//! Config store contract tests (Task 3).
//! `config.json` mirrors the Electron app's electron-store file: camelCase keys,
//! partial legacy files must parse with `DEFAULT_CONFIG` fallbacks.

use gitlabradar_core::models::{AppConfig, NotificationConfig, Theme, ViewMode};
use gitlabradar_core::store::ConfigStore;

fn default_notifications() -> NotificationConfig {
    NotificationConfig {
        enabled: true,
        new_mr_assigned: true,
        mr_mentioned: true,
        pipeline_started: false,
        pipeline_failed: true,
        pipeline_success: false,
        mr_approved: true,
    }
}

/// `DEFAULT_CONFIG` in `src/shared/types/config.ts`.
#[test]
fn defaults_match_ts_default_config() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::load(dir.path()).unwrap();

    let expected = AppConfig {
        refresh_interval: 60_000,
        launch_at_startup: false,
        notifications: default_notifications(),
        watched_project_ids: Vec::new(),
        watched_projects_data: Vec::new(),
        theme: Theme::System,
        failed_pipeline_max_age: 24,
        show_unassigned_mrs: false,
        show_commented_mrs: false,
        dismissed_pipelines: Vec::new(),
        dismissed_mrs: Vec::new(),
        dismissed_releases: Vec::new(),
        view_mode: ViewMode::Developer,
        untag_excluded_project_ids: Vec::new(),
        menubar_window_width: 500.0,
        menubar_window_height: 650.0,
    };
    assert_eq!(*store.get(), expected);
}

/// Brief Step 1: partial legacy file → defaults for absent keys, given values kept.
#[test]
fn partial_legacy_file_parses_with_defaults() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("config.json"),
        r#"{"refreshInterval": 30000, "theme": "dark"}"#,
    )
    .unwrap();

    let store = ConfigStore::load(dir.path()).unwrap();
    let config = store.get();
    assert_eq!(config.refresh_interval, 30_000);
    assert_eq!(config.theme, Theme::Dark);
    // Absent keys fall back to DEFAULT_CONFIG.
    assert!(!config.launch_at_startup);
    assert_eq!(config.failed_pipeline_max_age, 24);
    assert_eq!(config.view_mode, ViewMode::Developer);
    assert!(config.watched_project_ids.is_empty());
    assert_eq!(config.notifications, default_notifications());
    assert_eq!(config.menubar_window_width, 500.0);
    assert_eq!(config.menubar_window_height, 650.0);
}

/// Brief Step 1: update sets a value and the file on disk round-trips camelCase.
#[test]
fn update_persists_camel_case_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::load(dir.path()).unwrap();

    store.update(|config| {
        config.refresh_interval = 45_000;
        config.menubar_window_width = 420.0;
        config.menubar_window_height = 560.0;
    });

    // Visible immediately through get().
    assert_eq!(store.get().refresh_interval, 45_000);

    // On disk: camelCase keys only, value survived.
    let raw = std::fs::read_to_string(store.path()).unwrap();
    let on_disk: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(on_disk["refreshInterval"], 45_000);
    assert!(on_disk.get("refresh_interval").is_none());
    assert_eq!(on_disk["theme"], "system");
    assert_eq!(on_disk["notifications"]["newMRAssigned"], true);
    assert_eq!(on_disk["notifications"]["pipelineFailed"], true);
    assert_eq!(on_disk["notifications"]["pipelineStarted"], false);
    // Task 15: popup window size round-trips as camelCase numbers.
    assert_eq!(on_disk["menubarWindowWidth"], 420.0);
    assert_eq!(on_disk["menubarWindowHeight"], 560.0);

    // And a fresh load reads it back.
    let reloaded = ConfigStore::load(dir.path()).unwrap();
    assert_eq!(reloaded.get().refresh_interval, 45_000);
    assert_eq!(reloaded.get().menubar_window_width, 420.0);
    assert_eq!(reloaded.get().menubar_window_height, 560.0);
}

#[test]
fn missing_dir_loads_defaults_and_update_creates_file() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("deeply/nested/user-data");

    let store = ConfigStore::load(&nested).unwrap();
    assert_eq!(store.get().refresh_interval, 60_000);

    store.update(|config| config.theme = Theme::Light);
    assert!(nested.join("config.json").exists());
    let reloaded = ConfigStore::load(&nested).unwrap();
    assert_eq!(reloaded.get().theme, Theme::Light);
}

/// Unreadable (corrupt) file → defaults + log, never a hard failure.
#[test]
fn corrupt_file_falls_back_to_defaults() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("config.json"), "{not json at all").unwrap();

    let store = ConfigStore::load(dir.path()).unwrap();
    assert_eq!(*store.get(), AppConfig::default());
}
