# Task 13 Report: GPUI application entry + single instance + state bridge

**Status:** DONE — commit `ea8a37eab7` on `rust` (parent `0b285b6e2d`), 8 paths, one commit.

## API discoveries (all verified in vendored sources, none invented)

gpui-kit 1.0.0 (`~/.cargo/registry/src/…/gpui-kit-1.0.0/`) + gpui 0.3.0 stack:

| Concern | Verified API |
|---|---|
| Bootstrap | `gpui_kit::application().run(\|cx: &mut App\| { … })` — `gpui_platform::application()` → `gpui::Application::with_platform`; `run(F: FnOnce(&mut App))` (gpui-kit `lib.rs`, README, `examples/driver_smoke.rs`). Briefed pattern works **as-is** — no NEEDS_CONTEXT. |
| Layer init | `gpui_kit::init(cx)` → `gpui_component::init(cx)` (component feature on by default). |
| Hidden window (--smoke) | `gpui_kit::open_window(WindowOptions { show: false, focus: false, ..Default::default() }, cx, build)` then `.detach()`; quit via `cx.spawn(async \|cx\| { cx.background_executor().timer(1s).await; cx.update(\|cx\| cx.quit()); }).detach()` — copied shape from upstream `driver_smoke.rs`. gpui 0.3.0 `WindowOptions` really has `show`/`focus` fields. |
| Async spawn | `App::spawn(AsyncFnOnce(&mut AsyncApp) -> R)`, `Context::<T>::spawn(AsyncFnOnce(WeakEntity<T>, &mut AsyncApp) -> R)` — native async closures stable in rustc 1.100. |
| Entity update | `WeakEntity::update(cx, \|&mut T, &mut Context<T>\|)` works with `AsyncApp` (`C: AppContext`). `Context::notify()`, `Context::observe(&entity, cb)` / `observe_self(cb)` → `Subscription::detach()`. |
| Theme | `gpui_kit::component::{Theme, ThemeMode}` (gpui-component 1.0.0 re-exported as `component`). `Theme::change(ThemeMode::Light/Dark, None, cx)`; `Theme::sync_system_appearance(None, cx)` for `system` (falls back to `cx.window_appearance()` without a window). Maps 1:1 onto core `models::Theme::{System,Light,Dark}`. |
| Headless test harness | **Exists in 1.0.0** — no fallback needed. dev-dep `gpui-kit = { features = ["test-support"] }` gives `#[gpui_kit::test]`, `TestAppContext` (`cx.update(gpui_kit::init)`, `cx.new`, `cx.run_until_parked`, `entity.update/read`), `observe_self` for notification counting. Pattern taken from gpui-kit's own `tests/ui.rs` + `tests/common/mod.rs`. |
| Data dir | `dirs::data_dir()` = `~/Library/Application Support` on macOS — matches Electron `userData` default; joined with `gitlabradar`. |

## Substitutions / deviations (all deliberate)

1. **Added `src/lib.rs`** (not in the brief's file list) — `tests/state.rs` is an integration test and can only import a lib target; bin-only `main.rs` is unreachable from `tests/`.
2. **Added `src/single_instance.rs` module** (brief listed only main/state) — the lock has real edge cases (stale socket after crash, ping forwarding) that needed unit tests; main.rs stays a thin sequencer.
3. **Additive core change: `gitlabradar_core::polling::spawn_with(accounts, config)`** — 3 lines; existing `spawn(dir)` now delegates to it. Justification: `spawn(dir)` loads its *own* store instances, so the app's `Arc<ConfigStore>` and the engine's would be two divergent copies — Task 21 preference writes would never reach the engine without this. Semantics otherwise identical.
4. **`AppContext { config, accounts, polling }` from the brief became `AppStores { config, accounts }` + handle inside `RadarModel`** — `PollingHandle` is not `Clone` and the brief also mandates the model holds it; single ownership forced the split. `AppState { stores, model, pings }` is set as a GPUI global (`impl Global`) so Tasks 14/15 do exactly one `mount_tray(cx)` / `mount_menubar(cx)` call each (marked `// Task 14` / `// Task 15` in main.rs; no TODOs).
5. **Lock acquired before `polling::spawn_with`** (brief listed spawn first) — a second launch must never briefly run a second engine.
6. **Pump architecture per the brief's own fallback sketch, because the harness exists but `PollingHandle` can't be faked**: the loop is a gpui-free `pub async fn pump(events, on_batch) -> bool` (true = channel closed, false = consumer gone); the GPUI task in `RadarModel::spawn_pump` wires `handle.events()` into it with `on_batch = weak.update(sync_from_engine)`. The harness test uses `RadarModel::seeded(handle)` (no pump) and drives `pump` itself over a synthetic `async_channel` with synthetic snapshots — fully deterministic (no real-thread timing in assertions); a second harness test covers `sync_from_engine` + command wrappers against a hermetic NoAccounts engine (`polling::spawn(empty tempdir)` never does HTTP). Per-batch semantics honored: engine publishes snapshots *before* events, so batches trigger re-read + swap + `cx.notify()`.

## TDD evidence

- Step 1–2 (failing first): `tests/state.rs` written before implementation; `cargo test -p gitlabradar --test state` → **FAIL, 17 compile errors** (unresolved modules/deps — expected pre-implementation state).
- Step 4 (pass): 6/6 green — `pump_applies_synthetic_batches_and_notifies`, `model_mirrors_engine_and_delegates_commands`, `pump_applies_per_batch_until_close`, `pump_stops_when_the_consumer_reports_gone`, `single_instance_pings_and_recovers_from_stale_lock`, `single_instance_recovers_from_stale_socket_file` (0.03s).
- One test-harness lesson recorded: `futures::future::join(pump, send)` kept the `tx`-owning future alive forever → deadlock; fixed with explicit `drop(tx)` inside the send block (comment in test explains why).

## Verification (all run)

- `cargo test --workspace` — 17 test binaries, **0 failed** (core suites untouched and green).
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo fmt --all --check` — clean (after `cargo fmt --all`).
- `--version` → `gitlabradar 0.2.9` (exact, no leading `v`).
- `--smoke` → exit 0, **1.29 s** wall (bare binary; 1 s in-app timer). Opens one hidden window, no data dir/lock/engine touched. CI would need a display; accepted per brief.
- Single-instance end-to-end on the real binary: first launch bound `~/Library/Application Support/gitlabradar/radar.sock`; second launch **exited 0** while first stayed alive; after SIGKILL left a stale socket file, next launch recovered and bound fresh (stale file cleaned up afterwards). Full mode otherwise left running only briefly; no UI/notifications exist yet so no user-visible side effects.

## Notes for later tasks

- Task 15: pings arrive on `cx.global::<AppState>().pings` (`PrimaryInstance::try_recv_ping`); `spawn_pump`/`sync_from_engine`/`apply_snapshots` are the only mutation paths of the model.
- Task 22: `RadarModel::set_update_info(Some(UpdateInfo), cx)` already notifies.
- Untag snapshot: model refreshes it on every radar event batch (cheap `ArcSwap` loads); if Task 15 needs untag-only cadence updates between radar polls, add an untag event or a timer then.
- `tray-core` / `tray-host-gpui` remain declared app deps (unused yet, allowed by workspace lint) for Tasks 14/15.

## Fix report (review finding: unlink-on-connect-failure race) — commit `2e1f57d5dd`

**Finding:** two near-simultaneous launches could both fail the `UnixStream::connect` probe; the loser's `remove_file` could unlink the winner's live socket, letting both bind → two primaries (duplicate engines/tray). Also, any transient connect failure against a live listener triggered the unlink.

**Change (`crates/gitlabradar/src/single_instance.rs`, +119 −31):**
- Whole probe/cleanup/bind sequence is now serialized by a `flock` on `<dir>/gitlabradar.lock` (`File::try_lock`), held for the primary's process lifetime via `PrimaryInstance._lock: File` (kernel auto-releases on process death — preserves crash recovery). `acquire()` loop: `try_lock` Ok → `bind_primary` (stale-socket removal kept, now provably exclusive); `WouldBlock` → ping the socket, retrying up to 50 × 20 ms while the winner is still between lock and bind, then re-attempt the lock; timeout → `io::ErrorKind::TimedOut` (failure exit).
- Bind `EADDRINUSE` routes through `on_bind_error` → ping the live winner + `Instance::Secondary` (main exits 0) instead of `FAILURE`. `Drop for PrimaryInstance` removes the socket while the flock is still held (Drop body precedes field teardown).
- `--smoke` untouched: it never calls `acquire` (verified: no `gitlabradar.lock` created in the smoke path's code route — smoke() returns before any data-dir code).

**Covering tests:**
- `simultaneous_acquires_yield_exactly_one_primary` (tests/state.rs): two threads race `acquire` on a shared dir via `thread::scope` — asserts exactly 1 `Primary` + 1 `Secondary`. Stressed 10 consecutive runs: `10 × ok` (0.02–0.03 s each).
- `bind_addr_in_use_stands_down_and_pings_the_winner` (in-module, private seam `on_bind_error`): live listener bound at the socket path + synthetic `AddrInUse` → `Instance::Secondary`, and the winner's `accept()` reads the ping byte `p`; non-AddrInUse errors stay fatal. (First draft called `bind_primary` directly and failed — its stale-cleanup legitimately removed the test's socket; the routing was extracted to its own seam to test the real policy.)
- Existing `single_instance_pings_and_recovers_from_stale_lock` + `single_instance_recovers_from_stale_socket_file` still pass unchanged (flock released by Drop/kernel-death preserves both behaviors).

**Commands + output:**
- `cargo test --workspace` → 17/17 suites, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings` → clean (after switching the test to `read_exact`, clippy `unused_io_amount`).
- `cargo fmt --all --check` → clean.
- E2E double-launch re-run (real binary): primary → `gitlabradar.lock` (0-byte, flocked) + `radar.sock` present; second launch → `SECOND_EXIT=0`; `kill -TERM` primary → relaunch recovers (flock auto-released, stale socket re-bound) → `RELAUNCH_OK`; temp files cleaned afterwards. Both instances ran silently (no error output).
