//! The menubar popup: a `WindowKind::PopUp` panel anchored under the status
//! item, hidden — not destroyed — on blur, resized by the user with the size
//! persisted to config (`menubarWindowWidth`/`menubarWindowHeight`).
//!
//! Port of `src/main/tray.ts` `toggleMenuWindow`/`positionWindow` and the
//! `MenubarApp.tsx` outer layout (header placeholder + empty tab strip +
//! empty body; Task 16 fills the tab strip).
//!
//! Lifecycle: `MenubarWindow::mount` opens the panel hidden once and parks
//! the handle in the [`MenubarGlobal`]; every later toggle/show reuses it,
//! so reopening is instant. Because the handle must survive the whole run,
//! the panel is never closed (only `orderOut`-ed) — see [`native`].
//!
//! Anchoring: tray-icon keeps its `NSStatusItem` private, so the status
//! item's window (`NSStatusBarWindow`, the window AppKit wraps every status
//! button in — our process owns exactly one) is found by enumeration in
//! `NSApp.windows` and its frame read via objc2-app-kit. Frame equals the
//! `NSStatusBarButton`'s screen rect, matching Electron's
//! `tray.getBounds()` anchor math: centered under the icon, just below the
//! menu bar, clamped to the item's screen visible frame. Fallback when the
//! status window cannot be found: top-right of the main screen, just below
//! the menu bar (logged to stderr, mirroring the briefing's fallback).

use std::sync::Arc;
use std::time::Duration;

use gitlabradar_core::store::ConfigStore;
use gpui_kit::prelude::*;
use gpui_kit::{
    actions, component::Theme, div, point, px, size, App, Bounds, Context, FocusHandle, Global,
    KeyBinding, Pixels, Render, SharedString, Size, Subscription, TitlebarOptions, WeakEntity,
    Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};

// The Esc reaction: hides the popup (the window stays alive).
actions!(gitlabradar, [HideMenubar]);

/// Key context the Esc binding matches against (the popup's root element).
const KEY_CONTEXT: &str = "Menubar";

/// Config defaults, mirroring Electron's `menuWindowSize` fallback.
pub const DEFAULT_MENUBAR_WINDOW_WIDTH: f64 = 420.0;
pub const DEFAULT_MENUBAR_WINDOW_HEIGHT: f64 = 560.0;

/// Sizing envelope, mirroring the Electron BrowserWindow constraints
/// (minWidth/minHeight/maxWidth/maxHeight). The min is enforced by the
/// window itself, the max by the native panel (Task 15 parity with
/// `tray.ts`).
pub const MIN_MENUBAR_WINDOW_WIDTH: f64 = 400.0;
pub const MIN_MENUBAR_WINDOW_HEIGHT: f64 = 400.0;
pub const MAX_MENUBAR_WINDOW_WIDTH: f64 = 800.0;
pub const MAX_MENUBAR_WINDOW_HEIGHT: f64 = 900.0;

/// Trailing debounce for size persistence: one config write per resize
/// gesture, not one per frame.
const PERSIST_DEBOUNCE: Duration = Duration::from_millis(300);

/// Handle over the app's single menubar popup (window kept alive for the
/// whole run). Stored in the [`MenubarGlobal`]; `toggle`/`show` are the
/// entry points wired to the tray menu and the single-instance ping.
#[derive(Clone)]
pub struct MenubarWindow {
    /// The popup's root view. The window itself is gpui-kit's `Root`
    /// wrapper (its typed handle is unreachable), so operations run through
    /// the view entity: `WeakEntity::update_in` leases the view inside the
    /// window's context without double-leasing the `Root` root view.
    view: WeakEntity<MenubarView>,
}

/// Global slot keeping the popup handle alive; `None` while the window is
/// still opening (mount resolves asynchronously).
pub struct MenubarGlobal(Option<MenubarWindow>);

impl Global for MenubarGlobal {}

impl MenubarWindow {
    /// Opens the popup hidden and registers the Esc binding. Resolves the
    /// handle into [`MenubarGlobal`] once the window exists.
    pub fn mount(width: f64, height: f64, config: Arc<ConfigStore>, cx: &mut App) {
        cx.bind_keys([KeyBinding::new("escape", HideMenubar, Some(KEY_CONTEXT))]);
        let task = gpui_kit::open_window(popup_options(width, height), cx, move |window, cx| {
            cx.new(|cx| MenubarView::new(width, height, Arc::clone(&config), window, cx))
        });
        cx.spawn(async move |cx| {
            let Ok((_handle, view)) = task.await else {
                return;
            };
            let view = view.downgrade();
            cx.update(move |cx| {
                cx.set_global(MenubarGlobal(Some(MenubarWindow { view })));
            });
        })
        .detach();
    }

    /// The mounted popup, if its window has finished opening.
    fn get(cx: &mut App) -> Option<Self> {
        cx.try_global::<MenubarGlobal>()?.0.clone()
    }

    /// Runs `f` on the root [`MenubarView`]; no-op if the window closed.
    fn update_view(
        &self,
        cx: &mut App,
        f: impl FnOnce(&mut MenubarView, &mut Window, &mut Context<MenubarView>),
    ) {
        let _ = self.view.update_in(cx, f);
    }

    /// Tray menu / single-instance ping reaction: visible → hide, hidden →
    /// show (re-anchored under the status item), like Electron's
    /// `toggleMenuWindow`.
    pub fn toggle(cx: &mut App) {
        let Some(this) = Self::get(cx) else {
            return;
        };
        this.update_view(cx, MenubarView::toggle);
    }

    /// Shows (and re-anchors) the popup; no-op while already shown.
    pub fn show(cx: &mut App) {
        let Some(this) = Self::get(cx) else {
            return;
        };
        this.update_view(cx, MenubarView::show);
    }

    /// Whether the popup window finished opening.
    pub fn is_mounted(cx: &App) -> bool {
        cx.try_global::<MenubarGlobal>()
            .is_some_and(|g| g.0.is_some())
    }
}

/// `WindowOptions` for the popup: borderless-looking (`appears_transparent`
/// titlebar — the only way this gpui grants a user-resizable window), an
/// `NSPanel` via [`WindowKind::PopUp`] (becomes key without activating the
/// app, the menubar-popup behavior), transparent background so the rounded
/// content draws over the desktop. `show: false` — visibility is managed by
/// [`MenubarView::show`]/[`hide`](MenubarView::hide) after anchoring.
pub fn popup_options(width: f64, height: f64) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(width as f32), px(height as f32)),
        })),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::new_static("GitLabRadar")),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        focus: true,
        show: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: true,
        is_minimizable: false,
        window_min_size: Some(size(
            px(MIN_MENUBAR_WINDOW_WIDTH as f32),
            px(MIN_MENUBAR_WINDOW_HEIGHT as f32),
        )),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    }
}

/// Clamps a configured size into the Electron envelope (hand-edited
/// `config.json` should not be able to open an absurd popup).
pub fn clamped_size(config_width: f64, config_height: f64) -> (f64, f64) {
    (
        config_width.clamp(MIN_MENUBAR_WINDOW_WIDTH, MAX_MENUBAR_WINDOW_WIDTH),
        config_height.clamp(MIN_MENUBAR_WINDOW_HEIGHT, MAX_MENUBAR_WINDOW_HEIGHT),
    )
}

/// The popup's root view: placeholder shell (header + empty tab strip +
/// empty body) with the blur-hide and resize-persist observers attached.
struct MenubarView {
    focus: FocusHandle,
    /// Logical visibility, mirrored from/to the native panel by
    /// [`show`](Self::show)/[`hide`](Self::hide). Source of truth for the
    /// toggle state machine so headless tests can drive it.
    visible: bool,
    /// Current content size (starts from config, updated on resize).
    size: Size<Pixels>,
    config: Arc<ConfigStore>,
    persist_scheduled: bool,
    _blur_watch: Option<Subscription>,
    _resize_watch: Option<Subscription>,
}

impl MenubarView {
    fn new(
        width: f64,
        height: f64,
        config: Arc<ConfigStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        // Held for the view's lifetime: dropping a subscription unregisters
        // the observer (and blur-hide / resize-persist with it).
        let _blur_watch = Some(cx.observe_window_activation(window, |this, window, cx| {
            this.on_activation_changed(window, cx);
        }));
        let _resize_watch = Some(cx.observe_window_bounds(window, |this, window, cx| {
            this.on_bounds_changed(window, cx);
        }));

        // The transparent-titlebar trick keeps the standard buttons around;
        // a menubar popup wants none of them.
        #[cfg(target_os = "macos")]
        if let Some(ns_window) = native::ns_window(window) {
            native::hide_traffic_lights(&ns_window);
            native::clamp_resizable_size(&ns_window);
        }

        Self {
            focus,
            visible: false,
            size: size(px(width as f32), px(height as f32)),
            config,
            persist_scheduled: false,
            _blur_watch,
            _resize_watch,
        }
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible {
            self.hide(window, cx);
        } else {
            self.show(window, cx);
        }
    }

    /// Shows and re-anchors the panel under the status item, then takes key
    /// focus so Esc reaches the [`HideMenubar`] binding.
    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.visible = true;
        window.focus(&self.focus, cx);

        #[cfg(target_os = "macos")]
        if let Some(ns_window) = native::ns_window(window) {
            let width = ns_window.frame().size.width;
            let anchor = match native::anchor(width) {
                Some(anchor) => anchor,
                None => match native::fallback_anchor(width) {
                    Some(anchor) => {
                        eprintln!(
                            "gitlabradar: menubar: status item window not found; \
                             anchoring to the main screen top-right"
                        );
                        anchor
                    }
                    None => return,
                },
            };
            native::show_panel(&ns_window, anchor);
        }
    }

    /// Orders the panel out; the window (and its GPUI state) stays alive so
    /// reopening is instant.
    fn hide(&mut self, window: &mut Window, _cx: &mut Context<Self>) {
        self.visible = false;
        #[cfg(target_os = "macos")]
        if let Some(ns_window) = native::ns_window(window) {
            native::hide_panel(&ns_window);
        }
    }

    /// Blur reaction: clicking elsewhere hides the popup (Electron's
    /// `on('blur', () => hide())`). Guarded by `visible` so the resign-key
    /// storm triggered by our own `orderOut` cannot loop.
    fn on_activation_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() && self.visible {
            self.hide(window, cx);
        }
    }

    /// Resize reaction: track the size and persist it (debounced) to the
    /// config store, as Electron persisted `menuWindowSize` on `resize`.
    fn on_bounds_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let viewport = window.viewport_size();
        self.size = Size {
            width: viewport.width.round(),
            height: viewport.height.round(),
        };
        if self.persist_scheduled {
            return;
        }
        self.persist_scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PERSIST_DEBOUNCE).await;
            let _ = this.update(cx, |this, _cx| {
                this.persist_scheduled = false;
                let width = f64::from(this.size.width);
                let height = f64::from(this.size.height);
                this.config.update(|config| {
                    config.menubar_window_width = width;
                    config.menubar_window_height = height;
                });
            });
        })
        .detach();
    }

    fn render_header(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        div()
            .id("menubar-header")
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.colors.border)
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(theme.colors.foreground)
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child("GitLabRadar"),
            )
            // Status dot placeholder; Task 16 replaces the header with the
            // account avatar/status row from `MenubarApp.tsx`.
            .child(
                div()
                    .id("menubar-header-status")
                    .size(px(8.0))
                    .rounded_full()
                    .bg(theme.colors.muted_foreground),
            )
    }

    fn render_tab_strip(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        div()
            .id("menubar-tabs")
            .flex()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme.colors.border)
        // Empty until Task 16 mounts the tab strip.
    }

    fn render_body(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        div()
            .id("menubar-body")
            .flex_1()
            .overflow_y_scroll()
            .p_3()
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(theme.colors.muted_foreground)
                    .child("No accounts configured yet."),
            )
    }
}

impl Render for MenubarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        div()
            .id("menubar-root")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &HideMenubar, window, cx| {
                this.hide(window, cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(theme.window_radius)
            .border_1()
            .border_color(theme.colors.border)
            .bg(theme.colors.background)
            .child(self.render_header(cx))
            .child(self.render_tab_strip(cx))
            .child(self.render_body(cx))
    }
}

#[cfg(target_os = "macos")]
mod native {
    use objc2::rc::Retained;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSScreen, NSView, NSWindow, NSWindowButton};
    use objc2_foundation::{NSPoint, NSSize};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle, WindowHandle as RawWindowHandleOf};

    use gpui_kit::Window;

    /// The panel's native `NSWindow` (an `NSPanel` for `WindowKind::PopUp`),
    /// reached through the standard raw-window-handle path: gpui's content
    /// view → its window.
    pub(super) fn ns_window(window: &Window) -> Option<Retained<NSWindow>> {
        // `Window` has an inherent `window_handle` (the gpui handle), so the
        // raw-window-handle trait methods are called fully qualified.
        let win: RawWindowHandleOf<'_> = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(handle) = win.as_raw() else {
            return None;
        };
        // SAFETY: `ns_view` points at the live GPUI content view (an NSView
        // subclass) for the duration of the call; retaining it keeps the
        // object alive past the raw borrow.
        let view = unsafe { Retained::<NSView>::retain(handle.ns_view.as_ptr().cast()) }?;
        view.window()
    }

    /// Hides the close/minimize/zoom buttons the transparent titlebar keeps
    /// around — a menubar popup has no use for them.
    pub(super) fn hide_traffic_lights(ns_window: &NSWindow) {
        for role in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(button) = ns_window.standardWindowButton(role) {
                button.setHidden(true);
            }
        }
    }

    /// Enforces the Electron `maxWidth`/`maxHeight` envelope natively (gpui
    /// options only carry a minimum).
    pub(super) fn clamp_resizable_size(ns_window: &NSWindow) {
        ns_window.setContentMaxSize(NSSize::new(
            super::MAX_MENUBAR_WINDOW_WIDTH,
            super::MAX_MENUBAR_WINDOW_HEIGHT,
        ));
    }

    /// Screen point (AppKit global coordinates, bottom-left origin) for the
    /// popup's top-left corner: centered under the status item, just below
    /// the menu bar, clamped to the item's screen visible frame — the
    /// `positionWindow` math from `tray.ts` in AppKit coordinates.
    ///
    /// The status item's window is found by class-name enumeration over our
    /// own process's windows: tray-icon keeps the `NSStatusItem` private,
    /// but AppKit hosts every status button in a private
    /// `NSStatusBarWindow` owned by the creating process (ours owns
    /// exactly one). Its frame wraps the `NSStatusBarButton`, so it
    /// matches Electron's `tray.getBounds()`.
    pub(super) fn anchor(window_width: f64) -> Option<NSPoint> {
        let mtm = MainThreadMarker::new()?;
        let app = NSApplication::sharedApplication(mtm);
        let status_window = app
            .windows()
            .into_iter()
            .find(|window| window.class().name() == c"NSStatusBarWindow")?;
        let screen = status_window
            .screen()
            .or_else(|| NSScreen::mainScreen(mtm))?;
        Some(anchored_point(status_window.frame(), &screen, window_width))
    }

    /// Fallback anchor: top-right of the main screen, just below the menu
    /// bar (`visibleFrame` bottom edge = menu bar bottom).
    pub(super) fn fallback_anchor(window_width: f64) -> Option<NSPoint> {
        let mtm = MainThreadMarker::new()?;
        let screen = NSScreen::mainScreen(mtm)?;
        let visible = screen.visibleFrame();
        let width = window_width.min(visible.size.width);
        Some(NSPoint::new(
            visible.origin.x + visible.size.width - width,
            visible.origin.y + visible.size.height,
        ))
    }

    /// Centers `button_rect` horizontally and floats the popup directly
    /// below it, clamped into the screen's visible frame. The popup's
    /// top-left lands on the button's bottom edge: Electron's
    /// `y = trayBounds.y + trayBounds.height` (top-left, y-down) is the
    /// frame origin (bottom edge) in AppKit's y-up coordinates.
    fn anchored_point(
        button_rect: objc2_foundation::NSRect,
        screen: &NSScreen,
        width: f64,
    ) -> NSPoint {
        let visible = screen.visibleFrame();
        let width = width.min(visible.size.width);
        let x = button_rect.origin.x + button_rect.size.width / 2.0 - width / 2.0;
        let x = x
            .max(visible.origin.x)
            .min(visible.origin.x + (visible.size.width - width).max(0.0));
        let y = button_rect.origin.y.max(visible.origin.y);
        NSPoint::new(x, y)
    }

    /// Moves the panel under the status item and orders it in as the key
    /// window (non-activating: the app does not come forward, the panel
    /// does — that is what lets click-elsewhere blur it shut). The app is
    /// activated so keyboard input reaches the panel even when the popup
    /// was opened from the ping path.
    pub(super) fn show_panel(ns_window: &NSWindow, top_left: NSPoint) {
        ns_window.setFrameTopLeftPoint(top_left);
        ns_window.makeKeyAndOrderFront(None);
        if let Some(mtm) = MainThreadMarker::new() {
            NSApplication::sharedApplication(mtm).activate();
        }
    }

    /// `orderOut` without `close`: the window stays alive for an instant
    /// reopen (there is no gpui-level hide, and destroying would drop the
    /// whole GPUI window state).
    pub(super) fn hide_panel(ns_window: &NSWindow) {
        ns_window.orderOut(None);
    }
}

#[cfg(not(target_os = "macos"))]
mod native {
    // Anchoring/hiding are AppKit-specific; non-macOS builds compile with
    // the logical state machine intact and no native calls (the panel would
    // stay at its creation bounds). Linux lands with the Wayland work.
    use gpui_kit::Window;

    pub(super) fn ns_window(_window: &Window) -> Option<()> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::TestAppContext;

    fn store(width: f64, height: f64) -> Arc<ConfigStore> {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = ConfigStore::load(dir.path()).expect("config store loads");
        store.update(|config| {
            config.menubar_window_width = width;
            config.menubar_window_height = height;
        });
        Arc::new(store)
    }

    #[test]
    fn popup_options_set_kind_bounds_and_resizability() {
        let options = popup_options(DEFAULT_MENUBAR_WINDOW_WIDTH, DEFAULT_MENUBAR_WINDOW_HEIGHT);
        assert_eq!(options.kind, WindowKind::PopUp);
        assert!(options.is_resizable);
        assert!(!options.is_movable);
        assert!(!options.is_minimizable);
        assert!(!options.show);
        let Some(WindowBounds::Windowed(bounds)) = options.window_bounds else {
            panic!("window bounds must be set");
        };
        assert_eq!(bounds.size.width, px(DEFAULT_MENUBAR_WINDOW_WIDTH as f32));
        assert_eq!(bounds.size.height, px(DEFAULT_MENUBAR_WINDOW_HEIGHT as f32));
        assert_eq!(
            options.window_min_size,
            Some(size(
                px(MIN_MENUBAR_WINDOW_WIDTH as f32),
                px(MIN_MENUBAR_WINDOW_HEIGHT as f32)
            ))
        );
    }

    #[test]
    fn clamped_size_keeps_the_electron_envelope() {
        assert_eq!(clamped_size(420.0, 560.0), (420.0, 560.0));
        assert_eq!(clamped_size(100.0, 5000.0), (400.0, 900.0));
    }

    #[gpui_kit::test]
    fn view_is_hidden_at_construction_with_configured_size(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let config = store(500.0, 650.0);
        let handle = cx.open_window(size(px(500.0), px(650.0)), |window, cx| {
            MenubarView::new(500.0, 650.0, config, window, cx)
        });
        handle
            .update(cx, |view, _window, _cx| {
                assert!(!view.visible);
                assert_eq!(view.size.width, px(500.0));
                assert_eq!(view.size.height, px(650.0));
                assert!(view._blur_watch.is_some());
                assert!(view._resize_watch.is_some());
            })
            .expect("window alive");
    }

    #[gpui_kit::test]
    fn toggle_show_and_blur_drive_the_visible_state(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let config = store(DEFAULT_MENUBAR_WINDOW_WIDTH, DEFAULT_MENUBAR_WINDOW_HEIGHT);
        let handle = cx.open_window(
            size(
                px(DEFAULT_MENUBAR_WINDOW_WIDTH as f32),
                px(DEFAULT_MENUBAR_WINDOW_HEIGHT as f32),
            ),
            |window, cx| {
                MenubarView::new(
                    DEFAULT_MENUBAR_WINDOW_WIDTH,
                    DEFAULT_MENUBAR_WINDOW_HEIGHT,
                    config,
                    window,
                    cx,
                )
            },
        );
        handle
            .update(cx, |view, window, cx| {
                assert!(!view.visible);
                view.show(window, cx);
                assert!(view.visible);
                // Show is idempotent while visible.
                view.show(window, cx);
                assert!(view.visible);
                // Blur (deactivation) hides while visible…
                view.on_activation_changed(window, cx);
                assert!(!view.visible);
                // …and is a no-op while hidden (no hide-of-hide loop).
                view.on_activation_changed(window, cx);
                assert!(!view.visible);
                // Toggle reopens…
                view.toggle(window, cx);
                assert!(view.visible);
                // …and hides again.
                view.toggle(window, cx);
                assert!(!view.visible);
            })
            .expect("window alive");
    }

    #[gpui_kit::test]
    fn escape_hides_the_popup(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            cx.bind_keys([KeyBinding::new("escape", HideMenubar, Some(KEY_CONTEXT))]);
        });
        let config = store(DEFAULT_MENUBAR_WINDOW_WIDTH, DEFAULT_MENUBAR_WINDOW_HEIGHT);
        let handle = cx.open_window(
            size(
                px(DEFAULT_MENUBAR_WINDOW_WIDTH as f32),
                px(DEFAULT_MENUBAR_WINDOW_HEIGHT as f32),
            ),
            |window, cx| {
                MenubarView::new(
                    DEFAULT_MENUBAR_WINDOW_WIDTH,
                    DEFAULT_MENUBAR_WINDOW_HEIGHT,
                    config,
                    window,
                    cx,
                )
            },
        );
        handle
            .update(cx, |view, window, cx| view.show(window, cx))
            .expect("window alive");
        // `render_frame`/`press` lease the root view for drawing, so they
        // must run through `update_window` (no root-view borrow): the Esc
        // listener re-updates the root view itself.
        cx.update_window(handle.into(), |_, window, cx| {
            window.press("escape", cx);
        })
        .expect("window alive");
        handle
            .update(cx, |view, _, _| assert!(!view.visible))
            .expect("window alive");
    }
}
