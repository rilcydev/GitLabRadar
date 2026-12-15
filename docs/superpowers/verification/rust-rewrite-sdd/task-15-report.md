# Task 15 Report: Popup window shell

**Status:** DONE — commit `3e626b6aa8` on `rust` (parent `4e067cf`), 8 paths, one commit.

## API discoveries (all verified in vendored sources)

gpui 0.3.0 / gpui_platform_macos 0.3.0 / gpui-kit 1.0.0:

| Concern | Verified API |
|---|---|
| Popup kind | `WindowKind::PopUp` (platform.rs:3073) → macOS creates an **`NSPanel` with `NonactivatingPanel`** style mask (gpui_platform_macos `window.rs:1076`) — becomes key without activating the app; exactly the menubar-popup behavior. |
| Hide-without-destroy | **Does not exist in gpui.** `PlatformWindow` exposes activate/minimize/zoom only; `visibility()` is read-only (occlusion-derived). Chosen rule: **keep-alive via native `orderOut:`** through raw-window-handle (`HasWindowHandle::window_handle(win).ok()?.as_raw()` → `RawWindowHandle::AppKit.ns_view` → `NSView::window()` → `NSWindow::orderOut(None)`); reopen = `setFrameTopLeftPoint` + `makeKeyAndOrderFront` on the same window. `on_window_should_close` returning false is NOT enough (nothing to hide with). gpui's `Window` has an *inherent* `window_handle()` (returns the gpui `AnyWindowHandle`) that shadows the trait method — the raw-window-handle one must be called fully qualified, and the borrow accessor is `.as_raw()`, not `.raw_window_handle()`. |
| Blur observation | `Context::<T>::observe_window_activation(window, cb)` (app/context.rs:410) — fired from `windowDidBecomeKey/ResignKey` (macos `window_did_change_key_status`). Subscriptions must be **held** (dropping detaches). Sibling: `observe_window_bounds` (resize), `observe_window_visibility`. |
| Resizable "borderless" | gpui only adds `NSWindowStyleMask::Resizable` when `titlebar: Some(_)` (macos `window.rs:1057-1075`); `titlebar: None` is hard-nonresizable. So the popup uses `TitlebarOptions { appears_transparent: true }` (gpui then sets transparent titlebar + hidden title itself) and the traffic lights are hidden natively (`standardWindowButton(...).setHidden(true)`) — Electron `titleBarStyle:'hidden' + hiddenTrafficLights` recipe. Max size enforced natively (`setContentMaxSize`), min via `WindowOptions.window_min_size`. |
| Rounded/transparent | `WindowOptions.window_background: WindowBackgroundAppearance::Transparent` + rounded root div (`theme.window_radius`); `WindowKind::PopUp` panels draw with shadow. |
| gpui-kit window root | `gpui_kit::open_window` wraps the built view in `base::Root` — the window root is `Root`, so a typed `WindowHandle<V>` is unreachable (the returned `AnyWindowHandle` carries Root's TypeId; `downcast` fails). Fix: keep the returned `Entity<V>` as `WeakEntity<V>` and drive ops via **`WeakEntity::update_in(cx, f)`** (goes through `with_window`, no root lease). |
| Harness dispatch | `WindowHandle::update` leases the root view; `window.render_frame`/`press` re-lease it for drawing → double-lease panic. Dispatch/press/render in tests must go through `AppContext::update_window` (no root borrow). Production key events don't have this problem. |
| Actions | gpui_kit `actions!(ns, [T])` — namespace is a **stringified single ident**, never path-resolved; `KeyBinding::new("escape", HideMenubar, Some("Menubar"))` + `.key_context("Menubar").track_focus(&focus)` + `.on_action(cx.listener(...))`. |
| objc2 stack | Lock already had `objc2 0.6.5`, `objc2-app-kit 0.3.2`, `objc2-foundation 0.3.2` (gpui side) — our deps (`objc2 = "0.6"`, `objc2-app-kit = "0.3.2"` with NSApplication/NSScreen/NSView/NSWindow features, foundation `NSGeometry`, `raw-window-handle = "0.6"`) **reuse those entries** (lock diff: 5 lines, no new versions; the pre-existing `objc2 0.5.3`/`app-kit 0.2.2` pair belongs to accesskit and is untouched). |

## Anchor path chosen

**Primary path is live: status-item enumeration.** tray-icon keeps its `NSStatusItem` private (no accessor), so the code enumerates `NSApplication::windows()` for the class name `NSStatusBarWindow` — the private AppKit window hosting every status button; our process owns exactly one (tray-icon's). Its frame wraps the `NSStatusBarButton`, equivalent to Electron's `tray.getBounds()`. Math ported from `tray.ts positionWindow` into AppKit y-up coordinates: x = center under the button clamped to the screen `visibleFrame`; **y = button frame `origin.y`** (Electron's `trayBounds.y + trayBounds.height` in y-down space *is* the frame origin in y-up space — an off-by-button-height bug was caught by arithmetic before commit). Fallback (top-right of main screen, below the menu bar) is implemented, logged to stderr when hit, and was never exercised live.

## On-macOS observations (hermetic `HOME=/tmp/t15home`, so no real data/network)

- Tray menu enumerates as before (T14): `Open GitLabRadar, '', Refresh, Preferences…, '', Check for updates…, '', Quit GitLabRadar`; System Events clicked `menu bar item 1` → `Open GitLabRadar` and the callback fired.
- Status item AX frame `pos={906,4} size={36,24}`; display 1512×982 pt with a **33 pt** menu bar (CGWindowList layer-25 status windows: Y=0, H=33).
- UDS ping: second instance `exit=0`; toggle ran each time — first ping took the show branch, second the hide branch (state machine verified live both ways).
- Native window frame after show (probed, and again +2 s — stable): `origin=(714,389) size=(420,560) content=(420,560) scale=2` → top-left in y-down space = **(714, 33)**: x is *exactly* centered under the AX button (906+18−210), y is *exactly* the menu-bar bottom (33). `setFrameTopLeftPoint` anchoring verified.
- **Open discrepancy:** CGWindowList reports the same (single) window as `{X:718, Y:78, W:379, H:505}` — ~9.8 % smaller and offset vs the NSWindow frame, stable over minutes, one display, one process. `NSWindow.frame()` (what AppKit/gpui lay out against) and kCGWindowBounds disagree on this macOS 26 build; `screencapture` is blocked here by TCC ("could not create image from display"), so which one is *visually* real needs one human eyeball or a screen-recording-granted run. System Events also lists **0 windows** for the process while the panel is shown (non-activating panels are invisible to its window list) — don't rely on AX for panel checks.
- Esc/click-elsewhere/resize could not be driven end-to-end by automation: System Events `click at` errors (-25200), no pyobjc/CGEvent for synthetic clicks, no keystroke path to a background app. Their wiring is covered headlessly (see below); live confirmation is a manual 30-second check: tray → Open GitLabRadar → click elsewhere → Esc → drag-resize → relaunch.

## TDD evidence

- Core config fields: tests updated first → `cargo test -p gitlabradar-core --test config_store` **FAIL, 8 compile errors** (`unknown field menubar_window_width/height`) → implemented → **5/5 green** (defaults 420.0/560.0, partial-legacy defaults, camelCase round-trip `menubarWindowWidth/Height` + reload).
- New headless tests (`#[gpui_kit::test]`, all green): `popup_options_set_kind_bounds_and_resizability` (PopUp, resizable, show:false, bounds from constants, min size), `clamped_size_keeps_the_electron_envelope` (400…800 × 400…900), `view_is_hidden_at_construction_with_configured_size` (visible=false, size 500×650 from a real ConfigStore, blur+resize subscriptions held), `toggle_show_and_blur_drive_the_visible_state` (show → visible, idempotent show, deactivation hides, hide-of-hide no-op, toggle reopens and hides), `escape_hides_the_popup` (real keybinding dispatch: Esc → HideMenubar → hidden).
- Full workspace: **100 passed / 0 failed** (17 binaries); `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo fmt --all --check` clean.

## Substitutions / deviations

1. **`WeakEntity<MenubarView>` in `MenubarWindow` instead of a typed `WindowHandle`** — forced by the gpui-kit Root wrapper (see discoveries); ops go through `update_in`.
2. **Native `orderOut`/`makeKeyAndOrderFront`/`setFrameTopLeftPoint`/`setContentMaxSize`/traffic-light hiding** — no gpui APIs exist for hide, native reposition, max size, or button hiding.
3. **`show()` also calls `NSApp.activate()`** so keyboard (Esc) reaches the panel when the popup was opened by the ping path from the background; Electron's tray popups take focus the same way.
4. **Resize persist is debounced (300 ms)** — `ConfigStore::update` writes the file per call; gpui fires bounds events per frame during a drag (the TS app wrote per event to localStorage, which has no such cost).
5. **Esc listener is a plain `cx.listener` on the root div** (no defer) — re-entrancy is a harness-only artifact, handled in the test by dispatching via `update_window`.
6. `--smoke`/`--smoke-tray` untouched (menubar mounts only in the real `run()`); the old "Task 15" marker comment in `run()` is replaced by the real `mount_menubar(cx)` + `spawn_ping_listener(cx)` calls.

## Concerns for the reviewer

1. The CGWindowList bounds mismatch above — if the panel truly presents at 379×505 @(718,78), something system-side rescales non-activating panels on this build and the anchor/size needs revisiting; if it presents at the native frame, everything is exact. One screenshot closes this.
2. Esc only reaches the panel while our app is active (non-activating panel + background app: keystrokes go to the active app). Menu-opened popups have the app active; ping-opened ones activate it via `NSApp.activate()`.
3. A toggle in the first ~50 ms after boot (window still opening) is a silent no-op.
4. Linux/Windows: `native` module compiles to `None` stubs (window would open at creation bounds, never hidden) — intentional; macOS is the target until the Linux packaging task.
