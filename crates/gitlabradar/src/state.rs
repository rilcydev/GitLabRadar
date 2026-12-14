//! GPUI state bridge: [`RadarModel`] mirrors the polling engine's published
//! snapshots inside a GPUI entity, so the tray, menubar and windows (Tasks
//! 14-15) render live data and dispatch commands through one owner.

use std::cell::Cell;
use std::sync::Arc;

use gitlabradar_core::gitlab::GitLabClient;
use gitlabradar_core::models::{MergeRequest, UpdateInfo};
use gitlabradar_core::notifications::RadarEvent;
use gitlabradar_core::polling::{calculate_status, PollingHandle, RadarSnapshot, UntagSnapshot};
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gpui_kit::{Context, Entity, Global};

use crate::single_instance::PrimaryInstance;

/// Long-lived app state shared by every UI mount (tray, menubar, windows).
///
/// Set as an application global by `main`; UI tasks read
/// `cx.global::<AppState>()`.
pub struct AppState {
    /// Stores shared with the polling engine (see `polling::spawn_with`).
    pub stores: AppStores,
    /// Live radar state and the command surface.
    pub model: Entity<RadarModel>,
    /// One message per secondary-instance launch; Task 15 toggles the popup.
    pub pings: PrimaryInstance,
}

impl Global for AppState {}

/// Stores shared between the app shell and the polling engine.
pub struct AppStores {
    pub config: Arc<ConfigStore>,
    pub accounts: Arc<AccountsStore>,
}

/// GPUI entity mirroring the polling engine's published snapshots.
///
/// Owns the app's [`PollingHandle`] (it is not cloneable, so this entity is
/// the single owner): snapshot reads and every command go through it.
pub struct RadarModel {
    snapshot: Arc<RadarSnapshot>,
    untag: Arc<UntagSnapshot>,
    update_info: Option<UpdateInfo>,
    polling: PollingHandle,
    /// Observability for headless UI tests: how many times
    /// [`RadarModel::refresh_now`] was called through this model. The
    /// command itself always goes straight to the engine's control channel
    /// (same behavior in test and production); the counter only adds a way
    /// to observe the dispatch, since a `PollingHandle` cannot be spied on.
    refresh_requests: Cell<u64>,
    /// Same observability contract for the tray-status recalculations the
    /// MR tab's dismiss/restore commands dispatch ([`Self::status_recalculations`]).
    status_recalculations: Cell<u64>,
    /// Same observability contract for the "me" member actions (MR tab
    /// "Assign me"/"Add me as reviewer"): the command spawns a background
    /// GitLab write; the counter observes the dispatch without network.
    assign_me_requests: Cell<u64>,
    add_reviewer_requests: Cell<u64>,
}

impl RadarModel {
    /// Production constructor: seeds from the engine's current state and
    /// spawns the event pump over the engine's own event stream.
    pub fn new(polling: PollingHandle, cx: &mut Context<Self>) -> Self {
        let model = Self::seeded(polling);
        model.spawn_pump(cx);
        model
    }

    /// Seeds from the engine's current state without spawning the pump.
    ///
    /// Production callers want [`RadarModel::new`]; tests use this to drive
    /// the pump deterministically over a synthetic channel.
    pub fn seeded(polling: PollingHandle) -> Self {
        Self {
            snapshot: polling.snapshot(),
            untag: polling.untag_snapshot(),
            update_info: None,
            polling,
            refresh_requests: Cell::new(0),
            status_recalculations: Cell::new(0),
            assign_me_requests: Cell::new(0),
            add_reviewer_requests: Cell::new(0),
        }
    }

    /// How many [`RadarModel::refresh_now`] dispatches went through this
    /// model (test observation; see the field doc).
    pub fn refresh_requests(&self) -> u64 {
        self.refresh_requests.get()
    }

    /// Latest published radar snapshot.
    pub fn snapshot(&self) -> Arc<RadarSnapshot> {
        Arc::clone(&self.snapshot)
    }

    /// Latest published untag snapshot.
    pub fn untag(&self) -> Arc<UntagSnapshot> {
        Arc::clone(&self.untag)
    }

    /// Pending-release banner data, when an update has been detected.
    pub fn update_info(&self) -> Option<&UpdateInfo> {
        self.update_info.as_ref()
    }

    /// Stores the update-banner data (Task 22's update check fills it).
    pub fn set_update_info(&mut self, update_info: Option<UpdateInfo>, cx: &mut Context<Self>) {
        self.update_info = update_info;
        cx.notify();
    }

    /// Triggers an immediate poll cycle.
    pub fn refresh_now(&self) {
        self.refresh_requests.set(self.refresh_requests.get() + 1);
        self.polling.refresh_now();
    }

    /// Re-reads the refresh interval from config and restarts the cadence.
    pub fn restart_interval(&self) {
        self.polling.restart_interval();
    }

    /// Recomputes the tray status from the current snapshot and dismissed
    /// lists, without fetching.
    pub fn recalculate_status(&self) {
        self.polling.recalculate_status();
    }

    /// Empties the untag exclusion list.
    pub fn clear_untag_exclusions(&self) {
        self.polling.clear_untag_exclusions();
    }

    /// Per-batch apply step: the engine publishes snapshots BEFORE sending
    /// the events that announce them, so a batch means "re-read the latest
    /// and swap it in". Also usable to force a sync outside the pump.
    pub fn sync_from_engine(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.polling.snapshot();
        let untag = self.polling.untag_snapshot();
        self.apply_snapshots(snapshot, untag, cx);
    }

    /// Swaps in the given snapshots and notifies observers. Exposed so tests
    /// can drive the pump with synthetic snapshots.
    pub fn apply_snapshots(
        &mut self,
        snapshot: Arc<RadarSnapshot>,
        untag: Arc<UntagSnapshot>,
        cx: &mut Context<Self>,
    ) {
        self.snapshot = snapshot;
        self.untag = untag;
        cx.notify();
    }

    /// Spawns the production pump: one batch → one re-read + notify, until
    /// the engine's event channel closes (engine stopped or app exiting).
    fn spawn_pump(&self, cx: &Context<Self>) {
        let events = self.polling.events();
        cx.spawn(async move |model, cx| {
            pump(events, || {
                model.update(cx, RadarModel::sync_from_engine).is_ok()
            })
            .await;
        })
        .detach();
    }
}

/// Event-pump loop: waits for one `Vec<RadarEvent>` batch at a time and calls
/// `on_batch` after each delivered batch (the engine has already published
/// the matching snapshots by then).
///
/// Returns `true` if the channel closed (engine stopped — normal shutdown)
/// and `false` if `on_batch` reported the consuming entity gone.
///
/// Free of GPUI types so it is testable headlessly with a synthetic channel.
pub async fn pump(
    events: async_channel::Receiver<Vec<RadarEvent>>,
    mut on_batch: impl FnMut() -> bool,
) -> bool {
    loop {
        match events.recv().await {
            Ok(_) => {
                if !on_batch() {
                    return false;
                }
            }
            Err(async_channel::RecvError) => return true,
        }
    }
}

/// The two MR-tab member actions, differing only in the endpoint called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemberAction {
    Assign,
    AddReviewer,
}
