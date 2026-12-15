//! The menubar popup: a `WindowKind::PopUp` panel anchored under the status
//! item, hidden — not destroyed — on blur, resized by the user with the size
//! persisted to config (`menubarWindowWidth`/`menubarWindowHeight`).
//!
//! Port of `src/main/tray.ts` `toggleMenuWindow`/`positionWindow` and the
//! `MenubarApp.tsx` outer layout: header with refresh, tab strip with
//! counts, per-tab body placeholders (real tabs: Tasks 17-19) and the
//! footer status row. Submodules: [`fmt`] (formatters ported from
//! `format.ts`) and [`tabs`] (tab kinds, strip, shared scaffolding).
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

use gitlabradar_core::models::ViewMode;
use gitlabradar_core::polling::TrayStatus;
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gpui_kit::prelude::*;
use gpui_kit::{
    actions, component::Theme, div, point, px, size, white, AnyElement, App, Bounds, Context,
    Entity, FocusHandle, FontWeight, Global, KeyBinding, Pixels, Render, Role, SharedString, Size,
    Subscription, TestSupportExt as _, TitlebarOptions, WeakEntity, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};

mod fmt;
mod mrs;
mod pipelines;
mod po;
mod releases;
mod tabs;
mod untag;

use crate::state::RadarModel;
use crate::windows::theme_exact as tx;
use tabs::TabKind;

// Reactions bound on the popup's root element: Esc hides the popup (the
// window stays alive); Cmd+R triggers an immediate poll.
actions!(gitlabradar, [HideMenubar, RefreshRadar]);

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
    /// Opens the popup hidden and registers the Esc and Cmd+R bindings.
    /// Resolves the handle into [`MenubarGlobal`] once the window exists.
    pub fn mount(
        width: f64,
        height: f64,
        config: Arc<ConfigStore>,
        accounts: Arc<AccountsStore>,
        model: Entity<RadarModel>,
        cx: &mut App,
    ) {
        cx.bind_keys([
            KeyBinding::new("escape", HideMenubar, Some(KEY_CONTEXT)),
            KeyBinding::new("cmd-r", RefreshRadar, Some(KEY_CONTEXT)),
        ]);
        let task = gpui_kit::open_window(popup_options(width, height), cx, move |window, cx| {
            cx.new(|cx| {
                MenubarView::new(
                    width,
                    height,
                    Arc::clone(&config),
                    Arc::clone(&accounts),
                    model.clone(),
                    window,
                    cx,
                )
            })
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

/// The popup's root view: header (title + refresh button), tab strip with
/// counts, per-tab body and footer, with the blur-hide, resize-persist and
/// model observers attached.
struct MenubarView {
    focus: FocusHandle,
    /// Logical visibility, mirrored from/to the native panel by
    /// [`show`](Self::show)/[`hide`](Self::hide). Source of truth for the
    /// toggle state machine so headless tests can drive it.
    visible: bool,
    /// Current content size (starts from config, updated on resize).
    size: Size<Pixels>,
    config: Arc<ConfigStore>,
    /// Accounts store; `has_accounts()` gates the tab strip like TSX
    /// `data.hasAccounts` gates `tabsDisplay`.
    accounts: Arc<AccountsStore>,
    /// Live radar state: snapshot reads and the refresh command.
    model: Entity<RadarModel>,
    /// Developer tab currently shown (`activeTab` in `MenubarApp.tsx`).
    active_tab: TabKind,
    persist_scheduled: bool,
    /// Re-renders whenever the engine publishes a new snapshot.
    _model_watch: Option<Subscription>,
    _blur_watch: Option<Subscription>,
    _resize_watch: Option<Subscription>,
}

impl MenubarView {
    fn new(
        width: f64,
        height: f64,
        config: Arc<ConfigStore>,
        accounts: Arc<AccountsStore>,
        model: Entity<RadarModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        // Held for the view's lifetime: dropping a subscription unregisters
        // the observer (and blur-hide / resize-persist / model-watch with it).
        let _blur_watch = Some(cx.observe_window_activation(window, |this, window, cx| {
            this.on_activation_changed(window, cx);
        }));
        let _resize_watch = Some(cx.observe_window_bounds(window, |this, window, cx| {
            this.on_bounds_changed(window, cx);
        }));
        let _model_watch = Some(cx.observe(&model, |_, _, cx| cx.notify()));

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
            accounts,
            model,
            active_tab: TabKind::MergeRequests,
            persist_scheduled: false,
            _model_watch,
            _blur_watch,
            _resize_watch,
        }
    }

    /// Badge counts for the four tabs, straight off the model's snapshots
    /// and the dismissed lists in config (see [`tabs::tab_counts`]).
    fn tab_counts(&self, cx: &Context<Self>) -> [usize; 4] {
        let model = self.model.read(cx);
        let snapshot = model.snapshot();
        let untag = model.untag();
        let config = self.config.get();
        tabs::tab_counts(
            &snapshot,
            &untag,
            &config.dismissed_mrs,
            &config.dismissed_pipelines,
            &config.dismissed_releases,
        )
    }

    /// Dispatches an immediate poll through the model — the refresh button
    /// and the Cmd+R action land here (TS `handleRefresh`).
    fn refresh(&self, cx: &mut Context<Self>) {
        self.model.update(cx, |model, _| model.refresh_now());
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible {
            self.hide(window, cx);
        } else {
            self.show(window, cx);
        }
    }

    /// Shows and re-anchors the panel under the status item, then takes key
    /// focus so Esc reaches the [`HideMenubar`] binding. Also the TS
    /// popup-open update-check hook (`getAvailableUpdate` on open; the model
    /// throttles to TS `CHECK_THROTTLE`, 10 min).
    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.visible = true;
        window.focus(&self.focus, cx);
        self.model.update(cx, |model, cx| model.on_popup_show(cx));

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
        let _theme = Theme::global(cx);
        // `MenubarApp.module.css .header`: 16px 20px padding,
        // `--bg-elevated-menubar`, 1px `--glass-border` bottom; title 15px
        // semibold `--text-primary` (gradient text clip is CSS-only);
        // refresh button 36px square, card bg, glass border, `--radius-md`,
        // `--text-secondary`, purple hover border. The header's CSS
        // `backdrop-filter` blur/saturate is CSS-only.
        div()
            .id("menubar-header")
            .flex()
            .items_center()
            .justify_between()
            .px(px(20.0))
            .py(px(16.0))
            .bg(tx::TOKEN_BG_ELEVATED)
            .border_b_1()
            .border_color(tx::TOKEN_GLASS_BORDER)
            .child(
                div()
                    .text_size(px(15.0))
                    .text_color(tx::TOKEN_TEXT_PRIMARY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("GitLabRadar"),
            )
            .child(
                div()
                    .id("refresh-btn")
                    .test_support()
                    .aria_label("Refresh")
                    .cursor_pointer()
                    .size(px(36.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(tx::RADIUS_MD))
                    .bg(tx::TOKEN_BG_CARD)
                    .border_1()
                    .border_color(tx::TOKEN_GLASS_BORDER)
                    .text_size(px(14.0))
                    .text_color(tx::TOKEN_TEXT_SECONDARY)
                    .hover(move |style| {
                        style
                            .bg(tx::TOKEN_BG_CARD_HOVER)
                            .text_color(tx::TOKEN_TEXT_PRIMARY)
                            .border_color(tx::TOKEN_ACCENT_PURPLE)
                    })
                    // Glyph stands in for the TSX SVG arrow; icons/assets are
                    // wired in Task 23. The spin animation on refresh is
                    // CSS-only.
                    .child("↻")
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
    }

    fn render_tab_strip(&self, counts: [usize; 4], cx: &Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        let view = cx.entity().downgrade();
        tabs::tab_strip(self.active_tab, counts, theme, move |kind, cx| {
            let _ = view.update(cx, |view, cx| {
                view.active_tab = kind;
                cx.notify();
            });
        })
    }

    /// Red banner carrying the poll error; naturally dismissed by the next
    /// successful poll republishing an error-free snapshot.
    fn render_error_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let _theme = Theme::global(cx);
        let error = self.model.read(cx).snapshot().error.clone()?;
        Some(
            div()
                .id("error-banner")
                .test_support()
                .role(Role::Status)
                .aria_label(error.clone())
                .mx(px(20.0))
                .mt(px(8.0))
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(tx::RADIUS_MD))
                .bg(tx::TOKEN_ACCENT_RED)
                .text_color(white())
                .text_size(px(11.0))
                .child(error)
                .into_any_element(),
        )
    }

    fn render_body(&self, _counts: [usize; 4], cx: &Context<Self>) -> impl IntoElement {
        let _theme = Theme::global(cx);
        // `MenubarApp.module.css .content`: 16px 20px padding, scroll-y.
        let body = div()
            .id("menubar-body")
            .flex_1()
            .overflow_y_scroll()
            .px(px(20.0))
            .py(px(16.0));
        if !self.accounts.has_accounts() {
            return body
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(tx::TOKEN_TEXT_SECONDARY)
                        .child("No accounts configured yet."),
                )
                .into_any_element();
        }
        if self.config.get().view_mode == ViewMode::ProductOwner {
            // Task 20: the real PO view (grouped releases, filter, "Load
            // more"); the tab strip is hidden for the mode (TSX
            // `tabsDisplay`). No placeholder anymore.
            return body
                .child(po::render_view(
                    &self.model,
                    Arc::clone(&self.config),
                    Arc::clone(&self.accounts),
                    cx,
                ))
                .into_any_element();
        }
        let content = match self.active_tab {
            // Task 17: the real MR tab (sections, badges, dismiss).
            TabKind::MergeRequests => mrs::render_tab(
                &self.model,
                Arc::clone(&self.config),
                Arc::clone(&self.accounts),
                cx,
            ),
            // Task 18: the real pipelines tab (rows, chips, jobs, dismiss).
            TabKind::Pipelines => pipelines::render_tab(&self.model, Arc::clone(&self.config), cx),
            // Task 19: the real releases tab (sections per project,
            // deployment rows, dismiss) and untag tab (exclusions, commit
            // lists).
            TabKind::Releases => releases::render_tab(&self.model, Arc::clone(&self.config), cx),
            TabKind::Untag => untag::render_tab(&self.model, cx),
        };
        body.child(content).into_any_element()
    }

    /// Footer status row: connection dot plus the "Updated at HH:MM" label
    /// (TSX footer; `fmt::updated_time` ports the TSX `formatUpdatedAt`).
    fn render_footer(&self, cx: &Context<Self>) -> impl IntoElement {
        let _theme = Theme::global(cx);
        let snapshot = self.model.read(cx).snapshot();
        let updated = fmt::updated_time(snapshot.last_updated);
        // `.statusDotConnected` accent-green / `.statusDotError` accent-red /
        // `.statusDotOffline` `--text-muted`; `.statusText` 11px tertiary.
        let dot_color = if snapshot.error.is_some() {
            tx::TOKEN_ACCENT_RED
        } else if snapshot.status == TrayStatus::Gray {
            tx::TOKEN_TEXT_MUTED
        } else {
            tx::TOKEN_ACCENT_GREEN
        };
        div()
            .id("menubar-footer")
            .flex()
            .items_center()
            .px(px(20.0))
            .py(px(14.0))
            .bg(tx::TOKEN_BG_ELEVATED)
            .border_t_1()
            .border_color(tx::TOKEN_GLASS_BORDER)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .id("status-dot")
                            .size(px(8.0))
                            .rounded_full()
                            .bg(dot_color),
                    )
                    .child(
                        div()
                            .id("footer-updated")
                            .test_support()
                            .aria_label(format!("Updated at {updated}"))
                            .text_size(px(11.0))
                            .text_color(tx::TOKEN_TEXT_TERTIARY)
                            .child(format!("Updated at {updated}")),
                    ),
            )
    }
}

impl Render for MenubarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        let counts = self.tab_counts(cx);
        let show_tabs =
            self.accounts.has_accounts() && self.config.get().view_mode == ViewMode::Developer;
        div()
            .id("menubar-root")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &HideMenubar, window, cx| {
                this.hide(window, cx);
            }))
            .on_action(cx.listener(|this, _: &RefreshRadar, _, cx| {
                this.refresh(cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(theme.window_radius)
            .border_1()
            .border_color(tx::TOKEN_GLASS_BORDER)
            .bg(tx::TOKEN_BG_BASE)
            .text_color(tx::TOKEN_TEXT_PRIMARY)
            .child(self.render_header(cx))
            .children(show_tabs.then(|| self.render_tab_strip(counts, cx)))
            .children(self.render_error_banner(cx))
            .child(self.render_body(counts, cx))
            .child(self.render_footer(cx))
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
    use gitlabradar_core::polling::{RadarSnapshot, UntagSnapshot};
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt};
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

    const ACCOUNTS_JSON: &str = r#"{"accounts":[{"id":"a1","name":"Test","instanceUrl":"https://gitlab.example","username":"user","avatarUrl":null,"isActive":true}]}"#;

    /// Fresh per-test store pair (process id keeps parallel tests apart).
    /// Pass `with_account` to pre-seed `accounts.json` — it must land on
    /// disk BEFORE the store loads (the store never re-reads the file).
    fn stores(name: &str, with_account: bool) -> (Arc<ConfigStore>, Arc<AccountsStore>) {
        let dir =
            std::env::temp_dir().join(format!("gitlabradar-menubar-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test data dir");
        if with_account {
            std::fs::write(dir.join("accounts.json"), ACCOUNTS_JSON).expect("accounts fixture");
        }
        (
            Arc::new(ConfigStore::load(&dir).expect("config store loads")),
            Arc::new(AccountsStore::with_keychain(&dir).expect("accounts store loads")),
        )
    }

    /// Engine over an empty data dir (no accounts, no HTTP) wrapped in a
    /// model that never spawns the production pump.
    fn hermetic_model(cx: &mut TestAppContext, name: &str) -> Entity<RadarModel> {
        let handle = gitlabradar_core::polling::spawn(std::env::temp_dir().join(format!(
            "gitlabradar-menubar-model-{name}-{}",
            std::process::id()
        )));
        cx.new(|_| RadarModel::seeded(handle))
    }

    /// Canned radar state: 2 MRs, 1 pipeline, 1 release — the brief's
    /// fixture — plus a fresh `last_updated` so the footer reads "now".
    fn canned_snapshot() -> Arc<RadarSnapshot> {
        use gitlabradar_core::models::Pipeline;
        use tabs::fixtures;
        let mut snapshot = RadarSnapshot::empty();
        // Post-first-poll state (the engine clears `loading` on publish).
        snapshot.loading = false;
        snapshot.merge_requests = vec![fixtures::mr(1), fixtures::mr(2)];
        snapshot.pipelines = vec![Pipeline {
            id: 10,
            ..Default::default()
        }];
        snapshot.releases = vec![fixtures::release(20)];
        Arc::new(snapshot)
    }

    fn canned_untag(snapshot: &RadarSnapshot) -> Arc<UntagSnapshot> {
        use gitlabradar_core::models::UntagProject;
        Arc::new(UntagSnapshot {
            untag_projects: vec![UntagProject::default(), UntagProject::default()],
            excluded_count: 0,
            last_updated: snapshot.last_updated,
            loading: false,
        })
    }

    fn apply_canned(model: &Entity<RadarModel>, cx: &mut impl gpui_kit::AppContext) {
        let snapshot = canned_snapshot();
        let untag = canned_untag(&snapshot);
        model.update(cx, |model, cx| {
            model.apply_snapshots(snapshot, untag, cx);
        });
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
        let accounts = Arc::new(
            AccountsStore::with_keychain(tempfile::tempdir().expect("tempdir").path())
                .expect("accounts store loads"),
        );
        let model = hermetic_model(cx, "hidden");
        let handle = cx.open_window(size(px(500.0), px(650.0)), |window, cx| {
            MenubarView::new(500.0, 650.0, config, accounts, model, window, cx)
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
        let (config, accounts) = stores("toggle", false);
        let model = hermetic_model(cx, "toggle");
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
                    accounts,
                    model,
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
        let (config, accounts) = stores("escape", false);
        let model = hermetic_model(cx, "escape");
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
                    accounts,
                    model,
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

    /// Shell fixture: an account configured so the developer tab strip
    /// shows, plus the model carrying the canned snapshot.
    fn shell_window(
        cx: &mut TestAppContext,
        name: &str,
        configure: impl FnOnce(&ConfigStore),
    ) -> (
        gpui_kit::WindowHandle<MenubarView>,
        Entity<RadarModel>,
        Arc<AccountsStore>,
    ) {
        cx.update(gpui_kit::init);
        let (config, accounts) = stores(name, true);
        configure(&config);
        let model = hermetic_model(cx, name);
        apply_canned(&model, cx);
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
                    Arc::clone(&accounts),
                    model.clone(),
                    window,
                    cx,
                )
            },
        );
        (handle, model, accounts)
    }

    #[gpui_kit::test]
    fn tab_strip_renders_four_tabs_with_snapshot_counts(cx: &mut TestAppContext) {
        let (handle, _model, _accounts) = shell_window(cx, "tabs", |_| {});
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // Four tabs, verbatim labels.
            assert!(window.try_find_by_label("MRs").is_some());
            assert!(window.try_find_by_label("Pipelines").is_some());
            assert!(window.try_find_by_label("Releases").is_some());
            assert!(window.try_find_by_label("Untag").is_some());
            // Counts straight off the canned snapshot (2 MRs / 1 / 1 / 2).
            assert_eq!(window.find("tab-badge-mrs").label(), Some("2"));
            assert_eq!(window.find("tab-badge-pipelines").label(), Some("1"));
            assert_eq!(window.find("tab-badge-releases").label(), Some("1"));
            assert_eq!(window.find("tab-badge-untag").label(), Some("2"));
            // MRs is the active tab; its real body (Task 17) is mounted —
            // the two canned assignee MRs land in one "Assigned" section.
            assert!(window.try_find("mrs-list").is_some());
            assert!(window.try_find("section-assignee-header").is_some());
            assert!(window.try_find("mr-row-1").is_some());
            assert!(window.try_find("mr-row-2").is_some());
            // Footer carries the "Updated at HH:MM" label. The canned
            // snapshot's last_updated is the fixture's "now", so only the
            // shape is pinned here — fmt.rs pins the exact en-US format.
            let label = window
                .find("footer-updated")
                .label()
                .map(|l| l.to_string())
                .expect("footer-updated label");
            let time = label
                .strip_prefix("Updated at ")
                .unwrap_or_else(|| panic!("Updated-at prefix, got {label:?}"));
            assert_eq!(time.len(), 8, "HH:MM AM/PM, got {label:?}");
            assert!(
                time.ends_with(" AM") || time.ends_with(" PM"),
                "got {label:?}"
            );
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn clicking_a_tab_switches_the_active_body(cx: &mut TestAppContext) {
        let (handle, model, _accounts) = shell_window(cx, "switch", |_| {});
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // TabBar children carry integer element ids (their strip index).
            window.click(1usize, cx);
            // Task 18: the real pipelines tab (the canned pipeline 10
            // renders; its empty project fields exercise the title fallback
            // chain's 'Pipeline' step).
            assert!(window.try_find("pipeline-row-10").is_some());
            assert!(window.try_find("tab-body-mrs").is_none());
        })
        .expect("window alive");
        model.update(cx, |model, _| {
            assert_eq!(model.snapshot().pipelines.len(), 1);
        });
        handle
            .update(cx, |view, _, _| {
                assert_eq!(view.active_tab, TabKind::Pipelines);
            })
            .expect("window alive");

        // Task 19: tabs 2/3 mount the real releases/untag bodies over the
        // canned data (1 release in "group/proj", 2 untag projects).
        cx.update_window(handle.into(), |_, window, cx| {
            window.click(2usize, cx);
            assert!(window
                .try_find("section-releases-group/proj-header")
                .is_some());
            assert!(window.try_find("release-row-20").is_some());
            window.click(3usize, cx);
            assert!(window.try_find("untag-list").is_some());
            assert!(window.try_find("untag-row-0").is_some());
            assert!(window.try_find("untag-row-1").is_some());
        })
        .expect("window alive");
        handle
            .update(cx, |view, _, _| assert_eq!(view.active_tab, TabKind::Untag))
            .expect("window alive");
    }

    #[gpui_kit::test]
    fn error_banner_renders_the_poll_error(cx: &mut TestAppContext) {
        let (handle, model, _accounts) = shell_window(cx, "banner", |_| {});
        let mut errored = (*canned_snapshot()).clone();
        errored.error = Some("GitLab unreachable".to_string());
        model.update(cx, |model, cx| {
            model.apply_snapshots(Arc::new(errored), canned_untag(&RadarSnapshot::empty()), cx);
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("error-banner").label(),
                Some("GitLab unreachable")
            );
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn cmd_r_and_the_refresh_button_dispatch_refresh_now(cx: &mut TestAppContext) {
        let (handle, model, _accounts) = shell_window(cx, "refresh", |_| {});
        model.update(cx, |model, _| assert_eq!(model.refresh_requests(), 0));
        // The keymap is registered by `MenubarWindow::mount` in production;
        // the test window is opened directly, so bind it here the same way.
        cx.update(|cx| {
            cx.bind_keys([KeyBinding::new("cmd-r", RefreshRadar, Some(KEY_CONTEXT))]);
        });
        handle
            .update(cx, |view, window, cx| view.show(window, cx))
            .expect("window alive");
        // Cmd+R (root key context, focus taken by `show`).
        cx.update_window(handle.into(), |_, window, cx| {
            window.press("cmd-r", cx);
        })
        .expect("window alive");
        model.update(cx, |model, _| assert_eq!(model.refresh_requests(), 1));
        // The toolbar button runs the same model command.
        cx.update_window(handle.into(), |_, window, cx| {
            window.click("refresh-btn", cx);
        })
        .expect("window alive");
        model.update(cx, |model, _| assert_eq!(model.refresh_requests(), 2));
    }

    #[gpui_kit::test]
    fn po_mode_hides_the_tab_strip_and_mounts_the_po_view(cx: &mut TestAppContext) {
        let (handle, _model, _accounts) = shell_window(cx, "po", |config| {
            config.update(|config| config.view_mode = ViewMode::ProductOwner);
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("menubar-tabs").is_none());
            assert!(window.try_find_by_label("MRs").is_none());
            // Task 20: the placeholder is gone, the real PO view is mounted
            // over the canned release (project "group/proj").
            assert!(window.try_find("po-placeholder").is_none());
            assert!(window.try_find("po-list").is_some());
            assert!(window.try_find("po-project-header-group/proj").is_some());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn no_accounts_hides_the_tab_strip(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (config, accounts) = stores("no-accounts", false);
        let model = hermetic_model(cx, "no-accounts");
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
                    accounts,
                    model,
                    window,
                    cx,
                )
            },
        );
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("menubar-tabs").is_none());
            assert!(window.try_find("po-list").is_none());
        })
        .expect("window alive");
    }
}
