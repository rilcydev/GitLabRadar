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

