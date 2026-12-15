# Task 11 Report: Legacy migration (`migrate_if_needed`)

**Status:** DONE — commit `8862bfb83b` on `rust` (parent `dc3310e`)
**Scope:** crates/gitlabradar-core: `src/migrate.rs` (new), `src/lib.rs` (`pub mod migrate;`), `src/store/mod.rs` + `src/store/accounts.rs` (visibility widening only), `tests/migrate.rs`, `tests/fixtures/legacy-{config,accounts}.json`

## Ruling applied

The sentinel is a sibling marker **file** `.rust-migrated` in the store dir — never a key inside `config.json` (the brief's `"__rustMigrated": true` key idea is dropped: it would pollute the AppConfig schema and be silently dropped by the next `ConfigStore` write). `migrate_if_needed(dir)` skips iff `dir.join(".rust-migrated")` exists; the marker is touched **last**, only after config + accounts are confirmed persisted.

## Implementation

- `pub struct MigrationReport { imported_accounts: usize, config_fields: usize, tokens_required: Vec<String>, skipped: bool }` (internal, no serde).
- `pub fn migrate_if_needed(dir: &Path) -> CoreResult<MigrationReport>`:
  1. marker exists → `skipped: true`, zeros.
  2. Legacy `config.json` parsed to `serde_json::Value`; object keys counted (`config_fields` = keys present, `__internal__` included per ruling); parsed into `AppConfig` via `from_value` — per-field serde defaults fill gaps and unknown keys are ignored. Missing/unreadable/malformed/non-object/unusable → treated as absent (defaults kept, logged to stderr, never a failure).
  3. Merge: `ConfigStore::load(dir)` then `update(|c| *c = parsed)` — parsing already filled defaults, so the assignment **is** the overlay; the write is the store's canonical atomic tmp+rename.
  4. Accounts: legacy file parsed with the store's own `AccountsFile` shape (`pub(crate)`-widened in `accounts.rs` — no second definition of the format); written via the store's own `persist()` (`pub(crate)`-widened) → identical `{"accounts":[...]}` pretty JSON, atomic. No bulk-import method existed, so reuse-not-duplicate was chosen over a private helper in migrate.rs (same sanctioned outcome, single source of truth for the format). No Keychain touch. Missing/malformed accounts → empty list.
  5. `tokens_required` = names of imported accounts (tokens live in Electron's Keychain; re-entry is Task 21).
  6. Atomicity: `ConfigStore::update` swallows persist errors, so the merged config is **read back and compared** (`verify_persisted_config`) before accounts are written and the marker touched; any mismatch/IO error → `Err`, no marker, next launch retries (both steps are idempotent — sources are rewritten in place in canonical form).
- First-time user (both files absent): nothing written except the marker, zeros reported.

## TDD

**RED** — `cargo test -p gitlabradar-core --test migrate` after writing tests + fixtures:
```
error[E0432]: unresolved import `gitlabradar_core::migrate`
 --> crates/gitlabradar-core/tests/migrate.rs:9:23
9 | use gitlabradar_core::migrate::migrate_if_needed;
  |                       ^^^^^^^ could not find `migrate` in `gitlabradar_core`
```
(Two follow-up compile fixes during implementation: `pub(crate)` on `mod accounts`, `AccountsFile`, its `accounts` field, `ACCOUNTS_FILE`, `persist` — visibility only, zero behavior change.)

**GREEN** — same command after implementation:
```
running 4 tests
test empty_dir_reports_zeros_and_marks_migrated ... ok
test malformed_config_tolerated_accounts_still_imported ... ok
test second_call_is_skipped ... ok
test imports_fixtures_and_writes_marker ... ok
test result: ok. 4 passed; 0 failed
```

## Tests (tests/migrate.rs) — cover the four brief cases

- **(a)** both fixtures → `config_fields=5` (4 real + `__internal__`, counted per ruling), `imported_accounts=2`, `tokens_required=["Work","Personal"]`; merged config round-trips via `ConfigStore::load` (refreshInterval 30000, theme dark, watched [42,7], showCommentedMRs, defaults kept elsewhere); accounts file holds both incl. `isActive:false`; marker exists.
- **(b)** second call → `skipped:true`, zeros.
- **(c)** malformed config + valid accounts → `Ok`, `config_fields=0`, defaults kept (`== AppConfig::default()`), 2 accounts imported, marker written.
- **(d)** empty dir → zeros + marker only (no config.json/accounts.json created).

Fixtures are realistic: legacy config with `__internal__` electron-store key + 4 set fields; accounts with 2 entries (one `isActive: false`, one `avatarUrl: null`).

## Verification

- `cargo test -p gitlabradar-core`: 12 suites, 74 tests, **0 failed** (1 pre-existing ignored).
- `cargo clippy -p gitlabradar-core --all-targets -- -D warnings`: clean.
- `cargo fmt -p gitlabradar-core -- --check`: clean.

## Notes / concerns

- `config_fields` counts the legacy object's keys verbatim per the controller ruling — with `__internal__` present this over-counts "real" fields by 1; cosmetic only (report field).
- On a crash between config persist and marker write, a re-run re-reads the already-merged config.json as "legacy" and converges to the same state (merge is idempotent); report counts on that retry reflect the merged file, which is accurate for what was imported that run.
- TS reference `src/main/store/migrateUserData.ts` (dir rename GitLabBar→GitLabRadar) read-only, untouched; this task covers the electron-store file adoption inside the (already renamed) dir.
