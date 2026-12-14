//! Accounts store round-trip (`accounts.json`, electron-store compatible) and
//! Keychain-backed token storage.

use std::collections::HashMap;
use std::fs;
use std::sync::Mutex;

use gitlabradar_core::models::GitLabAccount;
use gitlabradar_core::store::{keychain, AccountsStore, TokenStore};
use uuid::Uuid;

/// In-memory [`TokenStore`] — the headless stand-in for the macOS Keychain.
/// `Clone` shares the same underlying map, so a test keeps a handle while
/// the store boxes its own copy.
#[derive(Default, Clone)]
struct MapTokens(std::sync::Arc<Mutex<HashMap<String, String>>>);

impl MapTokens {
    fn get_entry(&self, account_id: &str) -> Option<String> {
        self.0
            .lock()
            .expect("map tokens mutex")
            .get(account_id)
            .cloned()
    }
}

impl TokenStore for MapTokens {
    fn save(&self, account_id: &str, token: &str) -> gitlabradar_core::CoreResult<()> {
        self.0
            .lock()
            .expect("map tokens mutex")
            .insert(account_id.to_string(), token.to_string());
        Ok(())
    }

    fn get(&self, account_id: &str) -> gitlabradar_core::CoreResult<Option<String>> {
        Ok(self.get_entry(account_id))
    }

    fn delete(&self, account_id: &str) -> gitlabradar_core::CoreResult<()> {
        self.0.lock().expect("map tokens mutex").remove(account_id);
        Ok(())
    }
}

/// The exact JSON shape the Electron app's `accounts` electron-store writes.
const EXISTING_FILE: &str = r#"{
  "accounts": [
    {
      "id": "b3f9c1a2-4d5e-4f6a-8b7c-9d0e1f2a3b4c",
      "name": "Work",
      "instanceUrl": "https://gitlab.com",
      "username": "me",
      "avatarUrl": null,
      "isActive": true
    }
  ]
}"#;

fn store_with_file(raw: Option<&str>) -> (tempfile::TempDir, AccountsStore, MapTokens) {
    let dir = tempfile::tempdir().expect("tempdir");
    if let Some(raw) = raw {
        fs::write(dir.path().join("accounts.json"), raw).expect("write accounts.json");
    }
    let tokens = MapTokens::default();
    let store =
        AccountsStore::with_token_store(dir.path(), Box::new(tokens.clone())).expect("load store");
    (dir, store, tokens)
}

fn work_account() -> GitLabAccount {
    GitLabAccount {
        id: "b3f9c1a2-4d5e-4f6a-8b7c-9d0e1f2a3b4c".into(),
        name: "Work".into(),
        instance_url: "https://gitlab.com".into(),
        username: "me".into(),
        avatar_url: None,
        is_active: true,
    }
}

#[test]
fn loads_existing_accounts_file() {
    let (_dir, store, _tokens) = store_with_file(Some(EXISTING_FILE));
    assert_eq!(store.get_all(), vec![work_account()]);
    assert_eq!(store.get_active(), vec![work_account()]);
    assert_eq!(
        store.get_by_id("b3f9c1a2-4d5e-4f6a-8b7c-9d0e1f2a3b4c"),
        Some(work_account())
    );
    assert_eq!(store.get_by_id("missing"), None);
    assert!(store.has_accounts());
}

#[test]
fn missing_file_yields_empty_store() {
    let (_dir, store, _tokens) = store_with_file(None);
    assert!(store.get_all().is_empty());
    assert!(store.get_active().is_empty());
    assert!(!store.has_accounts());
}

#[test]
fn add_generates_uuid_id_and_persists_camel_case() {
    let (dir, store, tokens) = store_with_file(None);
    let added = store
        .add("Work", "https://gitlab.com", "glpat-token")
        .expect("add");
    Uuid::parse_str(&added.id).expect("id is a uuid v4");
    assert_eq!(added.name, "Work");
    assert_eq!(added.instance_url, "https://gitlab.com");
    assert!(added.is_active);

    let raw = fs::read_to_string(dir.path().join("accounts.json")).expect("read back");
    assert!(raw.contains("\"instanceUrl\""), "camelCase contract: {raw}");
    assert!(raw.contains(&added.id), "persisted id: {raw}");

    let reloaded = AccountsStore::with_keychain(dir.path()).expect("reload");
    assert_eq!(reloaded.get_all(), vec![added.clone()]);

    // The token went to the TokenStore backend, keyed by the generated id.
    assert_eq!(tokens.get_entry(&added.id).as_deref(), Some("glpat-token"));
    assert_eq!(store.token(&added.id).as_deref(), Some("glpat-token"));
}

#[test]
fn set_token_stores_token_for_existing_account() {
    let (_dir, store, tokens) = store_with_file(Some(EXISTING_FILE));
    let id = "b3f9c1a2-4d5e-4f6a-8b7c-9d0e1f2a3b4c";
    assert_eq!(store.token(id), None, "migrated account starts tokenless");

    store
        .set_token(id, "glpat-reentered")
        .expect("token saved for existing account");
    assert_eq!(store.token(id).as_deref(), Some("glpat-reentered"));
    assert_eq!(tokens.get_entry(id).as_deref(), Some("glpat-reentered"));
}

#[test]
fn update_mutates_and_persists() {
    let (_dir, store, _tokens) = store_with_file(None);
    let added = store
        .add("Work", "https://gitlab.com", "glpat-token")
        .expect("add");

    let updated = store
        .update(&added.id, |account| account.is_active = false)
        .expect("update existing");
    assert!(!updated.is_active);
    assert!(store.get_active().is_empty());
    assert_eq!(store.get_all(), vec![updated]);

    assert!(
        store.update("missing", |_| {}).is_none(),
        "unknown id → None, like TS null"
    );
}

#[test]
fn remove_deletes_account_and_persists() {
    let (dir, store, tokens) = store_with_file(None);
    let added = store
        .add("Work", "https://gitlab.com", "glpat-token")
        .expect("add");

    assert!(store.remove(&added.id), "existing id removed");
    assert!(store.get_all().is_empty());
    assert!(!store.remove(&added.id), "unknown id → false, like TS");
    assert!(!store.has_accounts());
    assert!(
        tokens.get_entry(&added.id).is_none(),
        "remove deletes the backend token"
    );
    assert_eq!(store.token(&added.id), None);

    let raw = fs::read_to_string(dir.path().join("accounts.json")).expect("read back");
    assert!(
        raw.contains("\"accounts\": []"),
        "persisted empty list: {raw}"
    );
}

/// Keychain-safe everywhere: a `SecItemCopyMatching` miss needs no user
/// interaction and must come back as `None`, not an error.
#[test]
fn token_of_unknown_account_is_none() {
    let (_dir, store, _tokens) = store_with_file(None);
    let unknown = Uuid::new_v4().to_string();
    assert_eq!(store.token(&unknown), None);
    assert_eq!(
        keychain::get_token(&unknown).expect("miss is not an error"),
        None
    );
}

/// Full Keychain round-trip. Ignored by default: it touches the real login
/// Keychain and may prompt. Run manually with `cargo test -p gitlabradar-core
/// --test accounts_keychain -- --ignored`.
#[test]
#[cfg(target_os = "macos")]
#[ignore = "touches the real login Keychain and may prompt"]
fn keychain_round_trip() {
    let id = Uuid::new_v4().to_string();
    let _ = keychain::delete_token(&id); // clean slate if a previous run leaked

    keychain::save_token(&id, "glpat-roundtrip").expect("save");
    assert_eq!(
        keychain::get_token(&id).expect("get").as_deref(),
        Some("glpat-roundtrip")
    );

    keychain::save_token(&id, "glpat-rotated").expect("replace");
    assert_eq!(
        keychain::get_token(&id).expect("get").as_deref(),
        Some("glpat-rotated")
    );

    keychain::delete_token(&id).expect("delete");
    assert_eq!(keychain::get_token(&id).expect("get after delete"), None);
}
