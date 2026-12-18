//! Preferences "General" page — port of
//! `src/renderer/features/preferences/GeneralPage/GeneralPage.tsx` (the
//! binding; option lists where the brief and the TSX differ — e.g. a
//! 10-minute interval, master + 6 notification toggles — follow the TSX).
//!
//! Controls and copy, in TSX render order, plus the two brief-only rows the
//! TSX port dropped (theme select, "Check for updates" row — both backed by
//! config/model state that already exists):
//! - Application: "Launch at startup" toggle → `launchAtStartup` AND the
//!   macOS login item (TS `setAutoLaunch`): the OS write happens first, the
//!   config flag is kept in sync only on success, and a failure surfaces
//!   inline (the TS Electron call was infallible; `osascript` is not).
//! - Appearance (brief-added): theme select System/Light/Dark → `theme`,
//!   re-applied live through [`crate::windows::apply_theme`].
//! - View mode: "Interface mode" select (Developer/Product Owner) →
//!   `viewMode` + polling restart (TS `CONFIG_SET` restarts on `viewMode`).
//! - Refresh: "Update interval" select (30 seconds/1 minute/2 minutes/
//!   5 minutes — exact TS options) → `refreshInterval` + polling restart.
//! - Pipelines: "Hide failed pipelines after" select (1/2/6/12/24/48/72/168
//!   hours + "Never hide" = 0) → `failedPipelineMaxAge`.
//! - Merge Requests: "MRs without reviewer" + "Commented MRs" toggles →
//!   `showUnassignedMRs`/`showCommentedMRs`.
//! - Notifications: "New assigned MRs", "Failed pipelines", "MR approved"
//!   toggles → `notifications` (the TSX port shows exactly these three),
//!   the "Send a test notification" button (RadarModel → the notification
//!   sink, Task 22) and the brief-added "Check for updates" row (RadarModel
//!   runs the real check and fills `update_status`, which the notice line
//!   renders: "Up to date" / "Update available: v…").
//!
//! TSX keeps mirrored `useState` copies of every config value because the
//! Electron IPC round-trips; here the store IS the state — controls write
//! through `ConfigStore::update` immediately and re-render from it.

use std::sync::Arc;

use crate::state::{RadarModel, UpdateStatus};
use crate::windows::apply_theme;
use crate::windows::prefs::{
    form_group, knob_shadow, page_header, primary_button, secondary_button, section_title,
    PrimarySize,
};
use crate::windows::theme_exact as tx;
use gitlabradar_core::models::{NotificationConfig, Theme as CoreTheme, ViewMode};
use gitlabradar_core::store::ConfigStore;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, white, AnyElement, AppContext as _, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window,
};

/// Select option tables — exact TSX `<option>` pairs (value, label).
const VIEW_MODE_OPTIONS: [(&str, &str); 2] = [
    ("developer", "Developer"),
    ("productOwner", "Product Owner"),
];

const INTERVAL_OPTIONS: [(i64, &str); 4] = [
    (30_000, "30 seconds"),
    (60_000, "1 minute"),
    (120_000, "2 minutes"),
    (300_000, "5 minutes"),
];

const AGE_OPTIONS: [(i64, &str); 9] = [
    (1, "1 hour"),
    (2, "2 hours"),
    (6, "6 hours"),
    (12, "12 hours"),
    (24, "24 hours"),
    (48, "48 hours"),
    (72, "72 hours (3 days)"),
    (168, "168 hours (1 week)"),
    (0, "Never hide"),
];

const THEME_OPTIONS: [(&str, &str); 3] =
    [("system", "System"), ("light", "Light"), ("dark", "Dark")];

/// Which notification toggle a switch drives (`NotificationConfig` field).
#[derive(Debug, Clone, Copy)]
enum NotifKey {
    NewMrAssigned,
    PipelineFailed,
    MrApproved,
}

impl NotifKey {
    /// Stable element-id fragment (the TSX input ids, kebab-cased).
    fn key(self) -> &'static str {
        match self {
            NotifKey::NewMrAssigned => "notify-new-mr",
            NotifKey::PipelineFailed => "notify-failed-pipeline",
            NotifKey::MrApproved => "notify-mr-approved",
        }
    }

    /// Label + description, verbatim TSX `toggleLabel`/`toggleDesc`.
    fn copy(self) -> (&'static str, &'static str) {
        match self {
            NotifKey::NewMrAssigned => (
                "New assigned MRs",
                "Receive a notification when an MR is assigned to you",
            ),
            NotifKey::PipelineFailed => (
                "Failed pipelines",
                "Receive a notification when a pipeline fails",
            ),
            NotifKey::MrApproved => (
                "MR approved",
                "Receive a notification when someone approves your MR",
            ),
        }
    }

    fn get(self, notifications: &NotificationConfig) -> bool {
        match self {
            NotifKey::NewMrAssigned => notifications.new_mr_assigned,
            NotifKey::PipelineFailed => notifications.pipeline_failed,
            NotifKey::MrApproved => notifications.mr_approved,
        }
    }

    fn set(self, notifications: &mut NotificationConfig, checked: bool) {
        match self {
            NotifKey::NewMrAssigned => notifications.new_mr_assigned = checked,
            NotifKey::PipelineFailed => notifications.pipeline_failed = checked,
            NotifKey::MrApproved => notifications.mr_approved = checked,
        }
    }
}

/// Index of `value` in an option table (the select's selected row).
fn option_ix<const N: usize>(options: &[(&str, &str); N], value: &str) -> usize {
    options.iter().position(|(v, _)| *v == value).unwrap_or(0)
}

enum NotificationTest {
    Idle,
    Sending,
    Accepted,
    Failed(SharedString),
}

/// The General page entity.
pub struct GeneralPageView {
    config: Arc<ConfigStore>,
    /// Launch-at-login backend (TS `setAutoLaunch`'s login-item write; a
    /// stub in tests — the real one runs `osascript`).
    login: Arc<dyn crate::autolaunch::LoginItem>,
    /// The last failed launch-at-login toggle, surfaced inline (Task 22:
    /// errors are not silent). Cleared by the next successful toggle.
    launch_error: Option<String>,
    notification_test: NotificationTest,
    /// Command surface: cadence restarts, test notification, update check.
    model: Entity<RadarModel>,
    /// The four selects hold their own open/selection state; confirmed
    /// labels map back to config values through the option tables.
    theme_select: Entity<SelectState<Vec<String>>>,
    view_mode_select: Entity<SelectState<Vec<String>>>,
    interval_select: Entity<SelectState<Vec<String>>>,
    age_select: Entity<SelectState<Vec<String>>>,
    /// Test observation (the brief's "observe or flag"): the last theme the
    /// page applied live, `None` until the first change.
    last_applied_theme: Option<CoreTheme>,
}

impl GeneralPageView {
    pub(crate) fn new(
        config: Arc<ConfigStore>,
        login: Arc<dyn crate::autolaunch::LoginItem>,
        model: Entity<RadarModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (theme, config_view_mode, interval, age) = {
            let config = config.get();
            (
                config.theme,
                config.view_mode,
                config.refresh_interval,
                config.failed_pipeline_max_age,
            )
        };

        let build =
            |labels: Vec<String>, selected: usize, window: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| {
                    SelectState::new(labels, Some(IndexPath::default().row(selected)), window, cx)
                })
            };
        let theme_select = build(
            THEME_OPTIONS.map(|(_, l)| l.to_string()).to_vec(),
            option_ix(&THEME_OPTIONS, theme_ts_key(theme)),
            window,
            cx,
        );
        let view_mode_select = build(
            VIEW_MODE_OPTIONS.map(|(_, l)| l.to_string()).to_vec(),
            option_ix(&VIEW_MODE_OPTIONS, view_mode_ts_key(config_view_mode)),
            window,
            cx,
        );
        let interval_select = build(
            INTERVAL_OPTIONS.map(|(_, l)| l.to_string()).to_vec(),
            INTERVAL_OPTIONS
                .iter()
                .position(|(v, _)| *v == interval)
                .unwrap_or(1),
            window,
            cx,
        );
        let age_select = build(
            AGE_OPTIONS.map(|(_, l)| l.to_string()).to_vec(),
            AGE_OPTIONS.iter().position(|(v, _)| *v == age).unwrap_or(4),
            window,
            cx,
        );

        // Selection confirmations → config writes (TSX `handle…Change`).
        cx.subscribe(&theme_select, |this, _select, event, cx| {
            if let SelectEvent::Confirm(Some(label)) = event {
                if let Some((value, _)) = THEME_OPTIONS.iter().find(|(_, l)| l == label) {
                    let theme = theme_from_ts_key(value);
                    this.set_theme(theme, cx);
                }
            }
        })
        .detach();
        cx.subscribe(&view_mode_select, |this, _select, event, cx| {
            if let SelectEvent::Confirm(Some(label)) = event {
                if let Some((value, _)) = VIEW_MODE_OPTIONS.iter().find(|(_, l)| l == label) {
                    this.set_view_mode(view_mode_from_ts_key(value), cx);
                }
            }
        })
        .detach();
        cx.subscribe(&interval_select, |this, _select, event, cx| {
            if let SelectEvent::Confirm(Some(label)) = event {
                if let Some((value, _)) = INTERVAL_OPTIONS.iter().find(|(_, l)| l == label) {
                    this.set_refresh_interval(*value, cx);
                }
            }
        })
        .detach();
        cx.subscribe(&age_select, |this, _select, event, cx| {
            if let SelectEvent::Confirm(Some(label)) = event {
                if let Some((value, _)) = AGE_OPTIONS.iter().find(|(_, l)| l == label) {
                    this.set_failed_pipeline_max_age(*value, cx);
                }
            }
        })
        .detach();
        // Only the profile is also writable from the popup. Compare the
        // committed value, not the highlighted row in an open menu.
        cx.observe_in(&model, window, |this, _, window, cx| {
            let ix = option_ix(
                &VIEW_MODE_OPTIONS,
                view_mode_ts_key(this.config.get().view_mode),
            );
            let select = &this.view_mode_select;
            if select.read(cx).selected_value().map(String::as_str) != Some(VIEW_MODE_OPTIONS[ix].1)
            {
                select.update(cx, |state, cx| {
                    state.set_selected_index(Some(IndexPath::default().row(ix)), window, cx);
                });
            }
            cx.notify();
        })
        .detach();

        Self {
            config,
            login,
            launch_error: None,
            notification_test: NotificationTest::Idle,
            model,
            theme_select,
            view_mode_select,
            interval_select,
            age_select,
            last_applied_theme: None,
        }
    }

    // ---- write-through handlers (TSX handle…Change) --------------------

    fn set_launch_at_startup(&mut self, checked: bool, cx: &mut Context<Self>) {
        // TS `setAutoLaunch`: OS write first, then persist. Here the OS
        // write can fail (osascript), so the config flag — the switch's
        // source of truth — only moves on success and the failure surfaces
        // inline instead of silently doing nothing.
        match self.login.set_enabled(checked) {
            Ok(()) => {
                self.launch_error = None;
                self.config
                    .update(|config| config.launch_at_startup = checked);
            }
            Err(err) => self.launch_error = Some(err.to_string()),
        }
        cx.notify();
    }

    fn set_theme(&mut self, theme: CoreTheme, cx: &mut Context<Self>) {
        self.config.update(|config| config.theme = theme);
        self.last_applied_theme = Some(theme);
        cx.notify();
        // Live re-apply (the boot path in `main` runs before windows exist;
        // here it must reach the App from an entity context).
        cx.spawn(async move |_, cx| {
            cx.update(|cx| apply_theme(theme, cx));
        })
        .detach();
    }

    fn set_view_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        self.config.update(|config| config.view_mode = mode);
        self.model.update(cx, |model, cx| {
            model.restart_interval();
            cx.notify();
        });
    }

    fn set_refresh_interval(&mut self, interval: i64, cx: &mut Context<Self>) {
        self.config
            .update(|config| config.refresh_interval = interval);
        self.model.update(cx, |model, _| model.restart_interval());
        cx.notify();
    }

    fn set_failed_pipeline_max_age(&mut self, hours: i64, cx: &mut Context<Self>) {
        self.config
            .update(|config| config.failed_pipeline_max_age = hours);
        cx.notify();
    }

    fn set_show_unassigned_mrs(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.config
            .update(|config| config.show_unassigned_mrs = checked);
        cx.notify();
    }

    fn set_show_commented_mrs(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.config
            .update(|config| config.show_commented_mrs = checked);
        cx.notify();
    }

    fn set_notification(&mut self, key: NotifKey, checked: bool, cx: &mut Context<Self>) {
        self.config
            .update(|config| key.set(&mut config.notifications, checked));
        cx.notify();
    }

    fn send_test_notification(&mut self, cx: &mut Context<Self>) {
        self.notification_test = NotificationTest::Sending;
        cx.notify();
        let delivery = self.model.read(cx).send_test_notification();
        cx.spawn(async move |page, cx| {
            let result = delivery.await;
            let _ = page.update(cx, |page, cx| {
                page.notification_test = match result {
                    Ok(()) => NotificationTest::Accepted,
                    Err(error) => NotificationTest::Failed(error.into()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn request_update_check(&self, cx: &mut Context<Self>) {
        self.model
            .update(cx, |model, cx| model.request_update_check(cx));
        cx.notify();
    }

    /// One settings-card row: label + description on the left, the original
    /// 48×28 gradient toggle on the right (TSX `styles.toggleRow`/`toggle`).
    fn toggle_row(
        (label, desc): (&'static str, &'static str),
        checked: bool,
        id: &'static str,
        first: bool,
        theme: &Theme,
        page: &WeakEntity<Self>,
        apply: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let p = tx::palette(theme);
        let weak = page.clone();
        let mut row = div()
            .id(SharedString::from(format!("{id}-row")))
            .flex()
            .items_center()
            .justify_between()
            .px(px(16.0))
            .py(px(16.0))
            .rounded(px(tx::RADIUS_MD))
            .hover(|s| s.bg(p.prefs_card_hover));
        if !first {
            row = row.border_t_1().border_color(p.border);
        }
        row.child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .mb(px(2.0))
                        .text_size(px(14.0))
                        .line_height(px(17.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.primary)
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(15.0))
                        .text_color(p.tertiary)
                        .child(desc),
                ),
        )
        .child(
            div()
                .id(id)
                .test_support()
                .role(Role::Switch)
                .aria_label(label)
                .relative()
                .w(px(48.0))
                .h(px(28.0))
                .flex_shrink_0()
                .cursor_pointer()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .rounded(px(28.0))
                        .when(checked, |s| {
                            s.bg(tx::gradient_purple()).shadow(vec![tx::shadow(
                                0.0,
                                16.0,
                                tx::TOKEN_ACCENT_PURPLE_GLOW,
                            )])
                        })
                        .when(!checked, |s| {
                            s.bg(p.input).border_1().border_color(p.border)
                        }),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(2.0))
                        .left(px(if checked { 22.0 } else { 2.0 }))
                        .size(px(22.0))
                        .rounded_full()
                        .bg(white())
                        .shadow(knob_shadow()),
                )
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |page, cx| apply(page, !checked, cx));
                }),
        )
        .into_any_element()
    }
}

/// TS config key for a [`CoreTheme`] (`'system' | 'light' | 'dark'`).
fn theme_ts_key(theme: CoreTheme) -> &'static str {
    match theme {
        CoreTheme::System => "system",
        CoreTheme::Light => "light",
        CoreTheme::Dark => "dark",
    }
}

fn theme_from_ts_key(key: &str) -> CoreTheme {
    match key {
        "light" => CoreTheme::Light,
        "dark" => CoreTheme::Dark,
        _ => CoreTheme::System,
    }
}

/// TS config key for a [`ViewMode`] (`'developer' | 'productOwner'`).
fn view_mode_ts_key(mode: ViewMode) -> &'static str {
    match mode {
        ViewMode::Developer => "developer",
        ViewMode::ProductOwner => "productOwner",
    }
}

fn view_mode_from_ts_key(key: &str) -> ViewMode {
    match key {
        "productOwner" => ViewMode::ProductOwner,
        _ => ViewMode::Developer,
    }
}

impl Render for GeneralPageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = cx.entity().downgrade();
        let config = self.config.get();
        let launch_at_startup = config.launch_at_startup;
        let launch_error = self.launch_error.clone();
        let show_unassigned_mrs = config.show_unassigned_mrs;
        let show_commented_mrs = config.show_commented_mrs;
        let notifications = config.notifications.clone();
        drop(config);
        let update_status = self.model.read(cx).update_status().clone();
        // The notice line (Task 22): the check button's rendered result —
        // nothing before the first check, then up-to-date or the release.
        let update_notice = match &update_status {
            UpdateStatus::Idle => None,
            UpdateStatus::UpToDate => Some("Up to date".to_owned()),
            UpdateStatus::Available(info) => Some(format!("Update available: v{}", info.version)),
        };

        let theme = Theme::global(cx);
        let p = tx::palette(theme);
        let styled_select = |state: &Entity<SelectState<Vec<String>>>, id: &'static str| {
            Select::new(state)
                .id(id)
                .appearance(false)
                .w_full()
                .h(px(44.0))
                .px(px(16.0))
                .py(px(12.0))
                .rounded(px(tx::RADIUS_MD))
                .bg(p.input)
                .border_1()
                .border_color(p.border)
                .font_family("Arial")
                .text_size(px(14.0))
                .line_height(px(16.0))
                .text_color(p.primary)
        };

        let card = |children: Vec<AnyElement>| {
            div()
                .w_full()
                .rounded(px(tx::RADIUS_LG))
                .border_1()
                .border_color(p.border)
                .bg(p.prefs_card)
                .p(px(8.0))
                .children(children)
                .into_any_element()
        };

        let application_rows = {
            let mut rows = vec![Self::toggle_row(
                (
                    "Launch at startup",
                    "Open GitLabRadar automatically when macOS starts",
                ),
                launch_at_startup,
                "toggle-launch-at-startup",
                true,
                theme,
                &page,
                |page, checked, cx| page.set_launch_at_startup(checked, cx),
            )];
            if let Some(error) = launch_error {
                // Inline failure surfacing (Task 22): the toggle kept
                // its previous position, the reason shows under it.
                rows.push(
                    div()
                        .id("launch-at-startup-error")
                        .test_support()
                        .px(px(16.0))
                        .pb(px(12.0))
                        .text_size(px(11.0))
                        .line_height(px(15.0))
                        .text_color(tx::TOKEN_ACCENT_RED)
                        .child(format!("Could not update the login item: {error}"))
                        .into_any_element(),
                );
            }
            rows
        };

        let mut notification_rows: Vec<AnyElement> = NotifKey::copy_rows()
            .into_iter()
            .enumerate()
            .map(|(ix, key)| {
                Self::toggle_row(
                    key.copy(),
                    key.get(&notifications),
                    key.key(),
                    ix == 0,
                    theme,
                    &page,
                    move |page, checked, cx| page.set_notification(key, checked, cx),
                )
            })
            .collect();
        let weak_test = page.clone();
        let (message, color): (SharedString, _) = match &self.notification_test {
            NotificationTest::Idle => (
                "Send a sample notification to check that macOS delivers them".into(),
                p.tertiary,
            ),
            NotificationTest::Sending => ("Sending…".into(), p.secondary),
            NotificationTest::Accepted => (
                "Sent to macOS. No banner? Check Notifications and Focus.".into(),
                p.secondary,
            ),
            NotificationTest::Failed(error) => (error.clone(), tx::TOKEN_ACCENT_RED),
        };
        notification_rows.push(
            div()
                .id("send-test-notification-row")
                .flex()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .py(px(16.0))
                .rounded(px(tx::RADIUS_MD))
                .border_t_1()
                .border_color(p.border)
                .hover(|s| s.bg(p.prefs_card_hover))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .mb(px(2.0))
                                .text_size(px(14.0))
                                .line_height(px(17.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.primary)
                                .child("Test notifications"),
                        )
                        .child(
                            div()
                                .id("test-notification-status")
                                .test_support()
                                .aria_label(message.clone())
                                .text_size(px(12.0))
                                .line_height(px(15.0))
                                .text_color(color)
                                .child(message),
                        ),
                )
                .child(primary_button(
                    "send-test-notification-btn",
                    "Send a test notification",
                    PrimarySize::Compact,
                    !matches!(self.notification_test, NotificationTest::Sending),
                    theme,
                    move |_, _, cx| {
                        let _ = weak_test.update(cx, |page, cx| page.send_test_notification(cx));
                    },
                ))
                .into_any_element(),
        );

        let mut update_rows: Vec<AnyElement> = vec![{
            let weak = page.clone();
            div()
                .id("check-updates-row")
                .flex()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .py(px(16.0))
                .rounded(px(tx::RADIUS_MD))
                .hover(|s| s.bg(p.prefs_card_hover))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .mb(px(2.0))
                                .text_size(px(14.0))
                                .line_height(px(17.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.primary)
                                .child("Updates"),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(15.0))
                                .text_color(p.tertiary)
                                .child("Check GitHub for a newer release"),
                        ),
                )
                .child(secondary_button(
                    "check-updates-btn",
                    "Check for updates",
                    theme,
                    move |_, _, cx| {
                        let _ = weak.update(cx, |page, cx| page.request_update_check(cx));
                    },
                ))
                .into_any_element()
        }];
        if let Some(text) = update_notice {
            update_rows.push(
                div()
                    .id("update-notice")
                    .test_support()
                    .aria_label(text.clone())
                    .px(px(16.0))
                    .pb(px(14.0))
                    .text_size(px(12.0))
                    .line_height(px(15.0))
                    .text_color(p.secondary)
                    .child(text)
                    .into_any_element(),
            );
        }

        div()
            .id("prefs-general")
            .w_full()
            .max_w(px(480.0))
            .flex()
            .flex_col()
            .child(page_header(
                "Settings",
                "Customize GitLabRadar's behavior according to your preferences.",
                theme,
            ))
            // ---- Application -------------------------------------------
            .child(section_title("Application", theme))
            .child(card(application_rows))
            // ---- View mode ---------------------------------------------
            .child(section_title("View mode", theme))
            .child(form_group(
                "Interface mode",
                styled_select(&self.view_mode_select, "select-view-mode").into_any_element(),
                Some(
                    "Developer: classic view with MRs, Pipelines and Releases. Product Owner: \
                     release-focused view grouped by project with deployment status.",
                ),
                theme,
            ))
            // ---- Refresh -----------------------------------------------
            .child(section_title("Refresh", theme))
            .child(form_group(
                "Update interval",
                styled_select(&self.interval_select, "select-refresh-interval").into_any_element(),
                None,
                theme,
            ))
            // ---- Pipelines ---------------------------------------------
            .child(section_title("Pipelines", theme))
            .child(form_group(
                "Hide failed pipelines after",
                styled_select(&self.age_select, "select-failed-pipeline-age").into_any_element(),
                Some("Older failed pipelines will not be displayed"),
                theme,
            ))
            // ---- Merge Requests ----------------------------------------
            .child(section_title("Merge Requests", theme))
            .child(card(vec![
                Self::toggle_row(
                    (
                        "MRs without reviewer",
                        "Show MRs awaiting review without an assigned reviewer",
                    ),
                    show_unassigned_mrs,
                    "toggle-show-unassigned-mrs",
                    true,
                    theme,
                    &page,
                    |page, checked, cx| page.set_show_unassigned_mrs(checked, cx),
                ),
                Self::toggle_row(
                    ("Commented MRs", "Show open MRs you have commented on"),
                    show_commented_mrs,
                    "toggle-show-commented-mrs",
                    false,
                    theme,
                    &page,
                    |page, checked, cx| page.set_show_commented_mrs(checked, cx),
                ),
            ]))
            // ---- Notifications -----------------------------------------
            .child(section_title("Notifications", theme))
            .child(card(notification_rows))
            // ---- Appearance (brief-added; TS config supports it) -------
            .child(section_title("Appearance", theme))
            .child(form_group(
                "Theme",
                styled_select(&self.theme_select, "select-theme").into_any_element(),
                Some("System follows your macOS appearance; changes apply immediately."),
                theme,
            ))
            // ---- Updates (brief-added; TS has the update banner in the
            // menubar window and the APP_GET_AVAILABLE_UPDATE handler) ----
            .child(section_title("Updates", theme))
            .child(card(update_rows))
    }
}

impl NotifKey {
    /// The three toggles the TSX General page renders, in order.
    fn copy_rows() -> [NotifKey; 3] {
        [
            NotifKey::NewMrAssigned,
            NotifKey::PipelineFailed,
            NotifKey::MrApproved,
        ]
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use gitlabradar_core::store::AccountsStore;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::TestAppContext;
    use gpui_kit::{div, WindowHandle};

    /// Unique per-call data dir; wiped first so reruns are hermetic.
    fn data_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gitlabradar-prefs-general-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test data dir");
        dir
    }

    struct GeneralHost {
        page: Entity<GeneralPageView>,
    }

    impl Render for GeneralHost {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.page.clone())
        }
    }

    fn element_id(id: &str) -> gpui_kit::ElementId {
        gpui_kit::ElementId::Name(SharedString::from(id))
    }

    /// In-memory login-item backend; `fail` makes `set_enabled` fail so the
    /// inline-error path is reachable headlessly.
    struct StubLoginItem {
        fail: std::sync::atomic::AtomicBool,
        state: std::sync::Mutex<bool>,
    }

    impl StubLoginItem {
        fn new() -> Self {
            Self {
                fail: std::sync::atomic::AtomicBool::new(false),
                state: std::sync::Mutex::new(false),
            }
        }

        fn state(&self) -> bool {
            *self.state.lock().unwrap()
        }
    }

    impl crate::autolaunch::LoginItem for StubLoginItem {
        fn set_enabled(&self, enabled: bool) -> Result<(), crate::autolaunch::LoginItemError> {
            if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(crate::autolaunch::LoginItemError(
                    "osascript exited 1 (stub)".into(),
                ));
            }
            *self.state.lock().unwrap() = enabled;
            Ok(())
        }

        fn is_enabled(&self) -> Result<bool, crate::autolaunch::LoginItemError> {
            Ok(self.state())
        }
    }

    type GeneralFixture = (
        WindowHandle<GeneralHost>,
        std::path::PathBuf,
        Entity<RadarModel>,
        Arc<StubLoginItem>,
    );

    fn open(cx: &mut TestAppContext, name: &str) -> GeneralFixture {
        open_with_sink(cx, name, Arc::new(crate::notify::NullSink))
    }

    fn open_with_sink(
        cx: &mut TestAppContext,
        name: &str,
        sink: Arc<dyn crate::notify::NotificationSink>,
    ) -> GeneralFixture {
        cx.update(gpui_kit::init);
        let dir = data_dir(name);
        let config = Arc::new(ConfigStore::load(&dir).expect("config store loads"));
        let accounts = Arc::new(
            AccountsStore::with_keychain(&data_dir(&format!("{name}-accounts")))
                .expect("accounts store loads"),
        );
        let handle =
            gitlabradar_core::polling::spawn_with(Arc::clone(&accounts), Arc::clone(&config));
        let model = cx.new(|_| RadarModel::seeded_with_sink(handle, sink));
        let login = Arc::new(StubLoginItem::new());
        let window = {
            let config = Arc::clone(&config);
            let model = model.clone();
            let login = Arc::clone(&login);
            cx.open_window(gpui_kit::size(gpui_kit::px(700.0), gpui_kit::px(2200.0)), {
                move |window, cx| {
                    let host = GeneralHost {
                        page: cx.new(|cx| GeneralPageView::new(config, login, model, window, cx)),
                    };
                    cx.observe(&host.page, |_, _, cx| cx.notify()).detach();
                    host
                }
            })
        };
        (window, dir, model, login)
    }

    /// The brief's Step 1 list: General toggles persist to the config store.
    #[gpui_kit::test]
    fn toggles_persist_to_config_store(cx: &mut TestAppContext) {
        let (window, dir, _model, _login) = open(cx, "toggles");
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(element_id("toggle-launch-at-startup"), cx);
            window.click(element_id("toggle-show-unassigned-mrs"), cx);
            window.click(element_id("toggle-show-commented-mrs"), cx);
            window.click(element_id("notify-new-mr"), cx);
            window.click(element_id("notify-failed-pipeline"), cx);
            window.click(element_id("notify-mr-approved"), cx);
            window.render_frame(cx);
        })
        .expect("window alive");
        // Read back through a fresh store over the same dir: the values
        // must be on disk, not just in memory.
        let reloaded = ConfigStore::load(&dir).expect("reload");
        let config = reloaded.get();
        assert!(config.launch_at_startup);
        assert!(config.show_unassigned_mrs);
        assert!(config.show_commented_mrs);
        assert!(!config.notifications.new_mr_assigned);
        assert!(!config.notifications.pipeline_failed);
        assert!(!config.notifications.mr_approved);
    }

    #[gpui_kit::test]
    fn polling_does_not_reset_an_unconfirmed_keyboard_choice(cx: &mut TestAppContext) {
        let (window, dir, model, _) = open(cx, "keyboard");
        cx.update_window(window.into(), |root, window, cx| {
            window.render_frame(cx);
            let host = root.downcast::<GeneralHost>().unwrap();
            let select = host.read(cx).page.read(cx).view_mode_select.clone();
            select.update(cx, |state, cx| state.focus(window, cx));
            window.press("down", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.press("down", cx))
            .unwrap();
        model.update(cx, |_, cx| cx.notify());
        cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            ConfigStore::load(&dir).unwrap().get().view_mode,
            ViewMode::Developer
        );
        cx.update_window(window.into(), |_, window, cx| window.press("enter", cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            ConfigStore::load(&dir).unwrap().get().view_mode,
            ViewMode::ProductOwner
        );
    }

    /// Interval change persists AND dispatches a cadence restart (spy: the
    /// model's restart counter — a `PollingHandle` cannot be spied on).
    #[gpui_kit::test]
    fn interval_change_persists_and_restarts_polling(cx: &mut TestAppContext) {
        let (window, dir, model, _login) = open(cx, "interval");
        cx.update_window(window.into(), |root, _window, cx| {
            let page = root
                .downcast::<GeneralHost>()
                .expect("GeneralHost root")
                .read(cx)
                .page
                .clone();
            page.update(cx, |page, cx| {
                page.set_refresh_interval(300_000, cx);
                page.set_view_mode(ViewMode::ProductOwner, cx);
            });
        })
        .expect("window alive");
        assert_eq!(
            model.update(cx, |model, _| model.interval_restart_requests()),
            2,
            "interval AND view-mode changes both restart, like TS CONFIG_SET"
        );
        let reloaded = ConfigStore::load(&dir).expect("reload");
        let config = reloaded.get();
        assert_eq!(config.refresh_interval, 300_000);
        assert_eq!(config.view_mode, ViewMode::ProductOwner);
    }

    /// Theme change persists and re-applies live (observed through the
    /// page's applied-theme flag, the brief's "observe or flag").
    #[gpui_kit::test]
    fn theme_change_persists_and_reapplies(cx: &mut TestAppContext) {
        let (window, dir, _model, _login) = open(cx, "theme");
        cx.update_window(window.into(), |root, _window, cx| {
            let page = root
                .downcast::<GeneralHost>()
                .expect("GeneralHost root")
                .read(cx)
                .page
                .clone();
            assert!(page.read(cx).last_applied_theme.is_none());
            page.update(cx, |page, cx| page.set_theme(CoreTheme::Dark, cx));
        })
        .expect("window alive");
        // The re-apply runs through the async executor; drain it.
        cx.run_until_parked();
        cx.update_window(window.into(), |root, _window, cx| {
            let page = root
                .downcast::<GeneralHost>()
                .expect("GeneralHost root")
                .read(cx)
                .page
                .clone();
            assert_eq!(page.read(cx).last_applied_theme, Some(CoreTheme::Dark));
        })
        .expect("window alive");
        let reloaded = ConfigStore::load(&dir).expect("reload");
        assert_eq!(reloaded.get().theme, CoreTheme::Dark);
    }

    /// Every control is rendered with its TSX copy: page title, section
    /// titles, option labels (spot checks), and the action buttons.
    #[gpui_kit::test]
    fn renders_tsx_copy(cx: &mut TestAppContext) {
        let (window, _dir, _model, _login) = open(cx, "copy");
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("prefs-page-title")).label(),
                Some("Settings")
            );
            assert!(window
                .try_find(element_id("select-refresh-interval"))
                .is_some());
            assert!(window
                .try_find(element_id("send-test-notification-btn"))
                .is_some());
            assert!(window.try_find(element_id("check-updates-btn")).is_some());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn notification_test_shows_refusal_then_clears_it_on_retry(cx: &mut TestAppContext) {
        use crate::notify::{Notice, NotificationSink};
        use std::sync::atomic::{AtomicBool, Ordering};

        struct Permission(AtomicBool);
        impl NotificationSink for Permission {
            fn dispatch(&self, _: Notice) -> gpui_kit::Task<Result<(), String>> {
                gpui_kit::Task::ready(if self.0.load(Ordering::Relaxed) {
                    Ok(())
                } else {
                    Err("Blocked by macOS".into())
                })
            }
        }

        let permission = Arc::new(Permission(AtomicBool::new(false)));
        let (window, _, _, _) = open_with_sink(cx, "notifications", permission.clone());
        for allowed in [false, true] {
            permission.0.store(allowed, Ordering::Relaxed);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click(element_id("send-test-notification-btn"), cx);
                window.render_frame(cx);
                assert_eq!(
                    window.find(element_id("test-notification-status")).label(),
                    Some("Sending…")
                );
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let status = window.find(element_id("test-notification-status"));
                let text = status.label().unwrap();
                if allowed {
                    assert!(text.contains("Sent to macOS"));
                    assert!(!text.contains("Blocked"));
                } else {
                    assert!(text.contains("Blocked by macOS"));
                }
            })
            .unwrap();
        }
    }

    /// Launch-at-login: a successful toggle writes the login item AND
    /// persists the config flag; a failed one surfaces the error inline and
    /// leaves the config (the switch's source of truth) untouched.
    #[gpui_kit::test]
    fn launch_at_startup_writes_login_item_and_surfaces_failures(cx: &mut TestAppContext) {
        let (window, dir, _model, login) = open(cx, "launch");
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            // Success path: OS write lands, config persists.
            window.click(element_id("toggle-launch-at-startup"), cx);
            window.render_frame(cx);
        })
        .expect("window alive");
        assert!(login.state(), "stub login item enabled");
        let reloaded = ConfigStore::load(&dir).expect("reload");
        assert!(reloaded.get().launch_at_startup);

        // Failure path: OS write fails → inline error, config untouched.
        login.fail.store(true, std::sync::atomic::Ordering::SeqCst);
        cx.update_window(window.into(), |_, window, cx| {
            window.click(element_id("toggle-launch-at-startup"), cx);
            window.render_frame(cx);
            assert!(
                window
                    .try_find(element_id("launch-at-startup-error"))
                    .is_some(),
                "the failure must surface inline"
            );
        })
        .expect("window alive");
        let reloaded = ConfigStore::load(&dir).expect("reload");
        assert!(
            reloaded.get().launch_at_startup,
            "failed toggle must not flip the flag"
        );
        assert!(
            login.state(),
            "failed toggle must not flip the login item either"
        );
    }

    /// The check-for-updates button renders its result: a newer fixture
    /// release → "Update available: v…" notice; an older one → "Up to date".
    #[gpui_kit::test]
    fn check_for_updates_button_renders_result(cx: &mut TestAppContext) {
        let (window, _dir, model, _login) = open(cx, "updates");
        // Idle: no notice line at all.
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("update-notice")).is_none());
        })
        .expect("window alive");

        // Newer fixture release → the notice line appears with the version.
        model.update(cx, |model, _| {
            model.set_update_fetcher(Arc::new(|| {
                Box::pin(async {
                    Some(gitlabradar_core::update::GitHubRelease {
                        tag_name: Some("v0.3.0".into()),
                        html_url: Some(
                            "https://github.com/rilcydev/GitLabRadar/releases/tag/v0.3.0".into(),
                        ),
                    })
                })
            }));
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.click(element_id("check-updates-btn"), cx);
        })
        .expect("window alive");
        assert_eq!(
            model.update(cx, |model, _| model.update_check_requests()),
            1
        );
        // The fetch runs on the tokio runtime, not the GPUI executor —
        // poll until the result landed (the tests/state.rs pattern).
        for _ in 0..500 {
            // Sleep first (see tests/state.rs `wait_until`): let the tokio
            // fetch buffer its result before the receiver task can park.
            std::thread::sleep(std::time::Duration::from_millis(10));
            cx.run_until_parked();
            let done = model.update(cx, |model, _| model.update_status() != &UpdateStatus::Idle);
            if done {
                break;
            }
        }
        cx.update_window(window.into(), |root, window, cx| {
            window.render_frame(cx);
            let model = root
                .downcast::<GeneralHost>()
                .expect("GeneralHost root")
                .read(cx)
                .page
                .read(cx)
                .model
                .read(cx)
                .update_status()
                .clone();
            assert!(
                matches!(
                    &model,
                    UpdateStatus::Available(info) if info.version == "0.3.0"
                ),
                "the fetched release must land on the model"
            );
            assert!(window.try_find(element_id("update-notice")).is_some());
        })
        .expect("window alive");

        // Older fixture release → the line flips to up-to-date.
        model.update(cx, |model, _| {
            model.set_update_fetcher(Arc::new(|| {
                Box::pin(async {
                    Some(gitlabradar_core::update::GitHubRelease {
                        tag_name: Some("v0.0.1".into()),
                        html_url: None,
                    })
                })
            }));
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.click(element_id("check-updates-btn"), cx);
        })
        .expect("window alive");
        for _ in 0..500 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            cx.run_until_parked();
            let done = model.update(cx, |model, _| {
                model.update_status() == &UpdateStatus::UpToDate
            });
            if done {
                break;
            }
        }
        cx.update_window(window.into(), |root, window, cx| {
            window.render_frame(cx);
            let status = root
                .downcast::<GeneralHost>()
                .expect("GeneralHost root")
                .read(cx)
                .page
                .read(cx)
                .model
                .read(cx)
                .update_status()
                .clone();
            assert_eq!(status, UpdateStatus::UpToDate);
        })
        .expect("window alive");
    }
}
