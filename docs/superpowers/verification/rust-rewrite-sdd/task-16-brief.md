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

