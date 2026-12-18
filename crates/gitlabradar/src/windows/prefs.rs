//! The preferences window: a separate `WindowKind::Normal` window
//! ("GitLabRadar - Preferences", Electron parity 700×500, min 600×400) with
//! a three-page sidebar (Accounts, Projects, General, in TSX
//! `PreferencesApp.tsx` `NAV_ITEMS` order), ported page by page in the
//! [`accounts`], [`projects`] and [`general`] submodules.
//!
//! Lifecycle mirrors the menubar popup: `PrefsWindow::open` (the tray
//! "Preferences…" reaction) mounts the window once and parks the handle in
//! [`PrefsGlobal`]; later opens focus the existing window instead of stacking
//! a second one (TS `showPreferencesWindow`). Unlike the popup the window is
//! a plain closable Normal window — closing it drops the view, so a stale
//! global entry is detected (weak upgrade fails) and the next open remounts.
//!
//! Theme: the configured theme is applied at boot (`main`); the General
//! page re-applies it live on change through [`windows::apply_theme`].

use std::sync::Arc;

use crate::state::{AppState, RadarModel};
use crate::windows::theme_exact as tx;
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::Theme;
use gpui_kit::{
    black, div, px, size, white, AnyElement, App, AppContext as _, ClickEvent, Context, ElementId,
    Entity, FocusHandle, FontWeight, Global, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, TitlebarOptions, WeakEntity, Window, WindowBounds, WindowKind,
    WindowOptions,
};

mod accounts;
mod general;
mod projects;

/// Window geometry, mirroring the Electron `BrowserWindow` options in
/// `tray.ts` `showPreferencesWindow` (width/height/minWidth/minHeight).
pub const DEFAULT_PREFS_WINDOW_WIDTH: f64 = 700.0;
pub const DEFAULT_PREFS_WINDOW_HEIGHT: f64 = 500.0;
pub const MIN_PREFS_WINDOW_WIDTH: f64 = 600.0;
pub const MIN_PREFS_WINDOW_HEIGHT: f64 = 400.0;

/// Window title, verbatim from `tray.ts` (`title: 'GitLabRadar - Preferences'`).
pub const PREFS_WINDOW_TITLE: &str = "GitLabRadar - Preferences";

/// Original 24×24 SVG paths from `PreferencesApp.tsx` `NAV_ITEMS`.
const NAV_ACCOUNTS_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 12c2.21 0 4-1.79 4-4s-1.79-4-4-4-4 1.79-4 4 1.79 4 4 4zm0 2c-2.67 0-8 1.34-8 4v2h16v-2c0-2.66-5.33-4-8-4z"/></svg>"#;
const NAV_PROJECTS_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M20 6h-8l-2-2H4c-1.1 0-1.99.9-1.99 2L2 18c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V8c0-1.1-.9-2-2-2zm0 12H4V8h16v10z"/></svg>"#;
const NAV_GENERAL_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M19.14 12.94c.04-.31.06-.63.06-.94 0-.31-.02-.63-.06-.94l2.03-1.58c.18-.14.23-.41.12-.61l-1.92-3.32c-.12-.22-.37-.29-.59-.22l-2.39.96c-.5-.38-1.03-.7-1.62-.94l-.36-2.54c-.04-.24-.24-.41-.48-.41h-3.84c-.24 0-.43.17-.47.41l-.36 2.54c-.59.24-1.13.57-1.62.94l-2.39-.96c-.22-.08-.47 0-.59.22L2.74 8.87c-.12.21-.08.47.12.61l2.03 1.58c-.04.31-.06.63-.06.94s.02.63.06.94l-2.03 1.58c-.18.14-.23.41-.12.61l1.92 3.32c.12.22.37.29.59.22l2.39-.96c.5.38 1.03.7 1.62.94l.36 2.54c.05.24.24.41.48.41h3.84c.24 0 .44-.17.47-.41l.36-2.54c.59-.24 1.13-.56 1.62-.94l2.39.96c.22.08.47 0 .59-.22l1.92-3.32c.12-.22.07-.47-.12-.61l-2.01-1.58zM12 15.6c-1.98 0-3.6-1.62-3.6-3.6s1.62-3.6 3.6-3.6 3.6 1.62 3.6 3.6-1.62 3.6-3.6 3.6z"/></svg>"#;

fn page_icon(kind: PageKind) -> &'static [u8] {
    match kind {
        PageKind::Accounts => NAV_ACCOUNTS_SVG,
        PageKind::Projects => NAV_PROJECTS_SVG,
        PageKind::General => NAV_GENERAL_SVG,
    }
}

/// The three pages, in `PreferencesApp.tsx` `NAV_ITEMS` order
/// (`'accounts' | 'projects' | 'general'` — accounts first, the TSX default).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageKind {
    Accounts,
    Projects,
    General,
}

impl PageKind {
    /// Sidebar order (TSX `NAV_ITEMS`).
    pub const ALL: [PageKind; 3] = [PageKind::Accounts, PageKind::Projects, PageKind::General];

    /// Visible label (verbatim from `NAV_ITEMS`).
    pub fn label(self) -> &'static str {
        match self {
            PageKind::Accounts => "Accounts",
            PageKind::Projects => "Projects",
            PageKind::General => "General",
        }
    }

    /// Stable element-id fragment (the TSX `Page` union).
    pub fn key(self) -> &'static str {
        match self {
            PageKind::Accounts => "accounts",
            PageKind::Projects => "projects",
            PageKind::General => "general",
        }
    }

    /// Position in [`PageKind::ALL`].
    pub fn ix(self) -> usize {
        PageKind::ALL
            .iter()
            .position(|k| *k == self)
            .expect("PageKind is in ALL")
    }
}

/// Handle over the app's single preferences window.
#[derive(Clone)]
pub struct PrefsWindow {
    view: WeakEntity<PrefsView>,
}

/// Global slot keeping the window handle alive; `None` while the window is
/// still opening (mount resolves asynchronously).
pub struct PrefsGlobal(Option<PrefsWindow>);

impl Global for PrefsGlobal {}

impl PrefsWindow {
    /// Tray "Preferences…" reaction: focus the open window, else mount one
    /// (TS `showPreferencesWindow`: existing → `show()` + `focus()`).
    pub fn open(cx: &mut App) {
        if let Some(prefs) = Self::get(cx) {
            if prefs.alive(cx) {
                prefs.focus(cx);
                return;
            }
        }
        Self::mount(cx);
    }

    /// Opens the window (shown immediately) and resolves the handle into
    /// [`PrefsGlobal`] once it exists.
    pub fn mount(cx: &mut App) {
        let state = cx.global::<AppState>();
        let config = state.stores.config.clone();
        let accounts = state.stores.accounts.clone();
        let model = state.model.clone();
        let login = state.stores.login.clone();
        let task = gpui_kit::open_window(prefs_options(cx), cx, |window, cx| {
            cx.new(|cx| PrefsView::new(config, accounts, login, model, window, cx))
        });
        cx.spawn(async move |cx| {
            let Ok((_handle, view)) = task.await else {
                return;
            };
            let prefs = PrefsWindow {
                view: view.downgrade(),
            };
            cx.update(move |cx| {
                prefs.focus(cx);
                cx.set_global(PrefsGlobal(Some(prefs)));
            });
        })
        .detach();
    }

    fn get(cx: &mut App) -> Option<Self> {
        cx.try_global::<PrefsGlobal>()?.0.clone()
    }

    /// Whether the window still exists (closing it drops the view entity).
    fn alive(&self, _cx: &App) -> bool {
        self.view.upgrade().is_some()
    }

    fn focus(&self, cx: &mut App) {
        let _ = self.view.update_in(cx, PrefsView::focus);
    }
}

/// `WindowOptions` for the preferences window: a regular, movable,
/// resizable Normal window with a transparent titlebar (`hiddenInset`
/// parity with Electron `tray.ts` `showPreferencesWindow`). The content
/// extends under the traffic lights; the sidebar/main top padding (70px,
/// from `PreferencesApp.module.css`) keeps every control clear of them.
fn prefs_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            None,
            size(
                px(DEFAULT_PREFS_WINDOW_WIDTH as f32),
                px(DEFAULT_PREFS_WINDOW_HEIGHT as f32),
            ),
            cx,
        )),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::new_static(PREFS_WINDOW_TITLE)),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        focus: true,
        show: true,
        kind: WindowKind::Normal,
        is_movable: true,
        is_resizable: true,
        is_minimizable: true,
        window_min_size: Some(size(
            px(MIN_PREFS_WINDOW_WIDTH as f32),
            px(MIN_PREFS_WINDOW_HEIGHT as f32),
        )),
        ..Default::default()
    }
}

/// The window's root view: sidebar (logo header, three nav items, version
/// footer — TSX `PreferencesApp` layout) plus the active page entity.
pub struct PrefsView {
    focus: FocusHandle,
    /// Page currently shown (TSX `page` state, default `'accounts'`).
    active: PageKind,
    accounts_page: Entity<accounts::AccountsPageView>,
    projects_page: Entity<projects::ProjectsPageView>,
    general_page: Entity<general::GeneralPageView>,
}

impl PrefsView {
    fn new(
        config: Arc<ConfigStore>,
        accounts: Arc<AccountsStore>,
        login: Arc<dyn crate::autolaunch::LoginItem>,
        model: Entity<RadarModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let accounts_page = cx.new(|cx| {
            accounts::AccountsPageView::new(Arc::clone(&accounts), model.clone(), window, cx)
        });
        let projects_page = cx.new(|cx| {
            projects::ProjectsPageView::new(
                Arc::clone(&config),
                Arc::clone(&accounts),
                model.clone(),
                window,
                cx,
            )
        });
        let general_page = cx.new(|cx| {
            general::GeneralPageView::new(Arc::clone(&config), login, model.clone(), window, cx)
        });
        Self {
            focus,
            active: PageKind::Accounts,
            accounts_page,
            projects_page,
            general_page,
        }
    }

    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A status-menu action can leave another app active. Raise this
        // window even while activation is pending, without making it float.
        cx.activate(true);
        #[cfg(target_os = "macos")]
        if let Some(native) = super::ns_window(window) {
            if native.isMiniaturized() {
                native.deminiaturize(None);
            }
            native.orderFrontRegardless();
        }
        window.activate_window();
        window.focus(&self.focus, cx);
    }

    fn set_active(&mut self, page: PageKind, cx: &mut Context<Self>) {
        if self.active != page {
            self.active = page;
            cx.notify();
        }
    }

    /// The sidebar: TSX `sidebarHeader` (logo + title + "Preferences"
    /// subtitle), `sidebarNav` (three items) and `sidebarVersion`
    /// (`v{app.getVersion()}` — here `CARGO_PKG_VERSION`).
    fn render_sidebar(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        let p = tx::palette(theme);
        let active = self.active;
        let view = cx.entity().downgrade();
        let items = PageKind::ALL.map(|kind| {
            let weak = view.clone();
            let is_active = kind == active;
            let group = SharedString::from(format!("prefs-nav-{}", kind.key()));
            let icon_color = if is_active { white() } else { p.secondary };
            let icon = tx::icon(page_icon(kind), 18.0, icon_color);
            let icon = if is_active {
                icon
            } else {
                icon.group_hover(group.clone(), |s| s.text_color(p.primary))
            };
            let mut item = div()
                .id(SharedString::from(format!("nav-{}", kind.key())))
                .test_support()
                .role(Role::Button)
                .aria_label(kind.label())
                .group(group)
                .relative()
                .flex()
                .items_center()
                .gap(px(12.0))
                .px(px(14.0))
                .py(px(10.0))
                .mb(px(4.0))
                .rounded(px(tx::RADIUS_MD))
                .overflow_hidden()
                .cursor_pointer()
                .text_size(px(13.0))
                .line_height(px(16.0));
            if is_active {
                item = item
                    .bg(tx::gradient_purple())
                    .text_color(white())
                    .shadow(tx::glow(p, 20.0));
            } else {
                item = item
                    .text_color(p.secondary)
                    .hover(|s| s.bg(p.prefs_card_hover).text_color(p.primary));
            }
            item.child(icon)
                .child(div().font_weight(FontWeight::MEDIUM).child(kind.label()))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |view, cx| view.set_active(kind, cx));
                })
                .into_any_element()
        });
        div()
            .id("prefs-sidebar")
            .w(px(220.0))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(p.prefs_elevated)
            .border_r_1()
            .border_color(p.border)
            .pt(px(70.0))
            .px(px(16.0))
            .pb(px(20.0))
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                window.start_window_move();
            })
            .child(
                div()
                    .id("prefs-sidebar-header")
                    .flex()
                    .flex_col()
                    .mb(px(24.0))
                    .px(px(8.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .mb(px(2.0))
                            .child(
                                div()
                                    .size(px(32.0))
                                    .flex_shrink_0()
                                    .rounded(px(tx::RADIUS_SM))
                                    .bg(tx::gradient_purple())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .shadow(vec![tx::shadow(
                                        4.0,
                                        12.0,
                                        tx::TOKEN_ACCENT_PURPLE_GLOW,
                                    )])
                                    .child(tx::icon(tx::LOGO, 18.0, white())),
                            )
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .line_height(px(18.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.primary)
                                    .child("GitLabRadar"),
                            ),
                    )
                    .child(
                        div()
                            .pl(px(44.0))
                            .text_size(px(11.0))
                            .line_height(px(13.0))
                            .text_color(p.tertiary)
                            .child("Preferences"),
                    ),
            )
            .child(
                div()
                    .id("prefs-sidebar-nav")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .children(items),
            )
            .child(
                div()
                    .id("prefs-sidebar-version")
                    .pt(px(16.0))
                    .text_size(px(11.0))
                    .line_height(px(13.0))
                    .text_color(p.tertiary)
                    .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
            )
    }
}

impl Render for PrefsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        let p = tx::palette(theme);
        let page = match self.active {
            PageKind::Accounts => self.accounts_page.clone().into_any_element(),
            PageKind::Projects => self.projects_page.clone().into_any_element(),
            PageKind::General => self.general_page.clone().into_any_element(),
        };
        div()
            .id("prefs-root")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(p.prefs_base)
            .font_family(theme.font_family.clone())
            .text_size(px(13.0))
            .text_color(p.primary)
            .child(tx::mesh(theme, true))
            .child(
                div()
                    .flex()
                    .size_full()
                    .child(self.render_sidebar(cx))
                    .child(
                        div()
                            .id("prefs-main")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .pt(px(70.0))
                            .px(px(32.0))
                            .pb(px(32.0))
                            .child(page),
                    ),
            )
    }
}

/// Page title + description block (TSX `styles.pageTitle`/`pageDesc`,
/// shared by the three pages). The effective geometry mirrors the browser
/// reference: the `h1` default top margin (0.67em = 18.76px) pushes the
/// title down from the main's 70px top padding, its bottom margin collapses
/// with the paragraph's top margin to 14px, and the description is 14px/1.5
/// with no bottom margin (each page controls the 32px gap that follows).
pub(super) fn page_header(title: &str, desc: &str, theme: &Theme) -> AnyElement {
    let p = tx::palette(theme);
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .id("prefs-page-title")
                .test_support()
                .aria_label(title.to_string())
                .mt(px(18.8))
                .mb(px(14.0))
                .text_size(px(28.0))
                .line_height(px(33.0))
                .font_weight(FontWeight::BOLD)
                .text_color(p.primary)
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(21.0))
                .text_color(p.secondary)
                .child(desc.to_string()),
        )
        .into_any_element()
}

/// Uppercase section heading with the trailing rule (TSX
/// `styles.sectionTitle`): 11px/700/tertiary, 32px above, 16px below.
pub(super) fn section_title(text: &str, theme: &Theme) -> AnyElement {
    let p = tx::palette(theme);
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .mt(px(32.0))
        .mb(px(16.0))
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(13.0))
                .font_weight(FontWeight::BOLD)
                .text_color(p.tertiary)
                .child(text.to_uppercase()),
        )
        .child(div().flex_1().h(px(1.0)).bg(p.border))
        .into_any_element()
}

/// Labeled form group: uppercase 12px label above the field, optional 11px
/// hint below (TSX `styles.formGroup`/`formLabel`/`formHint`).
pub(super) fn form_group(
    label: &str,
    input: AnyElement,
    hint: Option<&str>,
    theme: &Theme,
) -> AnyElement {
    let p = tx::palette(theme);
    let mut group = div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .mb(px(8.0))
                .text_size(px(12.0))
                .line_height(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.secondary)
                .child(label.to_uppercase()),
        )
        .child(input);
    if let Some(hint) = hint {
        group = group.child(
            div()
                .mt(px(6.0))
                .text_size(px(11.0))
                .line_height(px(15.4))
                .text_color(p.tertiary)
                .child(hint.to_string()),
        );
    }
    group.into_any_element()
}

/// `.formInput` frame around a kit `Input`: 42px tall (12px vertical / 16px
/// horizontal padding, 1px glass border, 12px radius), `Arial 14px` like
/// the Chromium form control, with the purple focus border + glow.
pub(super) fn input_box(
    input: &Entity<InputState>,
    focused: bool,
    theme: &Theme,
    left_padding: f32,
) -> AnyElement {
    let p = tx::palette(theme);
    let mut frame = div()
        .flex()
        .items_center()
        .w_full()
        .h(px(42.0))
        .rounded(px(tx::RADIUS_MD))
        .border_1()
        .border_color(if focused {
            tx::TOKEN_ACCENT_PURPLE
        } else {
            p.border
        })
        .bg(p.input);
    if focused {
        frame = frame.shadow(vec![tx::shadow(0.0, 8.0, tx::TOKEN_ACCENT_PURPLE_GLOW)]);
    }
    frame
        .child(
            Input::new(input)
                .appearance(false)
                .bordered(false)
                .w_full()
                .h_full()
                .pl(px(left_padding))
                .pr(px(16.0))
                .py(px(0.0))
                .font_family("Arial")
                .text_size(px(14.0))
                .line_height(px(16.0))
                .text_color(p.primary),
        )
        .into_any_element()
}

enum PrimarySize {
    Standard,
    Compact,
}

/// `.btnPrimary` (TSX `styles.btn` + `btnPrimary`): purple gradient, white
/// Arial text, 12px radius, shadow-md + purple glow, dimmed when disabled.
fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    size: PrimarySize,
    enabled: bool,
    theme: &Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (height, padding_x, font_size, line_height, weight) = match size {
        PrimarySize::Standard => (40., 24., 14., 16., FontWeight::SEMIBOLD),
        PrimarySize::Compact => (33., 16., 13., 15., FontWeight::MEDIUM),
    };
    let p = tx::palette(theme);
    let label: SharedString = label.into();
    let mut button = div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(height))
        .px(px(padding_x))
        .rounded(px(tx::RADIUS_MD))
        .bg(tx::gradient_purple())
        .text_color(white())
        .text_size(px(font_size))
        .line_height(px(line_height))
        .font_weight(weight)
        .font_family("Arial")
        .shadow(tx::glow(p, 20.0));
    if enabled {
        button = button
            .cursor_pointer()
            .hover(|s| s.shadow(vec![tx::shadow(8.0, 24.0, tx::TOKEN_ACCENT_PURPLE_GLOW)]))
            .on_click(on_click);
    } else {
        button = button.opacity(0.5);
    }
    button.child(label).into_any_element()
}

/// Secondary action (the brief-added token/untag/update controls): input
/// surface, glass border, Arial 13px.
pub(super) fn secondary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let p = tx::palette(theme);
    let label: SharedString = label.into();
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(33.0))
        .px(px(16.0))
        .rounded(px(tx::RADIUS_MD))
        .bg(p.input)
        .border_1()
        .border_color(p.border)
        .text_color(p.primary)
        .text_size(px(13.0))
        .line_height(px(15.0))
        .font_weight(FontWeight::MEDIUM)
        .font_family("Arial")
        .cursor_pointer()
        .hover(|s| s.bg(p.prefs_card_hover))
        .child(label)
        .on_click(on_click)
        .into_any_element()
}

/// Unused `black` helper kept local to the module for the knob shadow.
pub(super) fn knob_shadow() -> Vec<gpui_kit::BoxShadow> {
    vec![tx::shadow(2.0, 4.0, black().opacity(0.2))]
}
