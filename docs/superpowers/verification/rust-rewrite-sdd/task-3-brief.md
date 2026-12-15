### Task 3: Config store

**Files:**
- Create: `crates/gitlabradar-core/src/store/mod.rs`, `src/store/config.rs`, `tests/config_store.rs`

**Reference:** `src/shared/types/config.ts` (whole file — `DEFAULT_CONFIG` is the contract), `src/main/store/config.ts` (get/set surface), `src/main/store/keychain.ts` (dir conventions).

**Interfaces:**
- Produces: `NotificationConfig`, `Theme` (`System|Light|Dark`), `ViewMode` (`Developer|ProductOwner`), `AppConfig` (all 16 fields of the TS interface, camelCase, `Default` = `DEFAULT_CONFIG`), `ConfigStore` with `load(dir: &Path) -> CoreResult<Self>` (missing file → defaults; unreadable → defaults + log), `get(&self) -> &AppConfig`, `update(&self, f: impl FnOnce(&mut AppConfig))` (persists atomically: write tmp + rename), `path()`.

- [ ] **Step 1: Failing test** — write an `AppConfig` JSON fragment to a tempdir as `config.json` (`{"refreshInterval": 30000, "theme": "dark"}`), assert load → defaults for absent keys + given values present; then `update` sets `refresh_interval_ms = 45000` and the file on disk round-trips with camelCase keys.
- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement** (serde defaults on every field so partial files parse; atomic write via `tempfile` sibling + `std::fs::rename`).
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): config store with electron-store compatible JSON`

---

