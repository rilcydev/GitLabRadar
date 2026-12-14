//! Accounts persistence, mirroring the Electron app's `src/main/store/accounts.ts`:
//! an `accounts.json` file in the user-data dir (electron-store compatible,
//! camelCase keys, pretty-printed) plus per-account tokens in the Keychain.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use uuid::Uuid;

use crate::models::GitLabAccount;
use crate::store::keychain::{KeychainStore, TokenStore};
use crate::CoreResult;

/// File name used by the TS accounts electron-store (`name: 'accounts'`).
pub(crate) const ACCOUNTS_FILE: &str = "accounts.json";

/// Sibling temp file written before the atomic [`std::fs::rename`] swap.
const ACCOUNTS_TMP: &str = "accounts.json.tmp";

/// Loads, exposes and persists [`GitLabAccount`]s as `accounts.json`, with
/// tokens held in the Keychain (never in the JSON file).
///
/// The file is only written on mutation, like electron-store: a fresh profile
/// has no file until the first `add`/`update`/`remove`.
pub struct AccountsStore {
    path: PathBuf,
    accounts: Mutex<Vec<GitLabAccount>>,
    /// Token backend, boxed so tests can substitute an in-memory map
    /// ([`TokenStore`]); production uses the macOS Keychain.
    tokens: Box<dyn TokenStore>,
}

impl AccountsStore {
    /// Production constructor: loads `dir/accounts.json` and stores tokens in
    /// the macOS Keychain. A missing or unreadable file yields an empty
    /// store (unreadable/corrupt is logged to stderr and never a hard failure).
    pub fn with_keychain(dir: &Path) -> CoreResult<Self> {
        Self::with_token_store(dir, Box::new(KeychainStore))
    }

    /// Like [`Self::with_keychain`], but the token backend is injected —
    /// the headless-test seam ([`TokenStore`]).
    pub fn with_token_store(dir: &Path, tokens: Box<dyn TokenStore>) -> CoreResult<Self> {
        let path = dir.join(ACCOUNTS_FILE);
        let accounts = match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<AccountsFile>(&raw) {
                Ok(file) => file.accounts,
                Err(err) => {
                    eprintln!(
                        "accounts: corrupt {}, starting empty: {err}",
                        path.display()
                    );
                    Vec::new()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(err) => {
                eprintln!(
                    "accounts: unreadable {}, starting empty: {err}",
                    path.display()
                );
                Vec::new()
            }
        };
        Ok(Self {
            path,
            accounts: Mutex::new(accounts),
            tokens,
        })
    }

    /// All accounts, in stored order.
    pub fn get_all(&self) -> Vec<GitLabAccount> {
        self.lock().clone()
    }

    /// Accounts with `isActive`, like TS `getActive()`.
    pub fn get_active(&self) -> Vec<GitLabAccount> {
        self.get_all().into_iter().filter(|a| a.is_active).collect()
    }

    /// Account by id, like TS `getById()`.
    pub fn get_by_id(&self, id: &str) -> Option<GitLabAccount> {
        self.lock().iter().find(|a| a.id == id).cloned()
    }

    /// Whether any account is stored, like TS `hasAccounts()`.
    pub fn has_accounts(&self) -> bool {
        !self.lock().is_empty()
    }

    /// Mirrors TS `add()`: generates a uuid v4 id, stores the token in the
    /// Keychain first (a failed token write aborts the add — the account is
    /// never persisted without its token), then appends and persists.
    ///
    /// `username`/`avatarUrl` start empty and are filled in by [`Self::update`]
    /// once the GitLab `/user` call returns, and new accounts start active.
    pub fn add(&self, name: &str, instance_url: &str, token: &str) -> CoreResult<GitLabAccount> {
        let id = Uuid::new_v4().to_string();
        self.tokens.save(&id, token)?;
        let account = GitLabAccount {
            id,
            name: name.to_string(),
            instance_url: instance_url.to_string(),
            username: String::new(),
            avatar_url: None,
            is_active: true,
        };
        let mut accounts = self.lock();
        accounts.push(account.clone());
        if let Err(err) = persist(&self.path, &accounts) {
            eprintln!(
                "accounts: persist failed for {}: {err}",
                self.path.display()
            );
        }
        Ok(account)
    }

    /// Applies `f` to the account with `id` and persists atomically, like TS
    /// `update()`; `None` when the id is unknown (TS returns null). Also backs
    /// TS `setActive()`.
    pub fn update(&self, id: &str, f: impl FnOnce(&mut GitLabAccount)) -> Option<GitLabAccount> {
        let mut accounts = self.lock();
        let account = accounts.iter_mut().find(|a| a.id == id)?;
        f(account);
        let updated = account.clone();
        if let Err(err) = persist(&self.path, &accounts) {
            eprintln!(
                "accounts: persist failed for {}: {err}",
                self.path.display()
            );
        }
        Some(updated)
    }

    /// Removes the account with `id` and its Keychain token, like TS `remove()`;
    /// `false` when the id is unknown. The token delete is best-effort and only
    /// logged on failure, exactly like the TS call order (file first, token after).
    pub fn remove(&self, id: &str) -> bool {
        let mut accounts = self.lock();
        let before = accounts.len();
        accounts.retain(|account| account.id != id);
        if accounts.len() == before {
            return false;
        }
        if let Err(err) = persist(&self.path, &accounts) {
            eprintln!(
                "accounts: persist failed for {}: {err}",
                self.path.display()
            );
        }
        drop(accounts);
        if let Err(err) = self.tokens.delete(id) {
            eprintln!("accounts: keychain delete failed for {id}: {err}");
        }
        true
    }

    /// Stores (or replaces) the Keychain token for an existing account —
    /// the preferences window's token re-entry flow for accounts migrated
    /// without one.
    pub fn set_token(&self, id: &str, token: &str) -> CoreResult<()> {
        self.tokens.save(id, token)
    }

    /// Token for `id`, like TS `getToken()`: a missing item or a backend
    /// failure yields `None` (the failure is logged).
    pub fn token(&self, id: &str) -> Option<String> {
        self.tokens.get(id).unwrap_or_else(|err| {
            eprintln!("accounts: token read failed for {id}: {err}");
            None
        })
    }

    /// Path of the backing `accounts.json`.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn lock(&self) -> MutexGuard<'_, Vec<GitLabAccount>> {
        self.accounts.lock().expect("accounts mutex poisoned")
    }
}

/// electron-store on-disk shape: a keyed object, not a bare array.
/// `pub(crate)` so the one-shot legacy migration (Task 11) reuses the exact
/// parse/write format instead of duplicating it.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct AccountsFile {
    pub(crate) accounts: Vec<GitLabAccount>,
}

pub(crate) fn persist(path: &Path, accounts: &[GitLabAccount]) -> CoreResult<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_file_name(ACCOUNTS_TMP);
    let file = AccountsFile {
        accounts: accounts.to_vec(),
    };
    fs::write(&tmp, serde_json::to_string_pretty(&file)?)?;
    fs::rename(&tmp, path)?;
    Ok(())
}
