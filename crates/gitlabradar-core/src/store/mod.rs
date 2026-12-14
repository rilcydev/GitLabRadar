//! JSON-backed persistence for the Electron-compatible config and accounts
//! files, plus Keychain-backed token storage.

mod accounts;
mod config;
pub mod keychain;

pub use accounts::AccountsStore;
pub use config::ConfigStore;
