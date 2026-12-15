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
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gpui_kit::component::sidebar::{Sidebar, SidebarMenu, SidebarMenuItem};
use gpui_kit::component::Theme;
use gpui_kit::{
    div, point, px, size, App, AppContext as _, Bounds, Context, Entity, FocusHandle, FontWeight,
    Global, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, TitlebarOptions, WeakEntity,
    Window, WindowBounds, WindowKind, WindowOptions,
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
        let task = gpui_kit::open_window(prefs_options(), cx, |window, cx| {
            cx.new(|cx| PrefsView::new(config, accounts, login, model, window, cx))
        });
        cx.spawn(async move |cx| {
            let Ok((_handle, view)) = task.await else {
                return;
            };
            let view = view.downgrade();
            cx.update(move |cx| {
                cx.set_global(PrefsGlobal(Some(PrefsWindow { view })));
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
/// resizable Normal window with a standard titlebar (Electron
/// `showPreferencesWindow` parity — the vibrancy/hiddenInset chrome is the
/// one Electron-only nicety the port does not reproduce).
fn prefs_options() -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(
                px(DEFAULT_PREFS_WINDOW_WIDTH as f32),
                px(DEFAULT_PREFS_WINDOW_HEIGHT as f32),
            ),
        })),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::new_static(PREFS_WINDOW_TITLE)),
            appears_transparent: false,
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
        let active = self.active;
        let view = cx.entity().downgrade();
        let items = PageKind::ALL.map(|kind| {
            let weak = view.clone();
            SidebarMenuItem::new(kind.label())
                .id(SharedString::from(format!("nav-{}", kind.key())))
                .active(kind == active)
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |view, cx| view.set_active(kind, cx));
                })
        });
        div()
            .id("prefs-sidebar")
            .w(px(200.0))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(theme.colors.border)
            .bg(theme.colors.sidebar)
            .child(
                Sidebar::new("prefs-sidebar-widget")
                    .header(
                        div()
                            .id("prefs-sidebar-header")
                            .px_3()
                            .pt_3()
                            .pb_2()
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.colors.foreground)
                                    .child("GitLabRadar"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme.colors.muted_foreground)
                                    .child("Preferences"),
                            ),
                    )
                    .child(SidebarMenu::new().children(items))
                    .footer(
                        div()
                            .id("prefs-sidebar-version")
                            .px_3()
                            .py_2()
                            .text_size(px(11.0))
                            .text_color(theme.colors.muted_foreground)
                            .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                    ),
            )
    }
}

impl Render for PrefsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        let page = match self.active {
            PageKind::Accounts => self.accounts_page.clone().into_any_element(),
            PageKind::Projects => self.projects_page.clone().into_any_element(),
            PageKind::General => self.general_page.clone().into_any_element(),
        };
        div()
            .id("prefs-root")
            .flex()
            .h_full()
            .w_full()
            .bg(theme.colors.background)
            .text_color(theme.colors.foreground)
            .text_size(px(13.0))
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .id("prefs-main")
                    .flex_1()
                    .h_full()
                    .overflow_y_scroll()
                    .bg(theme.colors.background)
                    .child(page),
            )
    }
}

/// Page title + description block (TSX `styles.pageTitle`/`pageDesc`,
/// shared by the three pages).
pub(super) fn page_header(title: &str, desc: &str, theme: &Theme) -> gpui_kit::AnyElement {
    div()
        .pb_3()
        .child(
            div()
                .id("prefs-page-title")
                .test_support()
                .aria_label(title.to_string())
                .text_size(px(18.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.colors.foreground)
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.colors.muted_foreground)
                .child(desc.to_string()),
        )
        .into_any_element()
}

/// Uppercase section heading (TSX `styles.sectionTitle`).
pub(super) fn section_title(text: &str, theme: &Theme) -> gpui_kit::AnyElement {
    div()
        .pt_3()
        .pb_1()
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.colors.muted_foreground)
        .child(text.to_string())
        .into_any_element()
}

/// Labeled form group: label above an input, optional hint below
/// (TSX `styles.formGroup`/`formLabel`/`formHint`).
pub(super) fn form_group(
    label: &str,
    input: gpui_kit::AnyElement,
    hint: Option<&str>,
    theme: &Theme,
) -> gpui_kit::AnyElement {
    let mut group = div().pb_2().child(
        div()
            .pb_1()
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.colors.foreground)
            .child(label.to_string()),
    );
    group = group.child(input);
    if let Some(hint) = hint {
        group = group.child(
            div()
                .pt_1()
                .text_size(px(11.0))
                .text_color(theme.colors.muted_foreground)
                .child(hint.to_string()),
        );
    }
    group.into_any_element()
}
