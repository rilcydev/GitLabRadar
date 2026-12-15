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

