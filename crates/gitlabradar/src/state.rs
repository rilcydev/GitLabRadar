//! GPUI state bridge: [`RadarModel`] mirrors the polling engine's published
//! snapshots inside a GPUI entity, so the tray, menubar and windows (Tasks
//! 14-15) render live data and dispatch commands through one owner.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use gitlabradar_core::gitlab::GitLabClient;
use gitlabradar_core::models::{
    MergeRequest, MrNote, NotificationConfig, PipelineUser, Release, UpdateInfo,
};
use gitlabradar_core::notifications::RadarEvent;
use gitlabradar_core::polling::{calculate_status, PollingHandle, RadarSnapshot, UntagSnapshot};
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gitlabradar_core::update::{check_for_update, fetch_latest_release, GitHubRelease};
use gpui_kit::{Context, Entity, FocusHandle, Global, Window};

use crate::autolaunch::LoginItem;
use crate::notify;
use crate::notify::{Notice, NotificationSink, OsSink};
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

/// Stores shared between the app shell and the polling engine. `login` is
/// the OS login-item backend (Task 22; swap for a stub in tests).
pub struct AppStores {
    pub config: Arc<ConfigStore>,
    pub accounts: Arc<AccountsStore>,
    /// Launch-at-login backend (TS `setAutoLaunch`; Task 22).
    pub login: Arc<dyn LoginItem>,
}

/// GPUI entity mirroring the polling engine's published snapshots.
///
/// Owns the app's [`PollingHandle`] (it is not cloneable, so this entity is
/// the single owner): snapshot reads and every command go through it.
pub struct RadarModel {
    snapshot: Arc<RadarSnapshot>,
    untag: Arc<UntagSnapshot>,
    /// Result of the last update check (Task 22): idle before the first
    /// check, then up-to-date or the newer release's info.
    update_status: UpdateStatus,
    /// When the last update check was dispatched — the popup-open throttle
    /// (TS `CHECK_THROTTLE`) compares against this.
    last_update_check: Option<Instant>,
    /// Where gated notifications go (production: macOS; tests: a stub).
    sink: Arc<dyn NotificationSink>,
    /// Where update checks fetch the latest release (production: GitHub;
    /// tests: fixtures).
    update_fetch: UpdateFetch,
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
    /// Same observability contract for the MR tab member actions (the
    /// assign/reviewer picker): the command spawns a background GitLab
    /// write; the counter observes the dispatch without network.
    assign_me_requests: Cell<u64>,
    add_reviewer_requests: Cell<u64>,
    /// Same observability contract for the untag tab's "Reset exclusions"
    /// ([`Self::clear_untag_exclusions`]) and the preferences window's
    /// per-project exclusion removal ([`Self::remove_untag_exclusion`]):
    /// the commands clear/trim the config list and trigger an untag-only
    /// refresh; the counter observes the dispatch without waiting for the
    /// pass to land.
    untag_refresh_requests: Cell<u64>,
    /// Same observability contract for the cadence restarts the
    /// preferences window dispatches ([`Self::restart_interval`], the
    /// refresh-interval and interface-mode selects; TS restarts on both).
    interval_restarts: Cell<u64>,
    /// Same observability contract for the preferences window's
    /// "Send a test notification" button ([`Self::send_test_notification`],
    /// TS `APP_SEND_TEST_NOTIFICATION`). Task 22 replaces the stub with the
    /// real notification send.
    test_notification_requests: Cell<u64>,
    /// Same observability contract for the preferences window's
    /// "Check for updates" button ([`Self::request_update_check`], TS
    /// `APP_GET_AVAILABLE_UPDATE`). Task 22 fills `update_info` from the
    /// real check.
    update_check_requests: Cell<u64>,
    /// Floating comments panel state (TSX `NotesPanelState`): open for one
    /// (project, iid) or closed. Fetch status rides along.
    notes_panel: Option<NotesPanel>,
    /// Assign/reviewer member picker (TSX `DropdownState`), incl. the
    /// client-side search query and the search field's focus handle.
    member_picker: Option<MemberPicker>,
    /// (mr_id, action) pairs showing the transient "Done" button state
    /// (TSX `doneActions`): set on a successful write, cleared ~1s later,
    /// on any new snapshot (TSX clears on `data.mergeRequests`), and on
    /// dismiss/restore (TSX clears in the handlers).
    done_actions: HashSet<(i64, MemberAction)>,
    /// Expanded untag rows, keyed by the row's position in the snapshot
    /// (TSX `expandedIndices`: the array index, NOT the project id —
    /// UntagProjectRow.tsx's `idx` doc comment). Reset to empty whenever a
    /// fresh untag snapshot arrives (TSX resets the set on every
    /// `untagProjects` array change — a rebuilt list is always collapsed).
    untag_expanded: HashSet<usize>,
    /// Product Owner mode state: "Load more" pagination cache, the project
    /// filter (`None` = "All projects", TSX `filterProject: 'all'`), the
    /// filter dropdown's open flag, and the releases whose description is
    /// expanded (TSX per-row `useState`, keyed by release id — React keeps
    /// the row mounted across data refreshes, so expansion survives one for
    /// the same id).
    po_cache: PoCache,
    po_filter: Option<String>,
    po_filter_open: bool,
    po_expanded: HashSet<i64>,
}

/// Fetch/render status of the floating comments panel (TSX
/// `NotesPanelState.status`).
#[derive(Debug, Clone, PartialEq)]
pub enum NotesStatus {
    Loading,
    Empty,
    Error,
    Loaded(Vec<MrNote>),
}

/// Open comments panel (TSX `NotesPanelState`, minus the viewport
/// coordinates the GPUI port does not need — the panel renders inline under
/// the owning row).
#[derive(Debug, Clone, PartialEq)]
pub struct NotesPanel {
    pub project_id: i64,
    pub mr_iid: i64,
    pub status: NotesStatus,
}

/// Which write the member picker performs (TSX `DropdownKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemberAction {
    Assign,
    AddReviewer,
}

impl MemberAction {
    /// TSX button label — `+ Assign` / `+ Reviewer` (index.html:2864-2873).
    pub fn label(self) -> &'static str {
        match self {
            MemberAction::Assign => "Assign",
            MemberAction::AddReviewer => "Reviewer",
        }
    }
}

/// Fetch/interaction status of the member picker (TSX
/// `DropdownState.status`; `Loaded` carries the member list the search box
/// filters client-side).
#[derive(Debug, Clone, PartialEq)]
pub enum PickerStatus {
    Loading,
    Empty,
    Error,
    Loaded(Vec<PipelineUser>),
    Updating,
    /// The write after a member pick failed (TSX `itemError`).
    ItemError,
}

/// Open member picker (TSX `DropdownState`, minus the viewport coordinates
/// — the picker renders inline under the owning row's action buttons).
#[derive(Debug, Clone, PartialEq)]
pub struct MemberPicker {
    pub mr_id: i64,
    pub project_id: i64,
    pub mr_iid: i64,
    pub account_id: String,
    pub action: MemberAction,
    pub status: PickerStatus,
    /// Client-side search filter (TSX `query`), edited through the search
    /// field's key handling.
    pub query: String,
    /// Focus handle of the search field, created at open (and focused) so
    /// keystrokes land in the filter without a click first (TSX `autoFocus`).
    pub focus: FocusHandle,
}

/// Page size of the Product Owner "Load more releases" fetches
/// (index.html:3474 — hardcoded in the vanilla source, passed through the
/// `GITLAB_GET_PO_RELEASES` handler). The polling engine's initial PO fetch
/// uses the same 5 (Task 10, `ViewMode::ProductOwner` branch).
pub const PO_RELEASES_PER_PAGE: u32 = 5;

/// Product Owner mode pagination state (TSX `POView.tsx`'s `extraReleases`
/// / `pages` / `exhausted` / `loadingProjects`), keyed by project id. The
/// base releases always come from the published snapshot; this cache only
/// holds what "Load more" appended on top.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PoCache {
    /// Extra releases appended per project by "Load more" (TSX
    /// `extraReleases`). Cleared on every data refresh (TSX effect on
    /// `data.releases`).
    pub extra: HashMap<i64, Vec<Release>>,
    /// Last successfully fetched page per project (TSX `pages`). Deliberately
    /// NOT reset by a data refresh — the preserved vanilla quirk: the visible
    /// list reverts to page 1's worth but the next "Load more" resumes from
    /// wherever the counter left off, skipping the pages the refresh
    /// discarded (POView.test.tsx's pinning test).
    pub page: HashMap<i64, u32>,
    /// Projects whose fetch returned fewer than [`PO_RELEASES_PER_PAGE`]
    /// releases — their "Load more" button is unmounted (TSX `exhausted`,
    /// index.html:3518-3519). Cleared on every data refresh, like `extra`.
    pub exhausted: HashSet<i64>,
    /// Projects with a "Load more" page in flight — the button reads
    /// "Loading..." and is disabled (TSX `loadingProjects`). Only the fetch's
    /// own completion touches it, never a data refresh.
    pub loading: HashSet<i64>,
}

/// Update-check cadence (TS `SIX_HOURS` in updateChecker.ts).
const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// Popup-open re-check throttle (TS `CHECK_THROTTLE` in updateChecker.ts:
/// opening the popup gives a near-live answer without hammering GitHub's
/// unauthenticated rate limit).
const UPDATE_CHECK_THROTTLE: Duration = Duration::from_secs(10 * 60);

/// Update-check HTTP client: 10 s total timeout — the TS axios config
/// (`updateChecker.ts` `timeout: 10000`; the Task 12 review carried note).
static UPDATE_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("update-check HTTP client")
});

/// One latest-release fetch. Production: GitHub through [`UPDATE_CLIENT`].
/// Tests inject fixtures, so the loop is verifiable headlessly.
pub type UpdateFetchFuture = Pin<Box<dyn Future<Output = Option<GitHubRelease>> + Send>>;
pub type UpdateFetch = Arc<dyn Fn() -> UpdateFetchFuture + Send + Sync>;

/// The version the update check compares against (TS `app.getVersion()`).
/// `GITLABRADAR_VERSION_OVERRIDE` (test/smoke only — it fakes an older app
/// version so the real latest release reads as an update) takes precedence.
pub fn current_version() -> String {
    std::env::var("GITLABRADAR_VERSION_OVERRIDE")
        .unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_owned())
}

/// The last update check's outcome (Task 22): the preferences notice line
/// renders "Up to date" / "Update available: v…", the tray shows the menu
/// entry only for [`UpdateStatus::Available`]. Like TS `checkForUpdate`,
/// a failed fetch collapses to "up to date" — the check never errors out.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum UpdateStatus {
    /// No check has completed yet — nothing is rendered.
    #[default]
    Idle,
    /// The latest release is not newer than the running version.
    UpToDate,
    /// A strictly newer release exists.
    Available(UpdateInfo),
}

impl RadarModel {
    /// Production constructor: seeds from the engine's current state, spawns
    /// the event pump over the engine's own event stream (gate → notify) and
    /// the update-check loop (TS `startUpdateChecks`: one immediate check,
    /// then every six hours).
    pub fn new(polling: PollingHandle, config: Arc<ConfigStore>, cx: &mut Context<Self>) -> Self {
        let mut model = Self::seeded(polling);
        model.sink = Arc::new(OsSink);
        model.update_fetch =
            Arc::new(|| Box::pin(async { fetch_latest_release(&UPDATE_CLIENT).await }));
        model.spawn_pump(config, cx);
        model.spawn_update_check(cx);
        model.spawn_update_timer(cx);
        model
    }

    /// Seeds from the engine's current state without spawning the pump.
    ///
    /// Production callers want [`RadarModel::new`]; tests use this to drive
    /// the pump deterministically over a synthetic channel. The OS-bound
    /// services are inert by default: [`notify::NullSink`] drops gated
    /// notifications and the update fetch resolves `None` (up to date)
    /// instantly — inject real-observable stand-ins via
    /// [`Self::seeded_with_sink`] / [`Self::set_update_fetcher`].
    pub fn seeded(polling: PollingHandle) -> Self {
        Self {
            snapshot: polling.snapshot(),
            untag: polling.untag_snapshot(),
            update_status: UpdateStatus::Idle,
            last_update_check: None,
            sink: Arc::new(notify::NullSink),
            update_fetch: Arc::new(|| Box::pin(async { None })),
            polling,
            refresh_requests: Cell::new(0),
            status_recalculations: Cell::new(0),
            assign_me_requests: Cell::new(0),
            add_reviewer_requests: Cell::new(0),
            untag_refresh_requests: Cell::new(0),
            interval_restarts: Cell::new(0),
            test_notification_requests: Cell::new(0),
            update_check_requests: Cell::new(0),
            notes_panel: None,
            member_picker: None,
            done_actions: HashSet::new(),
            untag_expanded: HashSet::new(),
            po_cache: PoCache::default(),
            po_filter: None,
            po_filter_open: false,
            po_expanded: HashSet::new(),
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

    /// How many "Reset exclusions" commands dispatched through this model.
    pub fn untag_refresh_requests(&self) -> u64 {
        self.untag_refresh_requests.get()
    }

    /// Whether the untag row at this snapshot position is expanded.
    pub fn untag_row_expanded(&self, idx: usize) -> bool {
        self.untag_expanded.contains(&idx)
    }

    /// Toggles one untag row's commit list (TSX `toggleExpanded`). Position,
    /// not project id — see [`RadarModel::untag_expanded`].
    pub fn toggle_untag_row(&mut self, idx: usize, cx: &mut Context<Self>) {
        if !self.untag_expanded.remove(&idx) {
            self.untag_expanded.insert(idx);
        }
        cx.notify();
    }

    /// Product Owner "Load more" pagination cache (TSX `POView` state).
    pub fn po_cache(&self) -> &PoCache {
        &self.po_cache
    }

    /// Current PO project filter: `None` = "All projects" (TSX
    /// `filterProject: 'all'`), `Some(path)` = one exact project path.
    pub fn po_filter(&self) -> Option<&str> {
        self.po_filter.as_deref()
    }

    /// Whether the PO filter dropdown's option list is expanded (the TSX
    /// native `<select>`'s popup, managed by the browser there).
    pub fn po_filter_open(&self) -> bool {
        self.po_filter_open
    }

    /// Opens/closes the PO filter dropdown's option list.
    pub fn toggle_po_filter_open(&mut self, cx: &mut Context<Self>) {
        self.po_filter_open = !self.po_filter_open;
        cx.notify();
    }

    /// Selects the PO project filter (TSX `<select>` `onChange`); picking an
    /// option closes the dropdown. `None` = "All projects".
    pub fn set_po_filter(&mut self, filter: Option<String>, cx: &mut Context<Self>) {
        self.po_filter = filter;
        self.po_filter_open = false;
        cx.notify();
    }

    /// Whether one PO release's description is expanded (TSX per-row
    /// `expanded` state, keyed by release id).
    pub fn po_release_expanded(&self, release_id: i64) -> bool {
        self.po_expanded.contains(&release_id)
    }

    /// Toggles one PO release's description between the 3-line clamp and
    /// fully expanded (TSX "Show more"/"Show less", index.html:3452-3453).
    pub fn toggle_po_description(&mut self, release_id: i64, cx: &mut Context<Self>) {
        if !self.po_expanded.remove(&release_id) {
            self.po_expanded.insert(release_id);
        }
        cx.notify();
    }

    /// Fetches the next "Load more releases" page for one project (TSX
    /// `handleLoadMore` + the `GITLAB_GET_PO_RELEASES` handler,
    /// handlers.ts:275-293): page = cached page + 1, per page
    /// [`PO_RELEASES_PER_PAGE`], looping the active accounts until one
    /// returns a non-empty page (the TS handler's account loop). The result
    /// appends to [`PoCache::extra`]; fewer than
    /// [`PO_RELEASES_PER_PAGE`] releases mark the project exhausted
    /// (index.html:3518-3519). Like the TSX, the page counter advances only
    /// after a result landed (errors keep the button enabled without
    /// advancing — the TS `catch`).
    pub fn po_load_more(
        &mut self,
        project_id: i64,
        accounts: &AccountsStore,
        cx: &mut Context<Self>,
    ) {
        let page = self.po_cache.page.get(&project_id).copied().unwrap_or(1) + 1;
        self.po_cache.loading.insert(project_id);
        cx.notify();

        // The TS handler skips accounts without an active flag or a usable
        // token — the same filter `client_for` applies.
        let clients: Vec<GitLabClient> = accounts
            .get_active()
            .iter()
            .filter_map(|account| client_for(accounts, &account.id))
            .collect();
        let (tx, rx) = async_channel::bounded(1);
        GITLAB_RUNTIME.spawn(async move {
            let mut releases = Vec::new();
            for client in clients {
                // Endpoint errors degrade to an empty page inside the client
                // (Task 9) — the TS handler's per-account catch behaves the
                // same (log + try the next account).
                releases = client
                    .releases_with_deployments(project_id, PO_RELEASES_PER_PAGE, page)
                    .await;
                if !releases.is_empty() {
                    break;
                }
            }
            let _ = tx.send(releases).await;
        });
        cx.spawn(async move |model, cx| {
            let Ok(releases) = rx.recv().await else {
                return;
            };
            let _ = model.update(cx, |model, cx| {
                model.po_cache.loading.remove(&project_id);
                model.po_cache.page.insert(project_id, page);
                let fetched = releases.len();
                if fetched > 0 {
                    model
                        .po_cache
                        .extra
                        .entry(project_id)
                        .or_default()
                        .extend(releases);
                }
                if fetched < PO_RELEASES_PER_PAGE as usize {
                    model.po_cache.exhausted.insert(project_id);
                }
                cx.notify();
            });
        })
        .detach();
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
        // TSX `handleDismiss` clears `doneActions`.
        self.done_actions.clear();
        self.recalculate_and_apply_status(config, cx);
    }

    /// Restores every hidden MR: empties `dismissedMRs` (TS
    /// `GITLAB_RESTORE_MRS`) and recomputes the tray status.
    pub fn restore_mrs(&mut self, config: &ConfigStore, cx: &mut Context<Self>) {
        config.update(|config| config.dismissed_mrs.clear());
        // TSX `handleRestoreAll` clears `doneActions`.
        self.done_actions.clear();
        self.recalculate_and_apply_status(config, cx);
    }

    /// Hides one pipeline: appends its id to the config `dismissedPipelines`
    /// list (idempotent, TS `GITLAB_DISMISS_PIPELINE`, handlers.ts:143-152)
    /// and recomputes the tray status from the now-smaller visible set.
    /// Unlike the MR handlers, nothing here clears `doneActions` — the TS
    /// pipeline dismissal (`createDismissalContext`) never touches the MR
    /// tab's done-flash map.
    pub fn dismiss_pipeline(
        &mut self,
        pipeline_id: i64,
        config: &ConfigStore,
        cx: &mut Context<Self>,
    ) {
        config.update(|config| {
            if !config.dismissed_pipelines.contains(&pipeline_id) {
                config.dismissed_pipelines.push(pipeline_id);
            }
        });
        self.recalculate_and_apply_status(config, cx);
    }

    /// Restores every hidden pipeline: empties `dismissedPipelines` (TS
    /// `GITLAB_RESTORE_PIPELINES`, handlers.ts:154-161) and recomputes the
    /// tray status.
    pub fn restore_pipelines(&mut self, config: &ConfigStore, cx: &mut Context<Self>) {
        config.update(|config| config.dismissed_pipelines.clear());
        self.recalculate_and_apply_status(config, cx);
    }

    /// Hides one release: appends its id to the config `dismissedReleases`
    /// list (idempotent, TS `GITLAB_DISMISS_RELEASE`, handlers.ts:257-266)
    /// and recomputes the tray status — the TS handler calls
    /// `recalculateStatus()` here just like the MR/pipeline ones, even
    /// though `calculateStatus` itself never reads the release list.
    pub fn dismiss_release(
        &mut self,
        release_id: i64,
        config: &ConfigStore,
        cx: &mut Context<Self>,
    ) {
        config.update(|config| {
            if !config.dismissed_releases.contains(&release_id) {
                config.dismissed_releases.push(release_id);
            }
        });
        self.recalculate_and_apply_status(config, cx);
    }

    /// Restores every hidden release: empties `dismissedReleases` (TS
    /// `GITLAB_RESTORE_RELEASES`, handlers.ts:268-274) and recomputes the
    /// tray status.
    pub fn restore_releases(&mut self, config: &ConfigStore, cx: &mut Context<Self>) {
        config.update(|config| config.dismissed_releases.clear());
        self.recalculate_and_apply_status(config, cx);
    }

    /// MR-tab "Assign me" / "Add me as reviewer" write (TS
    /// `GITLAB_ASSIGN_MR`/`GITLAB_ADD_REVIEWER`): assigns/adds the picked
    /// member — `None` is the dropdown's "Me" row, resolved through
    /// `validate_token` (TS `resolveUserIds`' `client.getCurrentUser()`).
    /// Builds a one-off [`GitLabClient`] from the account's stored data —
    /// the TS handlers loop over all active accounts because the renderer
    /// does not send the account id, while [`MemberPicker`] carries the
    /// owning MR's `account_id`, so the loop collapses to one exact lookup.
    /// Success closes the picker, flashes "Done" on the button (TSX
    /// `doneActions`, cleared ~1s later) and refreshes (TS handlers call
    /// `pollingService.refresh()`); failure shows the picker's error state
    /// for 2s (TSX `itemError` + `setTimeout`).
    pub fn select_member(
        &mut self,
        member_id: Option<i64>,
        accounts: &AccountsStore,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &self.member_picker else {
            return;
        };
        // TSX `handleSelectMember` only ever runs off a rendered dropdown.
        if !matches!(
            picker.status,
            PickerStatus::Loaded(_) | PickerStatus::ItemError
        ) {
            return;
        }
        let (mr_id, project_id, mr_iid, account_id, action) = (
            picker.mr_id,
            picker.project_id,
            picker.mr_iid,
            picker.account_id.clone(),
            picker.action,
        );
        self.member_picker
            .as_mut()
            .expect("picker checked above")
            .status = PickerStatus::Updating;
        let counter = match action {
            MemberAction::Assign => &self.assign_me_requests,
            MemberAction::AddReviewer => &self.add_reviewer_requests,
        };
        counter.set(counter.get() + 1);
        cx.notify();

        let Some(client) = client_for(accounts, &account_id) else {
            self.member_picker_failed(project_id, mr_iid, action, cx);
            return;
        };
        let (tx, rx) = async_channel::bounded(1);
        GITLAB_RUNTIME.spawn(async move {
            // Unlike the TS handler — which proceeds with an empty id list
            // when the "me" lookup fails and would wipe the assignee/
            // reviewer set — bail into the error state instead.
            let resolved = match member_id {
                Some(id) => Some(id),
                None => client.validate_token().await.map(|user| user.id),
            };
            // `None` outcome = the "me" lookup failed: error feedback
            // instead of the TS's empty-id write that would wipe the list.
            let outcome = match resolved {
                Some(id) => Some(match action {
                    MemberAction::Assign => {
                        client.assign_merge_request(project_id, mr_iid, &[id]).await
                    }
                    MemberAction::AddReviewer => {
                        client
                            .add_reviewer_to_merge_request(project_id, mr_iid, &[id])
                            .await
                    }
                }),
                None => None,
            };
            let _ = tx.send(outcome).await;
        });
        cx.spawn(async move |model, cx| {
            let Ok(outcome) = rx.recv().await else {
                return;
            };
            let _ = model.update(cx, |model, cx| match outcome {
                Some(true) => {
                    model.member_picker = None;
                    model.done_actions.insert((mr_id, action));
                    // TSX: `setTimeout(() => setDoneActions(...), 1000)`-style
                    // clear — here after 1s, and also on the next snapshot
                    // (apply_snapshots) like the TSX data-change effect.
                    cx.spawn(async move |model, cx| {
                        cx.background_executor().timer(Duration::from_secs(1)).await;
                        let _ = model.update(cx, |model, cx| {
                            if model.done_actions.remove(&(mr_id, action)) {
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                    model.refresh_now();
                    cx.notify();
                }
                _ => model.member_picker_failed(project_id, mr_iid, action, cx),
            });
        })
        .detach();
    }

    /// Picker failure tail: show the error state and auto-close after 2s
    /// (TSX `itemError` + `setTimeout(…, 2000)`).
    fn member_picker_failed(
        &mut self,
        project_id: i64,
        mr_iid: i64,
        action: MemberAction,
        cx: &mut Context<Self>,
    ) {
        if let Some(picker) = &mut self.member_picker {
            if picker.project_id == project_id && picker.mr_iid == mr_iid && picker.action == action
            {
                picker.status = PickerStatus::ItemError;
            }
        }
        schedule_member_picker_close(project_id, mr_iid, action, cx);
        cx.notify();
    }

    /// Opens the floating comments panel for one MR (TSX `handleToggleNotes`):
    /// toggles closed when already open for it, otherwise opens with the
    /// loading state and fetches — the TS refetches on every open. Toggling
    /// notes also closes the member picker (TSX `setDropdown(null)`).
    pub fn toggle_notes(
        &mut self,
        mr: &MergeRequest,
        accounts: &AccountsStore,
        cx: &mut Context<Self>,
    ) {
        let toggled_closed = matches!(&self.notes_panel, Some(panel)
            if panel.project_id == mr.project_id && panel.mr_iid == mr.iid);
        if toggled_closed {
            self.notes_panel = None;
            cx.notify();
            return;
        }
        self.member_picker = None;
        self.notes_panel = Some(NotesPanel {
            project_id: mr.project_id,
            mr_iid: mr.iid,
            status: NotesStatus::Loading,
        });
        cx.notify();
        let Some(client) = client_for(accounts, &mr.account_id) else {
            if let Some(panel) = &mut self.notes_panel {
                panel.status = NotesStatus::Error;
            }
            cx.notify();
            return;
        };
        let (project_id, mr_iid) = (mr.project_id, mr.iid);
        // The HTTP call runs on the tokio runtime (reqwest needs one; GPUI's
        // executor is not one), the result comes back over a channel.
        let (tx, rx) = async_channel::bounded(1);
        GITLAB_RUNTIME.spawn(async move {
            let _ = tx.send(client.mr_notes(project_id, mr_iid).await).await;
        });
        cx.spawn(async move |model, cx| {
            let Ok(fetched) = rx.recv().await else {
                return;
            };
            // TSX: the panel flips to loaded only if it still shows this MR.
            let _ = model.update(cx, |model, cx| {
                if let Some(panel) = &mut model.notes_panel {
                    if panel.project_id == project_id && panel.mr_iid == mr_iid {
                        panel.status = match fetched {
                            Ok(notes) if notes.is_empty() => NotesStatus::Empty,
                            Ok(notes) => NotesStatus::Loaded(notes),
                            Err(_) => NotesStatus::Error,
                        };
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Closes the comments panel (TSX panel close button).
    pub fn close_notes(&mut self, cx: &mut Context<Self>) {
        if self.notes_panel.take().is_some() {
            cx.notify();
        }
    }

    /// Opens the assign/reviewer member picker (TSX `handleAction`): loads
    /// the project's members fresh on every open, shows the empty state
    /// (auto-closed after 2s) or the error state on failure. Clicking the
    /// action button does not close an open notes panel (TSX
    /// `handleAction` only sets the dropdown).
    pub fn open_member_picker(
        &mut self,
        mr: &MergeRequest,
        action: MemberAction,
        accounts: &AccountsStore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.member_picker = Some(MemberPicker {
            mr_id: mr.id,
            project_id: mr.project_id,
            mr_iid: mr.iid,
            account_id: mr.account_id.clone(),
            action,
            status: PickerStatus::Loading,
            query: String::new(),
            focus,
        });
        cx.notify();
        let (project_id, mr_iid) = (mr.project_id, mr.iid);
        let Some(client) = client_for(accounts, &mr.account_id) else {
            // No usable account for this MR: the member fetch cannot even
            // start — the picker's fetch-error state (TSX "Error loading
            // members"), auto-closed after 2s like the empty state.
            if let Some(picker) = &mut self.member_picker {
                if picker.project_id == project_id
                    && picker.mr_iid == mr_iid
                    && picker.action == action
                {
                    picker.status = PickerStatus::Error;
                }
            }
            schedule_member_picker_close(project_id, mr_iid, action, cx);
            cx.notify();
            return;
        };
        let (tx, rx) = async_channel::bounded(1);
        GITLAB_RUNTIME.spawn(async move {
            let _ = tx.send(client.project_members(project_id).await).await;
        });
        cx.spawn(async move |model, cx| {
            let Ok(members) = rx.recv().await else {
                return;
            };
            let _ = model.update(cx, |model, cx| {
                if let Some(picker) = &mut model.member_picker {
                    if picker.project_id == project_id
                        && picker.mr_iid == mr_iid
                        && picker.action == action
                    {
                        picker.status = if members.is_empty() {
                            PickerStatus::Empty
                        } else {
                            PickerStatus::Loaded(members)
                        };
                    }
                }
                if let Some(picker) = &model.member_picker {
                    if matches!(picker.status, PickerStatus::Empty) {
                        schedule_member_picker_close(project_id, mr_iid, action, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Closes the member picker (outside click in TS; Escape here).
    pub fn close_member_picker(&mut self, cx: &mut Context<Self>) {
        if self.member_picker.take().is_some() {
            cx.notify();
        }
    }

    /// Search-field edits (TSX `query` state): text in (one character per
    /// keystroke), or backspace. The member list filters client-side at
    /// render time.
    pub fn push_member_query(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.member_picker {
            picker.query.push_str(text);
            cx.notify();
        }
    }

    pub fn backspace_member_query(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.member_picker {
            picker.query.pop();
            cx.notify();
        }
    }

    /// Open comments panel, if any.
    pub fn notes_panel(&self) -> Option<&NotesPanel> {
        self.notes_panel.as_ref()
    }

    /// Open member picker, if any.
    pub fn member_picker(&self) -> Option<&MemberPicker> {
        self.member_picker.as_ref()
    }

    /// The search field's focus handle while the picker is open.
    pub fn picker_focus(&self) -> Option<&FocusHandle> {
        self.member_picker.as_ref().map(|picker| &picker.focus)
    }

    /// Whether the row's assign/reviewer button flashes "Done" (TSX
    /// `doneKinds`).
    pub fn is_done(&self, mr_id: i64, action: MemberAction) -> bool {
        self.done_actions.contains(&(mr_id, action))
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
        match &self.update_status {
            UpdateStatus::Available(info) => Some(info),
            UpdateStatus::Idle | UpdateStatus::UpToDate => None,
        }
    }

    /// The last update check's outcome (TS `getAvailableUpdate`; the
    /// preferences notice line renders the [`UpdateStatus::UpToDate`] case
    /// the banner never shows).
    pub fn update_status(&self) -> &UpdateStatus {
        &self.update_status
    }

    /// Applies a completed update check (the async tail of
    /// [`Self::spawn_update_check`]); also the test injection point for
    /// driving the notice line and the tray entry.
    pub fn apply_update_result(&mut self, info: Option<UpdateInfo>, cx: &mut Context<Self>) {
        self.update_status = match info {
            Some(info) => UpdateStatus::Available(info),
            None => UpdateStatus::UpToDate,
        };
        cx.notify();
    }

    /// Re-arms the update fetch (test hook): inject fixture releases so the
    /// loop is verifiable headlessly. Production keeps the real fetcher
    /// ([`Self::new`]).
    pub fn set_update_fetcher(&mut self, fetch: UpdateFetch) {
        self.update_fetch = fetch;
    }

    /// Seeds the model with an observable notification sink (test variant of
    /// [`Self::seeded`]): gated [`Notice`]s land in `sink` instead of
    /// macOS.
    pub fn seeded_with_sink(polling: PollingHandle, sink: Arc<dyn NotificationSink>) -> Self {
        let mut model = Self::seeded(polling);
        model.sink = sink;
        model
    }

    /// Triggers an immediate poll cycle.
    pub fn refresh_now(&self) {
        self.refresh_requests.set(self.refresh_requests.get() + 1);
        self.polling.refresh_now();
    }

    /// How many cadence restarts ([`Self::restart_interval`]) dispatched
    /// through this model.
    pub fn interval_restart_requests(&self) -> u64 {
        self.interval_restarts.get()
    }

    /// How many test-notification requests ([`Self::send_test_notification`])
    /// went through this model.
    pub fn test_notification_requests(&self) -> u64 {
        self.test_notification_requests.get()
    }

    /// How many update checks ([`Self::request_update_check`]) went through
    /// this model.
    pub fn update_check_requests(&self) -> u64 {
        self.update_check_requests.get()
    }

    /// Re-reads the refresh interval from config and restarts the cadence
    /// (the preferences window's refresh-interval select; TS also restarts
    /// on an interface-mode change, which the callers dispatch the same way
    /// — the pass re-reads both settings).
    pub fn restart_interval(&self) {
        self.interval_restarts.set(self.interval_restarts.get() + 1);
        self.polling.restart_interval();
    }

    /// Preferences "Send a test notification" (TS `APP_SEND_TEST_NOTIFICATION`,
    /// handlers.ts:388). Deliberately NOT gated by the notification config —
    /// its whole purpose is proving macOS delivers (TS `sendTestNotification`).
    pub fn send_test_notification(&self) {
        self.test_notification_requests
            .set(self.test_notification_requests.get() + 1);
        self.sink.dispatch(&Notice::test());
    }

    /// Preferences "Check for updates" (TS `APP_GET_AVAILABLE_UPDATE`): an
    /// immediate check; the result renders through
    /// [`Self::update_status`] (notice line) and [`Self::update_info`]
    /// (tray entry).
    pub fn request_update_check(&mut self, cx: &mut Context<Self>) {
        self.update_check_requests
            .set(self.update_check_requests.get() + 1);
        self.spawn_update_check(cx);
    }

    /// Popup-open hook (TS: the renderer polls `app.getAvailableUpdate` on
    /// open): re-checks unless one ran inside [`UPDATE_CHECK_THROTTLE`].
    pub fn on_popup_show(&mut self, cx: &mut Context<Self>) {
        let stale = self
            .last_update_check
            .is_none_or(|at| at.elapsed() >= UPDATE_CHECK_THROTTLE);
        if stale {
            self.spawn_update_check(cx);
        }
    }

    /// Dispatches one update check on the tokio runtime (the engine's own
    /// pattern: reqwest needs a tokio reactor) and applies the result when
    /// it lands. The fetch comes from [`Self::update_fetch`].
    fn spawn_update_check(&mut self, cx: &mut Context<Self>) {
        self.last_update_check = Some(Instant::now());
        let fetch = Arc::clone(&self.update_fetch);
        let (tx, rx) = async_channel::bounded(1);
        GITLAB_RUNTIME.spawn(async move {
            let info = check_for_update(&current_version(), async move || fetch().await).await;
            let _ = tx.send(info).await;
        });
        cx.spawn(async move |model, cx| {
            let Ok(info) = rx.recv().await else {
                return;
            };
            let _ = model.update(cx, |model, cx| model.apply_update_result(info, cx));
        })
        .detach();
    }

    /// Background update cadence (TS `startUpdateChecks`' `setInterval`):
    /// one check every six hours until the entity is gone.
    fn spawn_update_timer(&self, cx: &Context<Self>) {
        cx.spawn(async move |model, cx| loop {
            cx.background_executor().timer(UPDATE_CHECK_INTERVAL).await;
            let alive = model
                .update(cx, |model, cx| model.spawn_update_check(cx))
                .is_ok();
            if !alive {
                return;
            }
        })
        .detach();
    }

    /// Recomputes the tray status from the current snapshot and dismissed
    /// lists, without fetching.
    pub fn recalculate_status(&self) {
        self.polling.recalculate_status();
    }

    /// Untag-tab "Reset exclusions" (TS `GITLAB_CLEAR_UNTAG_EXCLUSIONS`,
    /// handlers.ts:340-344): empties the config exclusion list, then
    /// triggers an untag-only refresh — the refreshed
    /// `untagProjects`/`untagExcludedCount` arrive with the pass's publish,
    /// not from this call.
    pub fn clear_untag_exclusions(&mut self, cx: &mut Context<Self>) {
        self.untag_refresh_requests
            .set(self.untag_refresh_requests.get() + 1);
        self.polling.clear_untag_exclusions();
        self.polling.refresh_untag();
        cx.notify();
    }

    /// Preferences Projects page: removes one project from the untag
    /// exclusion list (`untagExcludedProjectIds`) and triggers an
    /// untag-only refresh so the project is scanned again on the next pass.
    /// No TS handler — the Electron preferences never offered per-project
    /// re-inclusion; Task 21's brief adds it.
    pub fn remove_untag_exclusion(
        &mut self,
        project_id: i64,
        config: &ConfigStore,
        cx: &mut Context<Self>,
    ) {
        config.update(|config| {
            config
                .untag_excluded_project_ids
                .retain(|&id| id != project_id)
        });
        self.untag_refresh_requests
            .set(self.untag_refresh_requests.get() + 1);
        self.polling.refresh_untag();
        cx.notify();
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
        // TSX resets `expandedIndices` when `data.untagProjects` gets a new
        // array — which happens exactly when a fresh untag publish lands,
        // never on an unrelated re-render. The engine swaps the untag cell
        // only on an untag pass, so the Arc identity is that signal.
        if !Arc::ptr_eq(&self.untag, &untag) {
            self.untag_expanded.clear();
        }
        self.untag = untag;
        // TSX clears `doneActions` on every `data.mergeRequests` change.
        self.done_actions.clear();
        // TSX POView effect on `data.releases`: any data refresh discards the
        // "Load more" extra pages and the exhaustion marks (the visible list
        // rebuilds purely from the snapshot). The page counter deliberately
        // survives — the preserved vanilla quirk (see [`PoCache::page`]).
        self.po_cache.extra.clear();
        self.po_cache.exhausted.clear();
        cx.notify();
    }

    /// Spawns the production pump: one batch → one re-read + notification
    /// gating, until the engine's event channel closes (engine stopped or
    /// app exiting).
    fn spawn_pump(&self, config: Arc<ConfigStore>, cx: &Context<Self>) {
        let events = self.polling.events();
        cx.spawn(async move |model, cx| {
            pump(events, |batch| {
                model
                    .update(cx, |model, cx| {
                        model.consume_events(batch, &config.get().notifications, cx)
                    })
                    .is_ok()
            })
            .await;
        })
        .detach();
    }

    /// Per-batch apply step (the production pump's callback): re-read the
    /// engine's snapshots, then gate every event through the notification
    /// config and dispatch the survivors to the sink. Public so headless
    /// tests drive the exact production wiring.
    pub fn consume_events(
        &mut self,
        batch: Vec<RadarEvent>,
        notifications: &NotificationConfig,
        cx: &mut Context<Self>,
    ) {
        self.sync_from_engine(cx);
        for event in batch {
            if let Some((title, body)) = notify::gate(&event, notifications) {
                let notice = Notice {
                    title: title.to_owned(),
                    body,
                    url: notify::event_url(&event).map(str::to_owned),
                };
                self.sink.dispatch(&notice);
            }
        }
    }
}

/// Event-pump loop: waits for one `Vec<RadarEvent>` batch at a time and hands
/// each delivered batch to `on_batch` (the engine has already published the
/// matching snapshots by then).
///
/// Returns `true` if the channel closed (engine stopped — normal shutdown)
/// and `false` if `on_batch` reported the consuming entity gone.
///
/// Free of GPUI types so it is testable headlessly with a synthetic channel.
pub async fn pump(
    events: async_channel::Receiver<Vec<RadarEvent>>,
    mut on_batch: impl FnMut(Vec<RadarEvent>) -> bool,
) -> bool {
    loop {
        match events.recv().await {
            Ok(batch) => {
                if !on_batch(batch) {
                    return false;
                }
            }
            Err(async_channel::RecvError) => return true,
        }
    }
}

/// Dedicated tokio runtime for the model's one-off GitLab calls: reqwest
/// needs a tokio reactor, which GPUI's own async executor is not — the
/// polling engine runs its own runtime thread for the same reason. Created
/// on first use, shared by every panel/picker/write fetch; results cross
/// back to the GPUI executor over channels.
pub(crate) static GITLAB_RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime for GitLab calls")
});

/// One-off authenticated client for an account, or `None` without an active
/// account/token (the TS handlers skip exactly those in their account
/// loops). The preferences window's Projects search inlines its own
/// per-account loop (`GITLAB_SEARCH_PROJECTS` semantics), so this stays
/// private to the model's picker/notes flows.
fn client_for(accounts: &AccountsStore, account_id: &str) -> Option<GitLabClient> {
    let account = accounts.get_by_id(account_id)?;
    if !account.is_active {
        return None;
    }
    let token = accounts.token(account_id)?;
    Some(GitLabClient::new(
        &account.instance_url,
        &token,
        account_id.to_string(),
    ))
}

/// Auto-closes an empty/failed picker after 2s if nothing else happened to
/// it (TSX `setTimeout(() => setDropdown(null), 2000)`).
fn schedule_member_picker_close(
    project_id: i64,
    mr_iid: i64,
    action: MemberAction,
    cx: &mut Context<'_, RadarModel>,
) {
    cx.spawn(async move |model, cx| {
        cx.background_executor().timer(Duration::from_secs(2)).await;
        let _ = model.update(cx, |model, cx| {
            let close = matches!(
                &model.member_picker,
                Some(picker)
                    if picker.project_id == project_id
                        && picker.mr_iid == mr_iid
                        && picker.action == action
                        && matches!(
                            picker.status,
                            PickerStatus::Empty | PickerStatus::Error | PickerStatus::ItemError
                        )
            );
            if close {
                model.member_picker = None;
                cx.notify();
            }
        });
    })
    .detach();
}
