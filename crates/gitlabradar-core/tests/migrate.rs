//! Legacy electron-store migration tests (Task 11).
//! `migrate_if_needed` adopts the Electron app's `config.json`/`accounts.json`
//! from the same dir, guards on the `.rust-migrated` marker file, and never
//! fails startup on missing or malformed legacy files.

use std::fs;
use std::path::Path;

use gitlabradar_core::migrate::migrate_if_needed;
use gitlabradar_core::models::{AppConfig, Theme};
use gitlabradar_core::store::{AccountsStore, ConfigStore};

const MARKER: &str = ".rust-migrated";

fn fixture_path(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// Seeds a tempdir with `fixture` copied in as `file_name`.
fn seed_dir(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (fixture, file_name) in files {
        fs::copy(fixture_path(fixture), dir.path().join(file_name)).unwrap();
    }
    dir
}

/// Brief (a): fixtures → report counts, config round-trips merged values,
/// accounts file contains both entries, marker written.
#[test]
fn imports_fixtures_and_writes_marker() {
    let dir = seed_dir(&[
        ("legacy-config.json", "config.json"),
        ("legacy-accounts.json", "accounts.json"),
    ]);

    let report = migrate_if_needed(dir.path()).unwrap();

    assert_eq!(report.config_fields, 5); // 4 real keys + `__internal__`
    assert_eq!(report.imported_accounts, 2);
    assert_eq!(report.tokens_required, vec!["Work", "Personal"]);
    assert!(!report.skipped);

    let config = ConfigStore::load(dir.path()).unwrap();
    {
        let cfg = config.get();
        assert_eq!(cfg.refresh_interval, 30_000);
        assert_eq!(cfg.theme, Theme::Dark);
        assert_eq!(cfg.watched_project_ids, vec![42, 7]);
        assert!(cfg.show_commented_mrs);
        // Absent keys keep DEFAULT_CONFIG values.
        assert_eq!(cfg.failed_pipeline_max_age, 24);
        assert!(!cfg.launch_at_startup);
    }

    let accounts = AccountsStore::with_keychain(dir.path()).unwrap();
    let all = accounts.get_all();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].id, "0f8b7f4e-1c2d-4e5a-9b6f-3a2c1d0e9f81");
    assert_eq!(all[0].name, "Work");
    assert_eq!(all[0].instance_url, "https://gitlab.com");
    assert!(all[0].is_active);
    assert_eq!(all[1].name, "Personal");
    assert!(!all[1].is_active);

    assert!(dir.path().join(MARKER).exists());
}

/// Brief (b): second call sees the marker and skips without touching anything.
#[test]
fn second_call_is_skipped() {
    let dir = seed_dir(&[
        ("legacy-config.json", "config.json"),
        ("legacy-accounts.json", "accounts.json"),
    ]);
    migrate_if_needed(dir.path()).unwrap();

    let report = migrate_if_needed(dir.path()).unwrap();

    assert!(report.skipped);
    assert_eq!(report.config_fields, 0);
    assert_eq!(report.imported_accounts, 0);
    assert!(report.tokens_required.is_empty());
}

/// Brief (c): malformed config JSON + valid accounts → Ok, defaults kept,
/// accounts still imported, marker written. Startup never blocks on garbage.
#[test]
fn malformed_config_tolerated_accounts_still_imported() {
    let dir = seed_dir(&[("legacy-accounts.json", "accounts.json")]);
    fs::write(dir.path().join("config.json"), "{not json at all").unwrap();

    let report = migrate_if_needed(dir.path()).unwrap();

    assert_eq!(report.config_fields, 0);
    assert_eq!(report.imported_accounts, 2);
    assert_eq!(report.tokens_required, vec!["Work", "Personal"]);
    assert!(!report.skipped);

    let config = ConfigStore::load(dir.path()).unwrap();
    assert_eq!(*config.get(), AppConfig::default());

    let accounts = AccountsStore::with_keychain(dir.path()).unwrap();
    assert_eq!(accounts.get_all().len(), 2);

    assert!(dir.path().join(MARKER).exists());
}

/// Brief (d): empty dir (first-time user) → zeros, marker only.
#[test]
fn empty_dir_reports_zeros_and_marks_migrated() {
    let dir = tempfile::tempdir().unwrap();

    let report = migrate_if_needed(dir.path()).unwrap();

    assert_eq!(report.config_fields, 0);
    assert_eq!(report.imported_accounts, 0);
    assert!(report.tokens_required.is_empty());
    assert!(!report.skipped);
    assert!(!dir.path().join("config.json").exists());
    assert!(!dir.path().join("accounts.json").exists());
    assert!(dir.path().join(MARKER).exists());
}

/// Spec §8: the menubar popup size Electron kept in `window-state.json`
/// lands in the merged config's `menubarWindowWidth`/`menubarWindowHeight`
/// alongside the adopted `config.json` values.
#[test]
fn window_state_size_migrates_into_the_merged_config() {
    let dir = seed_dir(&[
        ("legacy-config.json", "config.json"),
        ("legacy-window-state.json", "window-state.json"),
    ]);

    migrate_if_needed(dir.path()).unwrap();

    let config = ConfigStore::load(dir.path()).unwrap();
    assert_eq!(config.get().menubar_window_width, 777.0);
    assert_eq!(config.get().menubar_window_height, 555.0);
    assert_eq!(config.get().theme, Theme::Dark); // config.json still adopted
    assert!(dir.path().join(MARKER).exists());
}

/// `window-state.json` alone still migrates the size onto the defaults; a
/// malformed one degrades to the default sizes without failing the run.
#[test]
fn window_state_tolerates_missing_config_and_malformed_input() {
    let dir = seed_dir(&[("legacy-window-state.json", "window-state.json")]);
    migrate_if_needed(dir.path()).unwrap();
    let config = ConfigStore::load(dir.path()).unwrap();
    assert_eq!(config.get().menubar_window_width, 777.0);
    assert_eq!(config.get().menubar_window_height, 555.0);

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("window-state.json"), "{not json").unwrap();
    migrate_if_needed(dir.path()).unwrap();
    let config = ConfigStore::load(dir.path()).unwrap();
    assert_eq!(config.get().menubar_window_width, 420.0);
    assert_eq!(config.get().menubar_window_height, 560.0);
    assert!(dir.path().join(MARKER).exists());
}
