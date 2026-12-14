# GitLabRadar Rust/GPUI Rewrite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rebuild GitLabRadar (Electron menu-bar app, v0.2.9) as a native Rust GPUI application with full feature parity.

**Architecture:** Two-crate Cargo workspace. `gitlabradar-core` is framework-free (GitLab REST client, polling/diff engine, stores, migration, update check) and fully unit-tested headless. `gitlabradar` is the GPUI application (tray, popup window, preferences window, notifications) that consumes core through an `ArcSwap` snapshot plus an event channel.

**Tech Stack:** Rust stable, GPUI `=0.3.0` (via `gpui-kit =1.0.0` which pins it), `tray-host-gpui`/`tray-core` (git: `kkkqkx123/gui-tray`, commit-pinned), `reqwest`, `serde`, `tokio` (core-owned runtime), `security-framework` (Keychain), `mac-notification-sys`, `arc-swap`, `jiff`, `thiserror`, `wiremock` (tests), `auto-launch`.

**Spec:** `docs/superpowers/specs/2026-12-14-rust-gpui-rewrite-design.md` — the plan argues from the spec; executors read both.

**Reference app (source of truth for behavior):** the Electron implementation on `main`, transcribed file by file. Every core task names the exact TS file(s) and line ranges to port. Do not invent behavior; when the TS does something odd (dead `'mentioned'` branch, auto-exclusion of tagless projects), port it and add a comment naming the quirk.

## Global Constraints

- Branch `rust`. The TS sources on `main` are reference material; on `rust` the app is rebuilt under `crates/`. Do not edit TS files.
- Version pins (exact): `gpui-kit = "=1.0.0"` (it pins `gpui =0.3.0` itself); `tray-core`/`tray-host-gpui` as git dependency pinned to a full commit sha of `kkkqkx123/gui-tray` (branch `main`, gpui-kit feature).
- Rust edition 2021, workspace lints `#![warn(clippy::all)]`, `cargo clippy --workspace --all-targets` clean (no warnings) before each commit.
- All config/domain structs: `#[serde(rename_all = "camelCase")]` for TS-facing structs (`AppConfig`, `GitLabAccount`, `MergeRequest`, `Pipeline`, `Release`, `Deployment`, `UntagProject`, `UpdateInfo`, notification config, watched project); GitLab wire structs: `#[serde(rename_all = "snake_case")]`, unknown fields ignored (`#[serde(default)]` everywhere — GitLab adds fields freely).
- Timestamps in domain structs stay `String` (RFC 3339 as GitLab emits them); parse with `jiff` only where arithmetic (ages, display) needs it. This mirrors the TS and keeps serde trivial.
- Store location: `~/Library/Application Support/gitlabradar/` — same directory and same file names (`config.json`, `accounts.json`) as electron-store, adopted in place.
- Keychain service: `com.tourniercy.gitlabradar.tokens`, item account = account id (uuid v4).
- Bundle id: `com.tourniercy.gitlabradar` (unchanged from Electron so macOS notification permissions carry over). App display name `GitLabRadar`. `LSUIElement = true`.
- Testing: every core behavior ported from TS gets a unit test with a fixture or an inline mock; test names describe the behavior, not the function. `cargo test --workspace` must pass before every commit.
- UI tests use GPUI Kit's headless UI testing (see `gpui-kit` `story`/`ui tests` docs; patterns in `longbridge/gpui-kit` repo `crates/story` and `examples/ai_recipes`).
- Verification commands run from repo root: `cargo test -p gitlabradar-core`, `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`.
- Commit style: conventional commits (`feat:`, `test:`, `chore:`, `fix:`, `docs:`), one commit per task (may include several steps).

## File Structure (target state on branch `rust`)

```text
Cargo.toml                     workspace: members crates/*, pinned deps
rust-toolchain.toml            stable channel pin
crates/gitlabradar-core/
  src/lib.rs                   re-exports, CoreError
  src/gitlab/mod.rs            GitLabClient (reqwest), rate-limit retry
  src/gitlab/mrs.rs            MR scopes, dedup, unassigned, commented
  src/gitlab/enrich.rs         approvals + mention detection
  src/gitlab/pipelines.rs      active/failed pipelines, jobs
  src/gitlab/releases.rs       releases, deployments
  src/gitlab/untag.rs          latest tag, compare, untag info
  src/gitlab/projects.rs       project get/search/groups/members
  src/models/mod.rs            domain structs (MR, Pipeline, Release, ...)
  src/models/wire.rs           GitLab API response structs
  src/store/config.rs          AppConfig + JSON store
  src/store/accounts.rs        account list store
  src/store/keychain.rs        Keychain token storage
  src/polling.rs               engine, snapshot, tray status, events
  src/notifications.rs         RadarEvent diff rules + dedupe cache
  src/migrate.rs               legacy electron-store import
  src/update.rs                GitHub release check
  tests/                       fixtures + integration tests
crates/gitlabradar/
  src/main.rs                  entry, single-instance, GPUI app
  src/state.rs                 RadarModel (ArcSwap consumer), event pump
  src/tray.rs                  status item, icon colors, menu
  src/notify.rs                mac-notification-sys dispatch
  src/autolaunch.rs            login item
  src/windows/menubar.rs       popup window shell, tabs, blur/resize
  src/windows/menubar/mrs.rs   MR tab
  src/windows/menubar/pipelines.rs
  src/windows/menubar/releases.rs
  src/windows/menubar/untag.rs
  src/windows/menubar/po.rs    Product Owner mode
  src/windows/prefs.rs         preferences window shell
  src/windows/prefs/general.rs
  src/windows/prefs/accounts.rs
  src/windows/prefs/projects.rs
  assets/icons/                tray PNGs (4 colors × 1x/2x), app.icns
scripts/bundle-macos.sh        .app assembly + DMG
install.sh                     updated for Rust artifacts
docs/superpowers/plans/parity-checklist-rust.md  human acceptance doc
```

---

### Task 1: Workspace scaffold

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `crates/gitlabradar-core/Cargo.toml`, `crates/gitlabradar-core/src/lib.rs`, `crates/gitlabradar/Cargo.toml`, `crates/gitlabradar/src/main.rs`, `.gitignore`

**Interfaces:**
- Produces: workspace that builds; `gitlabradar-core::CoreError`; crate names used by every later task.

- [ ] **Step 1: Write workspace `Cargo.toml`**

```toml
[workspace]
resolver = "2"
members = ["crates/gitlabradar-core", "crates/gitlabradar"]

[workspace.dependencies]
gpui-kit = "=1.0.0"
tray-core = { git = "https://github.com/kkkqkx123/gui-tray", rev = "0095719731bf577b3d5846c166e2059d69e6e665" }
tray-host-gpui = { git = "https://github.com/kkkqkx123/gui-tray", rev = "0095719731bf577b3d5846c166e2059d69e6e665", default-features = false, features = ["gpui-kit"] }
reqwest = { version = "0.12", features = ["json", "rustls-tls"], default-features = false }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
tokio = { version = "1", features = ["rt-multi-thread", "macros", "time"] }
arc-swap = "1"
jiff = "1"
thiserror = "2"
uuid = { version = "1", features = ["v4"] }
security-framework = "3"
mac-notification-sys = "0.6"
auto-launch = "0.5"
wiremock = "0.6"
dirs = "6"

[profile.release]
strip = true
lto = "thin"
```

The `rev` above is `gui-tray` `main` as of 2026-12-14. If the dependency fails to compile against gpui-kit 1.0.0, advance `rev` to the newest commit that does and record the change + reason in the commit message.

- [ ] **Step 2: Write core `lib.rs` with the error type**

```rust
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("keychain: {0}")]
    Keychain(String),
    #[error("store: {0}")]
    Store(String),
}
pub type CoreResult<T> = Result<T, CoreError>;
```

- [ ] **Step 3: Write `crates/gitlabradar/src/main.rs` placeholder** that prints the crate version and exits 0 (replaced in Task 13).

- [ ] **Step 4: Verify**

Run: `cargo build --workspace && cargo test --workspace`
Expected: both crates compile, 0 tests run or pass, no warnings.

- [ ] **Step 5: Commit** — `chore: cargo workspace scaffold with pinned GPUI stack`

---

### Task 2: Domain and wire models

**Files:**
- Create: `crates/gitlabradar-core/src/models/mod.rs`, `crates/gitlabradar-core/src/models/wire.rs`, `crates/gitlabradar-core/tests/models.rs`
- Modify: `crates/gitlabradar-core/src/lib.rs` (add `pub mod models;`)

**Reference:** `src/shared/types/mergeRequest.ts`, `pipeline.ts`, `release.ts`, `untag.ts`, `update.ts`, `account.ts`, `config.ts` on `main`.

**Interfaces:**
- Produces (all `pub`, used everywhere later): `MergeRequestAuthor { id: i64, username: String, name: String, avatar_url: String }`, `UserRole` enum (`Author|Assignee|Reviewer|Mentioned|Unassigned|Commented`), `MergeRequest` (fields exactly as `mergeRequest.ts`, camelCase serde), `PipelineStatus`/`JobStatus` enums (all 11 / 8 variants, `#[serde(rename_all = "snake_case")]`), `Pipeline`, `PipelineJob`, `Release`, `Deployment`, `UntagProject`, `UntagCommit`, `WatchedProject`, `GitLabAccount`, `UpdateInfo`, wire structs `GitLabMergeRequestResponse`, `GitLabPipelineResponse`, `GitLabJobResponse`, `GitLabReleaseResponse`, `GitLabDeploymentResponse`, `GitLabEvent` (+ nested `note { noteable_type, noteable_iid }`), `GitLabApprovalsResponse`, `GitLabProject`, `GitLabGroup`, `GitLabTagResponse`, `GitLabCompareResponse`.
- Wire struct details: `MergeRequest` carries `user_role`, `account_id`, `project_name`, `project_path`, `user_mentioned_in_notes`, `approved_by`, `approvals_required` (TS defaults: `false`, `[]`, `0`). `Release.id` is `i64` computed by the port of the JS hash in Task 9 (field exists now, default 0). `Deployment.web_url` is always `String::new()` (GitLab does not expose it; TS comment says so).

- [ ] **Step 1: Write failing test** `tests/models.rs` — embed a minimal real-shape MR JSON (from `src/main/api/gitlab.ts` transform inputs) and assert `serde_json::from_str::<GitLabMergeRequestResponse>` succeeds and that serializing a `MergeRequest` emits `userRole`, `webUrl` keys:

```rust
#[test]
fn mr_wire_ignores_unknown_fields() {
    let raw = r#"{"id":1,"iid":2,"title":"t","description":"","web_url":"u","project_id":3,
        "author":{"id":1,"username":"a","name":"A","avatar_url":""},"state":"opened","draft":false,
        "created_at":"2026-12-14T10:00:00Z","updated_at":"2026-12-14T10:00:00Z",
        "source_branch":"f","target_branch":"m","merge_status":"can_be_merged","has_conflicts":false,
        "reviewers":[],"assignees":[],"user_notes_count":0,"extra_field":42}"#;
    let mr: gitlabradar_core::models::wire::GitLabMergeRequestResponse = serde_json::from_str(raw).unwrap();
    assert_eq!(mr.id, 1);
}

#[test]
fn domain_mr_serializes_camel_case() {
    use gitlabradar_core::models::*;
    let mr: MergeRequest = serde_json::from_str(r#"{"id":1,"iid":2,"title":"t","description":"",
        "webUrl":"u","projectId":3,"projectName":"p","projectPath":"p/t",
        "author":{"id":1,"username":"a","name":"A","avatar_url":""},"userRole":"assignee",
        "accountId":"acc","state":"opened","draft":false,
        "createdAt":"2026-12-14T10:00:00Z","updatedAt":"2026-12-14T10:00:00Z",
        "sourceBranch":"f","targetBranch":"m","mergeStatus":"can_be_merged","hasConflicts":false,
        "reviewers":[],"assignees":[],"userNotesCount":0,"userMentionedInNotes":false,
        "approvedBy":[],"approvalsRequired":0}"#).unwrap();
    let s = serde_json::to_value(&mr).unwrap();
    assert!(s.get("userRole").is_some() && s.get("webUrl").is_some());
}
```

- [ ] **Step 2: Run** `cargo test -p gitlabradar-core` — expected: FAIL (modules missing).
- [ ] **Step 3: Implement** both files by transcribing every TS interface 1:1 (see Reference). Enum variants exactly as TS union members; `Option<T>` only where TS has `?`.
- [ ] **Step 4: Run** `cargo test -p gitlabradar-core` — expected: PASS.
- [ ] **Step 5: Commit** — `feat(core): domain and wire models transcribed from TS types`

---

### Task 3: Config store

**Files:**
- Create: `crates/gitlabradar-core/src/store/mod.rs`, `src/store/config.rs`, `tests/config_store.rs`

**Reference:** `src/shared/types/config.ts` (whole file — `DEFAULT_CONFIG` is the contract), `src/main/store/config.ts` (get/set surface), `src/main/store/keychain.ts` (dir conventions).

**Interfaces:**
- Produces: `NotificationConfig`, `Theme` (`System|Light|Dark`), `ViewMode` (`Developer|ProductOwner`), `AppConfig` (all 16 fields of the TS interface, camelCase, `Default` = `DEFAULT_CONFIG`), `ConfigStore` with `load(dir: &Path) -> CoreResult<Self>` (missing file → defaults; unreadable → defaults + log), `get(&self) -> &AppConfig`, `update(&self, f: impl FnOnce(&mut AppConfig))` (persists atomically: write tmp + rename), `path()`.

- [ ] **Step 1: Failing test** — write an `AppConfig` JSON fragment to a tempdir as `config.json` (`{"refreshInterval": 30000, "theme": "dark"}`), assert load → defaults for absent keys + given values present; then `update` sets `refresh_interval_ms = 45000` and the file on disk round-trips with camelCase keys.
- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement** (serde defaults on every field so partial files parse; atomic write via `tempfile` sibling + `std::fs::rename`).
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): config store with electron-store compatible JSON`

---

### Task 4: Accounts store + Keychain tokens

**Files:**
- Create: `src/store/accounts.rs`, `src/store/keychain.rs`, `tests/accounts_keychain.rs`

**Reference:** `src/main/store/accounts.ts` (uuid ids, add/update/remove, getActive), `src/main/store/keychain.ts` (save/get/delete per account id).

**Interfaces:**
- Produces: `AccountsStore { load(dir), get_all() -> Vec<GitLabAccount>, get_active() -> Vec<...>, add(name, instance_url, token) -> CoreResult<GitLabAccount> (validates uuid id, stores token), update(...), remove(id) (deletes token too), token(id) -> Option<String> }`; `keychain::{save_token, get_token, delete_token}(account_id, ...) -> CoreResult<()>` using `security_framework::passwords` (service `com.tourniercy.gitlabradar.tokens`).
- Keychain ops that fail (no Keychain access in CI) must return `CoreError::Keychain`; `AccountsStore::add` takes the token write result and fails the add if it failed, exactly like TS `add()` returning null.

- [ ] **Step 1: Failing test** — accounts JSON `{"accounts":[{"id":"...uuid...","name":"Work","instanceUrl":"https://gitlab.com","username":"me","avatarUrl":null,"isActive":true}]}` loads; `token()` returns None when Keychain item absent (this call is safe in CI); save+get+delete round-trip marked `#[cfg(target_os = "macos")]` and `#[ignore]`d by default (Keychain prompt), run manually.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS (non-macos tests).
- [ ] **Step 5: Commit** — `feat(core): accounts store and Keychain-backed tokens`

---

### Task 5: GitLab client base

**Files:**
- Create: `src/gitlab/mod.rs`, `tests/gitlab_base.rs`

**Reference:** `src/main/api/gitlab.ts:28-95` (constructor, 429 interceptor, validateToken).

**Interfaces:**
- Produces: `GitLabClient::new(instance_url: &str, token: &str, account_id: String) -> Self` (trailing slash stripped, base `{url}/api/v4`, 30 s timeout); `async fn get_json<T: DeserializeOwned>(&self, path, query) -> CoreResult<T>`; `async fn validate_token(&self) -> Option<GitLabUser>`; `fn current_user_id(&self) -> Option<i64>`; `async fn put_json(&self, path, body) -> CoreResult<()>`. Rate limit: on 429 read `Retry-After` header (default 60 s), sleep, retry once.
- Requires testability: methods take `&self` and the reqwest `Client` is built in `new` — wiremock works against real HTTP, no trait needed.

- [ ] **Step 1: Failing test** (wiremock): mock `GET /api/v4/user` 200 with a user JSON → `validate_token()` returns `Some` and caches id; mock 429 with `Retry-After: 0` then 200 → retry succeeds; mock 401 → `None`.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): gitlab client base with 429 retry and token validation`

---

### Task 6: MR fetching

**Files:**
- Create: `src/gitlab/mrs.rs`, `tests/gitlab_mrs.rs`

**Reference:** `src/main/api/gitlab.ts:97-260` (scopes, reviewer, dedup priority reviewer > assignee > author, transformMergeRequest), `:200-248` (unassigned per project, `reviewer_id: None`, re-check `reviewers` empty), `:250-285` (commented: `/events?action=commented&per_page=100` → refs → per-MR fetch → keep `state=opened`), `src/main/api/commentedMrs.ts:20-30` (extract refs, dedupe by `project:iid`, only `noteable_type === "MergeRequest"`).

**Interfaces:**
- Produces: `async fn assign_merge_request(&self, project_id: i64, iid: i64, assignee_ids: &[i64]) -> bool` and `async fn add_reviewer_to_merge_request(&self, project_id: i64, iid: i64, reviewer_ids: &[i64]) -> bool` — `PUT /projects/{p}/merge_requests/{i}` with body `{"assignee_ids": [...]}` / `{"reviewer_ids": [...]}`, true on 2xx (power the MR-tab "Assign me"/"Add reviewer" actions, Task 17); `async fn merge_requests_scoped(&self, scope: MrScope) -> CoreResult<Vec<MergeRequest>>` (`MrScope::AssignedToMe|CreatedByMe`, params `scope,state=opened,per_page=100`, `user_role` = Assignee|Author); `async fn merge_requests_as_reviewer(&self) -> ...` (needs current user id: validates token if unset; params `reviewer_id={id},scope=all,state=opened,per_page=100`, role Reviewer); `async fn all_merge_requests(&self) -> Vec<MergeRequest>` (parallel three fetches, dedupe by `id` with priority Reviewer > Assignee > Author — insert order: created, assigned, review, later overwrite wins, same as TS map set order); `async fn unassigned_merge_requests(&self, project_ids: &[i64]) -> Vec<MergeRequest>` (per project `/projects/{id}/merge_requests?state=opened&reviewer_id=None&per_page=50`, keep only `reviewers.is_empty()`, fill project name/path via `projects::get`, role Unassigned); `async fn commented_merge_requests(&self) -> Vec<MergeRequest>` (role Commented, only opened, project name/path filled; per-ref failures skipped).

- [ ] **Step 1: Failing tests** (wiremock + fixtures): three scopes with one overlapping MR → dedup keeps Reviewer role; unassigned flow with one project having an MR that HAS reviewers → filtered out; commented flow: `/events` returns two events (one `MergeRequest`, one `Issue`) → only MR fetched, closed MR dropped.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): merge request scopes with dedup, unassigned and commented flows`

---

### Task 7: MR enrichment (approvals + mentions)

**Files:**
- Create: `src/gitlab/enrich.rs`, `tests/gitlab_enrich.rs`

**Reference:** `src/main/api/approvals.ts` (whole file: map, diffApprovers, enrichApprovals batch 5 best-effort), `src/main/api/gitlab.ts:355-375` (notes + mention check: only non-system notes, `@username` substring).

**Interfaces:**
- Produces: `async fn approvals(&self, project_id, iid) -> CoreResult<ApprovalState>` (`GET /projects/{p}/merge_requests/{i}/approvals` → `ApprovalState { approved_by: Vec<MergeRequestAuthor>, approvals_required: i64 }`); `pub fn diff_approvers(prev: &[MergeRequestAuthor], next: &[MergeRequestAuthor]) -> Vec<MergeRequestAuthor>`; `pub async fn enrich_approvals(mrs: &mut [MergeRequest], fetch: impl Fn(i64, i64) -> Future<Output = CoreResult<ApprovalState>>, batch: usize)` — on per-MR error keep defaults; `async fn is_user_mentioned(&self, project_id, iid, username) -> bool` (`/notes?per_page=20&sort=desc&order_by=created_at`, skip `system`, substring `@username`).

- [ ] **Step 1: Failing tests**: approvals JSON maps; `diff_approvers` returns only new ids; `enrich_approvals` with one failing mock leaves that MR's defaults and fills the other; mention check ignores system notes.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement** (use `futures::future::join_all` per batch of 5; add `futures` to workspace deps). **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): approval state and mention detection enrichment`

---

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

### Task 9: Releases, deployments, untag

**Files:**
- Create: `src/gitlab/releases.rs`, `src/gitlab/untag.rs`, `src/gitlab/projects.rs`, `tests/gitlab_releases_untag.rs`

**Reference:** `src/main/api/gitlab.ts:468-530` (releases: `per_page=limit&page&page?order_by=released_at&sort=desc`; JS hash `((acc<<5)-acc)+charCode` over `${projectId}-${tag_name}` → `Math.abs` as id), `:482-528` (deployments per_page=20 order created_at desc; keep `deployable.ref == tag && deployable.tag == true`; environment default `"production"`; webUrl empty), `:560-700` (untag: latest tag `repository/tags?order_by=updated&sort=desc&per_page=1`; compare `repository/compare?from=tag&to=default_branch`; top 20 commits; `commits_ahead = comparison.commits.length`; no tag or no commits → None), `src/main/services/untagPolling.ts` (5 min interval, batch 3, auto-exclude tagless projects, dedupe by projectId, clearExclusions).

**Interfaces:**
- Produces: `async fn get_project(&self, id) -> Option<GitLabProject>`; `search_projects(query)` (params `search, search_namespaces=true, membership=true, per_page=50, order_by=last_activity_at`); `get_groups()`, `group_projects(group_id)` (params `per_page=100, include_subgroups=true`); `project_members(project_id)`; `async fn releases_with_deployments(&self, project_id, limit, page) -> Vec<Release>`; `pub fn release_id(project_id: i64, tag: &str) -> i64` (the JS hash port — test pins known values, e.g. compute expected via the TS formula in the test comment); `async fn deployments_for_tag(&self, project_id, tag) -> Vec<Deployment>`; `async fn untag_info(&self, project_id) -> Option<UntagProject>`.

- [ ] **Step 1: Failing tests**: release fixture (with `_links.self`) maps with hashed id (assert against precomputed literal); deployment filter drops `deployable.tag == false` and non-matching refs; untag: project without tags → None; compare with empty commits → None; happy path fills top-20-capped commits and `last_tag_date`.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): releases with deployments, project lookups, untag info`

---

### Task 10: Polling engine + tray status + events

**Files:**
- Create: `src/polling.rs`, `src/notifications.rs`, `tests/polling.rs`

**Reference:** `src/main/services/polling.ts` (whole file — this task is its faithful port), `src/main/services/notifications.ts:44-241` (notify functions, check* diff rules, dedupe sets, clean cache 1000→500).

**Interfaces:**
- Produces: `TrayStatus { Red, Orange, Green, Gray }`; `RadarSnapshot { merge_requests: Vec<MergeRequest>, pipelines: Vec<Pipeline>, releases: Vec<Release>, last_updated: jiff::Zoned, status: TrayStatus, error: Option<String> }`; `RadarEvent { MrAssigned(MergeRequest), MrApproved { mr: MergeRequest, approver: MergeRequestAuthor }, PipelineStarted(Pipeline), PipelineFailed(Pipeline), PipelineSuccess(Pipeline) }`; `PollingEngine::new(accounts: Arc<AccountsStore>, config: Arc<ConfigStore>, notify: NotifyState)`; `async fn refresh_once(&self) -> RadarSnapshot` — orchestrates per active account exactly as TS `refresh()`: MRs + project fill + mention batches (size 5, only `user_notes_count > 0`) + approvals + optional unassigned/commented with dedup + active pipelines (watched, ≤7 d) + failed (maxAge) + dedup + jobs + releases (limit 5 PO / 3 developer) ; first success only seeds (no events); subsequent polls diff → `Vec<RadarEvent>`; `fn calculate_status(mrs, pipelines, dismissed_mrs, dismissed_pipelines) -> TrayStatus` (red: any visible failed; orange: any visible **running** — not pending, TS line ~290; green: visible reviewer-role MR or any visible MR/pipeline; else gray); `fn recalculate_status(&self)` for dismiss changes; `pub struct NotifyState { mr_keys: HashSet<String>, pipeline_keys: ..., approval_keys: ... }` with keys `mr-assigned-{id}`, `pipeline-{kind}-{id}`, `mr-approved-{mr}-{approver}` and `clean()` (sizes > 1000 → drop oldest 500).
- Production entry: `pub fn spawn(dir: PathBuf) -> PollingHandle` — owns a tokio `Runtime` on a std thread, interval `refresh_interval_ms`, publishes `ArcSwap<RadarSnapshot>`, `fn snapshot(&self) -> Arc<RadarSnapshot>`, `fn events(&self) -> &Receiver<Vec<RadarEvent>>`, `fn refresh_now(&self)`, `fn restart_interval(&self)`, `fn untag_snapshot(&self) -> Arc<UntagSnapshot>`, `fn clear_untag_exclusions(&self)`. The same thread also runs the untag cadence: every 5 minutes (constant `UNTAG_POLL_INTERVAL`), watched minus excluded projects in batches of 3, tagless projects auto-appended to `untag_excluded_project_ids` (port of `untagPolling.ts`).

- [ ] **Step 1: Failing tests** (`tests/polling.rs`, wiremock-backed fake accounts dir in tempdir): (a) first refresh emits zero events, second refresh with a new assigned MR emits exactly one `MrAssigned`; (b) MR disappearing does not emit; (c) pipeline running→failed emits `PipelineFailed` once (dedupe key blocks the second); (d) `calculate_status`: failed visible → Red; dismissed failed → not Red (falls through); running → Orange (pending alone is NOT orange); reviewer MR → Green; any visible MR/pipeline (incl. pending-only) → Green (TS `polling.ts:310-313` fallback); empty → Gray; (e) releases limit switches 3↔5 with view mode.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement** (engine methods re-use the Task 5–9 APIs; per-account errors are logged and skipped like the TS try/catch; on top-level error: keep old data, set `error`, status Gray). **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): polling engine with diff events, tray status, notification dedupe`

---

### Task 11: Legacy migration

**Files:**
- Create: `src/migrate.rs`, `tests/migrate.rs`, `tests/fixtures/legacy-config.json`, `tests/fixtures/legacy-accounts.json`

**Reference:** `src/main/store/migrateUserData.ts` + electron-store file layout; real files live in `~/Library/Application Support/gitlabradar/` (`config.json` root = AppConfig JSON possibly with `__internal__` key; `accounts.json` root = `{"accounts": [...]}`).

**Interfaces:**
- Produces: `pub fn migrate_if_needed(dir: &Path) -> CoreResult<MigrationReport>` where `MigrationReport { imported_accounts: usize, config_fields: usize, tokens_required: Vec<String> /* account names */, skipped: bool }`. Behavior: if `config.json` already contains sentinel key `"__rustMigrated": true` → `skipped`; else read legacy files (tolerate missing accounts file), merge over `AppConfig::default()` (unknown keys ignored), write merged config + accounts, append sentinel, never touch tokens (Keychain owned by Electron).

- [ ] **Step 1: Failing test**: fixtures copied into tempdir → report counts; second call → `skipped`; malformed legacy JSON → defaults kept, `Ok` report with zero fields (never panic, never block startup).
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): electron-store migration with sentinel and malformed-file tolerance`

---

### Task 12: Update check

**Files:**
- Create: `src/update.rs`, `tests/update.rs`

**Reference:** `src/main/services/updateCheck.ts` (whole file), `src/main/services/updateChecker.ts` (trigger points: on popup open + every 6 h; GitHub `repos/Tourniercy/GitLabRadar/releases/latest`).

**Interfaces:**
- Produces: `pub fn is_newer_version(latest: &str, current: &str) -> bool` (strip `v`, numeric dot-compare, missing parts = 0); `pub async fn check_for_update(current: &str, fetch: impl AsyncFnOnce() -> Option<GitHubRelease>) -> Option<UpdateInfo>` (never errors: catch-all → None); `UpdateInfo { version, url }` (camelCase serde). Keep the injected-fetch shape so tests don't hit GitHub.

- [ ] **Step 1: Failing tests**: `1.2.10 > 1.2.9`, `v0.3.0 > 0.2.9`, equal → false, older → false; `check_for_update` with fetch returning older tag / error / missing tag → None each.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): release-based update check`

---

### Task 13: GPUI application entry + single instance

**Files:**
- Create: `crates/gitlabradar/Cargo.toml` (deps filled), `src/main.rs`, `src/state.rs`, `tests/state.rs` (UI crate tests use gpui-kit headless test harness)

**Reference:** `src/main.ts` (app lifecycle), `src/main/tray.ts:41-230` (window names, show/hide semantics), gpui-kit `examples/ai_recipes` (application bootstrap pattern), gpui docs `Application::new().run(...)`.

**Interfaces:**
- Produces: `fn main()` — acquire single-instance lock: a Unix domain socket at `~/Library/Application Support/gitlabradar/radar.sock`; first instance binds and listens (one "ping" byte → toggle popup, Task 15); a second instance connects, pings, exits 0, `migrate_if_needed`, build `AppContext { config: Arc<ConfigStore>, accounts: Arc<AccountsStore>, polling: PollingHandle }`, then `gpui_kit::application().run(|cx| { gpui_kit::init(cx); ... })` with the gpui-kit theme applied from `config.theme` (`system` tracks macOS appearance; live re-apply when preferences change it, Task 21); `src/state.rs`: `RadarModel` (gpui `Entity`) wrapping `Arc<RadarSnapshot>` + `UntagSnapshot` + `update_info: Option<UpdateInfo>`, with `fn subscriber(cx)` task pumping `polling.events()` receiver and `cx.notify()`; expose `RadarModel::snapshot()`.
- Note: `UntagSnapshot { untag_projects, excluded_count, last_updated }` — polled on its own 5-minute timer inside the same polling thread (port of `untagPolling.ts` schedule; the fetch logic is Task 9's `untag_info`).

- [ ] **Step 1: Failing test** (headless): `RadarModel` updates when a synthetic event arrives through the channel (use the gpui-kit test application harness; assert model's snapshot pointer changed and `cx.notified` observed).
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement** entry + state bridge. **Step 4: Run** — PASS; `cargo run -p gitlabradar` opens nothing yet but exits cleanly with `--smoke` flag (add `--smoke` that inits and quits after 1 s — the tray/window tasks rely on it).
- [ ] **Step 5: Commit** — `feat(app): gpui application entry, single-instance lock, state bridge`

---

### Task 14: Tray status item

**Files:**
- Create: `src/tray.rs`, `assets/icons/tray-{red,orange,green,gray}{,@2x}.png`
- Modify: `src/main.rs`

**Reference:** `src/main/tray.ts:100-260` (click → show menubar window; right-click → menu: Refresh data, Preferences, Quit; icon update from status), gpui-kit `website/docs/multi-window.md` (status-item/overlay guidance), `tray-host-gpui` README (`Tray::new(cx, TrayOptions...)`, `set_menu`, left-click Action).

**Interfaces:**
- Produces: `TrayController { new(cx: &mut App, open_popup: impl Fn(&mut App), open_prefs: ..., refresh: ..., quit: ...) -> Self, set_status(&self, cx, TrayStatus) }`; menu items: `Refresh`, `Preferences…`, separator, `Check for updates…` (Task 22 wires the badge), separator, `Quit GitLabRadar` — matching TS menu (TS has Refresh/Preferences/Quit; update entry appears in menu when available).
- Icons: generated in Task 26's pipeline; for this task, placeholder 16/32 px circles with the four status colors committed to `assets/icons/` (script comes later; the PNGs here are real files, not placeholders).

- [ ] **Step 1: Implement** tray wiring per `tray-host-gpui` README (left click → `open_popup` action; menu built via `tray_menu`).
- [ ] **Step 2: Verify** — `cargo run -p gitlabradar -- --smoke-tray` (temporary flag, removed in Task 26): status item appears with gray icon, menu opens, Quit works. This is a manual on-macOS check; record result in the task notes. Headless test asserts only `TrayController::set_status` swaps the current icon id (no NSStatusItem in CI).
- [ ] **Step 3: Commit** — `feat(app): tray status item with color icons and native menu`

---

### Task 15: Popup window shell

**Files:**
- Create: `src/windows/menubar.rs`
- Modify: `src/main.rs`, `src/tray.rs`

**Reference:** `src/main/tray.ts:124-230` (position under status item, blur → hide, resize → persist, reopen), `src/renderer/windows/menubar/MenubarApp.tsx` (window layout: header with account avatar/status, tab strip, scroll body), gpui-kit `WindowOptions` / overlay window examples.

**Interfaces:**
- Produces: `MenubarWindow` — borderless popup window (`WindowKind::PopUp`), rounded, positioned under the status item (frame via `objc2_app_kit::NSStatusBarButton` through the tray handle; fallback: `NSScreen` main-screen top-right), width/height persisted to config keys `menubarWindowWidth`/`menubarWindowHeight` (new config fields, defaults 420×560), hidden on blur (window kept alive), `Esc` hides, `MenubarWindow::toggle(cx)`, `show(cx)` with re-anchor; the UDS ping listener (Task 13) calls `toggle` on receipt.
- Config addition (Task 3 struct): `menubar_window_width: f64`, `menubar_window_height: f64` with serde defaults — add in this task to `AppConfig` + a round-trip test line.

- [ ] **Step 1: Implement** window shell with header + empty tab strip + empty body; blur-hide via `on window should close`/blur observation per gpui overlay examples.
- [ ] **Step 2: Verify on macOS** — `cargo run`: tray click opens anchored panel under the icon; click elsewhere hides it; resize → relaunch keeps size. Record observations.
- [ ] **Step 3: Headless test** — window kind/bounds set from config on construction; blur handler registered (assert via test harness hooks).
- [ ] **Step 4: Commit** — `feat(app): anchored, resizable, blur-hiding popup window`

---

### Task 16: Data shell — tabs, refresh, mode switch

**Files:**
- Create: `src/windows/menubar/tabs.rs` (tab strip + shared list scaffolding)
- Modify: `src/windows/menubar.rs`, `src/state.rs`

**Reference:** `src/renderer/windows/menubar/MenubarApp.tsx` + `DataProvider.tsx` (tab state, data plumbing, refresh button, error banner, last-updated label, hidden-count summary), `src/renderer/shared/*` (SectionHeader, EmptyState, ItemCard, Avatar components — port as gpui-kit equivalents).

**Interfaces:**
- Produces: `TabKind { MergeRequests, Pipelines, Releases, Untag }`; tab strip with counts (MRs total, pipelines visible, releases, untag); refresh gesture (button + `Cmd+R` action → `polling.refresh_now()`); error banner when `snapshot.error` present; "Updated x ago" footer; shared `Section { header, count, children }` and `row_card()` scaffold used by all tabs; `view_mode` switch behavior (PO mode replaces tabs — Task 20).
- Shared formatters in `src/windows/menubar/fmt.rs`: `age(created_at) -> String` and `full_datetime(ts) -> String`, ported from `src/renderer/utils/format.ts` (read it; it has tests — port those test cases too into `fmt.rs` unit tests).

- [ ] **Step 1: Port `format.ts`** into `fmt.rs` with its tests (keep exact strings).
- [ ] **Step 2: Failing UI test** (headless): rendering with a canned snapshot shows four tabs with counts from the snapshot; error banner appears when `error` is Some.
- [ ] **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(app): menubar tab shell with counts, refresh, formatters`

---

### Task 17: Merge Requests tab

**Files:**
- Create: `src/windows/menubar/mrs.rs`
- Modify: `src/windows/menubar.rs` (mount tab)

**Reference:** `src/renderer/features/merge-requests/MergeRequestsTab.tsx` (562 l. — section order and visibility rules), `MergeRequestRow.tsx` (row layout), `ApprovalBadge.tsx`; dismiss handlers via IPC in `src/main/ipc/handlers.ts:239-274` (config lists + `recalculateStatus`).

**Interfaces:**
- Produces: MR tab rendering sections in TS order: To review (role Reviewer), Assigned (Assignee), Created by me (Author), No reviewer (role Unassigned, only when `show_unassigned_mrs`), Commented (role Commented, only when `show_commented_mrs`); each section collapses when empty (TS behavior — verify against `MergeRequestsTab.tsx` and match); row: author avatar (`img()` async, rounded), `project_path !iid`, title (draft → "Draft: " prefix + badge), branches `source → target`, conflicts badge, approvals `approved/required` badge (green when satisfied), assignee/reviewer avatar stacks (≤3 + count), age via `fmt::age`; per-row dismiss (×) → appends id to `dismissed_mrs` config, row disappears, tray recalculates; footer "N hidden — Show all" when dismissed non-empty → clears the list.
- Produces commands on `RadarModel`: `dismiss_mr(id)`, `restore_mrs()` (thin config updates + tray via `polling.recalculate_status()`); row actions from `MergeRequestsTab.tsx`: "Assign me" on Unassigned-role rows → `assign_merge_request(project_id, iid, [current_user_id])`, "Add me as reviewer" where the TSX offers it → `add_reviewer_to_merge_request` (current user id comes from the account's `GitLabClient.current_user_id`, exposed through `RadarModel` per account).

- [ ] **Step 1: Failing UI test** with canned snapshot (2 reviewer MRs, 1 assignee, 1 draft w/ conflicts, dismissed set non-empty): sections render in order, draft shows badge, dismissed MR absent + footer shows count; `dismiss_mr` moves id into config and updates tray status input.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(app): merge requests tab with sections, badges, dismiss`

---

### Task 18: Pipelines tab

**Files:**
- Create: `src/windows/menubar/pipelines.rs`
- Modify: `src/windows/menubar.rs`

**Reference:** `src/renderer/features/pipelines/PipelinesTab.tsx`, `PipelineRow.tsx` (stage/job chips), dismiss via `handlers.ts:143-160`.

**Interfaces:**
- Produces: two sections — Running/Pending (sorted per TS: verify `PipelinesTab.tsx` sort — newest first) and Failed (within maxAge); row: project path, branch with git glyph, status chip (color per status map in `PipelineRow.tsx` — transcribe the color map), source badge (push/web/schedule…), trigger avatar, duration, expandable jobs grouped by `stage` in stage order with per-job status dots (expanded state per pipeline id, default expanded for failed — verify in TSX); dismiss per row → `dismissed_pipelines` + tray recalc; restore footer same as MR tab.

- [ ] **Step 1: Failing UI test**: canned snapshot (1 running w/ 3 jobs over 2 stages, 1 failed, 1 dismissed) → sections, chips, job grouping, dismissed absent, restore clears.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(app): pipelines tab with stages/jobs, status chips, dismiss`

---

### Task 19: Releases + Untag tabs

**Files:**
- Create: `src/windows/menubar/releases.rs`, `src/windows/menubar/untag.rs`
- Modify: `src/windows/menubar.rs`

**Reference:** `src/renderer/features/releases/ReleasesTab.tsx`, `POReleaseRow.tsx` (row layout), `src/renderer/features/untag/UntagTab.tsx` (+ `UntagProjectRow.tsx`), `handlers.ts:257-274` (release dismiss, PO pagination), `:333-348` (untag get/refresh/clear exclusions).

**Interfaces:**
- Produces: Releases tab — grouped by project, rows: tag + name, released age, deployment chips per environment (status colors from `POReleaseRow.tsx`), web link open (`open::external` via `open` helper — add `open` crate or `objc2` `NSWorkspace`; pick `open = "5"`); dismiss per release + restore footer. Untag tab — project rows: name/path, `lastTagName`, `commitsAhead` count badge, last commit date, expandable top-20 commit list (short id, title, author, date); header shows "N excluded" + "Clear exclusions" action (calls core `clear_untag_exclusions` = set `untag_excluded_project_ids: []` + trigger untag refresh); excluded projects are hidden from the list but counted.

- [ ] **Step 1: Failing UI test**: releases grouped with deployment chips; untag row expands commits; clear-exclusions empties count and refreshes list; release dismiss works.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(app): releases and untag tabs with deployments and exclusions`

---

### Task 20: Product Owner mode

**Files:**
- Create: `src/windows/menubar/po.rs`
- Modify: `src/windows/menubar.rs` (mode switch), `src/state.rs`

**Reference:** `src/renderer/features/releases/POView.tsx` (284 l.) — the whole behavior spec lives there; `handlers.ts:275-293` (`GITLAB_GET_PO_RELEASES` pagination: per project `page`/`perPage`).

**Interfaces:**
- Produces: when `view_mode == ProductOwner` the window renders PO view instead of tabs: releases grouped by project, project filter (dropdown of watched projects + "All"), full date/time strings (`fmt::full_datetime`), Markdown descriptions via gpui-kit `Markdown` (expand "Show more/Less" per release), "Load more" per project → core command `po_releases(account_id, project_id, page, per_page)` appending to a PO-local cache in `RadarModel`; releases limit 5 (matches Task 10).
- Core addition: `GitLabClient::po_releases(project_id, page, per_page)` — reuses `releases_with_deployments`; add a small `PoCache { per project: Vec<Release>, page, exhausted: bool }` to `RadarModel`.

- [ ] **Step 1: Failing UI test**: with PO mode config, tabs hidden, groups render, filter narrows to one project, Load more appends the second fixture page and disables when exhausted.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(app): product owner mode with markdown, filter, pagination`

---

### Task 21: Preferences — General + Accounts + Projects

**Files:**
- Create: `src/windows/prefs.rs`, `src/windows/prefs/general.rs`, `src/windows/prefs/accounts.rs`, `src/windows/prefs/projects.rs`
- Modify: `src/main.rs` (open from tray/menu), `src/state.rs` (command plumbing)

**Reference:** `src/renderer/features/preferences/GeneralPage.tsx` (347 l.), `AccountsPage.tsx`, `ProjectsPage.tsx`; IPC `handlers.ts:30-125` (accounts add/update/remove with token, config get/set) and `:294-348` (search/groups), `:388-400` (test notification, version, update info).

**Interfaces:**
- Produces: separate `WindowKind::Normal` window, sidebar with three pages (gpui-kit `Sidebar`), port of each TSX page's controls and copy:
  - General: view mode radio (Developer/Product Owner), refresh interval select (30 s/1/2/5/10 min — exact TS options), failed-pipeline age select (6/12/24/72 h, 0 = no limit), Launch at login switch, theme select (System/Light/Dark), notifications master + 6 toggles, "Send a test notification" button, "Check for updates" button + update notice line, app version label.
  - Accounts: list (avatar, name, instance, active switch), add form (name, instance URL, token) → core `accounts.add` which calls `validate_token` first and Keychains the token; error state on invalid token; remove button; for migrated accounts without a token show "Token required — edit to re-enter" and the edit form stores it (fulfils the spec's token re-entry).
  - Projects: per active account — search input (debounced 300 ms) over `search_projects`, optional group browse (`get_groups` → `group_projects`), watched list with remove; untag exclusions sub-list with per-project remove + "Clear all".
- Every control writes through `config.update` immediately (TS parity) and interval changes call `polling.restart_interval()`.

- [ ] **Step 1: Failing UI tests**: General toggles persist to config store (tempdir); Accounts add with mock `/user` 401 shows inline error and no account added; 200 adds account + writes token path (Keychain call stubbed behind a `TokenStore` trait — production impl wraps security-framework; test impl uses a map); Projects search hits wiremock and adds to watched.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement** (introduce `pub trait TokenStore` in core `store/keychain.rs`; `AccountsStore` becomes generic or boxed over it — keep production constructor `AccountsStore::with_keychain(dir)`). **Step 4: Run** — PASS.
- [ ] **Step 5: On-macOS verification**: open prefs from tray, flip every General control, add a real account, watch polling pick it up. Record.
- [ ] **Step 6: Commit** — `feat(app): preferences window with general, accounts, projects pages`

---

### Task 22: Notifications + auto-launch + update surfacing

**Files:**
- Create: `src/notify.rs`, `src/autolaunch.rs`
- Modify: `src/state.rs` (consume `RadarEvent`s), `src/main.rs`, prefs General (test button, update check button)

**Reference:** `src/main/services/notifications.ts` (copy: titles/bodies exactly — "New MR assigned", "You have been mentioned", "Pipeline started/failed/succeeded", "MR approved: {approver} approved: {title}"; click → `shell.openExternal(webUrl)`), `src/main/services/autolaunch.ts` (login item semantics: `openAsHidden`), `src/main/services/updateChecker.ts` (6 h timer + on popup open).

**Interfaces:**
- Produces: `notify::dispatch(event: &RadarEvent, cfg: &NotificationConfig)` — gated by master + per-type flags; `mac_notification_sys::notify(title, body, ...) ` with default click-to-open (mac-notification-sys supports buttons/default action — if click-through URL is not supported by the crate, open the URL on notification activation via its `delivery`/`activate` API; if the crate cannot do it, fall back to opening on send-time is NOT acceptable — instead document the limitation in the task and keep activation a stretch, do not fake it); `send_test_notification()`; `autolaunch::{set_enabled(bool), is_enabled()} -> bool` via `auto-launch` crate (app name GitLabRadar, `--hidden` arg no-op since tray-only anyway); update loop in `state.rs`: check on popup open + every 6 h, store `Option<UpdateInfo>` in `RadarModel`, tray menu "Update available: vX" item opening the release URL.

- [ ] **Step 1: Unit-test gating logic** (pure function mapping event+config → Option<(&str title, &str body)>): all 6 flags on/off combos; master off → None for everything.
- [ ] **Step 2: Implement** dispatch + autolaunch + update loop.
- [ ] **Step 3: On-macOS verification**: trigger a test notification; toggle launch-at-login and observe System Settings > Login Items; fake an update by lowering app version via env override (`GITLABRADAR_VERSION_OVERRIDE`, test-only). Record.
- [ ] **Step 4: Commit** — `feat(app): native notifications, auto-launch, update surfacing`

---

### Task 23: Icon pipeline + app bundle + DMG + install.sh

**Files:**
- Create: `scripts/bundle-macos.sh`, `scripts/generate-icons-rs.mjs` (port of `scripts/generate-icons.mjs` output needs: tray 4 colors × 1x/2x + `app.icns`), `Info.plist` template, `docs/superpowers/plans/parity-checklist-rust.md`
- Modify: `install.sh`, `assets/icons/` (replace Task 14 placeholders with pipeline output)

**Reference:** `scripts/generate-icons.mjs`, `forge.config.ts` (packagerConfig icons, dmg settings), `install.sh` (detect/stop/replace/relaunch + `xattr -cr`), `docs/superpowers/plans/parity-checklist.md` (acceptance-doc pattern — adapt sections to the Rust app: tray colors, each tab, PO mode, prefs pages, notifications, migration, update).

**Interfaces:**
- Produces: `scripts/bundle-macos.sh` — `cargo build --release`, assemble `GitLabRadar.app` (`Contents/MacOS/gitlabradar`, `Info.plist` with `CFBundleIdentifier=com.tourniercy.gitlabradar`, `LSUIElement`, `CFBundleIconFile=app.icns`, `NSAppleEventsUsageDescription` not needed), code-sign ad-hoc (`codesign --force --deep -s -`) since macOS notification delivery expects signing (the TS file `notifications.ts:1-24` documents the Electron 43 UNNotification signing requirement — same applies here; the parity checklist includes a notification-delivery check), `create-dmg` (or `hdiutil` fallback) → `dist/GitLabRadar-<ver>.dmg`. `install.sh` updated: same UX, new artifact name/URL, `xattr -cr` retained. Parity checklist written with unticked boxes; agents never tick them (carry over the ownership warning from the old checklist verbatim in spirit).

- [ ] **Step 1: Port icon generation** (node script reading the same source SVG/emoji as `generate-icons.mjs`; diff the four tray PNGs against Task 14 placeholders — replace).
- [ ] **Step 2: Bundle script**; verify `.app` launches from `dist/`, tray appears, no Dock icon.
- [ ] **Step 3: DMG + install.sh dry-run** (`install.sh` against a local file URL). Record outputs.
- [ ] **Step 4: Write parity checklist** (every line needs macOS + packaged app; ownership note).
- [ ] **Step 5: Commit** — `feat(build): macOS bundle, DMG, install.sh, icon pipeline, parity checklist`

---

### Task 24: Full-suite gate + cleanup

**Files:**
- Modify: any file with leftover TODOs/dead code found by the gate; remove `--smoke*` debug flags added in Tasks 13–14

**Interfaces:** none new.

- [ ] **Step 1: Run the whole gate**: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` — all green.
- [ ] **Step 2: Budgets check**: `scripts/bundle-macos.sh` then measure — binary size (`ls -l dist/GitLabRadar.app/Contents/MacOS/`), RSS idle after 5 min (`ps -o rss=` on the pid), cold start (`time` from open to first tray icon — approximate via log timestamps). Targets from spec: < 30 MB binary, < 100 MB RSS, < 200 ms start. Record numbers in the parity checklist preamble; misses are reported, not silently accepted.
- [ ] **Step 3: Dead-code sweep**: no `TODO`, no `#[allow(dead_code)]` without a naming comment, no debug flags, no console-style logging noise in release path (swap `println!` debug traces from TS ports for `log`/`env_logger` at `info`/`warn`).
- [ ] **Step 4: Commit** — `chore: full-suite gate, budgets, dead-code sweep`

---

## Out of scope (from spec §13)

Windows/Linux packaging, `gpui-shell`, code signing/notarization (beyond ad-hoc), any feature absent from v0.2.9.

## Execution notes

- Tasks 2–12 (core) are strictly sequential in dependencies but each is self-contained; Tasks 13–15 sequential; 16–20 sequential (each mounts into the shell); 21–23 mostly independent after 15.
- Every task names its TS reference; when the TS and this plan disagree, **the TS on `main` wins** — port it, note the divergence in the task report.
- Human verification steps (tray rendering, notifications, DMG install) are marked "on-macOS verification"; executors must run them and record results — only Cyril ticks the parity checklist.
