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

    /// How many tray-status recalculations ([`Self::dismiss_mr`]/
    /// [`Self::restore_mrs`]) dispatched through this model.
    pub fn status_recalculations(&self) -> u64 {
        self.status_recalculations.get()
    }

    /// How many "Assign me" actions dispatched through this model.
    pub fn assign_me_requests(&self) -> u64 {
        self.assign_me_requests.get()
    }

    /// How many "Add me as reviewer" actions dispatched through this model.
    pub fn add_reviewer_requests(&self) -> u64 {
        self.add_reviewer_requests.get()
    }

    /// Hides one MR: appends its id to the config `dismissedMRs` list (idem
    /// potent, TS `GITLAB_DISMISS_MR` handler) and recomputes the tray
    /// status from the now-smaller visible set.
    pub fn dismiss_mr(&mut self, mr_id: i64, config: &ConfigStore, cx: &mut Context<Self>) {
        config.update(|config| {
            if !config.dismissed_mrs.contains(&mr_id) {
                config.dismissed_mrs.push(mr_id);
            }
        });
        self.recalculate_and_apply_status(config, cx);
    }

    /// Restores every hidden MR: empties `dismissedMRs` (TS
    /// `GITLAB_RESTORE_MRS`) and recomputes the tray status.
    pub fn restore_mrs(&mut self, config: &ConfigStore, cx: &mut Context<Self>) {
        config.update(|config| config.dismissed_mrs.clear());
        self.recalculate_and_apply_status(config, cx);
    }

    /// MR-tab "Assign me" (TS `GITLAB_ASSIGN_MR` with the `[0]` "me"
    /// sentinel): assigns the owning account's current user to the MR.
    /// Builds a one-off [`GitLabClient`] from the account's stored data —
    /// the TS handler loops over all active accounts because the renderer
    /// does not send the account id, while the Rust [`MergeRequest`] carries
    /// its `account_id`, so the loop collapses to one exact lookup.
    pub fn assign_me(
        &mut self,
        mr: &MergeRequest,
        accounts: &AccountsStore,
        cx: &mut Context<Self>,
    ) {
        self.assign_me_requests
            .set(self.assign_me_requests.get() + 1);
        self.request_member_action(mr, accounts, MemberAction::Assign, cx);
    }

    /// MR-tab "Add me as reviewer" (TS `GITLAB_ADD_REVIEWER`, same "me"
    /// sentinel): adds the owning account's current user as reviewer.
    pub fn add_me_reviewer(
        &mut self,
        mr: &MergeRequest,
        accounts: &AccountsStore,
        cx: &mut Context<Self>,
    ) {
        self.add_reviewer_requests
            .set(self.add_reviewer_requests.get() + 1);
        self.request_member_action(mr, accounts, MemberAction::AddReviewer, cx);
    }

    /// Shared tail of [`Self::assign_me`]/[`Self::add_me_reviewer`]:
    /// resolve the account + token, then run the write on the background
    /// executor and refresh on success (TS handlers call
    /// `pollingService.refresh()` after a successful write). No-ops without
    /// an active account/token (the TS loop only ever reaches active
    /// accounts holding a token).
    fn request_member_action(
        &mut self,
        mr: &MergeRequest,
        accounts: &AccountsStore,
        action: MemberAction,
        cx: &mut Context<Self>,
    ) {
        let Some(account) = accounts.get_by_id(&mr.account_id) else {
            return;
        };
        if !account.is_active {
            return;
        }
        let Some(token) = accounts.token(&mr.account_id) else {
            return;
        };
        let client = GitLabClient::new(&account.instance_url, &token, mr.account_id.clone());
        let (project_id, iid) = (mr.project_id, mr.iid);
        cx.spawn(async move |model, cx| {
            // TS `resolveUserIds` resolves the "me" sentinel through
            // `client.getCurrentUser()` per action; the core client exposes
            // the same lookup via `validate_token` (which caches the id).
            // Unlike the TS handler — which proceeds with an empty id list
            // when the lookup fails and would wipe the assignee/reviewer
            // sets — bail out instead.
            let Some(user) = client.validate_token().await else {
                return;
            };
            let updated = match action {
                MemberAction::Assign => {
                    client
                        .assign_merge_request(project_id, iid, &[user.id])
                        .await
                }
                MemberAction::AddReviewer => {
                    client
                        .add_reviewer_to_merge_request(project_id, iid, &[user.id])
                        .await
                }
            };
            if updated {
                let _ = model.update(cx, |model, _| model.refresh_now());
            }
        })
        .detach();
    }

    /// Recomputes the tray status from the current snapshot and the fresh
    /// dismissed lists, applying it to this model synchronously: the tray
    /// observes this entity (main.rs), and the engine-side recalculation
    /// dispatched below only lands on the polling thread — without the
    /// mirror, the tray (and this tab's re-render) would lag one engine
    /// event behind the click (TS `recalculateStatus` mutates the shared
    /// state synchronously).
    fn recalculate_and_apply_status(&mut self, config: &ConfigStore, cx: &mut Context<Self>) {
        self.status_recalculations
            .set(self.status_recalculations.get() + 1);
        self.polling.recalculate_status();
        let (dismissed_mrs, dismissed_pipelines) = {
            let config = config.get();
            (
                config.dismissed_mrs.clone(),
                config.dismissed_pipelines.clone(),
            )
        };
        let snapshot = Arc::clone(&self.snapshot);
        let status = calculate_status(
            &snapshot.merge_requests,
            &snapshot.pipelines,
            &dismissed_mrs,
            &dismissed_pipelines,
        );
        if status != snapshot.status {
            let mut next = (*snapshot).clone();
            next.status = status;
            self.snapshot = Arc::new(next);
        }
        cx.notify();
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
