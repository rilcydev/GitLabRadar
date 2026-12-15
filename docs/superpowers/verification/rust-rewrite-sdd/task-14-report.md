# Task 14 Report: Tray status item

Commit: `feat(app): tray status item with color icons and native menu` (branch `rust`, after 2e1f57d)

## Deliverables

- `crates/gitlabradar/src/tray.rs` — `TrayController` (`new` / `detached` / `status` / `set_status`), `TrayCallbacks`, `TrayGlobal` (app-lifetime slot, `Entity<TrayController>`), `icon_for(TrayStatus)`, GPUI action `OpenTrayPopup`.
- `assets/icons/tray-{red,orange,green,gray}{,@2x}.png` — real 16×16 / 32×32 RGBA PNGs (filled circle + darker ring, 4× supersampled AA), TS palette (red 255,57,46 · orange 255,150,0 · green 46,197,92 · gray 142,142,147). Generator was throwaway (Python stdlib, deleted). NOTE: these overwrite the TS app's MR-glyph PNGs at the same paths (SVGs untouched) — the rewrite plan owns `assets/icons/` from here; a legacy TS build would now ship circles.
- `crates/gitlabradar/src/main.rs` — `mount_tray(cx)` at the Task 14 marker: builds the controller, parks it in `TrayGlobal`, observes `AppState.model` and mirrors `snapshot().status` into the tray (initial value + on every notify). Callbacks: `refresh` → `RadarModel::refresh_now` (real), `quit` → `cx.quit()` (real), `open_popup`/`open_prefs`/`check_updates` → stderr log until Tasks 15/19/22.
- `--smoke-tray` flag (temporary, Task 24 removes): full boot over a hermetic temp data dir (no real data/lock/network), tray mounted, status flipped gray→green through the model 1 s in, quits after 3 s (`GITLABRADAR_SMOKE_SECS` overrides — needed for the automated menu interaction below).
- Tests in `crates/gitlabradar/tests/state.rs` (2 new).

## Fork API discoveries (rev bf9bf7da, vendored checkout)

- `Tray::new(cx: &mut App, TrayOptions) -> Result<Tray, TrayError>`; builder: `TrayOptions::builder("com.tourniercy.gitlabradar.tray").with_left_click(..).with_tooltip(..).with_icon(..).build()`. `Tray` is `!Send`, cheaply cloneable; dropping the last handle cancels its two driver tasks → the controller must outlive the run closure (hence the global).
- Left click: host `LeftClick::Action(AnyAction)` (`AnyAction = Arc<dyn gpui::Action + Send + Sync>`) → core `LeftClick::Dispatch` → macOS wires `statusItemClicked:` + `sendActionOn(LeftMouseUp)`; host dispatches via `cx.dispatch_action`. Fixed at creation.
- Menu: `tray.set_menu(cx, tray_menu(|m| …))`; items take a GPUI action (`m.action`) **or** a plain callback (`m.callback(label, Box<dyn FnMut(&mut App) + Send>)` — used here). Separators via `m.separator()`. macOS `set_menu` → `status_item.setMenu(Some(...))`.
- **macOS click semantics (material divergence from the plan's assumption):** an `NSStatusItem` runs menu *or* button action per click, not both. `create_backend` with `Dispatch` does `setMenu(None)`, but the later `set_menu` call re-attaches the `NSMenu` → all clicks open the menu → the left-click action is unreachable. The fork README/demo comment ("the menu is also available via right click") does **not** hold on macOS; `Tray::show_menu()` is `UnsupportedPlatform` there. This is a real fork limitation, not a wiring bug. Recorded empirically below.
- **Icons: `set_icon` takes raw sRGBA, not PNG bytes.** `TrayIconImage::new(width, height, scale, rgba)` validates `rgba.len() == width*height*4`, but all three backends treat the bytes as `pixel_width(=width*scale) × pixel_height` (Linux `IconPixmap`, Windows `Icon::from_rgba`, macOS `NSBitmapImageRep` + `copy_nonoverlapping(rgba.len())`). At scale ≥ 2 the byte accounting is internally inconsistent (macOS would fill ¼ of the buffer; Linux/Windows see a length mismatch) → **the fork's multi-scale icons are broken at this rev**. Only the 16×16 scale-1 PNG is embedded; the `@2x` files remain committed for Task 23. macOS sizes the `NSImage` logically from `width()/height()` (16 pt) — correct bar height on Retina, slightly soft without a 2x variant.
- App templates (`cx.on_action::<OpenTrayPopup>`) receive the tray's left-click dispatch through the normal GPUI action pipeline (no window needed — global action listener).

## TDD evidence

- Red: added the 2 tests first → `error[E0432]: could not find tray in gitlabradar`.
- Green: `cargo test --workspace` → all suites pass, including `tray_icons_decode_as_single_scale_bitmaps` (all four PNGs decode to 16×16 scale-1 non-template bitmaps, opaque center, 4 distinct colors) and `tray_set_status_swaps_icon_and_ignores_repeats` (`detached()` controller: Gray→Green→repeat no-op→Red).
- `cargo fmt --all -- --check` clean; `cargo clippy --workspace --all-targets -- -D warnings` clean; `--version` and `--smoke` unchanged (smoke exits 0).

## On-macOS observations (verbatim, macOS 26, arm64, Retina 3024×1964)

Run: `GITLABRADAR_SMOKE_SECS=90 ./target/debug/gitlabradar --smoke-tray`, driven via AppleScript System Events (screen-recording permission is missing in this environment, so no screenshots; all observations are AX + process + log evidence):

- Boot log: **empty** — no `tray unavailable`, no `tray icon update failed` (tray created; both the initial gray and the post-flip green `set_icon` succeeded).
- Status item: `menu bar item 1 of menu bar 1 of process "gitlabradar"` exists; `position {9084, 0}` (multi-display desktop), `size {34, 24}` (standard 24 pt bar), `description "status menu"`, AX action `AXPress`.
- Click (AXPress) on the item → **native menu opened** with exactly:
  `Refresh`, `Preferences…`, *(separator → `missing value`)*, `Check for updates…`, *(separator)*, `Quit GitLabRadar` — the 5 specified entries + 2 separators.
- Left-click popup callback: **did not fire** — no `tray popup requested` line in the log (menu intercepts clicks; see fork semantics above).
- Menu item `Quit GitLabRadar` clicked → `pgrep` confirms `PROCESS EXITED (Quit worked)` — menu callback → `cx.quit()` works end-to-end.
- Gray→green icon swap: not visually verifiable (no screen-recording permission); `set_icon` reported no error and the app kept running 40+ s past the flip.

## Concerns / decisions needed from the controller

1. **Left click vs native menu on macOS (fork limitation, pre-authorized BLOCKED path).** The smoke spec's "left-click fires the popup callback" and "menu opens" are mutually exclusive on macOS with this fork when both are configured; the menu wins. Current code keeps the TS-faithful priority (menu attached, `OpenTrayPopup` dispatched as action for the platform case where both work — Linux keeps menu on right-click with action on activation). Options: (a) accept for now — Task 15's popup then needs another trigger on macOS; (b) Task-scoped redesign to `tray-icon` 0.20 (`show_menu_on_left_click(false)` gives exactly left-click event + right-click menu on macOS); (c) patch the fork's macOS backend (subclass the status item button, right-click → menu, left-click → action). Ruling needed before Task 15.
2. `@2x` icons unusable at runtime until the fork fixes multi-scale byte accounting (or we pass pre-scaled pixels as width×scale with scale 1, losing the logical-size hint).
3. `assets/icons/tray-*.png` overwrite affects legacy TS builds (icons become circles instead of the MR glyph) — assumed intended per plan ownership of the path; flag if not.

## Checks to run after merge

`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` (green at commit time); manual `cargo run -p gitlabradar -- --smoke-tray` shows the status item.

---

# Fix round (controller ruling): tray-icon + menu-first UX

Ruling: replace the tray-host-gpui fork with `tray-icon` for the spec UX split; if the split is unreachable, fall back to menu-first ("Open GitLabRadar" first menu item → open_popup), NSEvent global monitor rejected.

## What was tried on macOS 26 (all verified empirically, AX + CGEvent-posted clicks + stderr probes)

1. **tray-icon 0.24.2 as intended** (`with_menu_on_left_click(false)` + attached menu): menu attaches, but tray-icon's click view (`TaoTrayTarget`, a subview of the status button) never receives mouse events — it is framed with the button's **window-space** frame *inside the button itself* (tray-icon 0.24.2 `platform_impl/macos/mod.rs`, `create()` + `update_dimensions()`), so hit-testing misses it. Evidence: zero `TrayIconEvent`s across the full item width with and without a menu; its `Enter`/`Leave` tracking events DO fire (tracking areas live in window space, where the wrong frame accidentally lands). Re-framing the subview to the button bounds (objc2 probe) did not make clicks arrive either — the status item never hit-tests into the button's subviews on this OS.
2. **Button target/action bridge** (`button.setTarget/setAction(trayClicked:)` + `cell.sendActionOn(LeftMouseUp|RightMouseUp)`): wiring verified by readback (`action=Some("trayClicked:") target_set=true`) and a `performClick` self-test that fired the full chain (handler → async_channel → gpui main-thread pump → callback). Real mouse clicks: action never dispatched, with and without an attached menu. gpui's `GPUIApplication` does not override `sendEvent:` (checked) — not the blocker.
3. **Classic AppKit recipe** (menu attached + action + `sendActionOn(LeftMouseUp)` → left = action, right = menu): fails here — the attached menu swallows every click on macOS 26; no action fired.

(The muda `MenuEvent` path works flawlessly through all of this: "Quit GitLabRadar" → MenuEvent → pump → callback → `cx.quit()` → clean exit, verified repeatedly.)

## Shipped design (menu-first, controller-approved fallback)

- Menu attached → any click pops it natively. Entries: **Open GitLabRadar** (id `open` → `open_popup`; the Task 15 popup toggle) / ─ / Refresh (`refresh` → `RadarModel::refresh_now`) / Preferences… (`open_prefs`) / ─ / Check for updates… (`check_updates`) / ─ / Quit GitLabRadar (`quit` → `cx.quit()`).
- Activations: `MenuEvent::set_event_handler` → `async_channel` (handler is `Send + Sync`, `AsyncApp` is not) → gpui main-thread pump task → callbacks. The TrayIconEvent path was removed entirely (dead on macOS; would double-fire on Linux where tray-icon also pops the menu on left click).
- objc2 bridge and its deps removed after the fallback made them dead code — tray-icon + muda only.
- **UX deviation (recorded per ruling):** left click opens the menu instead of toggling the popup; the popup opens via the menu's first entry. Revisit if the fork/tray-icon ever ship working click events on macOS 26, or in a later task that owns the click UX.

## Fix-round artifacts

- Icons moved to `assets/icons/tray/` (circles); the legacy TS glyph PNGs are restored at `assets/icons/tray-*.png` from the pre-Task-14 tree (checksums verified against the parent commit).
- `@2x` is now used directly: tray-icon re-encodes the 32×32 to `NSImage` at 18 pt — Retina-crisp; the tray fork's scale-2 bug is moot.
- Tests: `tray_icons_decode_as_distinct_32px_bitmaps` (unit, in `tray.rs`; all four PNGs decode 32×32, opaque center, four distinct colors) and `tray_set_status_swaps_icon_and_ignores_repeats` (headless id swap). `cargo test --workspace` all green; clippy `-D warnings` clean; fmt clean.

## Fix-round on-macOS observations (verbatim, same environment, AX + CGEvent clicks)

- Boot log: empty except smoke lines — no `tray unavailable`, no `tray icon update failed` (gray set at creation, green flip through the model mid-run both succeeded).
- Status item: `position {906, 4} size {36, 24}`, `description "status menu"`.
- Real (CGEvent) click on the item → native menu opens; AX enumeration verbatim: `Open GitLabRadar, missing value, Refresh, Preferences…, missing value, Check for updates…, missing value, Quit GitLabRadar` (6 entries, 3 separators).
- `click menu item "Open GitLabRadar"` → log line: `gitlabradar: tray popup requested (window lands in Task 15)` — the open_popup callback fired end-to-end.
- `click menu item "Quit GitLabRadar"` → `PROCESS EXITED (Quit worked)`; smoke run itself exited `exit 0`.
- Left-vs-right discrimination: unreachable on macOS 26 through tray-icon (documented above) — menu opens for both.
