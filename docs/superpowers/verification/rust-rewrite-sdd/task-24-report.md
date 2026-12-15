# Task 24 Report: Full-suite gate + cleanup

**Commit:** `chore: full-suite gate, budgets, dead-code sweep`
**Base:** b6d8d05 (`fix(build): install.sh hardening from review`)

## Step 1 — Full gate

Command: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`

| Stage | Result |
|---|---|
| `cargo fmt --all -- --check` | clean (no output, exit 0) |
| `cargo clippy --workspace --all-targets -- -D warnings` | `Finished \`dev\` profile ... in 2.00s` — zero warnings/errors at `-D warnings` |
| `cargo test --workspace` | **149 passed, 1 ignored, 0 failed** across 7 test targets (gitlabradar lib 114, gitlabradar bin 0, core suites 12 / 5 / 8 (7+1 ignored) / 5 / 6) |

The one clippy failure found mid-sweep (after removing the stale allow) was `constant EMPTY_AGE is never used` — fixed by deleting the const (see sweep).

## Step 2 — Budgets (packaged app, `scripts/bundle-macos.sh` rebuild)

| Budget | Target | Measured | Verdict |
|---|---|---|---|
| Binary size (`dist/GitLabRadar.app/Contents/MacOS/gitlabradar`) | < 30 MB | **29,600,896 B (~28.23 MiB)** | **PASS** — 1,856,384 B (~1.77 MiB) headroom |
| RSS idle after 5 min (`ps -o rss=` on the pid; 10 samples × 30 s) | < 100 MB | **peak 68,368 KiB (66.8 MiB), settled ~62,832 KiB (61.4 MiB)**; cputime < 1 s over the window | **PASS** (~33–39% headroom) |
| Cold start (open → first tray icon) | < 200 ms | **854 ms first-ever launch; 217 ms / 213 ms warm runs** | **MISS by ~7–8% at steady state** |

Cold-start method: a small Swift harness spawns the packaged binary directly and polls `CGWindowListCopyWindowInfo` every 2 ms until a window owned by the pid appears at layer ≥ 20 (status-bar level) — i.e. exec → status item committed to the window server, the tightest honest approximation of "open to first tray icon" (an `open -a` launch would only add LaunchServices overhead on top). First-ever launch pays signature validation + cold caches (854 ms); subsequent launches are the steady-state number.

The steady-state miss (~215 ms vs 200 ms) is **reported, not silently accepted**. Likely levers if Cyril wants the budget met (all out of T24 scope, none attempted): `[profile.release] strip = true` and/or `lto = "thin"` in the workspace Cargo.toml (binary is 28 MiB with symbols; stripping alone may also reclaim part of the binary headroom), then re-measure. DMG after rebuild: 13,034,867 B.

## Step 3 — Sweep

| Check | Finding | Action |
|---|---|---|
| `TODO`/`FIXME`/`XXX`/`HACK` in crates/ | none | nothing to do |
| `#[allow(dead_code)]` | one stale module-level allow: `fmt.rs` ("Tasks 17-19 consume these... so far" — T16 deferral) | removed; clippy then flagged `EMPTY_AGE` (Rust-invented const, no TS counterpart, no consumer outside its own tautological test) → deleted const + test. `tabs.rs` had no allow left. Gate re-run green after |
| `--smoke-tray` debug flag | present (T14 temporary gate: match arm + 60-line `smoke_tray()` + doc) | **removed**; now-unused `TrayStatus` import dropped. `--smoke` kept (T13 CI gate, verified `cargo run -p gitlabradar -- --smoke` → exit 0) |
| Stray `eprintln!` "smoke-tray ready" (was main.rs:176) | no longer present at that site (T14's minor; line had drifted/changed) | nothing to do; `smoke_tray` deletion removed the flag's remaining diagnostics |
| Stale "interim stderr path" doc comments (T21 landed prefs) | `po.rs:358-363`, `releases.rs:36-40` module doc + `releases.rs:423-425` fn doc (third instance of the same claim) | all three rewritten: the click "opens (or focuses) the preferences window" (`PrefsWindow::open`) |
| Per-poll `println!` noise in release paths | none. `notify.rs` bundle log is `Once`-gated (once per process, documented rationale: the send cannot observe macOS refusals) — kept, but switched `println!` → `eprintln!` to match every other diagnostic line. `polling.rs`/`accounts.rs`/`migrate.rs` `eprintln!`s are event-driven (auto-exclusion, invalid token, migration fallback), not per-poll | one-line consistency fix |
| Parity checklist vs removed flag | checklist line told the reader to run `--smoke-tray` | annotated: flag removed in Task 24, `--smoke` remains; binary/DMG size bullets updated to the rebuilt numbers |

## Step 4 — Commit

Single commit on `rust`: gate green, budgets recorded (one honest miss), sweep items above.

## Notes for the whole-branch review

- Only budget miss: cold start ~215 ms steady vs < 200 ms (methods and lever options above).
- `docs/superpowers/plans/2026-12-14-rust-gpui-rewrite.md` still mentions `--smoke-tray` ("removed in Task 26") — historical plan text, left as written.
