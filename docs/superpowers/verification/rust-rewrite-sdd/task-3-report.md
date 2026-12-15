# Task 3 Report: Config store

**Status:** DONE · Commit `3260a79` on `rust` (`feat(core): config store with electron-store compatible JSON`)

## What landed

### Models defaults (`crates/gitlabradar-core/src/models/mod.rs`)
- `NotificationConfig`: derive `Default` removed, replaced by a manual impl matching
  `DEFAULT_CONFIG.notifications` (enabled/newMRAssigned/mrMentioned/pipelineFailed/mrApproved = true;
  pipelineStarted/pipelineSuccess = false). Field-level serde defaults on `AppConfig.notifications`
  pull from this, so a legacy file without `notifications` gets the TS values, not all-false.
- `AppConfig`: manual `Default` impl = `DEFAULT_CONFIG` (refreshInterval 60000, theme system,
  failedPipelineMaxAge 24, viewMode developer, empty lists, launchAtStartup/showUnassignedMRs/
  showCommentedMRs false). Container-level `#[serde(default)]` + `#[serde(default)]` on every
  field (`default = "default_refresh_interval"` / `"default_failed_pipeline_max_age"` for the two
  non-zero defaults). Partial legacy files parse to TS values.
- `Theme`/`ViewMode` already carried correct `#[default]` variants (System / Developer) from Task 2 — reused, not redefined.

### Store (`src/store/mod.rs`, `src/store/config.rs`)
- `ConfigStore::load(dir: &Path) -> CoreResult<Self>` — missing file → defaults; corrupt JSON or
  unreadable file → defaults + `eprintln!` log (never a hard failure, per constraint).
- `get(&self) -> MutexGuard<'_, AppConfig>`, `path(&self) -> &Path`.
- `update(&self, f: impl FnOnce(&mut AppConfig))` — applies f, persists atomically:
  `create_dir_all` → write sibling `config.json.tmp` → `std::fs::rename`. On write failure the
  in-memory config keeps the mutation and the error is logged (retried on next update), mirroring
  electron-store's fire-and-forget `set`. Returns `()` per the brief's interface.
- File written lazily on first `update`, like electron-store; fresh profile has no file.

### Test (`tests/config_store.rs`) — 5 tests
1. `defaults_match_ts_default_config` — empty dir → full `DEFAULT_CONFIG` equality.
2. `partial_legacy_file_parses_with_defaults` — `{"refreshInterval": 30000, "theme": "dark"}` → given values kept, absent keys = TS defaults (incl. notifications booleans).
3. `update_persists_camel_case_round_trip` — update refresh_interval 45000 → visible via get(); on disk `refreshInterval` present / `refresh_interval` absent / `theme: "system"` / `notifications.newMRAssigned` etc.; fresh `load` reads 45000 back.
4. `missing_dir_loads_defaults_and_update_creates_file` — nested nonexistent dir; update creates `config.json`.
5. `corrupt_file_falls_back_to_defaults` — garbage file → `AppConfig::default()`.

## TDD evidence

**RED** (test written first, before store module/defaults):
```
error[E0432]: unresolved import `gitlabradar_core::store`
error[E0599]: ... `AppConfig` ... associated function or constant `default` not found
error: could not compile `gitlabradar-core` (test "config_store") due to 7 previous errors
```

**GREEN** (after implementing models defaults + store):
```
test defaults_match_ts_default_config ... ok
test corrupt_file_falls_back_to_defaults ... ok
test partial_legacy_file_parses_with_defaults ... ok
test update_persists_camel_case_round_trip ... ok
test missing_dir_loads_defaults_and_update_creates_file ... ok
test result: ok. 5 passed; 0 failed
tests/models.rs: test result: ok. 2 passed; 0 failed   (Task 2 suite unbroken)
```

## Verification
- `cargo test -p gitlabradar-core` — 7 passed, 0 failed.
- `cargo clippy -p gitlabradar-core --all-targets` — no warnings.
- `cargo fmt -p gitlabradar-core --check` — clean.

## Deviations / notes
- Brief says `get(&self) -> &AppConfig`; with `update(&self, …)` requiring interior mutability
  (`Mutex<AppConfig>`), a plain `&AppConfig` tied to `&self` is unimplementable in safe Rust.
  `get` returns `MutexGuard<'_, AppConfig>` (derefs to `&AppConfig` at call sites). `load` keeps
  the `CoreResult<Self>` signature even though missing/unreadable never Err — per contract.
- New dev-dependency `tempfile = "3"` (already in `Cargo.lock` transitively; no new resolution).
- TS interface field count: 14 fields (brief said 16) — struct transcribed in Task 2 is correct;
  nothing missing.
