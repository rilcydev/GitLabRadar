### Task 11: Legacy migration

**Files:**
- Create: `src/migrate.rs`, `tests/migrate.rs`, `tests/fixtures/legacy-config.json`, `tests/fixtures/legacy-accounts.json`

**Reference:** `src/main/store/migrateUserData.ts` + electron-store file layout; real files live in `~/Library/Application Support/gitlabradar/` (`config.json` root = AppConfig JSON possibly with `__internal__` key; `accounts.json` root = `{"accounts": [...]}`).

**Interfaces:**
- Produces: `pub fn migrate_if_needed(dir: &Path) -> CoreResult<MigrationReport>` where `MigrationReport { imported_accounts: usize, config_fields: usize, tokens_required: Vec<String> /* account names */, skipped: bool }`. Behavior: if `config.json` already contains sentinel key `"__rustMigrated": true` → `skipped`; else read legacy files (tolerate missing accounts file), merge over `AppConfig::default()` (unknown keys ignored), write merged config + accounts, append sentinel, never touch tokens (Keychain owned by Electron).

- [ ] **Step 1: Failing test**: fixtures copied into tempdir → report counts; second call → `skipped`; malformed legacy JSON → defaults kept, `Ok` report with zero fields (never panic, never block startup).
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): electron-store migration with sentinel and malformed-file tolerance`

---

