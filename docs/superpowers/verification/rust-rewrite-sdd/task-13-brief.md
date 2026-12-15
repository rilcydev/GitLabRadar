### Task 13: GPUI application entry + single instance

**Files:**
- Create: `crates/gitlabradar/Cargo.toml` (deps filled), `src/main.rs`, `src/state.rs`, `tests/state.rs` (UI crate tests use gpui-kit headless test harness)

**Reference:** `src/main.ts` (app lifecycle), `src/main/tray.ts:41-230` (window names, show/hide semantics), gpui-kit `examples/ai_recipes` (application bootstrap pattern), gpui docs `Application::new().run(...)`.

**Interfaces:**
- Produces: `fn main()` — acquire single-instance lock: a Unix domain socket at `~/Library/Application Support/gitlabradar/radar.sock`; first instance binds and listens (one "ping" byte → toggle popup, Task 15); a second instance connects, pings, exits 0, `migrate_if_needed`, build `AppContext { config: Arc<ConfigStore>, accounts: Arc<AccountsStore>, polling: PollingHandle }`, then `gpui_kit::application().run(|cx| { gpui_kit::init(cx); ... })` with the gpui-kit theme applied from `config.theme` (`system` tracks macOS appearance; live re-apply when preferences change it, Task 21); `src/state.rs`: `RadarModel` (gpui `Entity`) wrapping `Arc<RadarSnapshot>` + `UntagSnapshot` + `update_info: Option<UpdateInfo>`, with `fn subscriber(cx)` task pumping `polling.events()` receiver and `cx.notify()`; expose `RadarModel::snapshot()`.
- Note: `UntagSnapshot { untag_projects, excluded_count, last_updated }` — polled on its own 5-minute timer inside the same polling thread (port of `untagPolling.ts` schedule; the fetch logic is Task 9's `untag_info`).

- [ ] **Step 1: Failing test** (headless): `RadarModel` updates when a synthetic event arrives through the channel (use the gpui-kit test application harness; assert model's snapshot pointer changed and `cx.notified` observed).
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement** entry + state bridge. **Step 4: Run** — PASS; `cargo run -p gitlabradar` opens nothing yet but exits cleanly with `--smoke` flag (add `--smoke` that inits and quits after 1 s — the tray/window tasks rely on it).
- [ ] **Step 5: Commit** — `feat(app): gpui application entry, single-instance lock, state bridge`

---

