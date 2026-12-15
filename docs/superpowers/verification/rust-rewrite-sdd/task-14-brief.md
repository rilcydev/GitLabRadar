### Task 14: Tray status item

**Files:**
- Create: `src/tray.rs`, `assets/icons/tray-{red,orange,green,gray}{,@2x}.png`
- Modify: `src/main.rs`

**Reference:** `src/main/tray.ts:100-260` (click → show menubar window; right-click → menu: Refresh data, Preferences, Quit; icon update from status), gpui-kit `website/docs/multi-window.md` (status-item/overlay guidance), `tray-host-gpui` README (`Tray::new(cx, TrayOptions...)`, `set_menu`, left-click Action).

**Interfaces:**
- Produces: `TrayController { new(cx: &mut App, open_popup: impl Fn(&mut App), open_prefs: ..., refresh: ..., quit: ...) -> Self, set_status(&self, cx, TrayStatus) }`; menu items: `Refresh`, `Preferences…`, separator, `Check for updates…` (Task 22 wires the badge), separator, `Quit GitLabRadar` — matching TS menu (TS has Refresh/Preferences/Quit; update entry appears in menu when available).
- Icons: generated in Task 26's pipeline; for this task, placeholder 16/32 px circles with the four status colors committed to `assets/icons/` (script comes later; the PNGs here are real files, not placeholders).

- [ ] **Step 1: Implement** tray wiring per `tray-host-gpui` README (left click → `open_popup` action; menu built via `tray_menu`).
- [ ] **Step 2: Verify** — `cargo run -p gitlabradar -- --smoke-tray` (temporary flag, removed in Task 26): status item appears with gray icon, menu opens, Quit works. This is a manual on-macOS check; record result in the task notes. Headless test asserts only `TrayController::set_status` swaps the current icon id (no NSStatusItem in CI).
- [ ] **Step 3: Commit** — `feat(app): tray status item with color icons and native menu`

---

