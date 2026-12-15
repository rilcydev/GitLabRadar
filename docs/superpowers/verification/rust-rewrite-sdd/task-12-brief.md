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

