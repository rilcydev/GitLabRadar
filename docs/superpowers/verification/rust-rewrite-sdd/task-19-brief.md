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

