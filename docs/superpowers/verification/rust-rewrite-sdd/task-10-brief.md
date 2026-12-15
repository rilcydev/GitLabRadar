### Task 10: Polling engine + tray status + events

**Files:**
- Create: `src/polling.rs`, `src/notifications.rs`, `tests/polling.rs`

**Reference:** `src/main/services/polling.ts` (whole file — this task is its faithful port), `src/main/services/notifications.ts:44-241` (notify functions, check* diff rules, dedupe sets, clean cache 1000→500).

**Interfaces:**
- Produces: `TrayStatus { Red, Orange, Green, Gray }`; `RadarSnapshot { merge_requests: Vec<MergeRequest>, pipelines: Vec<Pipeline>, releases: Vec<Release>, last_updated: jiff::Zoned, status: TrayStatus, error: Option<String> }`; `RadarEvent { MrAssigned(MergeRequest), MrApproved { mr: MergeRequest, approver: MergeRequestAuthor }, PipelineStarted(Pipeline), PipelineFailed(Pipeline), PipelineSuccess(Pipeline) }`; `PollingEngine::new(accounts: Arc<AccountsStore>, config: Arc<ConfigStore>, notify: NotifyState)`; `async fn refresh_once(&self) -> RadarSnapshot` — orchestrates per active account exactly as TS `refresh()`: MRs + project fill + mention batches (size 5, only `user_notes_count > 0`) + approvals + optional unassigned/commented with dedup + active pipelines (watched, ≤7 d) + failed (maxAge) + dedup + jobs + releases (limit 5 PO / 3 developer) ; first success only seeds (no events); subsequent polls diff → `Vec<RadarEvent>`; `fn calculate_status(mrs, pipelines, dismissed_mrs, dismissed_pipelines) -> TrayStatus` (red: any visible failed; orange: any visible **running** — not pending, TS line ~290; green: visible reviewer-role MR or any visible MR/pipeline; else gray); `fn recalculate_status(&self)` for dismiss changes; `pub struct NotifyState { mr_keys: HashSet<String>, pipeline_keys: ..., approval_keys: ... }` with keys `mr-assigned-{id}`, `pipeline-{kind}-{id}`, `mr-approved-{mr}-{approver}` and `clean()` (sizes > 1000 → drop oldest 500).
- Production entry: `pub fn spawn(dir: PathBuf) -> PollingHandle` — owns a tokio `Runtime` on a std thread, interval `refresh_interval_ms`, publishes `ArcSwap<RadarSnapshot>`, `fn snapshot(&self) -> Arc<RadarSnapshot>`, `fn events(&self) -> &Receiver<Vec<RadarEvent>>`, `fn refresh_now(&self)`, `fn restart_interval(&self)`, `fn untag_snapshot(&self) -> Arc<UntagSnapshot>`, `fn clear_untag_exclusions(&self)`. The same thread also runs the untag cadence: every 5 minutes (constant `UNTAG_POLL_INTERVAL`), watched minus excluded projects in batches of 3, tagless projects auto-appended to `untag_excluded_project_ids` (port of `untagPolling.ts`).

- [ ] **Step 1: Failing tests** (`tests/polling.rs`, wiremock-backed fake accounts dir in tempdir): (a) first refresh emits zero events, second refresh with a new assigned MR emits exactly one `MrAssigned`; (b) MR disappearing does not emit; (c) pipeline running→failed emits `PipelineFailed` once (dedupe key blocks the second); (d) `calculate_status`: failed visible → Red; dismissed failed → not Red (falls through); running → Orange; reviewer MR → Green; empty → Gray; **pending-only → Gray** (TS parity); (e) releases limit switches 3↔5 with view mode.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement** (engine methods re-use the Task 5–9 APIs; per-account errors are logged and skipped like the TS try/catch; on top-level error: keep old data, set `error`, status Gray). **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): polling engine with diff events, tray status, notification dedupe`

---

