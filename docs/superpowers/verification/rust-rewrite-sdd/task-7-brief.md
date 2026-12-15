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

