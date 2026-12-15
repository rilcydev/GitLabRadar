# SDD ledger — plan: docs/superpowers/plans/2026-12-14-rust-gpui-rewrite.md

Repo: /tmp/GitLabRadar, branch `rust`, session start base: b5749c1
Spec: docs/superpowers/specs/2026-12-14-rust-gpui-rewrite-design.md (read; authority over plan)

## Pre-flight scan

| Pair / task | Produces → consumes | Finding | Ruling |
|---|---|---|---|
| T1 → all | workspace deps → per-crate Cargo.toml | clean (tasks add own deps; T7 adds `futures` explicitly) | — |
| T2 ↔ T5-T10 | models/wire structs → client modules | clean (names+signatures match plan text) | — |
| T3 ↔ T4 | store dir conventions → accounts store | clean (same dir, separate files) | — |
| T3 ↔ T11 | ConfigStore ↔ migration sentinel `"__rustMigrated": true` key in config.json | sentinel key is not an AppConfig field; ConfigStore would drop it on next `update()` write | **Ruling: sentinel = sibling marker file `.rust-migrated` in the store dir, never a config key — schema stays pure; migration checks marker existence** |
| T5 ↔ T6-T9 | get_json/put_json/validate_token → endpoint modules | clean | — |
| T8 ↔ T10 | filter_recent/failed_within → engine orchestration | clean | — |
| T10 ↔ T13 | PollingHandle (snapshot/events/untag_snapshot/refresh_now/restart_interval/clear_untag_exclusions) → AppContext | clean | — |
| T10 ↔ T19/T21 | untag handle methods | clean | — |
| T13 ↔ T14/T15 | `--smoke` flags → removed by T24 | clean (T24 step 3 covers) | — |
| T14 ↔ T15 | tray handle for status-item frame → popup anchor | clean (objc2 fallback documented) | — |
| T15 ↔ T17-T20 | MenubarWindow shell + fmt.rs → tabs | clean | — |
| T21 ↔ T4 | TokenStore trait introduced in T21 refactors T4 free functions | refactor inside T21 step 3 with `with_keychain` ctor; T4 tests re-run | carried in T21 dispatch |
| T22 ↔ T10 | RadarEvent + NotificationConfig → notify::dispatch | clean | — |
| T22 | mac-notification-sys click-through URL support | crate may not support activation URL | **Ruling: if activation-open is unsupported, ship without it and document in task report; never fake open-on-send** |
| T23 ↔ T14 | icon pipeline replaces placeholder PNGs | clean | — |
| T2 | test asserts serde round-trip | test asserts real behavior (field names) | clean |
| T17/T18 | dismissed lists + restore footers share pattern | duplication across tabs accepted (port of TS parity, files separate) | acceptable |

Scan: 1 schema conflict (ruled), 2 carried notes (T21 refactor, T22 crate limit). Proceeding.

## Progress

Task 1: dispatching (BASE b5749c1)
Task 1: complete (commits b5749c1..13016d5, review clean, 2 ⚠️ verified by controller)
Task 1: Ruling: gui-tray pin moved to fork rilcydev/gui-tray@bf9bf7da (branch gpui-0.3.0, verified = upstream 00957197 + 1 file) — no upstream commit can compile against gpui-kit 1.0.0 (upstream frozen 12-06, gpui 0.3.0 shipped 12-07). Cost if wrong: external fork dependency on user's GitHub account; upstream one-line PR recommended as follow-up. Later tasks must NOT revert the URL to kkkqkx123.
Task 1: minor (deferred): rust-toolchain.toml channel=stable floats; consider exact 1.100.0 pin for reproducibility.
Task 2: complete (commits 13016d5..25ca018, review clean)
Task 2: note: AppConfig/Theme/ViewMode/NotificationConfig/WatchedProject structs landed in models/mod.rs (per brief reference set) — T3 reuses them, adds Default (= DEFAULT_CONFIG values) in store/config.rs.
Task 3: complete (commits 25ca018..3260a79, review clean)
Task 3: minor (deferred): config.rs:55 get()/update() MutexGuard vs re-lock self-deadlock — needs doc note or reentrancy guard when first real caller lands (T10/T13).
Task 4: complete (commits 3260a79..5eb406b, review clean)
Task 4: minor (deferred): accounts_keychain.rs:96,113,133 add()-based tests leave fake tokens in real login Keychain (no delete_token cleanup); also assume writable Keychain in CI. Fix = cleanup calls; triage at final review.
Task 5: fix round 1/5 (2 addressed, 0 open — doc verbatim paths, PRIVATE-TOKEN header test; commits 1fb04b9..24f681b)
Task 5: complete (commits 5eb406b..24f681b, review clean after 1 fix round)
Task 5: minor (deferred): only the first wiremock mock asserts the auth header; get_json/put_json plumbing + 429 mocks don't pin it.
Task 6: complete (commits 24f681b..cc64560, review clean)
Task 7: complete (commits cc64560..00da3d0, review clean)
Task 7: minor (deferred): no test observes the <=batch concurrency bound of enrich_approvals (deterministic barrier test judged not cheap); chunk behavior proven instead.
Task 8: complete (commits 00da3d0..2b4d0b4, review clean)
Task 9: complete (commits 2b4d0b4..15ca7b8, review clean; untagPolling cadence confirmed owned by T10)
Task 10: Ruling: plan test (d) said "pending-only -> Gray (TS parity)" — WRONG; polling.ts:300-315 fallback returns Green for any visible items. Implementer ported Green. Plan text corrected (commit b5749c1+). Cost if wrong: tray shows green instead of gray for pending-only — matches shipping app either way only if TS is authority; it is.
Task 10: Ruling: RadarSnapshot.last_updated uses jiff::Timestamp (jiff 1.1.1 has no Zoned in this dep graph); plan's "jiff::Zoned" was wrong type name for the purpose. Cost if wrong: none — Timestamp is UTC-absolute, display layer localizes.
Task 10: fix round 1/5 (1 addressed, 0 open — collect_untag token guard; commits bd97bf5..dc3310e)
Task 10: complete (commits 15ca7b8..dc3310e, review clean after 1 fix round; core crate DONE)
Task 11: complete (commits dc3310e..8862bfb, review clean)
Task 12: complete (commits 8862bfb..0b285b6, review clean; core crate COMPLETE)
Task 12: carried note -> T22: production update-check reqwest Client must set a timeout (report says caller-owned; pin it in T22 dispatch).
Task 13: fix round 1/5 (1 addressed, 0 open — single-instance flock race; commits ea8a37e..2e1f57d)
Task 13: complete (commits 0b285b6..2e1f57d, review clean after 1 fix round)
Task 13: minor (deferred): on_bind_error ignores ping failure, stands down anyway (conservative, only reachable if flock non-functional); untag snapshot in model lags one radar interval (T15 may address).
Task 14: Ruling: left-click->popup direct is unreachable on macOS 26 via tray-icon 0.24 (click view mis-framed + real clicks never dispatch button action; proven by elimination incl. performClick self-test; classic sendActionOn recipe also fails — likely gpui NSApp interaction). Shipped menu-first: any click pops menu, "Open GitLabRadar" first item -> open_popup. Cost if wrong: one extra click for the main gesture vs TS UX; isolated in tray.rs, reversible by later objc2 work. NSEvent global monitor path REJECTED (fragile event taps). Deferred-minor: upstream-worthy tray-icon bug.
Task 14: complete (commits 2e1f57d..4e067cf, review clean; menu-first ruling in ledger)
Task 14: minor (deferred): main.rs:176 stray eprintln "smoke-tray: ready" in production run() — move into smoke_tray() or delete.
Task 15: complete (commits 4e067cf..3e626b6, review clean)
Task 15: minor (deferred): bounds debounce is trailing-throttle (300ms writes during drag, comment overstates); ping loop drops pings in first ~50ms (MenubarGlobal None); CGWindowList-vs-frame visual check -> parity checklist.
Task 16: complete (commits 3e626b6..fb8a939, review clean)
Task 16: minor (deferred): footer "Updated X ago" (brief) vs TSX "Updated at HH:MM" — byte-parity sweep at final review (menubar.rs:520-523).
Task 17: fix round 1/5 (4+2 addressed, 1 new P2 open — notes panel, member picker, done flash, loading state; commits 0b26daa..73c6582)
Task 17: fix round 2/5 (1 addressed, 0 open — picker Error auto-close guard; commits 73c6582..b482e19)
Task 17: complete (commits fb8a939..b482e19, review clean after 2 fix rounds)
Task 17: deferred minors: focus handle after picker close (unverified gpui-kit focus fallback); spinner static ring (no gpui animations); icons glyphs until T23.
Task 18: complete (commits b482e19..ba85267, review clean; TSX conflicts verified — flat list, jobs always visible, no duration)
Task 19: complete (commits ba85267..d588a97, review clean)
Task 19: minor (deferred): "Configure projects" button emits interim stderr notice until T21 mounts prefs window (tray entry same).
Task 20: complete (commits d588a97..7266fb3, review clean)
Task 20: minor (deferred): markdown header+bullet combo diverges (### - x bold-bullet vs TS literal) — po.rs:210-226, skip bullet strip when header_size>0 would fix; P3.
Task 21: fix round 1/5 (3 addressed, 0 open — prefs buttons wired, token-presence cache, client_for private; commits 2bf56f3..0980520)
Task 21: complete (commits 7266fb3..0980520, review clean after 1 fix round)
Task 21: deferred minors: 2 stale doc comments (po.rs:358-363, releases.rs:36-40 claim interim stderr path); Select dropdown headless-interaction untested; accounts delete no confirm dialog (no GPUI modal); tray->prefs GUI pass pending human.
Task 22: complete (commits 0980520..bfab820, review clean; agent resumed after provider 429)
Task 22: deferred minors: NSUserNotification backend denied on macOS 26 dev-CLI (delivery verdict on packaged app, T23/checklist); mrs.rs wiremock tests latent foreign-wake race (pre-existing, avoided not fixed).
Task 23: fix round 1/5 (3 addressed, 0 open — no-arg guard, killall gitlabradar, mount-before-remove; commits a3c74fe..b6d8d05)
Task 23: complete (commits bfab820..b6d8d05, review clean after 1 fix round)
Task 23: INCIDENT DISCLOSED TO USER AT FINISH: no-arg install.sh test replaced /Applications/GitLabRadar.app with live same-version Electron release (identical bits, no data loss); path since closed.
Task 23: deferred minors: dry-run sketch prints old order (cosmetic); notification delivery question -> checklist line 4.10 (human pass on packaged app).
Task 24: complete (commits b6d8d05..06eb882, review clean; controller independently verified 216+1 tests)
Task 24: budget MISS reported not accepted: cold start 215 ms steady vs <200 ms target (+7%); levers noted (already strip+thin LTO). Ruling at finish.
Task 24: ALL 24 PLAN TASKS COMPLETE -> final whole-branch review next.
