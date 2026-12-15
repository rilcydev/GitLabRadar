### Task 22: Notifications + auto-launch + update surfacing

**Files:**
- Create: `src/notify.rs`, `src/autolaunch.rs`
- Modify: `src/state.rs` (consume `RadarEvent`s), `src/main.rs`, prefs General (test button, update check button)

**Reference:** `src/main/services/notifications.ts` (copy: titles/bodies exactly — "New MR assigned", "You have been mentioned", "Pipeline started/failed/succeeded", "MR approved: {approver} approved: {title}"; click → `shell.openExternal(webUrl)`), `src/main/services/autolaunch.ts` (login item semantics: `openAsHidden`), `src/main/services/updateChecker.ts` (6 h timer + on popup open).

**Interfaces:**
- Produces: `notify::dispatch(event: &RadarEvent, cfg: &NotificationConfig)` — gated by master + per-type flags; `mac_notification_sys::notify(title, body, ...) ` with default click-to-open (mac-notification-sys supports buttons/default action — if click-through URL is not supported by the crate, open the URL on notification activation via its `delivery`/`activate` API; if the crate cannot do it, fall back to opening on send-time is NOT acceptable — instead document the limitation in the task and keep activation a stretch, do not fake it); `send_test_notification()`; `autolaunch::{set_enabled(bool), is_enabled()} -> bool` via `auto-launch` crate (app name GitLabRadar, `--hidden` arg no-op since tray-only anyway); update loop in `state.rs`: check on popup open + every 6 h, store `Option<UpdateInfo>` in `RadarModel`, tray menu "Update available: vX" item opening the release URL.

- [ ] **Step 1: Unit-test gating logic** (pure function mapping event+config → Option<(&str title, &str body)>): all 6 flags on/off combos; master off → None for everything.
- [ ] **Step 2: Implement** dispatch + autolaunch + update loop.
- [ ] **Step 3: On-macOS verification**: trigger a test notification; toggle launch-at-login and observe System Settings > Login Items; fake an update by lowering app version via env override (`GITLABRADAR_VERSION_OVERRIDE`, test-only). Record.
- [ ] **Step 4: Commit** — `feat(app): native notifications, auto-launch, update surfacing`

---

