//! Headless tests for the app state bridge (`gitlabradar::state`) and the
//! single-instance lock (`gitlabradar::single_instance`).
//!
//! UI tests run on gpui-kit's harness (`#[gpui_kit::test]`, `test-support`):
//! real entity + notify machinery, no window. The pump loop is additionally
//! exercised without GPUI through a synthetic channel.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gitlabradar::single_instance::{self, Instance};
use gitlabradar::state::RadarModel;
use gitlabradar::tray::{icon_for, TrayController};
use gitlabradar_core::models::UpdateInfo;
use gitlabradar_core::polling::{self, RadarSnapshot, TrayStatus, UntagSnapshot};
use gpui_kit::AppContext as _;
use gpui_kit::TestAppContext;
use tray_core::{TrayIcon, TrayIconImage};

/// Every status has a real 16×16 sRGBA bitmap behind it (the committed PNG
/// decodes), at 1x only: the pinned tray fork validates bitmap byte length
/// against `width * height` while every backend treats the bytes as
/// `pixel_width × pixel_height`, so scale ≥ 2 corrupts the icon.
#[test]
fn tray_icons_decode_as_single_scale_bitmaps() {
    let mut signatures = Vec::new();
    for status in [
        TrayStatus::Red,
        TrayStatus::Orange,
        TrayStatus::Green,
        TrayStatus::Gray,
    ] {
        let TrayIcon::Bitmap(bitmap) = icon_for(status) else {
            panic!("{status:?} must decode to a bitmap icon");
        };
        assert!(
            !bitmap.is_templated(),
            "{status:?}: tray icons are colored, not template"
        );
        assert_eq!(bitmap.images().len(), 1, "{status:?}: single-scale icon");
        let image: &TrayIconImage = &bitmap.images()[0];
        assert_eq!((image.width(), image.height(), image.scale()), (16, 16, 1));
        assert_eq!(image.rgba().len(), 16 * 16 * 4);
        // A filled circle: opaque center pixel in the status color.
        let center = &image.rgba()[(8 * 16 + 8) * 4..(8 * 16 + 8) * 4 + 4];
        assert_eq!(center[3], 255, "{status:?}: center pixel opaque");
        signatures.push((status, center[0], center[1], center[2]));
    }
    let mut colors: Vec<(u8, u8, u8)> = signatures.iter().map(|s| (s.1, s.2, s.3)).collect();
    colors.sort();
    colors.dedup();
    assert_eq!(
        colors.len(),
        4,
        "each status must have its own color: {signatures:?}"
    );
}

/// `set_status` swaps the current icon id and skips redundant swaps
/// (`TrayController::detached` carries no native status item, so nothing
/// outside the id is observable headlessly).
#[gpui_kit::test]
fn tray_set_status_swaps_icon_and_ignores_repeats(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        let tray = TrayController::detached();
        assert_eq!(tray.status(), TrayStatus::Gray);
        tray.set_status(cx, TrayStatus::Green);
        assert_eq!(tray.status(), TrayStatus::Green);
        tray.set_status(cx, TrayStatus::Green);
        assert_eq!(tray.status(), TrayStatus::Green);
        tray.set_status(cx, TrayStatus::Red);
        assert_eq!(tray.status(), TrayStatus::Red);
    });
}

/// Fresh per-test data dir; the process id keeps parallel tests apart.
fn temp_data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gitlabradar-tests-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Handle over an empty data dir: no accounts, so the engine never performs
/// HTTP and every publish is a deterministic `RadarSnapshot::empty()`.
fn hermetic_handle(name: &str) -> polling::PollingHandle {
    polling::spawn(temp_data_dir(name))
}

fn snapshot_with_status(status: TrayStatus) -> Arc<RadarSnapshot> {
    let mut snapshot = RadarSnapshot::empty();
    snapshot.status = status;
    Arc::new(snapshot)
}

fn untag_snapshot(excluded_count: usize) -> Arc<UntagSnapshot> {
    Arc::new(UntagSnapshot {
        untag_projects: Vec::new(),
        excluded_count,
        // Any timestamp does: tests never read it back.
        last_updated: RadarSnapshot::empty().last_updated,
    })
}

/// A synthetic event batch pumped through the model's channel makes the
/// model's snapshot pointer move and fires notifications.
#[gpui_kit::test]
fn pump_applies_synthetic_batches_and_notifies(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    // Seeded without the production pump so the test drives the loop itself.
    let entity = cx.new(|_| RadarModel::seeded(hermetic_handle("pump")));

    let notified = Arc::new(AtomicUsize::new(0));
    entity.update(cx, |_, cx| {
        let notified = Arc::clone(&notified);
        cx.observe_self(move |_, _| {
            notified.fetch_add(1, Ordering::SeqCst);
        })
        .detach();
    });

    // What the pump should apply per batch; the test swaps it between sends.
    let latest = Arc::new(Mutex::new((
        snapshot_with_status(TrayStatus::Green),
        untag_snapshot(0),
    )));

    let (tx, rx) = async_channel::unbounded::<Vec<gitlabradar_core::notifications::RadarEvent>>();
    entity.update(cx, |_, cx| {
        let latest = Arc::clone(&latest);
        cx.spawn(async move |model, cx| {
            gitlabradar::state::pump(rx, || {
                let (snapshot, untag) = latest.lock().unwrap().clone();
                model
                    .update(cx, |model, cx| model.apply_snapshots(snapshot, untag, cx))
                    .is_ok()
            })
            .await;
        })
        .detach();
    });

    tx.try_send(Vec::new()).unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let model = entity.read(cx);
        assert_eq!(model.snapshot().status, TrayStatus::Green);
        assert_eq!(model.untag().excluded_count, 0);
    });
    assert_eq!(notified.load(Ordering::SeqCst), 1);

    // A second batch carries new state: pointer and notifications move again.
    *latest.lock().unwrap() = (snapshot_with_status(TrayStatus::Red), untag_snapshot(3));
    drop(latest);
    tx.try_send(Vec::new()).unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let model = entity.read(cx);
        assert_eq!(model.snapshot().status, TrayStatus::Red);
        assert_eq!(model.untag().excluded_count, 3);
    });
    assert_eq!(notified.load(Ordering::SeqCst), 2);

    // Closing the channel (engine stopped) ends the pump without panicking.
    drop(tx);
    cx.run_until_parked();
}

/// `sync_from_engine` re-reads the engine's published state, discarding
/// anything stale in the model, and the command wrappers delegate without
/// requiring the polling thread to answer synchronously.
#[gpui_kit::test]
fn model_mirrors_engine_and_delegates_commands(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let entity = cx.new(|_| RadarModel::seeded(hermetic_handle("mirror")));

    // A NoAccounts engine always publishes empty/gray snapshots, so after a
    // sync the model must reflect the engine again.
    entity.update(cx, |model, cx| {
        model.apply_snapshots(
            snapshot_with_status(TrayStatus::Green),
            untag_snapshot(1),
            cx,
        );
    });
    entity.update(cx, RadarModel::sync_from_engine);
    cx.update(|cx| {
        let model = entity.read(cx);
        assert_eq!(model.snapshot().status, TrayStatus::Gray);
        assert!(model.snapshot().merge_requests.is_empty());
        assert!(model.untag().untag_projects.is_empty());
    });

    cx.update(|cx| {
        entity.read(cx).refresh_now();
        entity.read(cx).restart_interval();
        entity.read(cx).recalculate_status();
        entity.read(cx).clear_untag_exclusions();
    });

    // Update-info is carried on the model for the Task 22 update banner.
    entity.update(cx, |model, cx| {
        assert!(model.update_info().is_none());
        model.set_update_info(
            Some(UpdateInfo {
                version: "0.3.0".into(),
                url: "https://example.com/release".into(),
            }),
            cx,
        );
    });
    cx.update(|cx| {
        let info = entity.read(cx).update_info().expect("update info set");
        assert_eq!(info.version, "0.3.0");
    });
}

/// Pump loop, no GPUI: one apply per delivered batch, stop on channel close
/// or when the consumer reports the entity gone.
#[test]
fn pump_applies_per_batch_until_close() {
    let (tx, rx) = async_channel::unbounded::<Vec<gitlabradar_core::notifications::RadarEvent>>();
    let applies = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&applies);
    let (outcome, ()) = futures::executor::block_on(async {
        let pump = gitlabradar::state::pump(rx, move || {
            counter.fetch_add(1, Ordering::SeqCst);
            true
        });
        let send = async {
            tx.try_send(Vec::new()).unwrap();
            tx.try_send(Vec::new()).unwrap();
            // Close the channel now: `join` keeps this future alive until the
            // pump finishes, so an implicit drop would never run.
            drop(tx);
        };
        futures::future::join(pump, send).await
    });
    assert!(outcome, "pump should report channel-closed shutdown");
    assert_eq!(applies.load(Ordering::SeqCst), 2);
}

#[test]
fn pump_stops_when_the_consumer_reports_gone() {
    let (tx, rx) = async_channel::unbounded::<Vec<gitlabradar_core::notifications::RadarEvent>>();
    tx.try_send(Vec::new()).unwrap();
    tx.try_send(Vec::new()).unwrap();
    let applies = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&applies);
    let outcome = futures::executor::block_on(gitlabradar::state::pump(rx.clone(), move || {
        counter.fetch_add(1, Ordering::SeqCst);
        false
    }));
    assert!(!outcome, "pump should report consumer-gone shutdown");
    assert_eq!(applies.load(Ordering::SeqCst), 1);
    // The unconsumed batch stays queued behind the dead pump.
    assert!(rx.try_recv().is_ok());
}

/// First `acquire` wins the lock and receives the second launch's ping; a
/// dropped lock cleans the socket so the next launch binds again.
#[test]
fn single_instance_pings_and_recovers_from_stale_lock() {
    let dir = temp_data_dir("single-instance");

    let primary = match single_instance::acquire(&dir).unwrap() {
        Instance::Primary(primary) => primary,
        Instance::Secondary => panic!("fresh dir should yield the primary instance"),
    };
    assert!(matches!(
        single_instance::acquire(&dir).unwrap(),
        Instance::Secondary
    ));

    // The ping travels over the listener thread; poll briefly for it.
    let ping = (0..100).find_map(|_| {
        primary.try_recv_ping().ok().map(|_| true).or_else(|| {
            std::thread::sleep(Duration::from_millis(20));
            None
        })
    });
    assert_eq!(
        ping,
        Some(true),
        "primary should receive the secondary's ping"
    );

    drop(primary);
    // Socket removed with the guard: the next launch becomes primary again.
    assert!(matches!(
        single_instance::acquire(&dir).unwrap(),
        Instance::Primary(_)
    ));
}

/// A leftover file at the socket path (crashed instance) must not wedge the
/// lock: acquire clears it and binds.
#[test]
fn single_instance_recovers_from_stale_socket_file() {
    let dir = temp_data_dir("stale-socket");
    std::fs::write(dir.join(single_instance::SOCKET_NAME), b"junk").unwrap();

    assert!(matches!(
        single_instance::acquire(&dir).unwrap(),
        Instance::Primary(_)
    ));
}

/// Two near-simultaneous launches must yield exactly one primary: the loser
/// pings the winner's socket instead of unlinking it.
#[test]
fn simultaneous_acquires_yield_exactly_one_primary() {
    let dir = temp_data_dir("simultaneous");
    let dir = Arc::new(dir);

    let results: Vec<Instance> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let dir = Arc::clone(&dir);
                scope.spawn(move || single_instance::acquire(&dir).unwrap())
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    let primaries = results
        .iter()
        .filter(|r| matches!(r, Instance::Primary(_)))
        .count();
    let secondaries = results
        .iter()
        .filter(|r| matches!(r, Instance::Secondary))
        .count();
    assert_eq!(primaries, 1, "exactly one launch may win the lock");
    assert_eq!(secondaries, 1, "the loser must ping and stand down");
}
