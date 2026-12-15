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

