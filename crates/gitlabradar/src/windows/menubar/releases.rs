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
//!   keeps it invisible until the row is hovered.
//! - **"Configure projects" button.** The TSX empty state opens
//!   `showPreferences()`; the click opens (or focuses) the preferences
//!   window.

use std::sync::Arc;

use crate::state::RadarModel;
use gitlabradar_core::models::{Deployment, DeploymentStatus, Release};
use gitlabradar_core::store::ConfigStore;
use gpui_kit::component::Theme;
use gpui_kit::{
    div, px, white, AnyElement, App, Entity, FontWeight, Hsla, InteractiveElement as _,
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

/// Original SVGs from `ReleasesTab.tsx` / `POReleaseRow.tsx` (same paths in
/// both views), passed to [`tx::icon`].
const DEPLOYMENT_SUCCESS_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M13.78 4.22a.75.75 0 0 1 0 1.06l-7.25 7.25a.75.75 0 0 1-1.06 0L2.22 9.28a.75.75 0 1 1 1.06-1.06L6 10.94l6.72-6.72a.75.75 0 0 1 1.06 0z"/></svg>"#;
const DEPLOYMENT_RUNNING_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" fill="none" stroke="#000" stroke-width="2" stroke-dasharray="20" stroke-dashoffset="10"/></svg>"##;
const DEPLOYMENT_FAILED_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.72 3.72a.75.75 0 0 1 1.06 0L8 6.94l3.22-3.22a.75.75 0 1 1 1.06 1.06L9.06 8l3.22 3.22a.75.75 0 1 1-1.06 1.06L8 9.06l-3.22 3.22a.75.75 0 0 1-1.06-1.06L6.94 8 3.72 4.78a.75.75 0 0 1 0-1.06z"/></svg>"#;
const DEPLOYMENT_CREATED_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="3"/></svg>"#;
const DEPLOYMENT_CANCELED_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 0a8 8 0 1 0 0 16A8 8 0 0 0 8 0zM5.5 5.5h5v5h-5v-5z"/></svg>"#;
/// ReleasesTab's "not deployed" icon: circle outline PLUS a centered
/// plus-sign (POReleaseRow's equivalent is the bare circle).
const NOT_DEPLOYED_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1zM0 8a8 8 0 1 1 16 0A8 8 0 0 1 0 8z"/><path d="M8 4a.75.75 0 0 1 .75.75v2.5h2.5a.75.75 0 0 1 0 1.5h-2.5v2.5a.75.75 0 0 1-1.5 0v-2.5h-2.5a.75.75 0 0 1 0-1.5h2.5v-2.5A.75.75 0 0 1 8 4z"/></svg>"#;
/// Per-item `.item-icon.release` glyph (check circle).
const ITEM_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10c.69 0 1.36-.08 2-.21v-2.01c-.64.14-1.31.22-2 .22-4.41 0-8-3.59-8-8s3.59-8 8-8 8 3.59 8 8c0 .69-.08 1.36-.22 2h2.01c.13-.64.21-1.31.21-2 0-5.52-4.48-10-10-10zm-2 13l-4-4 1.41-1.41L10 12.17l6.59-6.59L18 7l-8 8z"/></svg>"#;

/// Status badge (background, border, text) per index.html:1084-1123
/// `.deployment-badge.<status>`: success/running/failed/created have tinted
/// rules; `canceled` has NO rule and falls back to the unstyled base
/// `.deploymentBadge` — `None` here means "no chip colors".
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

/// The status badge's original 16px glyph.
fn deployment_icon(status: DeploymentStatus) -> &'static [u8] {
    match status {
        DeploymentStatus::Success => DEPLOYMENT_SUCCESS_SVG,
        DeploymentStatus::Running => DEPLOYMENT_RUNNING_SVG,
        DeploymentStatus::Failed => DEPLOYMENT_FAILED_SVG,
        DeploymentStatus::Created => DEPLOYMENT_CREATED_SVG,
        DeploymentStatus::Canceled => DEPLOYMENT_CANCELED_SVG,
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
    let p = tx::palette(theme);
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
        .border_color(p.border);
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
/// ReleasesTab's circle-plus icon.
fn not_deployed_badge(release_id: i64, theme: &Theme) -> AnyElement {
    let p = tx::palette(theme);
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
        .bg(p.card)
        .border_1()
        .border_color(p.border)
        .text_color(p.tertiary)
        .child(tx::icon(NOT_DEPLOYED_SVG, 12.0, p.tertiary))
        .child("Not deployed")
        .into_any_element()
}

/// One `.releaseDeploymentRow`: status badge (icon + status word), the
/// environment (uppercased), an optional "by {name}" and the deployment
/// datetime pushed right.
fn deployment_row(release_id: i64, dep: &Deployment, theme: &Theme) -> AnyElement {
    let p = tx::palette(theme);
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
        .flex_wrap()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(px(8.0));
    let colors = badge_colors(dep.status);
    let (bg, border, fg) = colors.unwrap_or((p.card, p.border, p.primary));
    let mut badge = div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(6.0))
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(8.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .child(tx::icon(deployment_icon(dep.status), 12.0, fg))
        .child(text);
    // Canceled / unknown: the unstyled base badge — no bg/border colors.
    if colors.is_some() {
        badge = badge.bg(bg).border_1().border_color(border);
    }
    row = row.child(badge.text_color(fg));
    row = row.child(
        div()
            .max_w(gpui_kit::relative(1.0))
            .whitespace_normal()
            .text_size(px(10.0))
            .text_color(p.tertiary)
            .child(env),
    );
    let deployed_at = dep.deployed_at.as_deref().and_then(|raw| raw.parse().ok());
    if dep.triggered_by.is_some() || deployed_at.is_some() {
        // Keep the environment intact. Wrap the metadata as a unit when
        // there isn't room for the name and a full calendar date beside it.
        let both = dep.triggered_by.is_some() && deployed_at.is_some();
        let mut details = div()
            .flex()
            .min_w_0()
            .flex_grow_1()
            .flex_basis(px(if both { 106. } else { 58. }))
            .items_center()
            .gap(px(8.))
            .whitespace_normal()
            .text_size(px(10.0));
        if let Some(trigger) = &dep.triggered_by {
            details = details.child(
                div()
                    .min_w_0()
                    .italic()
                    .text_color(p.tertiary)
                    .child(format!("by {}", trigger.name)),
            );
        }
        if let Some(at) = deployed_at {
            details = details.child(
                div()
                    .ml_auto()
                    .min_w(px(58.))
                    .text_color(p.muted)
                    .child(fmt::full_datetime(at)),
            );
        }
        row = row.child(details);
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
    let p = tx::palette(theme);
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
            .text_color(p.primary)
            .truncate()
            .mb(px(4.0))
            .child(title),
    );
    content = content.child(
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_w_0()
            .overflow_hidden()
            .text_size(px(11.0))
            .text_color(p.secondary)
            .child(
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
        .w_full()
        .child(
            // index.html:3236 `.item-icon.release`: 40px green gradient box
            // (`--radius-md` 12px), 18px check-circle SVG, green glow.
            div()
                .size(px(40.0))
                .rounded(px(tx::RADIUS_MD))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .bg(tx::gradient_green())
                .shadow(vec![tx::shadow(4.0, 12.0, tx::TOKEN_ACCENT_GREEN_GLOW)])
                .child(tx::icon(ITEM_SVG, 18.0, white())),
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
                .text_color(p.tertiary)
                .child(age),
        );
    }
    line = line.child(
        tabs::dismiss_button(
            format!("release-dismiss-{id}").into(),
            "Hide this release",
            theme,
            {
                let config = Arc::clone(config);
                let model = model.clone();
                move |cx| model.update(cx, |model, cx| model.dismiss_release(id, &config, cx))
            },
        )
        .opacity(0.0)
        .group_hover("item-card", |style| style.opacity(1.0)),
    );

    tabs::row_card(SharedString::from(format!("release-row-{id}")), None, theme)
        .cursor_pointer()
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
        return tabs::loading_state("releases-loading", "Loading releases...", theme);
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
        return tabs::empty_state(
            "releases-empty",
            "No Releases",
            "Configure projects to follow in preferences to see their releases",
            tabs::EmptyIcon::Releases,
            Some(("config-releases-btn", "Configure projects")),
            theme,
        );
    }

    let mut root = div()
        .id("releases-list")
        .test_support()
        .flex()
        .flex_col()
        .w_full();

    if dismissed_count > 0 {
        let restore_config = Arc::clone(&config);
        let restore_model = model.clone();
        root = root.child(tabs::dismissed_notice(
            "dismissed-releases-notice",
            "restore-releases-btn",
            format!(
                "{dismissed_count} release{} hidden",
                if dismissed_count > 1 { "s" } else { "" }
            ),
            theme,
            move |cx| {
                restore_model.update(cx, |model, cx| model.restore_releases(&restore_config, cx));
            },
        ));
    }

    for (project, project_releases) in group_by_project(&visible) {
        // index.html:3178-3185 — green icon box with the download-tray icon.
        let mut section = Section::new(
            SharedString::from(format!("section-releases-{project}")),
            project,
            project_releases.len(),
        )
        .icon_color(tx::gradient_green())
        .release_icon();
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
