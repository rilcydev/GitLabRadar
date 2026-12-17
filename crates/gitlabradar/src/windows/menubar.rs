//! The menubar popup: a `WindowKind::PopUp` panel anchored under the status
//! item, hidden — not destroyed — on blur, resized by the user with the size
//! persisted to config (`menubarWindowWidth`/`menubarWindowHeight`).
//!
//! `MenubarApp.tsx` shell: activity, profile switch, developer tabs,
//! scrollable content, connection status and preferences.
//!
//! Lifecycle: `MenubarWindow::mount` opens the panel hidden once and parks
//! the handle in the [`MenubarGlobal`]; every later toggle/show reuses it,
//! so reopening is instant. Because the handle must survive the whole run,
//! the panel is never closed (only `orderOut`-ed) — see [`native`].
//!
//! Anchor to the actual NSStatusItem window, clamped to its display.
//! Without a status item, fall back to the main display's top right.

use std::sync::Arc;
use std::time::Duration;

use gitlabradar_core::models::{Theme as CoreTheme, ViewMode};
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gpui_kit::prelude::*;
use gpui_kit::{
    actions,
    component::{tooltip::Tooltip, Theme},
    div, point, px, relative, size, white, AnyElement, App, Bounds, ClipboardItem, Context, Easing,
    Entity, FocusHandle, FontWeight, Global, KeyBinding, Pixels, Render, Role, ScrollHandle,
    SharedString, Size, Subscription, Task, TestSupportExt as _, TimedTransformation,
    TitlebarOptions, Transformation, WeakEntity, Window, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions,
};

mod fmt;
mod mrs;
mod pipelines;
mod po;
mod releases;
mod tabs;
mod untag;

use crate::state::RadarModel;
use crate::windows::{prefs::PrefsWindow, theme_exact as tx};
use tabs::TabKind;

// Reactions bound on the popup's root element: Esc hides the popup (the
// window stays alive); Cmd+R triggers an immediate poll.
actions!(gitlabradar, [HideMenubar, RefreshRadar]);

/// Key context the Esc binding matches against (the popup's root element).
const KEY_CONTEXT: &str = "Menubar";

pub use gitlabradar_core::models::{DEFAULT_MENUBAR_WINDOW_HEIGHT, DEFAULT_MENUBAR_WINDOW_WIDTH};

const UPDATE_COMMAND: &str = "brew upgrade --cask gitlabradar";
const REFRESH: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M13.65 2.35A8 8 0 1 0 16 8h-2a6 6 0 1 1-1.76-4.24L10 6h6V0l-2.35 2.35z"/></svg>"#;
const UPDATE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 4l-8 8h5v8h6v-8h5z"/></svg>"#;
const SHIMMER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36"><defs><linearGradient id="shine"><stop stop-opacity="0"/><stop offset=".5" stop-opacity=".2"/><stop offset="1" stop-opacity="0"/></linearGradient></defs><rect width="36" height="36" fill="url(#shine)"/></svg>"##;
const PULSE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 14 14"><circle cx="7" cy="7" r="7"/></svg>"#;

fn activity(counts: [usize; 4]) -> String {
    use std::fmt::Write;
    let mut label = String::new();
    for (count, noun) in counts
        .into_iter()
        .zip(["MR", "pipeline", "release", "untag"])
    {
        if count == 0 {
            continue;
        }
        if !label.is_empty() {
            label.push_str(" • ");
        }
        let plural = if count > 1 && noun != "untag" {
            "s"
        } else {
            ""
        };
        write!(label, "{count} {noun}{plural}").unwrap();
    }
    if label.is_empty() {
        label.push_str("No activity");
    }
    label
}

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
    scroll: [ScrollHandle; 5],
    // Only a new radar publication finishes a refresh, not an unrelated
    // model notification (member search, update availability, etc.).
    refreshing: Option<jiff::Timestamp>,
    refresh_tail: Option<Task<()>>,
    copy_confirmation: Option<Task<()>>,
    persist_scheduled: bool,
    _appearance_watch: Subscription,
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
        let _appearance_watch = cx.observe_window_appearance(window, |this, window, cx| {
            if this.config.get().theme == CoreTheme::System {
                Theme::sync_system_appearance(Some(window), cx);
                super::style_controls(cx);
            }
        });
        let _model_watch = Some(cx.observe(&model, |this, model, cx| {
            if this
                .refreshing
                .is_some_and(|start| start != model.read(cx).snapshot().last_updated)
            {
                this.refreshing = None;
                this.refresh_tail = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.refresh_tail = None;
                        cx.notify();
                    });
                }));
            }
            cx.notify();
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
            accounts,
            model,
            active_tab: TabKind::MergeRequests,
            scroll: Default::default(),
            refreshing: None,
            refresh_tail: None,
            copy_confirmation: None,
            persist_scheduled: false,
            _appearance_watch,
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
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        self.refresh_tail = None;
        self.refreshing = Some(model.snapshot().last_updated);
        model.refresh_now();
        cx.notify();
    }

    fn set_profile(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        if self.config.get().view_mode == mode {
            return;
        }
        self.config.update(|config| config.view_mode = mode);
        self.model.update(cx, |model, cx| {
            model.restart_interval();
            cx.notify();
        });
        cx.notify();
    }

    fn copy_update(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(UPDATE_COMMAND.into()));
        let timer = cx.background_executor().timer(Duration::from_secs(2));
        self.copy_confirmation = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.copy_confirmation = None;
                cx.notify();
            });
        }));
        cx.notify();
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
        cx.notify();
        window.focus(&self.focus, cx);
        self.model.update(cx, |model, cx| model.on_popup_show(cx));

        #[cfg(target_os = "macos")]
        if let Some(ns_window) = native::ns_window(window) {
            let width = ns_window.frame().size.width;
            let anchor = match native::anchor(cx, width) {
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
    fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model.update(cx, |model, cx| {
            model.set_po_filter_open(false, cx);
            model.close_member_picker(cx);
            model.close_notes(cx);
        });
        self.visible = false;
        cx.notify();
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

    fn render_update(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let update = self.model.read(cx).update_info()?;
        let url = update.url.clone();
        let label = SharedString::from(format!("Update available: v{}", update.version));
        let copy = if self.copy_confirmation.is_some() {
            "✓ Copied"
        } else {
            "Copy update command"
        };
        Some(
            div()
                .id("update-banner")
                .w_full()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(8.))
                .px(px(14.))
                .py(px(8.))
                .bg(tx::gradient_purple())
                .text_color(white())
                .font_family("Arial")
                .font_weight(FontWeight::SEMIBOLD)
                .child(tx::icon(UPDATE, 14., white()))
                .child(
                    div()
                        .id("update-info")
                        .test_support()
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .cursor_pointer()
                        .text_size(px(12.))
                        .line_height(px(14.))
                        .hover(|style| style.underline())
                        .child(label)
                        .tooltip(|window, cx| {
                            Tooltip::new("See what's new in this release").build(window, cx)
                        })
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
                .child(
                    div()
                        .id("copy-update")
                        .test_support()
                        .role(Role::Button)
                        .aria_label(copy)
                        .flex_shrink_0()
                        .cursor_pointer()
                        .bg(white().opacity(0.18))
                        .rounded(px(tx::RADIUS_SM))
                        .border_1()
                        .border_color(white().opacity(0.5))
                        .px(px(10.))
                        .py(px(4.))
                        .text_size(px(11.))
                        .line_height(px(12.))
                        .hover(|s| s.bg(white().opacity(0.3)))
                        .tooltip(|window, cx| Tooltip::new(UPDATE_COMMAND).build(window, cx))
                        .child(copy)
                        .on_click(cx.listener(|this, _, _, cx| this.copy_update(cx))),
                )
                .into_any_element(),
        )
    }

    fn render_header(&self, counts: [usize; 4], cx: &Context<Self>) -> impl IntoElement {
        let p = tx::palette(Theme::global(cx));
        let subtitle = SharedString::from(activity(counts));
        let spinning = self.visible && (self.refreshing.is_some() || self.refresh_tail.is_some());
        div()
            .id("menubar-header")
            .relative()
            .flex()
            .flex_shrink_0()
            .items_center()
            .px(px(20.))
            .py(px(16.))
            .bg(p.elevated)
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(1.))
                    .bg(p.highlight),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .size(px(36.))
                    .mr(px(14.))
                    .rounded(px(tx::RADIUS_MD))
                    .overflow_hidden()
                    .bg(tx::gradient_purple())
                    .shadow(tx::glow(p, 20.))
                    .when(self.visible, |el| {
                        el.child(
                            tx::icon(SHIMMER, 36., white())
                                .absolute()
                                .inset_0()
                                .with_timed_transformation(
                                    TimedTransformation::new(Duration::from_secs(3))
                                        .from(Transformation::translate(point(px(-36.), px(0.))))
                                        .to(Transformation::translate(point(px(36.), px(0.))))
                                        .with_easing(Easing::EaseInOut)
                                        .with_max_fps(20.),
                                ),
                        )
                    })
                    .child(tx::icon(tx::LOGO, 20., white())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(15.))
                            .line_height(px(22.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.primary)
                            .child("GitLabRadar"),
                    )
                    .child(
                        div()
                            .id("header-subtitle")
                            .test_support()
                            .aria_label(subtitle.clone())
                            .mt(px(1.))
                            .text_size(px(11.))
                            .line_height(px(16.5))
                            .text_color(p.tertiary)
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .id("refresh-btn")
                    .group("refresh-btn")
                    .test_support()
                    .role(Role::Button)
                    .aria_label("Refresh")
                    .cursor_pointer()
                    .size(px(36.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(tx::RADIUS_MD))
                    .bg(p.card)
                    .border_1()
                    .border_color(p.border)
                    .text_color(p.secondary)
                    .hover(move |style| {
                        style
                            .bg(p.card_hover)
                            .text_color(p.primary)
                            .border_color(tx::TOKEN_ACCENT_PURPLE)
                            .shadow(vec![tx::shadow(0., 20., tx::TOKEN_ACCENT_PURPLE_GLOW)])
                    })
                    .tooltip(|window, cx| Tooltip::new("Refresh").build(window, cx))
                    .child(
                        tx::icon(REFRESH, 16., p.secondary)
                            .group_hover("refresh-btn", move |s| s.text_color(p.primary))
                            .when(spinning, |icon| {
                                icon.with_timed_transformation(
                                    TimedTransformation::rotation(
                                        Duration::from_millis(800),
                                        Transformation::default(),
                                    )
                                    .with_easing(Easing::EaseInOut)
                                    .with_max_fps(30.),
                                )
                            }),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
    }

    fn render_profiles(&self, mode: ViewMode, cx: &Context<Self>) -> impl IntoElement {
        let p = tx::palette(Theme::global(cx));
        let profiles = [
            ("profile-developer", "Developer", ViewMode::Developer),
            (
                "profile-product-owner",
                "Product Owner",
                ViewMode::ProductOwner,
            ),
        ];
        div()
            .id("profile-nav")
            .flex()
            .flex_shrink_0()
            .gap(px(6.))
            .pt(px(8.))
            .pb(px(12.))
            .px(px(20.))
            .bg(p.elevated)
            .border_b_1()
            .border_color(p.border)
            .children(profiles.into_iter().map(|(id, label, profile)| {
                let active = mode == profile;
                div()
                    .id(id)
                    .test_support()
                    .role(Role::Button)
                    .aria_label(label)
                    .aria_selected(active)
                    .flex_1()
                    .min_w_0()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .rounded(px(tx::RADIUS_MD))
                    .border_1()
                    .font_family("Arial")
                    .text_size(px(12.))
                    .line_height(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .when(active, |el| {
                        // GPUI paints the shadow through transparent fills.
                        // Cover its center with the color of the navigation bar.
                        el.bg(p.base.blend(p.elevated))
                            .text_color(tx::TOKEN_ACCENT_PURPLE)
                            .border_color(tx::TOKEN_ACCENT_PURPLE)
                            .shadow(vec![
                                tx::shadow(0., 0., tx::TOKEN_ACCENT_PURPLE).spread_radius(px(1.)),
                                tx::shadow(0., 16., tx::TOKEN_ACCENT_PURPLE_GLOW),
                            ])
                    })
                    .when(!active, |el| {
                        el.bg(p.card)
                            .border_color(p.border)
                            .text_color(p.secondary)
                            .hover(move |s| {
                                s.bg(p.card_hover)
                                    .text_color(p.primary)
                                    .border_color(tx::TOKEN_ACCENT_PURPLE.opacity(0.3))
                            })
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_profile(profile, cx)))
            }))
    }

    fn render_tab_strip(
        &self,
        counts: [usize; 4],
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let theme = Theme::global(cx);
        let view = cx.entity().downgrade();
        let compact = window.viewport_size().width < px(450.);
        tabs::tab_strip(self.active_tab, counts, compact, theme, move |kind, cx| {
            let _ = view.update(cx, |view, cx| {
                view.active_tab = kind;
                cx.notify();
            });
        })
    }

    fn render_body(&self, mode: ViewMode, cx: &Context<Self>) -> impl IntoElement {
        let scroll = if mode == ViewMode::ProductOwner {
            4
        } else {
            self.active_tab.ix()
        };
        let body = div()
            .id("menubar-body")
            .flex_1()
            .min_h_0()
            .overflow_x_hidden()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[scroll])
            .px(px(20.))
            .py(px(16.));
        if mode == ViewMode::ProductOwner {
            return body.child(po::render_view(
                &self.model,
                Arc::clone(&self.config),
                Arc::clone(&self.accounts),
                cx,
            ));
        }
        let content = match self.active_tab {
            TabKind::MergeRequests => mrs::render_tab(
                &self.model,
                Arc::clone(&self.config),
                Arc::clone(&self.accounts),
                cx,
            ),
            TabKind::Pipelines => pipelines::render_tab(&self.model, Arc::clone(&self.config), cx),
            TabKind::Releases => releases::render_tab(&self.model, Arc::clone(&self.config), cx),
            TabKind::Untag => untag::render_tab(&self.model, cx),
        };
        body.child(content)
    }

    fn render_footer(&self, cx: &Context<Self>) -> impl IntoElement {
        let p = tx::palette(Theme::global(cx));
        let snapshot = self.model.read(cx).snapshot();
        let updated = if snapshot.loading {
            SharedString::new_static("Not connected")
        } else {
            SharedString::from(format!(
                "Updated at {}",
                fmt::updated_time(snapshot.last_updated)
            ))
        };
        let dot = if snapshot.loading {
            p.muted
        } else if snapshot.error.is_some() {
            tx::TOKEN_ACCENT_RED
        } else {
            tx::TOKEN_ACCENT_GREEN
        };
        let indicator = div()
            .id("status-dot")
            .relative()
            .size(px(8.))
            .rounded_full()
            .bg(dot)
            .when(self.visible && !snapshot.loading, |el| {
                el.child(
                    tx::icon(PULSE, 14., dot)
                        .absolute()
                        .top(px(-3.))
                        .left(px(-3.))
                        .with_timed_transformation(
                            TimedTransformation::new(Duration::from_secs(2))
                                .from(Transformation::alpha(0.3))
                                .to(Transformation::alpha(0.).with_scaling(size(1.5, 1.5)))
                                .alternate()
                                .with_easing(Easing::EaseInOut)
                                .with_max_fps(20.),
                        ),
                )
            });
        let status = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(indicator)
            .child(
                div()
                    .id("footer-updated")
                    .test_support()
                    .aria_label(updated.clone())
                    .text_size(px(11.))
                    .line_height(px(16.5))
                    .text_color(p.tertiary)
                    .child(updated),
            );
        // Keep the poll error readable without inserting an extra banner
        // between the tabs and their scrollable content.
        let status = if let Some(error) = &snapshot.error {
            let error = SharedString::from(error.clone());
            status
                .id("error-banner")
                .test_support()
                .role(Role::Status)
                .aria_label(error.clone())
                .tooltip(move |window, cx| Tooltip::new(error.clone()).build(window, cx))
                .into_any_element()
        } else {
            status.into_any_element()
        };
        div()
            .id("menubar-footer")
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .px(px(20.))
            .py(px(14.))
            .bg(p.elevated)
            .border_t_1()
            .border_color(p.border)
            .child(status)
            .child(
                div()
                    .id("prefs-link")
                    .test_support()
                    .role(Role::Button)
                    .aria_label("Preferences")
                    .cursor_pointer()
                    .px(px(12.))
                    .py(px(6.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tx::TOKEN_ACCENT_PURPLE)
                    .rounded(px(tx::RADIUS_SM))
                    .bg(tx::TOKEN_ACCENT_PURPLE.opacity(0.1))
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .hover(|s| {
                        s.bg(tx::TOKEN_ACCENT_PURPLE.opacity(0.2))
                            .border_color(tx::TOKEN_ACCENT_PURPLE.opacity(0.3))
                    })
                    .child("Preferences")
                    .on_click(|_, _, cx| PrefsWindow::open(cx)),
            )
    }
}

impl Render for MenubarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        let p = tx::palette(theme);
        let counts = self.tab_counts(cx);
        let has_accounts = self.accounts.has_accounts();
        let mode = if has_accounts {
            self.config.get().view_mode
        } else {
            self.active_tab = TabKind::MergeRequests;
            ViewMode::Developer
        };
        div()
            .id("menubar-root")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &HideMenubar, window, cx| {
                let dismissed = this.model.update(cx, |model, cx| {
                    if model.po_filter_open() {
                        model.set_po_filter_open(false, cx);
                    } else if model.member_picker().is_some() {
                        model.close_member_picker(cx);
                    } else if model.notes_panel().is_some() {
                        model.close_notes(cx);
                    } else {
                        return false;
                    }
                    true
                });
                if dismissed {
                    window.focus(&this.focus, cx);
                } else {
                    this.hide(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &RefreshRadar, _, cx| {
                this.refresh(cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .relative()
            .bg(p.base)
            .text_color(p.primary)
            .font_family(".SystemUIFont")
            .text_size(px(13.))
            .line_height(relative(1.5))
            .child(tx::mesh(theme, false))
            .children(self.render_update(cx))
            .child(self.render_header(counts, cx))
            .children(has_accounts.then(|| self.render_profiles(mode, cx)))
            .children(
                (has_accounts && mode == ViewMode::Developer)
                    .then(|| self.render_tab_strip(counts, window, cx)),
            )
            .child(self.render_body(mode, cx))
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
    pub(super) fn anchor(cx: &gpui_kit::App, window_width: f64) -> Option<NSPoint> {
        let mtm = MainThreadMarker::new()?;
        let status_window = crate::tray::macos::status_window(cx)?;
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
    fn footer_reports_the_poll_error(cx: &mut TestAppContext) {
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
    fn changing_profiles_preserves_the_developer_tab_and_updates_the_store(
        cx: &mut TestAppContext,
    ) {
        let (handle, model, _) = shell_window(cx, "profiles", |_| {});
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("header-subtitle").label(),
                Some("2 MRs • 1 pipeline • 1 release • 2 untag")
            );
            window.click(1usize, cx);
            window.click("profile-product-owner", cx);
            assert!(window.try_find("menubar-tabs").is_none());
            assert!(window.try_find("po-list").is_some());
        })
        .expect("window alive");
        handle
            .update(cx, |view, _, _| {
                assert_eq!(view.config.get().view_mode, ViewMode::ProductOwner);
            })
            .expect("window alive");
        cx.update_window(handle.into(), |_, window, cx| {
            window.click("profile-product-owner", cx);
            window.click("profile-developer", cx);
            assert!(window.try_find("pipeline-row-10").is_some());
        })
        .expect("window alive");
        model.update(cx, |model, _| {
            assert_eq!(model.interval_restart_requests(), 2)
        });
    }

    #[gpui_kit::test]
    fn update_command_copies_and_resets_the_confirmation(cx: &mut TestAppContext) {
        let (handle, model, _) = shell_window(cx, "update-copy", |_| {});
        model.update(cx, |model, cx| {
            model.apply_update_result(
                Some(gitlabradar_core::models::UpdateInfo {
                    version: "0.3.0".into(),
                    url: "https://github.com/rilcydev/GitLabRadar/releases/tag/v0.3.0".into(),
                }),
                cx,
            );
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("update-info").label(),
                Some("Update available: v0.3.0")
            );
            window.click("copy-update", cx);
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .as_deref(),
                Some("brew upgrade --cask gitlabradar")
            );
            assert_eq!(window.find("copy-update").label(), Some("✓ Copied"));
        })
        .expect("window alive");
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("copy-update").label(),
                Some("Copy update command")
            );
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn po_filter_dismisses_before_the_popup_and_does_not_reopen_on_profile_change(
        cx: &mut TestAppContext,
    ) {
        let (handle, _, _) = shell_window(cx, "po-dismiss", |config| {
            config.update(|config| config.view_mode = ViewMode::ProductOwner);
        });
        cx.update(|cx| cx.bind_keys([KeyBinding::new("escape", HideMenubar, Some(KEY_CONTEXT))]));
        handle
            .update(cx, |view, window, cx| view.show(window, cx))
            .unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("po-project-filter", cx);
            assert!(window.try_find("po-filter-options").is_some());
            window.press("escape", cx);
            assert!(window.try_find("po-filter-options").is_none());
            window.click("po-project-filter", cx);
            window.click("po-project-filter", cx);
            assert!(window.try_find("po-filter-options").is_none());
            window.click("po-project-filter", cx);
            window.click("profile-developer", cx);
            window.click("profile-product-owner", cx);
            assert!(window.try_find("po-filter-options").is_none());
        })
        .unwrap();
        handle
            .update(cx, |view, _, _| assert!(view.visible))
            .unwrap();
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
                    model.clone(),
                    window,
                    cx,
                )
            },
        );
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("menubar-tabs").is_none());
            assert!(window.try_find("profile-developer").is_none());
            assert!(window.try_find("po-list").is_none());
            assert_eq!(window.find("header-subtitle").label(), Some("No activity"));
            assert_eq!(window.find("prefs-link").label(), Some("Preferences"));
            assert_eq!(window.find("footer-updated").label(), Some("Not connected"));
        })
        .expect("window alive");
        model.update(cx, |model, cx| {
            let mut settled = RadarSnapshot::empty();
            settled.loading = false;
            let untag = canned_untag(&settled);
            model.apply_snapshots(Arc::new(settled), untag, cx);
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("add-account-btn").label(),
                Some("Configure GitLab")
            );
        })
        .expect("window alive");
    }
}
