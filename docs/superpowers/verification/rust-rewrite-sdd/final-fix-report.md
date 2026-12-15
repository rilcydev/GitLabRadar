# Final fix wave — 2026-12-15 (branch `rust`, base 06eb882)

Six findings from the whole-branch review, closed in one wave. Gates at the bottom.

## 1. Dead repo URL in update check (Important)

- `crates/gitlabradar-core/src/update.rs`: introduced `pub const GITHUB_REPO: &str = "rilcydev/GitLabRadar"` as the single slug constant; the URL is now built via `releases_latest_url()` (`format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest")`). The old `Tourniercy` constant is gone. Only production path referencing the repo in Rust was update.rs (grepped all crates); `install.sh` keeps its own `REPO='rilcydev/GitLabRadar'` var — already correct, untouched.
- Covering test: `update.rs::tests::releases_latest_url_points_at_the_shared_repo_slug` pins the full URL. Injected-fetch tests in `tests/update.rs` untouched and green.

## 2. Token-paste panic in prefs flows (Important)

- `crates/gitlabradar/src/windows/prefs/accounts.rs`: new `token_is_valid_header()` helper (same `HeaderValue::from_str` check as the engine in polling.rs) wired into `submit_add` and `save_token` before `self.submitting = true`: invalid token → inline status `Token contains invalid characters`, no client construction, no store write, no poll.
- Covering tests (headless, `mod tests`):
  - `add_with_unpasteable_token_shows_inline_error_and_adds_nothing` — non-ASCII token → inline error, no account, no stored token, `refresh_requests == 0`.
  - `token_re_entry_with_unpasteable_token_shows_inline_error_and_stores_nothing` — re-entry form, non-ASCII token → inline error, account unchanged, nothing stored.
  - `token_is_valid_header_mirrors_the_engine_check` — pins rejection of `\n` and non-ASCII, acceptance of HTAB (legal in header values) and a normal token.
- Observation recorded in the test doc: gpui-kit's single-line input strips interior newlines from the field value, so a newline paste dies at the input; non-ASCII paste reaches the field and is what the end-to-end tests drive.

## 3. Self-contradicting acceptance checklist (Important)

- `docs/superpowers/plans/parity-checklist-rust.md` 4.1: left/right-click split box replaced with menu-first wording (any click opens the menu; "Open GitLabRadar", first item, opens the popup; Task 14 fix-round ruling).
- Same file 4.8: "Delete asks for confirmation" replaced with "Delete removes the account immediately — no confirmation prompt (no window-modal confirm in GPUI)". Checklist left human-owned, all boxes unticked.
- `Cargo.toml` tray-icon comment rewritten: tray-icon chosen for menu reliability; Electron click-split unreachable on macOS 26 (click view never receives events; proven by elimination in task-14-report.md); gui-tray fork rejected in the same ruling.

## 4. Window-size migration (Minor, controller ruling: IMPLEMENT)

- `crates/gitlabradar-core/src/migrate.rs`: reads legacy `window-state.json` (`LegacyWindowState` / `LegacyWindowSize`, Electron's `menuWindowSize` from `src/main/tray.ts`); maps width/height into `menubarWindowWidth`/`menubarWindowHeight` during the merge (legacy config values as base, size overlaid; size alone over defaults). Absent / malformed / no-`menuWindowSize` → treated as absent with the same eprintln convention as the other legacy files; marker/verify flow unchanged.
- Fixture: `tests/fixtures/legacy-window-state.json` (`777×555`).
- Covering tests (`tests/migrate.rs`): `window_state_size_migrates_into_the_merged_config` (config + window-state → size lands, config values still adopted); `window_state_tolerates_missing_config_and_malformed_input` (window-state alone migrates size; malformed degrades to 420×560 without failing).

## 5. Footer copy (Minor, fix-before-merge)

- `crates/gitlabradar/src/windows/menubar/fmt.rs`: ported TSX `formatUpdatedAt` as `updated_time` / `updated_time_in` (`%I:%M %p` → en-US "HH:MM AM/PM", e.g. "09:05 AM" / "03:07 PM"), alongside `full_datetime`. `fmt::age` kept — still used by mrs/pipelines/releases/untag age badges.
- `crates/gitlabradar/src/windows/menubar.rs` footer: renders `Updated at HH:MM` (label + aria_label), matching `MenubarApp.tsx:313`.
- Parity tests: fmt.rs "X ago"-era footer expectations replaced by `updated_time_formats_an_iso_time_as_en_us_hh_mm_am`, `updated_time_pads_pm_hours_and_switches_the_meridiem`, `updated_time_localizes_into_the_given_zone`; menubar footer test now asserts the `Updated at HH:MM AM/PM` shape (exact format pinned in fmt.rs).

## 6. Stale doc (Minor)

- `fmt.rs` module doc: the false "Task 20 renders descriptions through gpui-kit's `Markdown` component" claim replaced with the reality (hand-rolled `simpleMarkdown` subset port in `po.rs` — headers, bold, italic, inline code, links, bullets as styled GPUI text runs; gpui-kit 1.0.0 ships no Markdown component). Matches `po.rs:21-26`.

## Gates

- `cargo test --workspace` — **green: 225 passed / 1 ignored** (controller baseline 216/1; +9 covering tests from this wave).
- `cargo clippy --workspace --all-targets -- -D warnings` — **clean**.
- `cargo fmt --all -- --check` — **clean**.
- Commit: `fix: final review wave — update repo URL, token paste guard, checklist truth, window-size migration, footer copy` on `rust`.

---

## Flake fix: member-picker scheduler races ( FlakeFix, 2026-12-15 )

**Status:** DONE. Commit `7eb7483cc0c3` (`test: stabilize member-picker tests against scheduler races`) on `rust`, parent `45be018`. Tests only — production code untouched (race confirmed to be in test-harness usage, not production code).

**Root cause (confirmed in gpui-scheduler 0.3.0 source):** `TestScheduler::schedule_local` → `assert_correct_thread` records a non-determinism error (hard panic at `end_test`) whenever a parked GPUI continuation is woken from a foreign thread. The mrs.rs wiremock tests run their fetches on the dedicated tokio runtime (`GITLAB_RUNTIME`), so the async_channel send that carries the HTTP result back lands from a tokio worker thread. Whether the continuation is already parked on the channel when the response arrives is a coin flip → 5 failures on one run, 2 on the next, full suite green minutes earlier on the same commit. Exactly the latent race T20 (fix: `allow_parking()`) and T22 (Concern 4: "the pre-existing mrs.rs wiremock tests … carry the same latent race — flagging, not touching") both documented.

**Fix:** `cx.executor().allow_parking()` after `open_host` in all **5** real-I/O (wiremock + keychain token) tests of `windows/menubar/mrs.rs` — not just the 2 that flaked in the observed runs, since the whole family shares the harness (the "5 failures" run proves the siblings flake too). This is the documented escape hatch for mixing real I/O into the test scheduler (gpui-scheduler `block` doc; sets `parking_allowed_once`, which short-circuits `assert_correct_thread`), and T20's exact pattern in po.rs, comment wording included. The offline tests (`host_window` helper, `dismiss_click`, `loading`, `empty`, `picker-error`, `notes-error`, `done-none`, …) keep determinism checking: they spawn no tokio I/O, and stripping their "Parking forbidden" safety net would be over-broad. `wait_until`'s poll loop left as-is — with parking allowed the foreign wake is tolerated, so no sleeps were added.

Tests covered (all wiremock-backed):
- `notes_badge_renders_comments_with_system_notes_filtered`
- `assign_me_flow_picks_me_flashes_done_and_refreshes`
- `add_reviewer_flow_picks_a_member_symmetrically` ← named flaky
- `failed_member_write_shows_the_picker_error_state`
- `search_filters_members_and_escape_closes` ← named flaky

**Stability evidence — 5 consecutive `cargo test -p gitlabradar --lib` runs:**
```
=== RUN 1 === test result: ok. 120 passed; 0 failed; 0 ignored; finished in 0.26s
=== RUN 2 === test result: ok. 120 passed; 0 failed; 0 ignored; finished in 0.24s
=== RUN 3 === test result: ok. 120 passed; 0 failed; 0 ignored; finished in 0.24s
=== RUN 4 === test result: ok. 120 passed; 0 failed; 0 ignored; finished in 0.23s
=== RUN 5 === test result: ok. 120 passed; 0 failed; 0 ignored; finished in 0.23s
```

**Full gate:**
- `cargo test --workspace` — green: 225 passed / 0 failed / 1 ignored across 17 suites (all `test result: ok`).
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo fmt --all --check` — clean.
