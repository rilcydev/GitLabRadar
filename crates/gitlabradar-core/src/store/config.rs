//! Config persistence, mirroring the Electron app's `electron-store` layout:
//! a `config.json` file in the user-data dir, camelCase keys, pretty-printed.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use crate::models::AppConfig;
use crate::CoreResult;

/// File name used by electron-store's default store.
const CONFIG_FILE: &str = "config.json";

/// Sibling temp file written before the atomic [`std::fs::rename`] swap.
const CONFIG_TMP: &str = "config.json.tmp";

/// Loads, exposes and persists [`AppConfig`] as `config.json`.
///
/// The file is only written on [`ConfigStore::update`], like electron-store:
/// a fresh profile has no file until the first mutation.
pub struct ConfigStore {
    path: PathBuf,
    config: Mutex<AppConfig>,
}

impl ConfigStore {
    /// Loads `dir/config.json`. A missing or unreadable file yields defaults
    /// (unreadable/corrupt is logged to stderr and never a hard failure).
    pub fn load(dir: &Path) -> CoreResult<Self> {
        let path = dir.join(CONFIG_FILE);
        let config = match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str(&raw) {
                Ok(config) => config,
                Err(err) => {
                    eprintln!("config: corrupt {}, using defaults: {err}", path.display());
                    AppConfig::default()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => AppConfig::default(),
            Err(err) => {
                eprintln!(
                    "config: unreadable {}, using defaults: {err}",
                    path.display()
                );
                AppConfig::default()
            }
        };
        Ok(Self {
            path,
            config: Mutex::new(config),
        })
    }

    /// Current config; hold the guard while reading multiple fields.
    pub fn get(&self) -> MutexGuard<'_, AppConfig> {
        self.config.lock().expect("config mutex poisoned")
    }

    /// Applies `f` to the config and persists it atomically (tmp file + rename).
    /// The in-memory config keeps the mutation even if the write fails; the
    /// failure is logged and retried on the next update.
    pub fn update(&self, f: impl FnOnce(&mut AppConfig)) {
        let mut config = self.config.lock().expect("config mutex poisoned");
        f(&mut config);
        if let Err(err) = persist(&self.path, &config) {
            eprintln!("config: persist failed for {}: {err}", self.path.display());
        }
    }

    /// Path of the backing `config.json`.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn persist(path: &Path, config: &AppConfig) -> CoreResult<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_file_name(CONFIG_TMP);
    fs::write(&tmp, serde_json::to_string_pretty(config)?)?;
    fs::rename(&tmp, path)?;
    Ok(())
}
