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

use gitlabradar::notify::{Notice, NotificationSink};
use gitlabradar::single_instance::{self, Instance};
use gitlabradar::state::{RadarModel, UpdateStatus};
use gitlabradar::tray::TrayController;
use gitlabradar_core::models::{
    MergeRequest, MergeRequestAuthor, NotificationConfig, UpdateInfo, UserRole,
};
use gitlabradar_core::notifications::RadarEvent;
use gitlabradar_core::polling::{self, RadarSnapshot, TrayStatus, UntagSnapshot};
use gitlabradar_core::update::GitHubRelease;
use gpui_kit::AppContext as _;
use gpui_kit::TestAppContext;

/// Recording sink: gated [`Notice`]s land here instead of macOS, so the
/// pump/production wiring is observable headlessly.
#[derive(Default)]
struct RecordingSink {
    notices: Mutex<Vec<Notice>>,
}

impl NotificationSink for RecordingSink {
    fn dispatch(&self, notice: &Notice) {
        self.notices.lock().unwrap().push(notice.clone());
    }
}

fn test_mr() -> MergeRequest {
    MergeRequest {
        id: 7,
        iid: 3,
        title: "Fix the flux capacitor".into(),
        description: String::new(),
        web_url: "https://gitlab.example/mr/7".into(),
        project_id: 11,
        project_name: "ACME / Widget".into(),
        project_path: "acme/widget".into(),
        author: MergeRequestAuthor {
            id: 1,
            name: "Ada Lovelace".into(),
            username: "ada".into(),
            avatar_url: String::new(),
        },
        user_role: UserRole::Assignee,
        account_id: "acc".into(),
        state: gitlabradar_core::models::MergeRequestState::Opened,
        draft: false,
        created_at: String::new(),
        updated_at: String::new(),
        source_branch: "feature".into(),
        target_branch: "main".into(),
        merge_status: "can_be_merged".into(),
        has_conflicts: false,
        reviewers: Vec::new(),
        assignees: Vec::new(),
        user_notes_count: 0,
        user_mentioned_in_notes: false,
        approved_by: Vec::new(),
        approvals_required: 0,
    }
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

/// Waits (bounded) for a model condition. The update fetch runs on the
/// dedicated tokio runtime, NOT the GPUI executor, so
/// `cx.run_until_parked()` alone cannot wait for it — poll the model until
/// the response landed, then flush the executor (the mrs.rs test pattern).
fn wait_until(
    cx: &mut TestAppContext,
    model: &gpui_kit::Entity<RadarModel>,
    check: impl Fn(&RadarModel) -> bool,
) {
    // Sleep FIRST: the injected fetch completes in microseconds, so the
    // result is buffered in the channel before the GPUI receiver task ever
    // parks on it — the wake then happens on the test thread itself, which
    // is what gpui's deterministic scheduler requires (a wake from the
    // tokio worker thread trips its non-determinism detector).
    for _ in 0..500 {
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
        if model.update(cx, |model, _| check(model)) {
            return;
        }
    }
    panic!("condition not reached within 5s");
}

fn untag_snapshot(excluded_count: usize) -> Arc<UntagSnapshot> {
    Arc::new(UntagSnapshot {
        untag_projects: Vec::new(),
        excluded_count,
        // Any timestamp does: tests never read it back.
        last_updated: RadarSnapshot::empty().last_updated,
        loading: false,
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
            gitlabradar::state::pump(rx, |_: Vec<_>| {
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
        let model = entity.read(cx);
        model.refresh_now();
        model.restart_interval();
        model.recalculate_status();
    });
    // The untag command now also dispatches an untag-only refresh, so it
    // takes `&mut self` like the other interacting commands.
    entity.update(cx, |model, cx| model.clear_untag_exclusions(cx));

    // Update-info is carried on the model for the Task 22 update banner.
    entity.update(cx, |model, cx| {
        assert_eq!(model.update_status(), &UpdateStatus::Idle);
        assert!(model.update_info().is_none());
        model.apply_update_result(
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
        let pump = gitlabradar::state::pump(rx, move |_: Vec<_>| {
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
    let outcome =
        futures::executor::block_on(gitlabradar::state::pump(rx.clone(), move |_: Vec<_>| {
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

/// The event pump's notification wiring: gated events dispatch to the sink
/// with the exact TS copy, gated-out events dispatch nothing.
#[gpui_kit::test]
fn consume_events_gates_through_notification_config(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let sink = Arc::new(RecordingSink::default());
    let entity = cx.new(|_| {
        RadarModel::seeded_with_sink(
            hermetic_handle("consume"),
            Arc::clone(&sink) as Arc<dyn NotificationSink>,
        )
    });
    let notifications_on = NotificationConfig {
        enabled: true,
        new_mr_assigned: true,
        ..NotificationConfig::default()
    };

    // Flag on: the event survives the gate and reaches the sink with the
    // exact TS copy + the click URL.
    entity.update(cx, |model, cx| {
        model.consume_events(
            vec![RadarEvent::MrAssigned(test_mr())],
            &notifications_on,
            cx,
        )
    });
    {
        let notices = sink.notices.lock().unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].title, "New MR assigned");
        assert_eq!(notices[0].body, "Fix the flux capacitor\nBy Ada Lovelace");
        assert_eq!(
            notices[0].url.as_deref(),
            Some("https://gitlab.example/mr/7")
        );
    }

    // Kind flag off: gated out, nothing dispatched.
    let notifications_kind_off = NotificationConfig {
        new_mr_assigned: false,
        ..notifications_on.clone()
    };
    entity.update(cx, |model, cx| {
        model.consume_events(
            vec![RadarEvent::MrAssigned(test_mr())],
            &notifications_kind_off,
            cx,
        )
    });
    assert_eq!(sink.notices.lock().unwrap().len(), 1);

    // Master off: everything gated out, whatever the toggles.
    let notifications_master_off = NotificationConfig {
        enabled: false,
        new_mr_assigned: true,
        ..NotificationConfig::default()
    };
    entity.update(cx, |model, cx| {
        model.consume_events(
            vec![RadarEvent::MrAssigned(test_mr())],
            &notifications_master_off,
            cx,
        )
    });
    assert_eq!(sink.notices.lock().unwrap().len(), 1);
}

/// The test notification goes through the sink regardless of the
/// notification config (TS `sendTestNotification` is deliberately ungated).
#[gpui_kit::test]
fn send_test_notification_dispatches_ungated(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let sink = Arc::new(RecordingSink::default());
    let entity = cx.new(|_| {
        RadarModel::seeded_with_sink(
            hermetic_handle("test-notify"),
            Arc::clone(&sink) as Arc<dyn NotificationSink>,
        )
    });
    entity.update(cx, |model, _| {
        assert_eq!(model.test_notification_requests(), 0);
        model.send_test_notification();
    });
    let notices = sink.notices.lock().unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].title, "GitLabRadar");
    assert_eq!(notices[0].body, "This is a test notification.");
    assert_eq!(notices[0].url, None);
    drop(notices);
    cx.update(|cx| {
        assert_eq!(
            entity.read(cx).test_notification_requests(),
            1,
            "the observability counter still counts the dispatch"
        );
    });
}

/// A newer release lands in `update_status`/`update_info`; an older (or
/// equal) one resolves to up-to-date with no banner data.
#[gpui_kit::test]
fn update_check_records_newer_and_older_releases(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let entity = cx.new(|_| RadarModel::seeded(hermetic_handle("update")));

    // Newer release: v-prefixed tag is stripped, info lands on the model.
    entity.update(cx, |model, _| {
        model.set_update_fetcher(Arc::new(|| {
            Box::pin(async {
                Some(GitHubRelease {
                    tag_name: Some("v0.3.0".into()),
                    html_url: Some(
                        "https://github.com/rilcydev/GitLabRadar/releases/tag/v0.3.0".into(),
                    ),
                })
            })
        }));
    });
    entity.update(cx, |model, cx| model.request_update_check(cx));
    wait_until(cx, &entity, |model| {
        model.update_status() != &UpdateStatus::Idle
    });
    cx.update(|cx| {
        let model = entity.read(cx);
        assert_eq!(
            model.update_status(),
            &UpdateStatus::Available(UpdateInfo {
                version: "0.3.0".into(),
                url: "https://github.com/rilcydev/GitLabRadar/releases/tag/v0.3.0".into(),
            })
        );
        assert_eq!(
            model.update_info().map(|info| info.version.as_str()),
            Some("0.3.0")
        );
        assert_eq!(model.update_check_requests(), 1);
    });

    // Older release than the running app: up-to-date, banner data cleared.
    entity.update(cx, |model, _| {
        model.set_update_fetcher(Arc::new(|| {
            Box::pin(async {
                Some(GitHubRelease {
                    tag_name: Some("v0.0.1".into()),
                    html_url: None,
                })
            })
        }));
    });
    entity.update(cx, |model, cx| model.request_update_check(cx));
    wait_until(cx, &entity, |model| {
        model.update_status() == &UpdateStatus::UpToDate
    });
    cx.update(|cx| {
        let model = entity.read(cx);
        assert_eq!(model.update_status(), &UpdateStatus::UpToDate);
        assert!(model.update_info().is_none());
    });
}

/// A failed fetch collapses to up-to-date (TS `checkForUpdate` never
/// surfaces errors) and the popup-open hook throttles re-checks to the TS
/// 10-minute `CHECK_THROTTLE`.
#[gpui_kit::test]
fn failed_fetch_is_up_to_date_and_popup_show_throttles(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let entity = cx.new(|_| RadarModel::seeded(hermetic_handle("popup")));
    let fetches = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&fetches);
    entity.update(cx, |model, _| {
        model.set_update_fetcher(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { None })
        }));
    });

    // First popup show: stale (never checked) → one fetch.
    entity.update(cx, |model, cx| model.on_popup_show(cx));
    wait_until(cx, &entity, |model| {
        model.update_status() == &UpdateStatus::UpToDate
    });
    assert_eq!(fetches.load(Ordering::SeqCst), 1);

    // Second show inside the throttle window: no new fetch.
    entity.update(cx, |model, cx| model.on_popup_show(cx));
    cx.run_until_parked();
    assert_eq!(fetches.load(Ordering::SeqCst), 1);

    // The collapsed result: up-to-date, no update_info.
    cx.update(|cx| {
        let model = entity.read(cx);
        assert_eq!(model.update_status(), &UpdateStatus::UpToDate);
        assert!(model.update_info().is_none());
    });
}
