# Task 2 Report: Domain and wire models

**Status:** DONE
**Commit:** `25ca018` `feat(core): domain and wire models transcribed from TS types` (parent `13016d5`, branch `rust`)

## What was implemented

- `crates/gitlabradar-core/src/models/mod.rs` (367 lines) — domain types from `src/shared/types/*.ts`, `#[serde(rename_all = "camelCase")]`: `MergeRequestAuthor`, `UserRole` (6 variants), `MergeRequestState`, `MergeRequest` (25 fields), `PipelineStatus` (11), `PipelineCommit`, `PipelineUser`, `Pipeline` (19), `JobStatus` (8), `PipelineJob`, `Release`, `DeploymentStatus`, `Deployment`, `DeploymentTriggeredBy`, `UntagCommit`, `UntagProject`, `WatchedProject`, `GitLabAccount`, `GitLabAccountInput`, `GitLabUser`, `NotificationConfig`, `Theme`, `ViewMode`, `AppConfig`, `UpdateInfo`.
- `crates/gitlabradar-core/src/models/wire.rs` (289 lines) — GitLab wire types, `#[serde(rename_all = "snake_case", default)]` + derived `Default` everywhere: `GitLabMergeRequestResponse`, `GitLabPipelineResponse`, `GitLabPipelineDetailResponse`, `GitLabJobResponse`, `GitLabReleaseLinks`, `GitLabReleaseResponse`, `GitLabDeploymentEnvironment`, `GitLabDeploymentDeployable`, `GitLabDeploymentResponse`, `GitLabEventNote`, `GitLabEvent` (+ `note { noteable_type, noteable_iid }`), `GitLabApprovalApprover`, `GitLabApprovalsResponse`, `GitLabProjectNamespace`, `GitLabProject`, `GitLabGroup`, `GitLabTagCommit`, `GitLabTagRelease`, `GitLabTagResponse`, `GitLabCompareCommit`, `GitLabCompareHead`, `GitLabCompareResponse`, `MrRef` (camelCase, TS-facing).
- `crates/gitlabradar-core/tests/models.rs` (32 lines) — the two brief tests verbatim.
- `src/lib.rs`: added `pub mod models;`. `Cargo.toml`: added `serde = { workspace = true }` (workspace dep already has `derive`). `Cargo.lock`: +1 line from that dep.

## TDD evidence

**RED** — after writing only `tests/models.rs`:

```
$ cargo test -p gitlabradar-core
error[E0432]: unresolved import `gitlabradar_core::models`
  --> crates/gitlabradar-core/tests/models.rs:17:27
   |     use gitlabradar_core::models::*;
   |                           ^^^^^^ could not find `models` in `gitlabradar_core`
error: could not compile `gitlabradar-core` (test "models") due to 1 previous error
```

(A second run also flagged `could not find wire in models` before `pub mod wire;` was declared.)

**GREEN** — after implementing `models/mod.rs`, `models/wire.rs`, `pub mod wire;`:

```
$ cargo test -p gitlabradar-core
running 2 tests
test mr_wire_ignores_unknown_fields ... ok
test domain_mr_serializes_camel_case ... ok
test result: ok. 2 passed; 0 failed; 0 ignored
```

**Gates** (post-fmt, all clean):
- `cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile` (0 warnings)
- `cargo fmt --all -- --check` → clean
- `cargo test -p gitlabradar-core` → 2 passed (re-run after fmt)

## Transcription decisions

- **String-literal TS fields kept literal:** domain types whose TS fields are already snake_case (`avatar_url` in `MergeRequestAuthor`/`PipelineUser`/release author, all `PipelineCommit`/`GitLabUser` fields) use `rename_all = "snake_case"` — the domain test fixture feeds `"avatar_url"`, confirming camelCase must not apply to it. Brief's `MergeRequestAuthor { id, username, name, avatar_url }` honored exactly.
- **Acronym TS keys need explicit renames** (serde camelCase would emit `newMrAssigned`/`showUnassignedMrs`/`dismissedMrs`): `newMRAssigned`, `showUnassignedMRs`, `showCommentedMRs`, `dismissedMRs` got `#[serde(rename = …)]`.
- **Keywords:** `ref` → `pub r#ref` + explicit serde rename (Pipeline, Pipeline, deployable); `_links` → `links` field; `self` → `self_url` field (`r#self` is illegal in Rust).
- **TS unions → enums:** beyond the brief's PipelineStatus/JobStatus, transcribed `state: 'opened'|'closed'|'merged'` → `MergeRequestState`, deployment status → `DeploymentStatus`, `theme` → `Theme`, `viewMode` → `ViewMode` (camelCase rename so `ProductOwner` serializes as `"productOwner"`). All snake_case otherwise (`waiting_for_resource` round-trips).
- **`Option<T>` exactly where TS has `?`; `| null` also → `Option`** (`parent_id`, tag `release`, compare `commit`). `diffs: unknown[]` → `Vec<serde_json::Value>`. `duration` → `Option<f64>` (gitlab.ts passes GitLab's fractional seconds through untouched). `UntagCommit.id` and `GitLabAccount.id` stay `String` (SHA / uuid); all numeric ids `i64`.
- **Defaults per brief:** `Release.id` `#[serde(default)]` (0 until Task 9 hash port); `MergeRequest` `user_mentioned_in_notes`/`approved_by`/`approvals_required` `#[serde(default)]` (TS defaults false/[]/0). `Deployment.web_url` is a plain field, documented as always empty.
- **`GitLabPipelineDetailResponse`** (TS `extends`) written as a flat struct with non-optional `user`, exactly per TS.
- **Included every interface in the reference files**, not only the Produces list (assignment: "transcribe every interface 1:1"), e.g. `PipelineCommit`, `PipelineUser`, `AppConfig`, `GitLabAccountInput`, `GitLabUser`, `MrRef`. `DEFAULT_CONFIG` is a value, not an interface — not transcribed.
- Derives: `Debug, Clone, PartialEq, Default, Serialize, Deserialize` on structs; `Copy, Eq` additionally on unit-only enums. `#[default]` variants on all wire-reachable enums so container-level `#[serde(default)]` works; unknown fields ignored (test 1 asserts).

## Self-review

- Verified field-by-field against every TS interface (MR 25/25, wire MR 18/18, Pipeline 19/19, UntagProject 11/11, AppConfig 14/14, all others counted above); variant counts of all enums re-checked (11/8/6/5/3/3/2).
- Commit flow: first `commit.draft()` missed the fmt-reflowed test file and `Cargo.lock` (unrecorded/formatter units); amended `25ca018` to include both. Working tree clean afterwards.

## Concerns (non-blocking)

- `GitLabReleaseLinks.self_url` / `Pipeline.r#ref` field names differ from the JSON keys (`self`, `ref`) by Rust-keyword necessity — later tasks should use those accessor names.
- `Release.author` reuses `MergeRequestAuthor` where TS declares an identical anonymous inline shape — structurally 1:1.
- Enum `#[default]` variants (`Assignee`, `Opened`, …) are arbitrary fallbacks that only surface on malformed wire payloads.
