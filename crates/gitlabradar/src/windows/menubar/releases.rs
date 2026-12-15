//! Releases tab: the third developer content surface.
//!
//! Port of `src/renderer/features/releases/`: `ReleasesTab.tsx` (grouping,
//! dismiss/restore, loading/empty states, deployment rows) — `POReleaseRow`
//! is the Product-Owner view's row (Task 20), not this tab's.
//!
//! Mount point: `MenubarView::render_body` swaps this in for
//! `TabKind::Releases` (Task 19).
//!
//! Data flow, mirroring `mrs.rs`/`pipelines.rs`: rows render from
//! [`RadarModel`]'s published snapshot filtered by the config
//! `dismissedReleases` list; the interactions dispatch back through the
//! model — `dismiss_release`/`restore_releases` update the config list and
//! recompute the tray status (TS `GITLAB_DISMISS_RELEASE`/
//! `GITLAB_RESTORE_RELEASES`, handlers.ts:257-274).
//!
//! Deliberate TSX-over-brief decisions (documented in task-19-report.md):
//! - **Grouping.** Releases group by `projectPath || projectName ||
//!   'Unknown'` in first-seen order (the TS `Map`'s insertion order), one
//!   `SectionHeader` per project — NOT sorted (sorting is POView-only,
//!   index.html:3376).
//! - **Deployment rows.** This tab renders ReleasesTab's OWN vocabulary:
//!   one row per deployment with a status-text badge (icon + "Deployed"/
//!   "Deploying..."/…), then the environment (uppercased), an optional
//!   "by {user}" and the deployment datetime — NOT POReleaseRow's
//!   env-inside-badge grid (that is the PO row; Task 20 ports it).
//! - **No description.** `release.description` is never rendered in the
//!   developer tab (only `POReleaseRow` shows it, behind a simpleMarkdown
//!   toggle) — nothing to port here.
//! - **Dismiss button fade.** The release dismiss button has NO inline
//!   `opacity: 0.5` (unlike MR/pipeline): the base `.item-dismiss` rule
//!   keeps it invisible until the row is hovered. gpui has no
//!   ancestor-hover selector, but it does have group hover — the row is a
//!   `group("release")` and the button fades in via
//!   `group_hover("release", …)`, and stays clickable while invisible.
//! - **"Configure projects" button.** The TSX empty state opens
//!   `showPreferences()`; the click opens (or focuses) the preferences
//!   window.

use std::sync::Arc;

use crate::state::RadarModel;
use gitlabradar_core::models::{Deployment, DeploymentStatus, Release};
use gitlabradar_core::store::ConfigStore;
use gpui_kit::component::Theme;
use gpui_kit::{
    div, px, relative, white, AnyElement, App, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _,
};

use super::fmt;
use super::tabs::{self, Section};
use crate::windows::theme_exact as tx;

// index.html:3188-3193 / ReleasesTab.tsx `DEPLOYMENT_STATUS_TEXT`: the known
// statuses' display words; `DeploymentStatus` is a closed enum, so the TS
// `|| 'Unknown'` fallback is unreachable here.
fn status_text(status: DeploymentStatus) -> &'static str {
    match status {
        DeploymentStatus::Success => "Deployed",
        DeploymentStatus::Running => "Deploying...",
        DeploymentStatus::Failed => "Failed",
        DeploymentStatus::Created => "Pending",
        DeploymentStatus::Canceled => "Canceled",
    }
}

/// Status badge (background, border, text) per index.html:1084-1123
/// `.deployment-badge.<status>`: success/running/failed/created have tinted
/// rules; `canceled` has NO rule (verified against the source) and falls
/// back to the unstyled base `.deploymentBadge` — `None` here means "no
/// chip colors", exactly like the pipelines tab's canceled status chip. No
fn badge_colors(status: DeploymentStatus) -> Option<(Hsla, Hsla, Hsla)> {
    match status {
        DeploymentStatus::Success => Some((
            tx::TOKEN_ACCENT_GREEN.opacity(0.15),
            tx::TOKEN_ACCENT_GREEN.opacity(0.3),
            tx::TOKEN_ACCENT_GREEN,
        )),
        DeploymentStatus::Running => Some((
            tx::TOKEN_ACCENT_BLUE.opacity(0.15),
            tx::TOKEN_ACCENT_BLUE.opacity(0.3),
            tx::TOKEN_ACCENT_BLUE,
        )),
        DeploymentStatus::Failed => Some((
            tx::TOKEN_ACCENT_RED.opacity(0.15),
            tx::TOKEN_ACCENT_RED.opacity(0.3),
            tx::TOKEN_ACCENT_RED,
        )),
        DeploymentStatus::Created => Some((
            tx::TOKEN_ACCENT_ORANGE.opacity(0.15),
            tx::TOKEN_ACCENT_ORANGE.opacity(0.3),
            tx::TOKEN_ACCENT_ORANGE,
        )),
        DeploymentStatus::Canceled => None,
    }
}

/// The badge's leading glyph (ReleasesTab.tsx `DEPLOYMENT_ICONS`: check /
/// dashed circle / cross / dot / boxed square), as glyph stand-ins per the
/// shell convention until Task 23 wires real icons.
fn icon_glyph(status: DeploymentStatus) -> &'static str {
    match status {
        DeploymentStatus::Success => "✓",
        DeploymentStatus::Running => "◌",
        DeploymentStatus::Failed => "✕",
        DeploymentStatus::Created => "●",
        DeploymentStatus::Canceled => "▫",
    }
}

/// TSX `release.releasedAt || release.createdAt`, parsed (real GitLab data
/// always parses; the TS `formatTime` would render "NaNd" — not ported,
/// same as the pipelines tab).
fn released_at(release: &Release) -> Option<jiff::Timestamp> {
    let raw = if release.released_at.is_empty() {
        &release.created_at
    } else {
        &release.released_at
    };
    raw.parse().ok()
}

/// TSX `DeploymentRows` (index.html:3203-3231): one row per deployment, or
/// the single "Not deployed" badge when the release has none (the TSX also
/// treats a missing array as empty).
fn deployment_rows(release: &Release, theme: &Theme) -> AnyElement {
    let id = release.id;
    let mut block = div()
        .id(SharedString::from(format!("release-deployments-{id}")))
        .test_support()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .mt(px(10.0))
        .pt(px(10.0))
        .border_t_1()
        .border_color(tx::TOKEN_GLASS_BORDER);
    match release.deployments.as_deref() {
        None | Some(&[]) => block = block.child(not_deployed_badge(id, theme)),
        Some(deployments) => {
            for dep in deployments {
                block = block.child(deployment_row(release.id, dep, theme));
            }
        }
    }
    block.into_any_element()
}

/// TSX `deploymentBadgeNone`: the muted "Not deployed" badge with
/// ReleasesTab's circle-plus icon (a plus sign inside the outline — the PO
/// view's bare-circle variant is a different icon set, Task 20's concern).
fn not_deployed_badge(release_id: i64, _theme: &Theme) -> AnyElement {
    div()
        .id(SharedString::from(format!(
            "release-not-deployed-{release_id}"
        )))
        .test_support()
        .aria_label("Not deployed")
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(8.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .bg(tx::TOKEN_BG_CARD)
        .border_1()
        .border_color(tx::TOKEN_GLASS_BORDER)
        .text_color(tx::TOKEN_TEXT_TERTIARY)
        .child("⊕")
        .child("Not deployed")
        .into_any_element()
}

/// One `.releaseDeploymentRow`: status badge (icon + status word), the
/// environment (uppercased small caps), an optional "by {name}" and the
/// deployment datetime pushed right.
fn deployment_row(release_id: i64, dep: &Deployment, _theme: &Theme) -> AnyElement {
    let text = status_text(dep.status);
    let env = dep.environment.to_uppercase();
    let mut row = div()
        .id(SharedString::from(format!(
            "release-dep-{release_id}-{}",
            dep.id
        )))
        .test_support()
        .aria_label(format!("{text} {}", dep.environment))
        .flex()
        .items_center()
        .gap(px(8.0));
    let badge = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(8.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .child(icon_glyph(dep.status))
        .child(text);
    row = row.child(match badge_colors(dep.status) {
        Some((bg, border, fg)) => badge.bg(bg).border_1().border_color(border).text_color(fg),
        // Canceled / unknown: the unstyled base badge — no colors at all.
        None => badge.text_color(tx::TOKEN_TEXT_PRIMARY),
    });
    row = row.child(
        div()
            .text_size(px(10.0))
            .text_color(tx::TOKEN_TEXT_TERTIARY)
            .child(env),
    );
    if let Some(trigger) = &dep.triggered_by {
        row = row.child(
            div()
                .italic()
                .text_size(px(10.0))
                .text_color(tx::TOKEN_TEXT_TERTIARY)
                .child(format!("by {}", trigger.name)),
        );
    }
    // index.html:3217-3219 — TSX formatDateTime (full datetime, not an age).
    if let Some(at) = dep.deployed_at.as_deref().and_then(|raw| raw.parse().ok()) {
        row = row.child(
            div()
                .ml_auto()
                .text_size(px(10.0))
                .text_color(tx::TOKEN_TEXT_MUTED)
                .child(fmt::full_datetime(at)),
        );
    }
    row.into_any_element()
}

/// TSX `ReleaseRow` (index.html:3233-3252): one flat flex row — icon, then
/// the content column (title, tag chip, deployments), then the released age
/// and the dismiss button as DIRECT `.item` children (not nested in a
/// header row like MR/pipeline). Clicking anywhere except the dismiss
/// button opens `release.webUrl` (guarded: non-optional at compile time,
/// not at runtime — same reasoning as PipelineRow's `job.webUrl`).
fn row(
    release: &Release,
    config: &Arc<ConfigStore>,
    model: &Entity<RadarModel>,
    theme: &Theme,
) -> AnyElement {
    let id = release.id;
    // index.html:3239 — the fallback chain, literally.
    let title = if !release.name.is_empty() {
        release.name.clone()
    } else {
        release.tag_name.clone()
    };

    let mut content = div().flex_1().min_w_0();
    content = content.child(
        div()
            .id(SharedString::from(format!("release-title-{id}")))
            .test_support()
            .aria_label(title.clone())
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(tx::TOKEN_TEXT_PRIMARY)
            .truncate()
            .mb(px(4.0))
            .child(title),
    );
    content = content.child(
        div().flex().items_center().child(
            div()
                .id(SharedString::from(format!("release-tag-{id}")))
                .test_support()
                .aria_label(release.tag_name.clone())
                .font_family(theme.mono_font_family.clone())
                .text_size(px(11.0))
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .bg(tx::TOKEN_ACCENT_PURPLE.opacity(0.15))
                .border_1()
                .border_color(tx::TOKEN_ACCENT_PURPLE.opacity(0.3))
                .text_color(tx::TOKEN_ACCENT_PURPLE)
                .child(release.tag_name.clone()),
        ),
    );
    content = content.child(deployment_rows(release, theme));

    let mut line = div()
        .flex()
        .items_start()
        .gap(px(14.0))
        .child(
            // index.html:3236 `.item-icon.release`: green gradient box
            // (`--radius-md` 12px), 18px check circle.
            div()
                .size(px(40.0))
                .rounded(px(tx::RADIUS_MD))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .bg(tx::gradient_green())
                .text_color(white())
                .text_size(px(18.0))
                .child("✓"),
        )
        .child(content);
    // index.html:3247 — releasedAt || createdAt, as an age (TS formatTime).
    if let Some(age) = released_at(release).map(fmt::age) {
        line = line.child(
            div()
                .id(SharedString::from(format!("release-time-{id}")))
                .test_support()
                .aria_label(age.clone())
                .flex_shrink_0()
                .mt(px(2.0))
                .text_size(px(11.0))
                .text_color(tx::TOKEN_TEXT_TERTIARY)
                .child(age),
        );
    }
    line = line.child(dismiss_button(release, config, model, theme));

    tabs::row_card(SharedString::from(format!("release-row-{id}")), theme)
        .group("release")
        .on_click({
            let url = release.web_url.clone();
            move |_, _, cx| {
                if !url.is_empty() {
                    cx.open_url(&url);
                }
            }
        })
        .child(line)
        .into_any_element()
}

/// TSX `.itemDismiss` WITHOUT the MR/pipeline inline `opacity: 0.5`: the
/// base rule fades it in only on `.item:hover` (see the module doc). The
/// row is the hover group; this button starts at opacity 0 and becomes
/// opaque when the group hovers, with the red tint on its own hover.
fn dismiss_button(
    release: &Release,
    config: &Arc<ConfigStore>,
    model: &Entity<RadarModel>,
    _theme: &Theme,
) -> AnyElement {
    let id = release.id;
    div()
        .id(SharedString::from(format!("release-dismiss-{id}")))
        .test_support()
        .aria_label("Hide this release")
        .size(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .cursor_pointer()
        .flex_shrink_0()
        .ml(px(8.0))
        .text_size(px(11.0))
        .text_color(tx::TOKEN_TEXT_TERTIARY)
        .opacity(0.0)
        .group_hover("release", |style| style.opacity(1.0))
        .hover(move |style| {
            style
                .bg(tx::TOKEN_ACCENT_RED.opacity(0.15))
                .text_color(tx::TOKEN_ACCENT_RED)
        })
        // Glyph stands in for the TSX × SVG; icons/assets are wired in
        // Task 23.
        .child("✕")
        .on_click({
            let config = Arc::clone(config);
            let model = model.clone();
            move |_, _, cx| {
                // TSX: stopPropagation so the row's open-url handler does
                // not fire.
                cx.stop_propagation();
                model.update(cx, |model, cx| model.dismiss_release(id, &config, cx));
            }
        })
        .into_any_element()
}

/// TSX loading state (`releases-loading`).
fn loading_state(_theme: &Theme) -> AnyElement {
    // CSS-only: 0.8s linear loading-spin animation.
    div()
        .id("releases-loading")
        .test_support()
        .aria_label("Loading releases...")
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .py(px(48.0))
        .px(px(24.0))
        .child(
            div()
                .relative()
                .size(px(40.0))
                .mb(px(16.0))
                .child(
                    div()
                        .size(px(40.0))
                        .rounded_full()
                        .border_3()
                        .border_color(tx::TOKEN_GLASS_BORDER),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .left(px(10.0))
                        .w(px(20.0))
                        .h(px(3.0))
                        .bg(tx::TOKEN_ACCENT_PURPLE),
                ),
        )
        .child(
            div()
                .text_size(px(14.0))
                .text_color(tx::TOKEN_TEXT_SECONDARY)
                .child("Loading releases..."),
        )
        .into_any_element()
}

/// TSX `EmptyState` for a fully empty tab (`releases-empty`): download-tray
/// icon → glyph stand-in. The "Configure projects" action keeps its button
/// (unlike the pipelines tab, whose action was unreachable): with accounts
/// configured but no watched releases it is reachable — the click opens
/// (or focuses) the preferences window.
fn empty_state(_theme: &Theme) -> AnyElement {
    div()
        .id("releases-empty")
        .test_support()
        .aria_label("No Releases")
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .py(px(48.0))
        .px(px(24.0))
        .child(
            div()
                .size(px(80.0))
                .mb(px(20.0))
                .rounded_full()
                .bg(tx::TOKEN_BG_CARD)
                .border_1()
                .border_color(tx::TOKEN_GLASS_BORDER)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(32.0))
                .text_color(tx::TOKEN_TEXT_TERTIARY)
                .child("↓"),
        )
        .child(
            div()
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tx::TOKEN_TEXT_PRIMARY)
                .mb(px(8.0))
                .child("No Releases"),
        )
        .child(
            div()
                .text_size(px(13.0))
                .text_color(tx::TOKEN_TEXT_SECONDARY)
                .mb(px(24.0))
                .max_w(px(260.0))
                .line_height(relative(1.5))
                .child("Configure projects to follow in preferences to see their releases"),
        )
        .child(
            div()
                .id("config-releases-btn")
                .test_support()
                .aria_label("Configure projects")
                .cursor_pointer()
                .px(px(20.0))
                .py(px(10.0))
                .mt(px(8.0))
                .rounded(px(tx::RADIUS_MD))
                .bg(tx::gradient_purple())
                .text_color(white())
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Configure projects")
                .on_click(|_, _, cx| {
                    // TSX api.app.showPreferences(): opens (or focuses) the
                    // preferences window (Task 21).
                    crate::windows::prefs::PrefsWindow::open(cx);
                }),
        )
        .into_any_element()
}

/// "N hidden — Show all" notice above the sections (TSX `dismissedNotice`,
/// with its `release${count > 1 ? 's' : ''}` pluralization).
fn dismissed_notice(
    count: usize,
    config: &Arc<ConfigStore>,
    model: &Entity<RadarModel>,
    _theme: &Theme,
) -> AnyElement {
    div()
        .id("dismissed-releases-notice")
        .test_support()
        .aria_label(format!(
            "{count} release{} hidden",
            if count > 1 { "s" } else { "" }
        ))
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .px(px(16.0))
        .py(px(10.0))
        .mb(px(12.0))
        .rounded(px(tx::RADIUS_MD))
        .bg(tx::TOKEN_BG_CARD)
        .border_1()
        .border_color(tx::TOKEN_GLASS_BORDER)
        .text_size(px(12.0))
        .text_color(tx::TOKEN_TEXT_SECONDARY)
        .child(format!(
            "{count} release{} hidden",
            if count > 1 { "s" } else { "" }
        ))
        .child(
            div()
                .id("restore-releases-btn")
                .test_support()
                .aria_label("Show all")
                .cursor_pointer()
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(tx::TOKEN_GLASS_BORDER)
                .text_size(px(11.0))
                .text_color(tx::TOKEN_TEXT_PRIMARY)
                .hover(move |style| {
                    style
                        .bg(tx::TOKEN_BG_CARD_HOVER)
                        .border_color(tx::TOKEN_ACCENT_PURPLE)
                })
                .child("Show all")
                .on_click({
                    let config = Arc::clone(config);
                    let model = model.clone();
                    move |_, _, cx| {
                        model.update(cx, |model, cx| model.restore_releases(&config, cx));
                    }
                }),
        )
        .into_any_element()
}

/// TSX grouping (index.html:3154-3162): key =
/// `projectPath || projectName || 'Unknown'`, first-seen order preserved
/// (the TS `Map` iterates in insertion order). Deliberately NOT sorted.
fn group_by_project<'a>(releases: &[&'a Release]) -> Vec<(&'a str, Vec<&'a Release>)> {
    let mut groups: Vec<(&str, Vec<&Release>)> = Vec::new();
    for release in releases {
        let key = if !release.project_path.is_empty() {
            release.project_path.as_str()
        } else if !release.project_name.is_empty() {
            release.project_name.as_str()
        } else {
            "Unknown"
        };
        match groups.iter_mut().find(|(group, _)| *group == key) {
            Some((_, group)) => group.push(release),
            None => groups.push((key, vec![release])),
        }
    }
    groups
}

/// The releases tab body: dismissed notice, then one section per project
/// with its rows. All interactions dispatch through the model so the shell
/// (which observes the model) re-renders and the tray follows.
pub fn render_tab(model: &Entity<RadarModel>, config: Arc<ConfigStore>, cx: &App) -> AnyElement {
    let theme = Theme::global(cx);
    let snapshot = model.read(cx).snapshot();
    // TSX: the whole tab shows the loading state until the first poll
    // settles (TS `data.isLoading` → `RadarSnapshot.loading`).
    if snapshot.loading {
        return loading_state(theme);
    }
    // TSX `visibleReleases = data.releases.filter(r => !dismissedReleaseIds.includes(r.id))`.
    let dismissed: Vec<i64> = config.get().dismissed_releases.clone();
    let visible: Vec<&Release> = snapshot
        .releases
        .iter()
        .filter(|release| !dismissed.contains(&release.id))
        .collect();
    let dismissed_count = snapshot.releases.len() - visible.len();

    // TSX: the empty state wins over everything (including the notice).
    if visible.is_empty() && dismissed_count == 0 {
        return empty_state(theme);
    }

    let mut root = div()
        .id("releases-list")
        .test_support()
        .flex()
        .flex_col()
        .w_full();

    if dismissed_count > 0 {
        root = root.child(dismissed_notice(dismissed_count, &config, model, theme));
    }

    for (project, project_releases) in group_by_project(&visible) {
        // index.html:3178-3185 — `var(--gradient-green)` icon background.
        let mut section = Section::new(
            SharedString::from(format!("section-releases-{project}")),
            project,
            project_releases.len(),
        )
        .icon_color(tx::gradient_green());
        for release in &project_releases {
            section = section.child(row(release, &config, model, theme));
        }
        if let Some(block) = section.render(theme) {
            root = root.child(block);
        }
    }

    root.into_any_element()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gitlabradar_core::models::{
        AppConfig, Deployment, DeploymentStatus, DeploymentTriggeredBy,
    };
    use gitlabradar_core::polling::{RadarSnapshot, UntagSnapshot};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext as _, Context, ElementId, Render, TestAppContext, Window};

    use super::*;

    // ---- fixtures -------------------------------------------------------

    /// Hermetic data dir (process id keeps parallel tests apart).
    fn data_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gitlabradar-releases-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test data dir");
        dir
    }

    fn config_with(name: &str, configure: impl FnOnce(&mut AppConfig)) -> Arc<ConfigStore> {
        let store = ConfigStore::load(&data_dir(name)).expect("config store loads");
        store.update(configure);
        Arc::new(store)
    }

    fn release(id: i64, project_path: &str) -> Release {
        Release {
            id,
            tag_name: format!("v1.{id}.0"),
            name: format!("Release {id}"),
            description: "release notes that the developer tab never renders".into(),
            released_at: "2026-12-10T10:00:00Z".into(),
            created_at: "2026-12-10T09:00:00Z".into(),
            web_url: format!("https://gitlab.example/{project_path}/-/releases/v1.{id}.0"),
            project_id: 1,
            project_name: "proj".into(),
            project_path: project_path.into(),
            author: gitlabradar_core::models::MergeRequestAuthor::default(),
            deployments: None,
            account_id: "a1".into(),
        }
    }

    fn deployment(id: i64, status: DeploymentStatus, environment: &str) -> Deployment {
        Deployment {
            id,
            status,
            environment: environment.into(),
            deployed_at: Some("2026-12-11T08:30:00Z".into()),
            web_url: String::new(),
            triggered_by: None,
        }
    }

    /// 3 releases over 2 projects, first-seen order a, b, a: group/a gets
    /// releases 1 and 3, group/b release 2. Release 1 carries TWO
    /// deployment rows (the brief's 2-environment fixture), release 2 has
    /// none ("Not deployed").
    fn canned_snapshot() -> Arc<RadarSnapshot> {
        let mut snapshot = RadarSnapshot::empty();
        snapshot.loading = false;

        let mut first = release(1, "group/a");
        let mut running = deployment(11, DeploymentStatus::Running, "staging");
        running.triggered_by = Some(DeploymentTriggeredBy {
            name: "Alice".into(),
            username: "alice".into(),
            avatar_url: String::new(),
        });
        first.deployments = Some(vec![
            deployment(10, DeploymentStatus::Success, "production"),
            running,
        ]);
        let empty = release(2, "group/b");
        snapshot.releases = vec![first, empty, release(3, "group/a")];
        Arc::new(snapshot)
    }

    fn canned_untag(snapshot: &RadarSnapshot) -> Arc<UntagSnapshot> {
        Arc::new(UntagSnapshot {
            untag_projects: Vec::new(),
            excluded_count: 0,
            last_updated: snapshot.last_updated,
            loading: false,
        })
    }

    /// A minimal window host rendering exactly the releases tab,
    /// re-rendering on every model notify — the same observer wiring
    /// MenubarView uses.
    struct ReleasesHost {
        model: Entity<RadarModel>,
        config: Arc<ConfigStore>,
    }

    impl Render for ReleasesHost {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(render_tab(&self.model, Arc::clone(&self.config), cx))
        }
    }

    fn host_window(
        cx: &mut TestAppContext,
        name: &str,
    ) -> (
        gpui_kit::WindowHandle<ReleasesHost>,
        Entity<RadarModel>,
        Arc<ConfigStore>,
    ) {
        cx.update(gpui_kit::init);
        let config = config_with(name, |_| {});
        let handle = gitlabradar_core::polling::spawn(data_dir(&format!("{name}-engine")));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let snapshot = canned_snapshot();
            model.apply_snapshots(Arc::clone(&snapshot), canned_untag(&snapshot), cx);
        });
        let window = open_stateless_window(cx, &model, &config);
        (window, model, config)
    }

    fn open_stateless_window(
        cx: &mut TestAppContext,
        model: &Entity<RadarModel>,
        config: &Arc<ConfigStore>,
    ) -> gpui_kit::WindowHandle<ReleasesHost> {
        let config = Arc::clone(config);
        let model = model.clone();
        // Tall enough that every row is on screen — clicks require
        // visibility (find works for offscreen elements, not clicks).
        cx.open_window(
            gpui_kit::size(gpui_kit::px(420.0), gpui_kit::px(900.0)),
            move |_, cx| {
                let host = ReleasesHost { model, config };
                cx.observe(&host.model, |_, _, cx| cx.notify()).detach();
                host
            },
        )
    }

    fn element_id(id: impl Into<SharedString>) -> ElementId {
        ElementId::Name(id.into())
    }

    // ---- grouping + deployment rows (the brief's Step 1 list) -----------

    #[gpui_kit::test]
    fn releases_group_by_project_in_first_seen_order(cx: &mut TestAppContext) {
        let (handle, _model, _config) = host_window(cx, "grouping");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // Two sections, one per project group (no "proj" section: the
            // path wins the fallback chain). The observed element is the
            // section HEADER (`{id}-header`), not the root.
            assert!(window
                .try_find(element_id("section-releases-group/a-header"))
                .is_some());
            assert!(window
                .try_find(element_id("section-releases-group/b-header"))
                .is_some());
            // First-seen order: group/a (releases 1, 3) above group/b (2).
            let y = |path: &str| {
                window
                    .find(element_id(format!("section-releases-{path}-header")))
                    .bounds()
                    .origin
                    .y
            };
            assert!(y("group/a") < y("group/b"));
            // All three rows render, including the repeated group's second.
            for id in [1, 2, 3] {
                assert!(window
                    .try_find(element_id(format!("release-row-{id}")))
                    .is_some());
            }
            // Row anatomy: title (name), tag chip, released age.
            assert_eq!(
                window.find(element_id("release-title-1")).label(),
                Some("Release 1")
            );
            assert_eq!(
                window.find(element_id("release-tag-1")).label(),
                Some("v1.1.0")
            );
            assert!(window.try_find(element_id("release-time-1")).is_some());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn deployment_rows_render_per_environment_with_status_words(cx: &mut TestAppContext) {
        let (handle, _model, _config) = host_window(cx, "deployments");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // Release 1: two environments, status text + env name each.
            assert_eq!(
                window.find(element_id("release-dep-1-10")).label(),
                Some("Deployed production")
            );
            assert_eq!(
                window.find(element_id("release-dep-1-11")).label(),
                Some("Deploying... staging")
            );
            // Release 2 has no deployments: the muted "Not deployed" badge.
            assert_eq!(
                window.find(element_id("release-not-deployed-2")).label(),
                Some("Not deployed")
            );
            assert!(window.try_find(element_id("release-dep-2-10")).is_none());
        })
        .expect("window alive");
    }

    // ---- dismiss / restore ----------------------------------------------

    #[gpui_kit::test]
    fn dismiss_click_hides_the_release_and_restore_brings_it_back(cx: &mut TestAppContext) {
        let (handle, model, config) = host_window(cx, "dismiss-restore");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("release-row-1")).is_some());
            // The dismiss button fades in on ROW hover (the TSX base
            // `.item-dismiss` is opacity 0 until `.item:hover`) — hover the
            // row first, then click the revealed button.
            window.hover(element_id("release-row-1"), cx);
            window.render_frame(cx);
            window.click(element_id("release-dismiss-1"), cx);
            window.render_frame(cx);
            assert!(window.try_find(element_id("release-row-1")).is_none());
            // The notice pluralizes with the fixture's other releases still
            // visible (dismissed count is 1 here).
            assert_eq!(
                window.find(element_id("dismissed-releases-notice")).label(),
                Some("1 release hidden")
            );
            // The "Show all" restore footer is present.
            assert!(window
                .try_find(element_id("restore-releases-btn"))
                .is_some());
        })
        .expect("window alive");
        assert_eq!(config.get().dismissed_releases, vec![1]);
        assert_eq!(
            model.update(cx, |model, _| model.status_recalculations()),
            1
        );

        cx.update_window(handle.into(), |_, window, cx| {
            window.click(element_id("restore-releases-btn"), cx);
            window.render_frame(cx);
            assert!(window.try_find(element_id("release-row-1")).is_some());
            assert!(window
                .try_find(element_id("dismissed-releases-notice"))
                .is_none());
        })
        .expect("window alive");
        assert!(config.get().dismissed_releases.is_empty());
    }

    // ---- loading / empty states -----------------------------------------

    #[gpui_kit::test]
    fn loading_snapshot_renders_the_loading_state(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let config = config_with("loading", |_| {});
        let handle = gitlabradar_core::polling::spawn(data_dir("loading-engine"));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let snapshot = RadarSnapshot::empty();
            assert!(snapshot.loading, "empty snapshot starts loading");
            model.apply_snapshots(
                Arc::new(snapshot),
                canned_untag(&RadarSnapshot::empty()),
                cx,
            );
        });
        let window = open_stateless_window(cx, &model, &config);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("releases-loading")).label(),
                Some("Loading releases...")
            );
            // Loading wins over the section list and the empty state.
            assert!(window.try_find(element_id("releases-list")).is_none());
            assert!(window.try_find(element_id("releases-empty")).is_none());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn empty_snapshot_renders_the_empty_state(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let config = config_with("empty", |_| {});
        let handle = gitlabradar_core::polling::spawn(data_dir("empty-engine"));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let mut snapshot = RadarSnapshot::empty();
            snapshot.loading = false;
            model.apply_snapshots(
                Arc::new(snapshot),
                canned_untag(&RadarSnapshot::empty()),
                cx,
            );
        });
        let window = open_stateless_window(cx, &model, &config);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("releases-empty")).label(),
                Some("No Releases")
            );
            // Reachable with accounts configured: the preferences action.
            assert!(window.try_find(element_id("config-releases-btn")).is_some());
        })
        .expect("window alive");
    }
}
