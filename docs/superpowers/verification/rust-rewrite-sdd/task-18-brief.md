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

