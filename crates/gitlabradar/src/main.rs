//! GitLabRadar menu-bar app entry.
//!
//! Startup order: resolve the data dir (Electron-compatible
//! `~/Library/Application Support/gitlabradar` on macOS) → migrate → load the
//! stores → claim the single-instance lock → start the polling engine → boot
//! GPUI and hand [`gitlabradar::state::AppState`] to the UI mounts.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use gitlabradar::autolaunch;
use gitlabradar::single_instance::{self, Instance};
use gitlabradar::state::{AppState, AppStores, RadarModel};
use gitlabradar::tray::{TrayCallbacks, TrayController, TrayGlobal};
use gitlabradar::windows::apply_theme;
use gitlabradar::windows::menubar::{clamped_size, MenubarWindow};
use gitlabradar::windows::prefs::PrefsWindow;
use gitlabradar_core::migrate::migrate_if_needed;
use gitlabradar_core::polling::TrayStatus;
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gpui_kit::{App, AppContext as _};

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("--version") => {
            println!("gitlabradar {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("--smoke") => smoke(),
        Some("--smoke-tray") => smoke_tray(),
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

/// `--smoke-tray`: the full boot (hermetic temp data dir — no real data,
/// lock or network) plus the tray, flipping the status gray → green one
/// second in so the icon swap is observable, then quitting (3 s, override
/// with `GITLABRADAR_SMOKE_SECS`). Temporary gate, removed in Task 24.
fn smoke_tray() -> ExitCode {
    let data_dir =
        std::env::temp_dir().join(format!("gitlabradar-smoke-tray-{}", std::process::id()));
    if let Err(err) = std::fs::create_dir_all(&data_dir) {
        eprintln!("gitlabradar: cannot create {}: {err}", data_dir.display());
        return ExitCode::FAILURE;
    }
    let config = Arc::new(ConfigStore::load(&data_dir).expect("config store loads"));
    let accounts = Arc::new(AccountsStore::with_keychain(&data_dir).expect("accounts store loads"));
    let pings = match single_instance::acquire(&data_dir) {
        Ok(Instance::Primary(primary)) => primary,
        _ => {
            eprintln!("gitlabradar: smoke-tray could not claim the instance lock");
            return ExitCode::FAILURE;
        }
    };
    let polling = gitlabradar_core::polling::spawn_with(Arc::clone(&accounts), Arc::clone(&config));
    let seconds: u64 = std::env::var("GITLABRADAR_SMOKE_SECS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(3);

    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);

        let model = cx.new(|cx| RadarModel::new(polling, Arc::clone(&config), cx));
        cx.set_global(AppState {
            stores: AppStores {
                config,
                accounts,
                login: Arc::new(autolaunch::OsLoginItem),
            },
            model,
            pings,
        });
        mount_tray(cx);

        // One second in: force a green snapshot through the model so the
        // observe → set_status chain visibly swaps the icon.
        let model = cx.global::<AppState>().model.clone();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            cx.update(|cx| {
                model.update(cx, |model, cx| {
                    let mut snapshot = (*model.snapshot()).clone();
                    snapshot.status = TrayStatus::Green;
                    model.apply_snapshots(Arc::new(snapshot), model.untag(), cx);
                });
            });
        })
        .detach();

        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_secs(seconds))
                .await;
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
    let accounts = Arc::new(AccountsStore::with_keychain(&data_dir).expect("accounts store loads"));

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
    // TS `setupAutoLaunch`: push the persisted flag onto the macOS login
    // item at boot. Best-effort — a failure must not block startup.
    if let Err(err) =
        autolaunch::sync_from_config(&autolaunch::OsLoginItem, config.get().launch_at_startup)
    {
        eprintln!("gitlabradar: launch-at-login sync failed: {err}");
    }
    let theme = config.get().theme;

    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        // Menu bar app: no Dock icon, no app menu bar (TS `LSUIElement`).
        // Info.plist alone is not enough — gpui requests windowing as a
        // regular app, which overrides the LSUIElement hint, so the policy
        // is pinned here at boot (gpui's documented use for menu bar tools).
        cx.set_activation_policy(gpui_kit::ActivationPolicy::Accessory);
        apply_theme(theme, cx);

        let model = cx.new(|cx| RadarModel::new(polling, Arc::clone(&config), cx));
        cx.set_global(AppState {
            stores: AppStores {
                config,
                accounts,
                login: Arc::new(autolaunch::OsLoginItem),
            },
            model,
            pings,
        });

        mount_tray(cx);
        mount_menubar(cx);
        spawn_ping_listener(cx);
    });

    ExitCode::SUCCESS
}

/// Opens the popup window (hidden) and registers its Esc binding. Sizes
/// come from the config (defaults 420×560), clamped to the Electron
/// envelope.
fn mount_menubar(cx: &mut App) {
    let state = cx.global::<AppState>();
    let config = state.stores.config.clone();
    let accounts = state.stores.accounts.clone();
    let model = state.model.clone();
    let (width, height) = {
        let config = config.get();
        clamped_size(config.menubar_window_width, config.menubar_window_height)
    };
    MenubarWindow::mount(width, height, config, accounts, model, cx);
}

/// Single-instance ping listener (T13's UDS socket): one ping per secondary
/// launch → toggle the popup. `try_recv_ping` is non-blocking (the channel
/// is a std mpsc), so a light poll keeps the wiring on the GPUI main thread
/// without another thread.
fn spawn_ping_listener(cx: &mut App) {
    cx.spawn(async move |cx| loop {
        cx.update(|cx| {
            let pinged = cx.global::<AppState>().pings.try_recv_ping().is_ok();
            if pinged {
                MenubarWindow::toggle(cx);
            }
        });
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    })
    .detach();
}

/// Creates the status item and feeds it from the radar model: the tray
/// mirrors `RadarModel`'s snapshot status for the whole application run.
/// The controller parks in a [`TrayGlobal`] — dropping it would cancel the
/// tray's driver tasks and orphan the native icon.
fn mount_tray(cx: &mut App) {
    let model = cx.global::<AppState>().model.clone();
    let controller = match TrayController::new(cx, tray_callbacks()) {
        Ok(controller) => controller,
        Err(err) => {
            // A missing tray must not take the app down (the fork's own
            // contract: run normally, report availability).
            eprintln!("gitlabradar: tray unavailable: {err}");
            return;
        }
    };
    let tray = cx.new(|_| controller);
    cx.set_global(TrayGlobal(tray.clone()));

    cx.observe(&model, |model, cx| {
        let status = model.read(cx).snapshot().status;
        // Task 22: the detected update rides the same observation — the tray
        // menu's conditional entry mirrors `update_info`.
        let update = model.read(cx).update_info().cloned();
        let tray = cx.global::<TrayGlobal>().0.clone();
        tray.update(cx, |tray, cx| {
            tray.set_status(cx, status);
            tray.set_update(cx, update);
        });
    })
    .detach();
    let status = model.read(cx).snapshot().status;
    let update = model.read(cx).update_info().cloned();
    tray.update(cx, |tray, cx| {
        tray.set_status(cx, status);
        tray.set_update(cx, update);
    });
}

/// Menu/click reactions. `open_prefs` opens (or focuses) the preferences
/// window; `check_updates` runs an immediate update check (Task 22 — the
/// result feeds the conditional menu entry + the prefs notice);
/// `open_update` opens the detected release's page; `refresh` polls now.
fn tray_callbacks() -> TrayCallbacks {
    TrayCallbacks {
        open_popup: Arc::new(MenubarWindow::toggle),
        open_prefs: Arc::new(PrefsWindow::open),
        refresh: Arc::new(|cx| {
            let model = cx.global::<AppState>().model.clone();
            model.update(cx, |model, _| model.refresh_now());
        }),
        check_updates: Arc::new(|cx| {
            let model = cx.global::<AppState>().model.clone();
            model.update(cx, |model, cx| model.request_update_check(cx));
        }),
        open_update: Arc::new(|cx| {
            let model = cx.global::<AppState>().model.clone();
            let url = model.read(cx).update_info().map(|info| info.url.clone());
            match url.filter(|url| !url.is_empty()) {
                Some(url) => gitlabradar::notify::open_url(&url),
                None => eprintln!("gitlabradar: update entry clicked without a release URL"),
            }
        }),
        quit: Arc::new(|cx| cx.quit()),
    }
}
