### Task 15: Popup window shell

**Files:**
- Create: `src/windows/menubar.rs`
- Modify: `src/main.rs`, `src/tray.rs`

**Reference:** `src/main/tray.ts:124-230` (position under status item, blur → hide, resize → persist, reopen), `src/renderer/windows/menubar/MenubarApp.tsx` (window layout: header with account avatar/status, tab strip, scroll body), gpui-kit `WindowOptions` / overlay window examples.

**Interfaces:**
- Produces: `MenubarWindow` — borderless popup window (`WindowKind::PopUp`), rounded, positioned under the status item (frame via `objc2_app_kit::NSStatusBarButton` through the tray handle; fallback: `NSScreen` main-screen top-right), width/height persisted to config keys `menubarWindowWidth`/`menubarWindowHeight` (new config fields, defaults 420×560), hidden on blur (window kept alive), `Esc` hides, `MenubarWindow::toggle(cx)`, `show(cx)` with re-anchor; the UDS ping listener (Task 13) calls `toggle` on receipt.
- Config addition (Task 3 struct): `menubar_window_width: f64`, `menubar_window_height: f64` with serde defaults — add in this task to `AppConfig` + a round-trip test line.

- [ ] **Step 1: Implement** window shell with header + empty tab strip + empty body; blur-hide via `on window should close`/blur observation per gpui overlay examples.
- [ ] **Step 2: Verify on macOS** — `cargo run`: tray click opens anchored panel under the icon; click elsewhere hides it; resize → relaunch keeps size. Record observations.
- [ ] **Step 3: Headless test** — window kind/bounds set from config on construction; blur handler registered (assert via test harness hooks).
- [ ] **Step 4: Commit** — `feat(app): anchored, resizable, blur-hiding popup window`

---

