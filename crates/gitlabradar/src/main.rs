//! GitLabRadar menu-bar app entry.
//!
//! Startup order: resolve the data dir (Electron-compatible
//! `~/Library/Application Support/gitlabradar` on macOS) → migrate → load the
//! stores → claim the single-instance lock → start the polling engine → boot
//! GPUI and hand [`gitlabradar::state::AppState`] to the UI mounts.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use gitlabradar::single_instance::{self, Instance};
use gitlabradar::state::{AppState, AppStores, RadarModel};
use gitlabradar_core::migrate::migrate_if_needed;
use gitlabradar_core::models::Theme as CoreTheme;
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, AppContext as _};

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("--version") => {
            println!("gitlabradar {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("--smoke") => smoke(),
        _ => run(),
    }
}

/// `--smoke`: boots the GPUI stack headlessly and quits after a moment.
/// Gate for CI and Task 24; no data dir, lock or engine involved.
fn smoke() -> ExitCode {
    struct SmokeWindow;

    impl gpui_kit::Render for SmokeWindow {
        fn render(
            &mut self,
            _: &mut gpui_kit::Window,
            _: &mut gpui_kit::Context<Self>,
        ) -> impl gpui_kit::IntoElement {
            gpui_kit::div()
        }
    }

    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            gpui_kit::WindowOptions {
                show: false,
                focus: false,
                ..Default::default()
            },
            cx,
            |_, cx| cx.new(|_| SmokeWindow),
        )
        .detach();
        cx.spawn(async |cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    ExitCode::SUCCESS
}

/// Full startup: stores, single-instance lock, polling engine, GPUI shell.
fn run() -> ExitCode {
    let Some(data_dir) = dirs::data_dir().map(|dir| dir.join("gitlabradar")) else {
        eprintln!("gitlabradar: no user data directory available");
        return ExitCode::FAILURE;
    };
    if let Err(err) = std::fs::create_dir_all(&data_dir) {
        eprintln!("gitlabradar: cannot create {}: {err}", data_dir.display());
        return ExitCode::FAILURE;
    }
    if let Err(err) = migrate_if_needed(&data_dir) {
        // A failed migration is not fatal: stores load with what they can.
        eprintln!("gitlabradar: migration skipped: {err}");
    }
    let config = Arc::new(ConfigStore::load(&data_dir).expect("config store loads"));
    let accounts = Arc::new(AccountsStore::load(&data_dir).expect("accounts store loads"));

    // Single instance before the engine so a second launch never polls.
    let pings = match single_instance::acquire(&data_dir) {
        Ok(Instance::Primary(primary)) => primary,
        Ok(Instance::Secondary) => return ExitCode::SUCCESS, // pinged the running instance
        Err(err) => {
            eprintln!("gitlabradar: single-instance lock failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    // App and engine share the store instances (see `polling::spawn_with`).
    let polling = gitlabradar_core::polling::spawn_with(Arc::clone(&accounts), Arc::clone(&config));
    let theme = config.get().theme;

    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        apply_theme(theme, cx);

        let model = cx.new(|cx| RadarModel::new(polling, cx));
        cx.set_global(AppState {
            stores: AppStores { config, accounts },
            model,
            pings,
        });

        // Task 14: mount_tray(cx) — tray icon fed by cx.global::<AppState>().model.
        // Task 15: mount_menubar(cx) — popup window toggled per AppState pings.
    });

    ExitCode::SUCCESS
}

/// Applies the configured theme; `system` tracks the macOS appearance.
/// Task 21 re-applies live when preferences change it.
fn apply_theme(theme: CoreTheme, cx: &mut App) {
    match theme {
        CoreTheme::System => Theme::sync_system_appearance(None, cx),
        CoreTheme::Light => Theme::change(ThemeMode::Light, None, cx),
        CoreTheme::Dark => Theme::change(ThemeMode::Dark, None, cx),
    }
}
