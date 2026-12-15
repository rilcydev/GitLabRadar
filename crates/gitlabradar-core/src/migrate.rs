//! One-shot import of the legacy Electron app's store files, run at startup
//! before any store is opened: `config.json` (root-level AppConfig JSON,
//! possibly with electron-store's `__internal__` key) and `accounts.json`
//! (root `{"accounts": [...]}`) are adopted in place from the same user-data
//! dir. The menubar popup size Electron kept in a third store,
//! `window-state.json` (`menuWindowSize`), maps onto the config's
//! `menubarWindowWidth`/`menubarWindowHeight` during the same merge (spec
//! §8). Account tokens stay in the Keychain owned by Electron and are never
//! touched here; the GPUI app prompts for re-entry (Task 21), which is why
//! every imported account is reported in [`MigrationReport::tokens_required`].
//!
//! Completion is guarded by a sibling marker **file** `.rust-migrated` (never
//! a key inside `config.json` — it would pollute the AppConfig schema and be
//! dropped by the next [`ConfigStore`] write). The marker is written last, so
//! a crash or persist failure mid-migration leaves it absent and the next
//! launch retries; both steps are idempotent because the source files are
//! rewritten in place in their canonical store format.
//!
//! Malformed or unreadable legacy files are treated as absent (defaults kept):
//! startup must never block on garbage input.

use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::models::{AppConfig, GitLabAccount};
use crate::store::accounts::{self, AccountsFile, ACCOUNTS_FILE};
use crate::store::ConfigStore;
use crate::{CoreError, CoreResult};

/// Sibling marker file; its existence alone means "already migrated".
const MARKER_FILE: &str = ".rust-migrated";

/// Outcome of [`migrate_if_needed`]: what was adopted and which accounts need
/// their token re-entered. Internal type, no serde contract.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MigrationReport {
    /// Accounts written to `accounts.json` (0 when none found).
    pub imported_accounts: usize,
    /// Keys present in the legacy config JSON object (unknown keys included).
    pub config_fields: usize,
    /// Names of imported accounts; their tokens live in Electron's Keychain
    /// and must be prompted for again.
    pub tokens_required: Vec<String>,
    /// True when the marker file was already present (no-op run).
    pub skipped: bool,
}

/// Legacy config file parsed for import: the merged values plus the number of
/// keys the legacy object carried (for the report).
struct LegacyConfig {
    config: AppConfig,
    fields: usize,
}

/// Legacy electron-store `window-state.json`: the tray only ever persisted
/// the menubar popup size there (`tray.ts`'s `windowStore`); every other
/// setting lives in `config.json`.
#[derive(Debug, Deserialize)]
struct LegacyWindowState {
    #[serde(rename = "menuWindowSize", default)]
    menu_window_size: Option<LegacyWindowSize>,
}

#[derive(Debug, Deserialize)]
struct LegacyWindowSize {
    width: f64,
    height: f64,
}

/// Imports the Electron store files in `dir` unless already migrated.
///
/// Missing or malformed legacy files degrade to defaults (reported as zeros);
/// the marker file is only created after the merged config and the imported
/// accounts are both persisted.
pub fn migrate_if_needed(dir: &Path) -> CoreResult<MigrationReport> {
    if dir.join(MARKER_FILE).exists() {
        return Ok(MigrationReport {
            skipped: true,
            ..MigrationReport::default()
        });
    }

    let legacy_config = read_legacy_config(dir)?;
    let legacy_accounts = read_legacy_accounts(dir)?;
    let window_size = read_legacy_window_state(dir)?;

    // Everything feeding the config merge: the legacy config object itself,
    // plus the popup size Electron kept separately in `window-state.json`
    // (spec §8).
    if legacy_config.is_some() || window_size.is_some() {
        let store = ConfigStore::load(dir)?;
        // serde defaults filled every absent key while parsing, so starting
        // from the parsed config (defaults when there is none) and
        // overlaying the window size IS the merge.
        let mut merged = legacy_config
            .as_ref()
            .map_or_else(AppConfig::default, |legacy| legacy.config.clone());
        if let Some((width, height)) = window_size {
            merged.menubar_window_width = width;
            merged.menubar_window_height = height;
        }
        store.update(|config| *config = merged.clone());
        verify_persisted_config(&store, &merged)?;
    }

    if !legacy_accounts.is_empty() {
        accounts::persist(&dir.join(ACCOUNTS_FILE), &legacy_accounts)?;
    }

    fs::create_dir_all(dir)?;
    fs::write(dir.join(MARKER_FILE), b"")?;

    Ok(MigrationReport {
        imported_accounts: legacy_accounts.len(),
        config_fields: legacy_config.map_or(0, |legacy| legacy.fields),
        tokens_required: legacy_accounts.iter().map(|a| a.name.clone()).collect(),
        skipped: false,
    })
}

/// Parses the legacy `config.json`; `None` when missing, unreadable, malformed
/// or not an object (treated as absent, never a failure).
fn read_legacy_config(dir: &Path) -> CoreResult<Option<LegacyConfig>> {
    let path = dir.join("config.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return Ok(None);
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        eprintln!(
            "migrate: malformed {}, ignoring: using defaults",
            path.display()
        );
        return Ok(None);
    };
    let serde_json::Value::Object(fields) = value else {
        eprintln!(
            "migrate: {} is not an object, ignoring: using defaults",
            path.display()
        );
        return Ok(None);
    };
    let field_count = fields.len();
    match serde_json::from_value::<AppConfig>(serde_json::Value::Object(fields)) {
        Ok(config) => Ok(Some(LegacyConfig {
            config,
            fields: field_count,
        })),
        Err(err) => {
            eprintln!("migrate: unusable {}, ignoring: {err}", path.display());
            Ok(None)
        }
    }
}

/// Parses the legacy `accounts.json`; empty when missing or malformed.
fn read_legacy_accounts(dir: &Path) -> CoreResult<Vec<GitLabAccount>> {
    let path = dir.join(ACCOUNTS_FILE);
    let Ok(raw) = fs::read_to_string(&path) else {
        return Ok(Vec::new());
    };
    match serde_json::from_str::<AccountsFile>(&raw) {
        Ok(file) => Ok(file.accounts),
        Err(err) => {
            eprintln!(
                "migrate: malformed {}, ignoring: no accounts imported ({err})",
                path.display()
            );
            Ok(Vec::new())
        }
    }
}

/// Parses the legacy `window-state.json`; `None` when missing or malformed
/// (treated as absent, never a failure) or when it carries no
/// `menuWindowSize`. Returns the `(width, height)` Electron stored there.
fn read_legacy_window_state(dir: &Path) -> CoreResult<Option<(f64, f64)>> {
    let path = dir.join("window-state.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return Ok(None);
    };
    match serde_json::from_str::<LegacyWindowState>(&raw) {
        Ok(state) => Ok(state.menu_window_size.map(|size| (size.width, size.height))),
        Err(err) => {
            eprintln!(
                "migrate: malformed {}, ignoring: no window size ({err})",
                path.display()
            );
            Ok(None)
        }
    }
}

/// Re-reads the persisted config and checks it matches what was merged;
/// [`ConfigStore::update`] swallows write failures, so this is what keeps
/// the marker from being written over a config that never landed.
fn verify_persisted_config(store: &ConfigStore, expected: &AppConfig) -> CoreResult<()> {
    let raw = fs::read_to_string(store.path())?;
    let persisted: AppConfig = serde_json::from_str(&raw)?;
    if persisted != *expected {
        return Err(CoreError::Store(
            "migrate: merged config did not persist, marker withheld".into(),
        ));
    }
    Ok(())
}
