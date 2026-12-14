//! JSON-backed persistence for the Electron-compatible config and accounts
//! files, plus Keychain-backed token storage.

// `pub(crate)`: the one-shot legacy migration reuses the accounts file
// format directly; the public surface stays the re-exported store types.
pub(crate) mod accounts;
mod config;
pub mod keychain;

pub use accounts::AccountsStore;
pub use config::ConfigStore;
pub use keychain::{KeychainStore, TokenStore};
