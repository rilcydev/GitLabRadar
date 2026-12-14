//! Keychain-backed token storage, mirroring `src/main/store/keychain.ts`
//! (`saveToken`/`getToken`/`deleteToken` per account id) but using the macOS
//! Keychain via `security-framework` instead of electron-store + `safeStorage`.

use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};

use crate::{CoreError, CoreResult};

/// Keychain service shared by every account token; the account id is the
/// Keychain account (matches the TS keychain's per-account keys).
pub const TOKEN_SERVICE: &str = "com.tourniercy.gitlabradar.tokens";

/// `errSecItemNotFound` (-25300): stable Security-framework status for a
/// missing item. A miss is a normal state, not a failure.
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

/// Token storage backend, boxed into [`crate::store::AccountsStore`]: the
/// production implementation talks to the macOS Keychain
/// ([`KeychainStore`]); tests substitute an in-memory map so the
/// add-account flow runs headlessly without touching the user's Keychain.
pub trait TokenStore: Send + Sync {
    /// Stores `token` for `account_id`, replacing any previous value.
    fn save(&self, account_id: &str, token: &str) -> CoreResult<()>;

    /// Reads the token for `account_id`; `Ok(None)` when no item is stored.
    fn get(&self, account_id: &str) -> CoreResult<Option<String>>;

    /// Removes the token for `account_id`; `Ok(())` when nothing was stored.
    fn delete(&self, account_id: &str) -> CoreResult<()>;
}

/// Production [`TokenStore`]: the macOS Keychain via `security-framework`.
#[derive(Debug, Default, Clone, Copy)]
pub struct KeychainStore;

impl TokenStore for KeychainStore {
    fn save(&self, account_id: &str, token: &str) -> CoreResult<()> {
        save_token(account_id, token)
    }

    fn get(&self, account_id: &str) -> CoreResult<Option<String>> {
        get_token(account_id)
    }

    fn delete(&self, account_id: &str) -> CoreResult<()> {
        delete_token(account_id)
    }
}

/// Stores `token` for `account_id`, replacing any previous value.
pub fn save_token(account_id: &str, token: &str) -> CoreResult<()> {
    set_generic_password(TOKEN_SERVICE, account_id, token.as_bytes())
        .map_err(|err| CoreError::Keychain(format!("save token for {account_id}: {err}")))
}

/// Reads the token for `account_id`; `Ok(None)` when no item is stored.
pub fn get_token(account_id: &str) -> CoreResult<Option<String>> {
    match get_generic_password(TOKEN_SERVICE, account_id) {
        Ok(bytes) => String::from_utf8(bytes).map(Some).map_err(|err| {
            CoreError::Keychain(format!("token for {account_id} is not utf-8: {err}"))
        }),
        Err(err) if err.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(None),
        Err(err) => Err(CoreError::Keychain(format!(
            "get token for {account_id}: {err}"
        ))),
    }
}

/// Removes the token for `account_id`; `Ok(())` when nothing was stored.
pub fn delete_token(account_id: &str) -> CoreResult<()> {
    match delete_generic_password(TOKEN_SERVICE, account_id) {
        Ok(()) => Ok(()),
        Err(err) if err.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(()),
        Err(err) => Err(CoreError::Keychain(format!(
            "delete token for {account_id}: {err}"
        ))),
    }
}
