### Task 8: Pipelines

**Files:**
- Create: `src/gitlab/pipelines.rs`, `tests/gitlab_pipelines.rs`

**Reference:** `src/main/api/gitlab.ts:395-560` (getPipelines per_page=20, jobs per_page=100, details user, getUserActivePipelines: `/projects?membership=true&order_by=last_activity_at&per_page=50` → per project running+pending per_page=10), `src/main/services/polling.ts:157-200` (watched filter, 7-day cap on running/pending, failed with maxAge, dedup by id, jobs fetch).

**Interfaces:**
- Produces: `async fn pipelines(&self, project_id, status: Option<&str>) -> Vec<Pipeline>` (fills project name/path via one `get_project` call); `async fn user_active_pipelines(&self) -> Vec<Pipeline>`; `async fn pipeline_jobs(&self, project_id, pipeline_id) -> Vec<PipelineJob>`; `async fn pipeline_with_jobs(&self, p: Pipeline) -> Pipeline` (jobs + details user, best-effort); `pub fn filter_recent(p: &[Pipeline], watched: &[i64], max_running_age: Duration) -> Vec<Pipeline>`; `pub fn failed_within(p: &[Pipeline], max_age_hours: u32) -> Vec<Pipeline>` (0 = no limit).
- Age checks compare `created_at` (parsed with `jiff`) to now; unparseable timestamps count as expired (TS `NaN <= x` is false → filtered out; port that outcome, note the subtlety).

- [ ] **Step 1: Failing tests**: active-pipeline flow keeps only watched project ids, drops a 8-day-old running pipeline; `failed_within` boundary (exactly maxAge kept? TS: `age <= maxAgeMs` → kept; assert it); dedup by id preserves one.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): pipeline fetching with watched/age filters and jobs`

---

