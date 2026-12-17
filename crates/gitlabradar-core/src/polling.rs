//! Polling engine, tray status and event fan-out: the faithful port of
//! `src/main/services/polling.ts` (whole file) plus the untag cadence from
//! `src/main/services/untagPolling.ts`.
//!
//! Per active account with a token, `refresh` reproduces the TS pipeline:
//! MRs, project fill, mention batches (size 5, only `user_notes_count > 0`),
//! approval enrichment, optional unassigned/commented flows with id dedup,
//! active pipelines (watched, at most 7 days), failed pipelines (max-age, 0 =
//! unlimited), id dedup, jobs, then releases (5 per watched project in
//! productOwner mode, else 3). Per-account errors are logged and skipped like
//! the TS inner try/catch — the Task 5-9 endpoints already degrade
//! internally. On a top-level error the previous data is kept and the
//! snapshot is flagged with `error` + gray status (TS catch path).
//!
//! Publication model: the engine owns two `arc_swap::ArcSwap<T>` cells
//! (`ArcSwap<RadarSnapshot>` / `ArcSwap<UntagSnapshot>`; loads hand out
//! `Arc<T>`). `PollingHandle` shares the same cells, so the spawned thread is
//! the single writer and readers always get a consistent snapshot.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arc_swap::ArcSwap;
use futures::future::join_all;
use jiff::Timestamp;

use crate::gitlab::enrich::enrich_approvals;
use crate::gitlab::pipelines::{dedup_by_id, failed_within, filter_recent};
use crate::gitlab::GitLabClient;
use crate::models::{MergeRequest, Pipeline, PipelineStatus, Release, UserRole, ViewMode};
use crate::notifications::{NotifyState, RadarEvent};
use crate::store::{AccountsStore, ConfigStore};

/// Untag cadence (untagPolling.ts `UNTAG_POLL_INTERVAL`: 5 minutes).
pub const UNTAG_POLL_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// Untag projects checked concurrently per batch (untagPolling.ts
/// `BATCH_SIZE`).
const UNTAG_BATCH_SIZE: usize = 3;

/// Mention-detection / approval-enrichment concurrency window
/// (polling.ts `batchSize = 5`).
const MENTION_BATCH_SIZE: usize = 5;

/// 7-day cap on running/pending pipelines (polling.ts:170: "7 jours max
/// pour running/pending").
const MAX_RUNNING_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// `'green' | 'orange' | 'red' | 'gray'` (TS `TrayStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrayStatus {
    Red,
    Orange,
    Green,
    Gray,
}

/// One poll's worth of radar data (TS `PollingData`).
#[derive(Debug, Clone)]
pub struct RadarSnapshot {
    pub merge_requests: Vec<MergeRequest>,
    pub pipelines: Vec<Pipeline>,
    pub releases: Vec<Release>,
    pub last_updated: Timestamp,
    pub status: TrayStatus,
    pub error: Option<String>,
    /// Task 17 fix, additive: `true` only before the first poll settles —
    /// the MR/pipelines/releases tabs gate their "Loading…" state on it
    /// (TS `Data.isLoading`, index.html:2331: starts true, flips false once
    /// the first loadData settles — success OR failure — or the first
    /// `data:updated` push arrives, and never flips back).
    pub loading: bool,
}

impl RadarSnapshot {
    /// TS `lastData` initializer: empty, gray, no error, still loading.
    pub fn empty() -> Self {
        Self {
            merge_requests: Vec::new(),
            pipelines: Vec::new(),
            releases: Vec::new(),
            last_updated: Timestamp::now(),
            status: TrayStatus::Gray,
            error: None,
            loading: true,
        }
    }
}

/// One untag cadence pass (TS `UntagPollingData`).
#[derive(Debug, Clone)]
pub struct UntagSnapshot {
    pub untag_projects: Vec<crate::models::UntagProject>,
    pub excluded_count: usize,
    pub last_updated: Timestamp,
    /// Task 19 fix, additive, mirroring [`RadarSnapshot::loading`]: `true`
    /// only before the first untag pass settles — the untag tab gates its
    /// "Scanning unreleased commits…" state on it. The TS renderer keeps a
    /// SEPARATE `isUntagLoading` flag (index.html:2338, DataProvider.tsx's
    /// doc comment): reusing the radar `isLoading` would flip the untag
    /// spinner off while the (slower, 5-minute-cadence) untag fetch is
    /// still outstanding, rendering the "All Tagged" empty state for a
    /// window the source shows a spinner in.
    pub loading: bool,
}

impl UntagSnapshot {
    fn empty() -> Self {
        Self {
            untag_projects: Vec::new(),
            excluded_count: 0,
            last_updated: Timestamp::now(),
            loading: false,
        }
    }
}

/// Tray status from visible (non-dismissed) items only — TS
/// `calculateStatus` with the dismissed lists passed in for testability.
pub fn calculate_status(
    mrs: &[MergeRequest],
    pipelines: &[Pipeline],
    dismissed_mrs: &[i64],
    dismissed_pipelines: &[i64],
) -> TrayStatus {
    let visible_pipelines: Vec<&Pipeline> = pipelines
        .iter()
        .filter(|pipeline| !dismissed_pipelines.contains(&pipeline.id))
        .collect();
    let visible_mrs: Vec<&MergeRequest> = mrs
        .iter()
        .filter(|mr| !dismissed_mrs.contains(&mr.id))
        .collect();

    if visible_pipelines
        .iter()
        .any(|pipeline| pipeline.status == PipelineStatus::Failed)
    {
        return TrayStatus::Red;
    }
    // TS parity: only 'running' turns the tray orange; 'pending' does NOT
    // (polling.ts calculateStatus checks status === 'running' only).
    if visible_pipelines
        .iter()
        .any(|pipeline| pipeline.status == PipelineStatus::Running)
    {
        return TrayStatus::Orange;
    }
    if visible_mrs
        .iter()
        .any(|mr| mr.user_role == UserRole::Reviewer)
    {
        return TrayStatus::Green;
    }
    if !visible_mrs.is_empty() || !visible_pipelines.is_empty() {
        return TrayStatus::Green;
    }
    TrayStatus::Gray
}

/// What one refresh pass produced.
enum Outcome {
    /// TS empty-active-accounts early return: the snapshot resets and
    /// notification seeding does NOT advance (polling.ts returns before
    /// `hasSeededNotifications = true`).
    NoAccounts,
    /// TS top-level catch: keep previous data, flag the error, gray.
    Failed(String),
    Data(Collected),
}

struct Collected {
    merge_requests: Vec<MergeRequest>,
    pipelines: Vec<Pipeline>,
    releases: Vec<Release>,
}

/// The polling engine: `refresh` orchestrates the per-account pipeline and
/// diffs against the previous snapshot to emit [`RadarEvent`]s. Shared as
/// `Arc` between the GPUI layer and the spawned poll thread.
pub struct PollingEngine {
    accounts: Arc<AccountsStore>,
    config: Arc<ConfigStore>,
    notify: NotifyState,
    /// False until the first completed poll has seeded `last` — TS
    /// `hasSeededNotifications`. The first poll has no baseline, so diffing
    /// would announce everything already on GitLab as new.
    seeded: AtomicBool,
    /// TS `isRefreshing`: a refresh while one is in flight returns the
    /// current snapshot instead of piling up.
    refreshing: AtomicBool,
    last: Arc<ArcSwap<RadarSnapshot>>,
    untag: Arc<ArcSwap<UntagSnapshot>>,
}

impl PollingEngine {
    pub fn new(
        accounts: Arc<AccountsStore>,
        config: Arc<ConfigStore>,
        notify: NotifyState,
    ) -> Self {
        Self {
            accounts,
            config,
            notify,
            seeded: AtomicBool::new(false),
            refreshing: AtomicBool::new(false),
            last: Arc::new(ArcSwap::from_pointee(RadarSnapshot::empty())),
            untag: Arc::new(ArcSwap::from_pointee(UntagSnapshot {
                loading: true,
                ..UntagSnapshot::empty()
            })),
        }
    }

    /// Cells shared with a [`PollingHandle`] so the poll thread stays the
    /// single writer.
    fn shared_radar(&self) -> Arc<ArcSwap<RadarSnapshot>> {
        Arc::clone(&self.last)
    }

    fn shared_untag(&self) -> Arc<ArcSwap<UntagSnapshot>> {
        Arc::clone(&self.untag)
    }

    /// Current radar snapshot.
    pub fn snapshot(&self) -> Arc<RadarSnapshot> {
        self.last.load_full()
    }

    /// Current untag snapshot.
    pub fn untag_snapshot(&self) -> Arc<UntagSnapshot> {
        self.untag.load_full()
    }

    /// One refresh pass; events are folded into the dedupe state either way,
    /// so callers that do not need them can use [`Self::refresh_once`].
    pub async fn refresh_once(&self) -> RadarSnapshot {
        self.refresh_with_events().await.0
    }

    /// One refresh pass returning the published snapshot and the events it
    /// produced.
    pub async fn refresh_with_events(&self) -> (RadarSnapshot, Vec<RadarEvent>) {
        if self.refreshing.swap(true, Ordering::SeqCst) {
            let current = (**self.last.load()).clone();
            return (current, Vec::new());
        }
        let outcome = self.collect().await;
        let mut events = Vec::new();
        let snapshot = match outcome {
            // The first poll settles (TS index.html:3855/:3875 flip
            // isLoading false on success OR failure; the NoAccounts early
            // return settles too) — `loading` never flips back.
            Outcome::NoAccounts => RadarSnapshot {
                loading: false,
                ..RadarSnapshot::empty()
            },
            Outcome::Failed(message) => {
                // TS catch path: previous data kept, only the error flag,
                // timestamp and gray status change.
                let mut previous = (**self.last.load()).clone();
                previous.last_updated = Timestamp::now();
                previous.status = TrayStatus::Gray;
                previous.error = Some(message);
                previous.loading = false;
                previous
            }
            Outcome::Data(data) => {
                let previous = self.last.load();
                if self.seeded.load(Ordering::SeqCst) {
                    events.extend(
                        self.notify
                            .check_new_mrs(&previous.merge_requests, &data.merge_requests),
                    );
                    events.extend(
                        self.notify
                            .check_new_approvals(&previous.merge_requests, &data.merge_requests),
                    );
                    events.extend(
                        self.notify
                            .check_pipeline_status_change(&previous.pipelines, &data.pipelines),
                    );
                }
                drop(previous);
                self.seeded.store(true, Ordering::SeqCst);

                let (dismissed_mrs, dismissed_pipelines) = {
                    let config = self.config.get();
                    (
                        config.dismissed_mrs.clone(),
                        config.dismissed_pipelines.clone(),
                    )
                };
                let status = calculate_status(
                    &data.merge_requests,
                    &data.pipelines,
                    &dismissed_mrs,
                    &dismissed_pipelines,
                );
                let snapshot = RadarSnapshot {
                    merge_requests: data.merge_requests,
                    pipelines: data.pipelines,
                    releases: data.releases,
                    last_updated: Timestamp::now(),
                    status,
                    error: None,
                    loading: false,
                };
                // TS runs cleanNotificationCache after the data lands.
                self.notify.clean();
                snapshot
            }
        };
        self.last.store(Arc::new(snapshot.clone()));
        self.refreshing.store(false, Ordering::SeqCst);
        (snapshot, events)
    }

    /// Recomputes the tray status from the current snapshot + dismissed
    /// lists without fetching (polling.ts `recalculateStatus`, used when
    /// dismissing items).
    pub fn recalculate_status(&self) {
        let snapshot = self.last.load_full();
        let (dismissed_mrs, dismissed_pipelines) = {
            let config = self.config.get();
            (
                config.dismissed_mrs.clone(),
                config.dismissed_pipelines.clone(),
            )
        };
        let status = calculate_status(
            &snapshot.merge_requests,
            &snapshot.pipelines,
            &dismissed_mrs,
            &dismissed_pipelines,
        );
        if status != snapshot.status {
            let mut next = (*snapshot).clone();
            next.status = status;
            self.last.store(Arc::new(next));
        }
    }

    /// One untag cadence pass; publishes and returns the snapshot.
    pub async fn refresh_untag_once(&self) -> Arc<UntagSnapshot> {
        let snapshot = Arc::new(self.collect_untag().await);
        self.untag.store(Arc::clone(&snapshot));
        snapshot
    }

    /// TS `clearExclusions`: empties `untagExcludedProjectIds` (including the
    /// auto-exclusions).
    pub fn clear_untag_exclusions(&self) {
        self.config
            .update(|config| config.untag_excluded_project_ids.clear());
    }

    /// untagPolling.ts `autoExcludeProject`: tagless projects are appended to
    /// `untagExcludedProjectIds` and never checked again.
    fn auto_exclude_project(&self, project_id: i64) {
        self.config.update(|config| {
            if !config.untag_excluded_project_ids.contains(&project_id) {
                config.untag_excluded_project_ids.push(project_id);
                eprintln!("untag: auto-excluded project {project_id} (no tags found)");
            }
        });
    }

    async fn collect(&self) -> Outcome {
        let active_accounts = self.accounts.get_active();
        if active_accounts.is_empty() {
            return Outcome::NoAccounts;
        }
        let mut merge_requests = Vec::new();
        let mut pipelines = Vec::new();
        let mut releases = Vec::new();
        for account in active_accounts {
            let Some(token) = self.accounts.token(&account.id) else {
                continue;
            };
            // TS getGitLabClient throws on a token that is not a valid HTTP
            // header value; that throw escapes the per-account try and lands
            // in the top-level catch (previous data kept + error + gray).
            // GitLabClient::new panics on the same input, so validate first.
            if reqwest::header::HeaderValue::from_str(&token).is_err() {
                return Outcome::Failed(format!(
                    "account {}: token is not a valid HTTP header value",
                    account.name
                ));
            }
            let client = GitLabClient::new(&account.instance_url, &token, account.id.clone());
            // TS wraps the per-account body in try/catch (log + skip); the
            // endpoint modules degrade internally instead, so per-call
            // failures already surface as empty data.
            self.collect_account(&client, &mut merge_requests, &mut pipelines, &mut releases)
                .await;
        }
        Outcome::Data(Collected {
            merge_requests,
            pipelines,
            releases,
        })
    }

    /// polling.ts refresh() body for one account, in TS order.
    async fn collect_account(
        &self,
        client: &GitLabClient,
        all_mrs: &mut Vec<MergeRequest>,
        all_pipelines: &mut Vec<Pipeline>,
        all_releases: &mut Vec<Release>,
    ) {
        let mut mrs = client.all_merge_requests().await;

        // Fill project name/path per MR (polling.ts sequential loop).
        for mr in &mut mrs {
            if let Some(project) = client.get_project(mr.project_id).await {
                mr.project_name = project.name;
                mr.project_path = project.path_with_namespace;
            }
        }

        // Mention detection, best-effort, batches of 5, only MRs with notes.
        if let Some(user) = client.validate_token().await {
            let with_notes: Vec<usize> = mrs
                .iter()
                .enumerate()
                .filter(|(_, mr)| mr.user_notes_count > 0)
                .map(|(index, _)| index)
                .collect();
            for batch in with_notes.chunks(MENTION_BATCH_SIZE) {
                let username = user.username.clone();
                let checks = batch.iter().map(|&index| {
                    let (project_id, iid) = (mrs[index].project_id, mrs[index].iid);
                    let username = username.clone();
                    async move {
                        (
                            index,
                            client.is_user_mentioned(project_id, iid, &username).await,
                        )
                    }
                });
                for (index, mentioned) in join_all(checks).await {
                    mrs[index].user_mentioned_in_notes = mentioned;
                }
            }
        }

        // Approval enrichment for the approval badge.
        enrich_approvals(
            &mut mrs,
            |project_id, iid| client.approvals(project_id, iid),
            MENTION_BATCH_SIZE,
        )
        .await;

        all_mrs.extend(mrs);

        let watched = self.config.get().watched_project_ids.clone();

        // Optional unassigned-MR flow, deduped against what we already have.
        if self.config.get().show_unassigned_mrs && !watched.is_empty() {
            let unassigned = client.unassigned_merge_requests(&watched).await;
            let existing: HashSet<i64> = all_mrs.iter().map(|mr| mr.id).collect();
            all_mrs.extend(
                unassigned
                    .into_iter()
                    .filter(|mr| !existing.contains(&mr.id)),
            );
        }

        // Optional commented-MR flow: fresh ones only, approvals enriched.
        if self.config.get().show_commented_mrs {
            let commented = client.commented_merge_requests().await;
            let existing: HashSet<i64> = all_mrs.iter().map(|mr| mr.id).collect();
            let mut fresh: Vec<MergeRequest> = commented
                .into_iter()
                .filter(|mr| !existing.contains(&mr.id))
                .collect();
            enrich_approvals(
                &mut fresh,
                |project_id, iid| client.approvals(project_id, iid),
                MENTION_BATCH_SIZE,
            )
            .await;
            all_mrs.extend(fresh);
        }

        // Active pipelines: watched projects only, 7-day cap on
        // running/pending (stuck pipelines).
        let active = client.user_active_pipelines().await;
        let recent = filter_recent(&active, &watched, MAX_RUNNING_AGE);
        all_pipelines.extend(recent);

        // Failed pipelines from watched projects within the max-age window
        // (0 = unlimited).
        if !watched.is_empty() {
            let listings = join_all(
                watched
                    .iter()
                    .map(|&project_id| client.pipelines(project_id, None)),
            )
            .await;
            let listed: Vec<Pipeline> = listings.into_iter().flatten().collect();
            let max_age_hours = self.config.get().failed_pipeline_max_age;
            // Negative values are nonsense; clamp to 0 = unlimited (the
            // documented meaning of 0).
            let failed = failed_within(&listed, max_age_hours.clamp(0, i64::from(u32::MAX)) as u32);
            all_pipelines.extend(failed);
        }

        // TS quirk kept: dedup + job enrichment run per account over the
        // SHARED accumulators, so multi-account setups refetch the jobs of
        // earlier accounts' pipelines on each account pass
        // (polling.ts:195-215).
        let deduped = dedup_by_id(std::mem::take(all_pipelines));
        let with_jobs = join_all(
            deduped
                .into_iter()
                .map(|pipeline| client.pipeline_with_jobs(pipeline)),
        )
        .await;
        all_pipelines.extend(with_jobs);

        // Releases from watched projects: 5 per project in productOwner
        // mode, else 3.
        let releases_limit = match self.config.get().view_mode {
            ViewMode::ProductOwner => 5,
            ViewMode::Developer => 3,
        };
        if !watched.is_empty() {
            let per_project = join_all(watched.iter().map(|&project_id| {
                client.releases_with_deployments(project_id, releases_limit, 1)
            }))
            .await;
            all_releases.extend(per_project.into_iter().flatten());
        }
    }

    /// untagPolling.ts refresh(): watched minus excluded projects, batches of
    /// 3 per account, tagless projects auto-excluded, deduped by project id.
    async fn collect_untag(&self) -> UntagSnapshot {
        let active_accounts = self.accounts.get_active();
        if active_accounts.is_empty() {
            return UntagSnapshot::empty();
        }
        let (watched, excluded) = {
            let config = self.config.get();
            (
                config.watched_project_ids.clone(),
                config.untag_excluded_project_ids.clone(),
            )
        };
        if watched.is_empty() {
            return UntagSnapshot::empty();
        }
        let project_ids: Vec<i64> = watched
            .into_iter()
            .filter(|id| !excluded.contains(id))
            .collect();

        let mut untag_projects = Vec::new();
        for account in active_accounts {
            let Some(token) = self.accounts.token(&account.id) else {
                continue;
            };
            // Same defense as collect(): GitLabClient::new panics on a token
            // that is not a valid HTTP header value; skip the account so the
            // poll thread never unwinds and the untag service keeps running.
            if reqwest::header::HeaderValue::from_str(&token).is_err() {
                eprintln!(
                    "untag: skipping account {} (token is not a valid HTTP header value)",
                    account.name
                );
                continue;
            }
            let client = GitLabClient::new(&account.instance_url, &token, account.id.clone());
            let client = &client;
            for batch in project_ids.chunks(UNTAG_BATCH_SIZE) {
                let results = join_all(batch.iter().copied().map(|project_id| async move {
                    // A project without tags is auto-excluded and dropped;
                    // untag_info returning None is just "nothing to show".
                    if client.latest_tag(project_id).await.is_none() {
                        self.auto_exclude_project(project_id);
                        return None;
                    }
                    client.untag_info(project_id).await
                }))
                .await;
                untag_projects.extend(results.into_iter().flatten());
            }
        }

        // Deduplicate by project id, first occurrence wins (TS seen-set).
        let mut seen = HashSet::new();
        untag_projects.retain(|project| seen.insert(project.project_id));

        // Re-read: auto-exclusion may have grown the list during this pass.
        let excluded_count = self.config.get().untag_excluded_project_ids.len();
        UntagSnapshot {
            untag_projects,
            excluded_count,
            last_updated: Timestamp::now(),
            // A published pass is by definition the first pass having
            // settled (TS isUntagLoading flips false on the first untag
            // result, success or failure alike).
            loading: false,
        }
    }
}

/// Control messages driving the poll loop.
#[derive(Debug, Clone, Copy)]
enum Control {
    Refresh,
    RestartInterval,
    Recalculate,
    RefreshUntag,
    Stop,
}

/// Live handle onto a spawned polling thread. The thread owns a tokio
/// multi-thread runtime and is the single writer of both snapshots.
///
/// Publishing model: `ArcSwap<RadarSnapshot>` / `ArcSwap<UntagSnapshot>`
/// (`load_full()` hands out cheap `Arc` clones of the latest snapshot).
///
/// Stop/drop semantics: [`PollingHandle::stop`] signals the loop and joins
/// the thread (it may wait out one in-flight HTTP call, up to 30 s). Dropping
/// the handle only signals Stop and detaches — it never blocks; the thread
/// then exits on its next `select` iteration.
pub struct PollingHandle {
    radar: Arc<ArcSwap<RadarSnapshot>>,
    untag: Arc<ArcSwap<UntagSnapshot>>,
    config: Arc<ConfigStore>,
    control: async_channel::Sender<Control>,
    events: async_channel::Receiver<Vec<RadarEvent>>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

/// Production entry: loads the stores from `config_dir` and spawns the poll
/// thread (immediate refresh + interval + untag cadence).
pub fn spawn(config_dir: PathBuf) -> PollingHandle {
    let accounts =
        Arc::new(AccountsStore::with_keychain(&config_dir).expect("accounts store loads"));
    let config = Arc::new(ConfigStore::load(&config_dir).expect("config store loads"));
    spawn_with(accounts, config)
}

/// Like [`spawn`], but the caller supplies the stores so the app and the
/// engine share one `ConfigStore`/`AccountsStore` instance — preferences
/// written through the app's store are seen by the engine without a reload.
pub fn spawn_with(accounts: Arc<AccountsStore>, config: Arc<ConfigStore>) -> PollingHandle {
    spawn_engine(PollingEngine::new(accounts, config, NotifyState::default()))
}

fn spawn_engine(engine: PollingEngine) -> PollingHandle {
    let radar = engine.shared_radar();
    let untag = engine.shared_untag();
    let config = Arc::clone(&engine.config);
    let (control_tx, control_rx) = async_channel::unbounded();
    let (events_tx, events_rx) = async_channel::unbounded();
    let thread = std::thread::Builder::new()
        .name("gitlabradar-polling".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime for polling");
            runtime.block_on(poll_loop(engine, control_rx, events_tx));
        })
        .expect("polling thread spawns");
    PollingHandle {
        radar,
        untag,
        config,
        control: control_tx,
        events: events_rx,
        thread: Mutex::new(Some(thread)),
    }
}

fn refresh_period(config: &ConfigStore) -> Duration {
    let millis = config.get().refresh_interval;
    // tokio intervals need a positive period; TS relies on setInterval's ~1ms
    // floor the same way.
    Duration::from_millis(millis.clamp(1, i64::MAX) as u64)
}

async fn publish_refresh(engine: &PollingEngine, events: &async_channel::Sender<Vec<RadarEvent>>) {
    let (_snapshot, poll_events) = engine.refresh_with_events().await;
    // A dropped receiver (app shutting down) must not kill the loop.
    let _ = events.send(poll_events).await;
}

async fn publish_untag(engine: &PollingEngine, events: &async_channel::Sender<Vec<RadarEvent>>) {
    engine.refresh_untag_once().await;
    // The UI re-reads both snapshots on a batch. Untag has its own cadence
    // but no notification events; it must not wait for the next radar poll.
    let _ = events.send(Vec::new()).await;
}

async fn poll_loop(
    engine: PollingEngine,
    control: async_channel::Receiver<Control>,
    events: async_channel::Sender<Vec<RadarEvent>>,
) {
    // tokio intervals fire their first tick immediately, matching TS
    // start()/start of untagPolling which refresh right away.
    let mut ticker = tokio::time::interval(refresh_period(&engine.config));
    let mut untag_ticker = tokio::time::interval(UNTAG_POLL_INTERVAL);
    loop {
        tokio::select! {
            _ = ticker.tick() => publish_refresh(&engine, &events).await,
            _ = untag_ticker.tick() => publish_untag(&engine, &events).await,
            message = control.recv() => match message {
                Ok(Control::Refresh) => publish_refresh(&engine, &events).await,
                Ok(Control::RestartInterval) => {
                    ticker = tokio::time::interval(refresh_period(&engine.config));
                }
                Ok(Control::Recalculate) => engine.recalculate_status(),
                // TS `untagPollingService.refresh()` (handlers.ts:337-339):
                // an untag-only pass, distinct from a full radar refresh.
                Ok(Control::RefreshUntag) => publish_untag(&engine, &events).await,
                Ok(Control::Stop) | Err(_) => break,
            },
        }
    }
}

impl PollingHandle {
    /// Latest published radar snapshot.
    pub fn snapshot(&self) -> Arc<RadarSnapshot> {
        self.radar.load_full()
    }

    /// Latest published untag snapshot.
    pub fn untag_snapshot(&self) -> Arc<UntagSnapshot> {
        self.untag.load_full()
    }

    /// Receiver of one `Vec<RadarEvent>` per completed poll (empty vecs are
    /// delivered too, so consumers can refresh their view every poll).
    pub fn events(&self) -> async_channel::Receiver<Vec<RadarEvent>> {
        self.events.clone()
    }

    /// Triggers an immediate cycle (TS `refresh()` on demand).
    pub fn refresh_now(&self) {
        let _ = self.control.try_send(Control::Refresh);
    }

    /// Re-reads `refreshInterval` from config and restarts the cadence
    /// (TS `restart()`), which also fires an immediate refresh.
    pub fn restart_interval(&self) {
        let _ = self.control.try_send(Control::RestartInterval);
    }

    /// Recomputes the tray status from the current snapshot + dismissed
    /// lists, without fetching.
    pub fn recalculate_status(&self) {
        let _ = self.control.try_send(Control::Recalculate);
    }

    /// Empties `untagExcludedProjectIds` (TS `clearExclusions`).
    pub fn clear_untag_exclusions(&self) {
        self.config
            .update(|config| config.untag_excluded_project_ids.clear());
    }

    /// Runs one untag cadence pass now (TS `untagPollingService.refresh()`,
    /// handlers.ts:337-339) — an untag-only refresh, unlike
    /// [`Self::refresh_now`].
    pub fn refresh_untag(&self) {
        let _ = self.control.try_send(Control::RefreshUntag);
    }

    /// Signals the loop to stop and joins the thread. May block for the
    /// duration of one in-flight poll (bounded by the 30 s client timeout).
    pub fn stop(&self) {
        let _ = self.control.try_send(Control::Stop);
        if let Some(thread) = self.thread.lock().expect("thread mutex poisoned").take() {
            let _ = thread.join();
        }
    }
}

impl Drop for PollingHandle {
    fn drop(&mut self) {
        // Detach-on-drop: signal Stop without joining, so dropping a handle
        // never blocks on an in-flight HTTP call. The thread exits on its
        // next select iteration; a leaked loop dies with the process.
        let _ = self.control.try_send(Control::Stop);
    }
}
