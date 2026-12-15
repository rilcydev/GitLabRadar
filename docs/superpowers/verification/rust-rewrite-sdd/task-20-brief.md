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

