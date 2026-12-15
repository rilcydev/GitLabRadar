# Task 22 Report: Notifications + auto-launch + update surfacing

**Status:** COMPLETE — commit `bfab8209fb` (`feat(app): native notifications, auto-launch, update surfacing`) on `rust`, parent `0980520`.
**Gates:** `cargo test --workspace` green (217 passed, 0 failed across all suites, 5 stable reruns of the touched suites), `cargo clippy --workspace --all-targets -- -D warnings` clean, `cargo fmt --all` clean.

---

## 1. What was built

### `src/notify.rs` (new)
- **`gate(event: &RadarEvent, cfg: &NotificationConfig) -> Option<(&'static str, String)>`** — pure gating with copy EXACT from `notifications.ts`:
  - `MrAssigned` → `"New MR assigned"` / `"{mr.title}\nBy {mr.author.name}"` (flag `new_mr_assigned`)
  - `MrApproved` → `"MR approved"` / `"{approver.name} approved: {mr.title}"` (flag `mr_approved`)
  - `PipelineStarted` → `"Pipeline started"` / `"{project_name}\nBranch: {ref}"` (flag `pipeline_started`)
  - `PipelineFailed` → `"Pipeline failed"` / same body shape (flag `pipeline_failed`)
  - `PipelineSuccess` → `"Pipeline succeeded"` / same body shape (flag `pipeline_success`)
  - Master `enabled` off → `None` for everything. `event_url()` maps each event to its `web_url` (the TS `shell.openExternal` target).
  - **TS-parity quirk preserved:** `mr_mentioned` has no `RadarEvent` variant — `notifyMRMentioned` was dead code in the TS polling path (documented in `gitlabradar_core::notifications`); the flag exists but no event can carry it. The gate matrix therefore covers the 5 producing events; `mr_mentioned` is unreachable by construction (engine comment + report note).
- **`Notice { title, body, url }`** — gated payload; `Notice::test()` = TS `sendTestNotification`'s `GitLabRadar` / `This is a test notification.` (deliberately ungated).
- **`NotificationSink` trait** (`dispatch(&Notice)`) — production `OsSink`, inert `NullSink` for `RadarModel::seeded`, recording stubs in tests. This keeps the pump wiring testable headlessly.
- **`OsSink` dispatch (macOS):** `mac_notification_sys::Notification` with `.sound(Sound::Default)` (TS `silent: false`), delivered on a dedicated thread (the crate blocks ≤2 s for delivery confirmation; `wait_for_click` blocks until click/auto-dismiss — never on the GPUI main thread). Builder strings are cloned into the thread (`Notification<'a>` borrows).

### Click-through verdict (the API discovery)
**SUPPORTED by the crate, ARMED in the code, DENIED by macOS 26 in dev-CLI runs.**
- `mac-notification-sys` 0.6.16 API (read from vendored source, docs.rs lib name is `mac_notification_sys`): `send_notification(title, subtitle, message, Option<&Notification>) -> NotificationResult<NotificationResponse>`; `Notification::wait_for_click(true)` makes the send block on a Condvar until the native delegate fires `NotificationResponse::Click` (contents clicked) / `ActionButton` / `CloseButton` — or until auto-dismiss completes the wait (the ObjC side runs a dismissal watcher + poll timer, so an ignored notification does NOT leak the thread). On `Click` we run `open <url>` (`open_url`, the `shell.openExternal` equivalent). **No send-time open — the controller ruling holds.**
- **macOS 26.5.2 on-macOS finding (verbatim evidence below):** `usernoted` DENIES the legacy NSUserNotification connection for every *bundle* identity — including the app's own installed bundle `com.tourniercy.gitlabradar` (`/Applications/GitLabRadar.app` present) and a purpose-built ad-hoc `.app` delivering as itself: `Legacy client ... You can't mix modern clients with legacy clients` + `Denying message 3`. The ONLY accepted identity observed: the **responsible process** (`com.apple.Terminal`) — `successfully processed by pipeline, scheduled for delivery`, plus macOS's notification-permission prompt. Critically, the crate **cannot observe the denial** — `send_notification` returns `Ok(None)` either way. Consequence: with Terminal/notification permission granted, the banner works; otherwise nothing shows and nothing logs. Mitigation committed: `init_application` logs the delivering bundle id once (`gitlabradar: notifications delivered as bundle '...'`); failures log via the `Err` arm (TS `showNotification`'s `failed`-handler precedent). Flagging for a later task: a UNUserNotificationCenter-based delivery (or Electron parity via proper app packaging + notification registration) is the real fix if banners must show on macOS 26.
- `init_application`: `set_application(get_bundle_identifier_or_default("GitLabRadar"))` once (`Once`) — resolves to the packaged app's own bundle id when installed (correct identity for older macOS where borrowed/own identity is accepted).

### `src/autolaunch.rs` (new)
- **`LoginItem` trait** (`set_enabled`/`is_enabled`, `Send + Sync`) + **`OsLoginItem`** via `auto-launch` 0.5.0 (resolved by the workspace pin; 0.6 exists upstream, API differs — macOS ctor takes `MacOSLaunchMode`). Mode: **AppleScript login item** (`use_launch_agent: false`) with `--hidden` — the Electron `setLoginItemSettings({ openAtLogin, openAsHidden: true })` equivalent; shows in System Settings › Login Items.
- **Idempotent writes** (found during verification): the crate's `enable` adds a duplicate login item on repeat, and `disable` of a missing item fails (`AppleScriptFailed(1)` — reproduced verbatim). `OsLoginItem::set_enabled` checks `is_enabled()` first and skips matching writes; `sync_from_config(item, enabled)` (TS `setupAutoLaunch` boot push) uses the same guard. `LoginItemError(pub String)` displays verbatim in the prefs inline error.

### `src/state.rs`
- **Pump consumes events:** `pump(events, on_batch)` now hands each `Vec<RadarEvent>` batch to the callback; `spawn_pump(config)` gates through `consume_events(batch, &config.get().notifications, cx)` = `sync_from_engine` + `gate` + `sink.dispatch`. Production constructor: **`RadarModel::new(polling, config, cx)`** (config Arc now flows in; `seeded(polling)` keeps its signature — 24 existing test call sites untouched — and seeds inert defaults: `NullSink` + fetcher resolving `None`).
- **Update loop:** `UPDATE_CLIENT: LazyLock<reqwest::Client>` with **10 s timeout** (TS axios `timeout: 10000`; the carried T12 note — honored). Triggers: `request_update_check` (button + tray "Check for updates…", immediate), `on_popup_show` (from `MenubarView::show`, throttled to TS `CHECK_THROTTLE` = 10 min via `last_update_check`), and `spawn_update_timer` (6 h cadence, TS `SIX_HOURS`; `RadarModel::new` also fires one immediate check, TS `startUpdateChecks`). Fetch runs on the existing `GITLAB_RUNTIME` tokio runtime; result crosses back over an `async_channel` and lands via `apply_update_result`.
- **`UpdateStatus { Idle, UpToDate, Available(UpdateInfo) }`** on the model; `update_info()` derives `Some` iff `Available` (tray + banner readers unchanged); T13's `set_update_info` scaffolding **removed** (two-sources-of-truth avoided; existing test migrated). TS-parity: a failed fetch collapses to `UpToDate` (`checkForUpdate` never errors) — the notice line will read "Up to date" after a network failure, same semantic as the TS banner-stays-hidden.
- **`current_version()`** reads `GITLABRADAR_VERSION_OVERRIDE` (test/smoke only, documented on the fn) over `CARGO_PKG_VERSION`.
- `send_test_notification` now dispatches `Notice::test()` through the sink (counter kept).

### `src/tray.rs`
- `TrayCallbacks` gained `open_update` (6th reaction). `TrayController::set_update(Option<UpdateInfo>)` stores the state and rebuilds the menu (`tray.set_menu`); `build_menu(Option<&str>)` inserts `"update-available"` → `update_label(version)` = `"Update available: v{version}"` right before "Check for updates…". The pump maps the id to `open_update`, which opens `update_info().url` via `open_url`. Dedup: unchanged `update` skips the rebuild. Unit testable bits (label, detached-controller state) tested; full menu construction needs the main thread (muda), verified live below.

### Wiring
- `main.rs`: `RadarModel::new(polling, config, cx)`; `AppStores` gained `login: Arc<dyn LoginItem>`; boot `sync_from_config` (best-effort, logs on failure); the model observer now pushes `set_status` + `set_update` together; tray `check_updates` callback wired to the real `request_update_check`; `open_update` callback reads the URL from the model.
- `windows/menubar.rs`: `show()` calls `model.on_popup_show(cx)` (throttle makes repeated toggles cheap).
- `windows/prefs.rs` → `general.rs`: `GeneralPageView::new(config, login, model, window, cx)`. Launch-at-login: OS write **first**, config flag persisted **only on success**; failure sets `launch_error` → inline red line `launch-at-startup-error` ("Could not update the login item: …"), switch stays at the OS-backed truth. Updates card: notice line `update-notice` renders nothing while `Idle`, `"Up to date"` on `UpToDate`, `"Update available: v{version}"` on `Available`.

## 2. TDD / test evidence
New tests (all green, 5 stable reruns of touched suites):
- `notify.rs` unit tests: exact-copy checks per event; **exhaustive mask matrix** (all 2⁵ per-kind flag combinations × 5 events + master-off with all toggles on + defaults), `event_url` mapping, `Notice::test()` copy.
- `autolaunch.rs`: stub round-trip (enable→read→disable→read), `sync_from_config` no-write-when-matching (boot idempotence).
- `tests/state.rs`: `consume_events_gates_through_notification_config` (recording sink; exact copy + URL; kind-off and master-off dispatch nothing), `send_test_notification_dispatches_ungated`, `update_check_records_newer_and_older_releases` (injected fetch: v0.3.0 → `Available` + `update_info`; v0.0.1 → `UpToDate` + cleared), `failed_fetch_is_up_to_date_and_popup_show_throttles` (fetch-count spy: popup show fires once, second show inside 10-min throttle does not).
- `tray.rs`: `update_label`, `set_update` state tracking on detached controller.
- `general.rs` UI tests: launch toggle → stub login item enabled + config persisted; failing stub → inline `launch-at-startup-error` element, config and login item unchanged; check-for-updates button with fixture fetch → `update-notice` element appears (Available), then flips to `UpToDate` (element semantics need `.test_support()` — discovered: only opted-in elements register with the gpui observation registry).

**Headless-testing constraint found:** gpui's `TestScheduler` records non-determinism (hard test failure at exit) when a task parked on a channel is woken **from the tokio worker thread**. Fix pattern (now in `tests/state.rs::wait_until` + the two general.rs loops): sleep *before* the first `run_until_parked`, so the instant injected fetch buffers its result before the receiver ever parks — the wake then happens on the test thread. 5/5 stable reruns. (The pre-existing mrs.rs wiremock tests use run_until_parked-first; they kept passing but carry the same latent race — flagging, not touching: outside this task's scope.)

## 3. On-macOS verification (verbatim)
Environment: macOS 26.5.2 (25F84), arm64; `/Applications/GitLabRadar.app` present (the Electron app → bundle `com.tourniercy.gitlabradar`). Temp driver `examples/verify_task22.rs` used, deleted before commit; tray instrumentation added for one smoke run, reverted.

**3.1 Test notification (production `OsSink` path):**
```
dispatching test notification via OsSink…
dispatching gated-style 'Pipeline failed' notification with click URL…
done (banner lifetime elapsed; click-wait thread finished)
```
No banner appeared. `log show --predicate 'process == "usernoted"'`:
```
usernoted: [com.apple.unc:application] Legacy client com.tourniercy.gitlabradar connecting to modern client. You can't mix modern clients with legacy clients. <ClientConnect: ... identifier: com.tourniercy.gitlabradar pid: 69023 ...>
usernoted: [com.apple.unc:application] Denying message 3 from connection <LegacyConnection identifier: com.tourniercy.gitlabradar ...>
```
Identity probes (scratch binary against mac-notification-sys directly):
- `com.apple.Finder` (crate default): `Denying message 3` — denied.
- ad-hoc `/tmp/NotifyProbe.app` (CFBundleIdentifier `com.tourniercy.gitlabradar`, ad-hoc signed) delivering as **itself**: `Denying message 3` — denied.
- `com.apple.Terminal` (responsible process): **accepted** — `Record <NotificationRecord app:"com.apple.Terminal" ... staticCategory:"<LEGACY ...>"> successfully processed by pipeline, scheduled for delivery` + `Delivering ... to [ .alert .lockScreen .notificationCenter ]`, and macOS raised its notification-permission prompt (`askpermissions`). A banner then appears for Terminal-identity delivery (permission granted).
=> Banner visibility is a **platform/crate limitation** (legacy NSUserNotification connection denied for bundle identities on macOS 26; crate returns `Ok(None)` either way, so it is unobservable from our code). Recorded; no fake delivery. Works as designed wherever the legacy connection is accepted (older macOS / responsible-process identity with permission).

**3.2 Launch-at-login (real osascript path):**
```
baseline:    osascript … login items → Garmin Express Service, FigmaAgent, Raycast
enable:      is_enabled before: Ok(false) / set_enabled(true) → is_enabled now: Ok(true)
             osascript … login items → Garmin Express Service, verify_task22, FigmaAgent, Raycast
disable:     is_enabled before: Ok(true) / set_enabled(false) → is_enabled now: Ok(false)
             osascript … login items → Garmin Express Service, FigmaAgent, Raycast   (untoggled after, per brief)
double-off:  set_enabled(false) again → Ok (idempotence guard; pre-guard this errored
             AppleScriptFailed(1) — reproduced, then fixed by the is_enabled-first write)
```
(The item lists under the executable's basename — `verify_task22` for the driver; a packaged build lists under its bundle/executable name, same as Electron's `getPath('exe')` behavior.)

**3.3 Fake update (`GITLABRADAR_VERSION_OVERRIDE`):**
```
./verify_task22 version                      → current_version = 0.2.9
GITLABRADAR_VERSION_OVERRIDE=0.0.1 … version → current_version = 0.0.1
update mode, override 0.0.1 (RadarModel::new, real GitHub fetch, 10 s client):
  UPDATE_STATUS = Available(UpdateInfo { version: "0.2.9", url: "https://github.com/rilcydev/GitLabRadar/releases/tag/v0.2.9" })
  UPDATE_INFO  = Some(UpdateInfo { version: "0.2.9", url: "https://github.com/rilcydev/GitLabRadar/releases/tag/v0.2.9" })
update mode, no override:
  UPDATE_STATUS = UpToDate / UPDATE_INFO = None
GITLABRADAR_SMOKE_SECS=8 GITLABRADAR_VERSION_OVERRIDE=0.0.1 gitlabradar --smoke-tray (tray instrumented for the run):
  SMOKE-VERIFY set_update(None)
  SMOKE-VERIFY set_update(None)
  SMOKE-VERIFY set_update(Some(UpdateInfo { version: "0.2.9", url: "https://github.com/rilcydev/GitLabRadar/releases/tag/v0.2.9" }))
  SMOKE-VERIFY menu entry: Some("Update available: v0.2.9")
  SMOKE-VERIFY set_update(Some(...))   ← deduped: no second rebuild
```
=> The production loop (immediate check in `RadarModel::new` → real GitHub API → `apply_update_result` → tray observe → `set_update` → menu rebuild with "Update available: v0.2.9") fired live. The prefs notice line renders the same `UpdateStatus` (covered by the fixture-driven UI test `check_for_updates_button_renders_result`; the notice shows "Update available: v0.2.9" in that state, "Up to date" otherwise).

## 4. Concerns / notes for the main agent
1. **Notification visibility on macOS 26 is platform-blocked in dev-CLI runs** (see 3.1). The code is correct per the crate's contract; real banners require either an older macOS, the responsible-process identity with permission, or a future UNUserNotificationCenter delivery backend. Logged identity line added for observability.
2. **Up-to-date vs fetch failure collapse** (TS parity): a failed GitHub fetch renders "Up to date" in the prefs notice. Exact TS semantic; noted in case the brief wants a distinct error line later.
3. **`mr_mentioned` flag is dead** (no producing `RadarEvent`) — preserved TS-parity quirk, documented in code.
4. Test-scheduler foreign-wake pattern: new tests use sleep-first polling; the older mrs.rs tests keep their original shape (latent race, not exercised to failure here).
5. `auto-launch` workspace pin is 0.5 (AppleScript `AutoLaunch::new(name, path, use_launch_agent, args)`); 0.6 changed the macOS constructor. If the workspace bumps later, `OsLoginItem::launcher` is the only touch point.
6. Task 24 (packaging) owns: app bundle identity for notifications (own bundle id + TCC prompt) and the launch item's display name.
