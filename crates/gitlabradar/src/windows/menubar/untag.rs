//! Untag tab: the last developer content surface.
//!
//! Port of `src/renderer/features/untag/`: `UntagTab.tsx` (separate untag
//! loading gate, exclusion notice + bulk "Reset exclusions", empty state)
//! and `UntagProjectRow.tsx` (row anatomy: path title, tag/commits chips,
//! age-tier time badge, expandable commit list).
//!
//! Mount point: `MenubarView::render_body` swaps this in for
//! `TabKind::Untag` (Task 19).
//!
//! Data flow: unlike the other three tabs there is NO dismiss concept and
//! NO config filtering here — the engine already hides excluded projects
//! (`untagExcludedProjectIds`, auto-filled for tagless projects) and hands
//! the tab an [`UntagSnapshot`]. The one interaction,
//! "Reset exclusions", dispatches through the model:
//! [`RadarModel::clear_untag_exclusions`] empties the config list and
//! triggers an untag-only refresh (TS `GITLAB_CLEAR_UNTAG_EXCLUSIONS`,
//! handlers.ts:340-344); the refreshed counts arrive with the pass's
//! publish.
//!
//! Deliberate TSX-over-brief decisions (documented in task-19-report.md):
//! - **Commit rows show NO date.** The brief lists "short id, title,
//!   author, date", but UntagProjectRow renders `shortId`/`title`/
//!   `authorName` only — `committedDate` never reaches the DOM.
//! - **Positional expansion.** Rows expand by their snapshot index (the
//!   TSX `data-idx`), not the project id, and EVERY row collapses whenever
//!   a fresh untag publish lands (TSX resets `expandedIndices` on every
//!   `untagProjects` array change — the vanilla list rebuild is always
//!   collapsed). [`RadarModel`] mirrors that: the set clears when the untag
//!   `Arc` identity changes.
//! - **Own row shell, not `row_card`.** `.untag-item` is a from-scratch
//!   shell in the source (different padding/radius, purple hover border,
//!   NO accent bar) — reusing the shared row card would paint an accent bar
//!   untag rows never had (UntagTab.module.css's doc comment).
//! - **Loading gate.** The tab gates on the untag snapshot's own `loading`
//!   flag ("Scanning unreleased commits..."), NOT the radar one — the TS
//!   `isUntagLoading` is deliberately separate (DataProvider.tsx doc).

use gpui_kit::component::Theme;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, AnyElement, App, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _,
};

use crate::state::RadarModel;
use crate::windows::theme_exact as tx;
use gitlabradar_core::models::{UntagCommit, UntagProject};
use gitlabradar_core::polling::UntagSnapshot;

use super::fmt;

/// `UntagTab.module.css .detailPanel` `rgba(0, 0, 0, 0.15)`.
const HSLA_BLACK_15: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.0,
    a: 0.15,
};

/// The `.item-time-badge` color tier (UntagProjectRow.tsx `badgeClass`):
/// (background, border, text) per `UntagTab.module.css` `.badge*`; every
/// tier has a rule, no fallback needed — `fmt::untag_age_class` only ever
/// returns these five. Alert uses the distinct `#f97316` tier; critical
/// keeps the lighter `#f87171` text.
fn badge_colors(badge_class: &str) -> (Hsla, Hsla, Hsla) {
    match badge_class {
        "fresh" => (
            tx::TOKEN_ACCENT_GREEN.opacity(0.15),
            tx::TOKEN_ACCENT_GREEN.opacity(0.3),
            tx::TOKEN_ACCENT_GREEN,
        ),
        "warning" => (
            tx::TOKEN_ACCENT_ORANGE.opacity(0.15),
            tx::TOKEN_ACCENT_ORANGE.opacity(0.3),
            tx::TOKEN_ACCENT_ORANGE,
        ),
        "alert" => (
            tx::ALERT_ORANGE.opacity(0.15),
            tx::ALERT_ORANGE.opacity(0.3),
            tx::ALERT_ORANGE,
        ),
        "danger" => (
            tx::TOKEN_ACCENT_RED.opacity(0.15),
            tx::TOKEN_ACCENT_RED.opacity(0.3),
            tx::TOKEN_ACCENT_RED,
        ),
        _ => (
            tx::TOKEN_ACCENT_RED.opacity(0.2),
            tx::TOKEN_ACCENT_RED.opacity(0.4),
            tx::CRITICAL_RED_LIGHT,
        ),
    }
}

/// TSX `commitsLabel` (index.html:3757): singular below 2.
fn commits_label(commits_ahead: i64) -> &'static str {
    if commits_ahead == 1 {
        "commit"
    } else {
        "commits"
    }
}

/// The commit list (`untag-detail-panel`): sha chip, title, author — the
/// TSX renders exactly these three fields per commit (no date; module doc).
fn commit_list(idx: usize, commits: &[UntagCommit], theme: &Theme) -> AnyElement {
    let mut panel = div()
        .id(SharedString::from(format!("untag-detail-{idx}")))
        .test_support()
        .mt(px(10.0))
        .p(px(10.0))
        .rounded(px(tx::RADIUS_SM))
        .bg(HSLA_BLACK_15)
        .border_1()
        .border_color(tx::TOKEN_GLASS_BORDER);
    for (i, commit) in commits.iter().enumerate() {
        let label = format!(
            "{} {} {}",
            commit.short_id, commit.title, commit.author_name
        );
        panel = panel.child(
            div()
                .id(SharedString::from(format!("untag-commit-{idx}-{i}")))
                .test_support()
                .aria_label(label)
                .flex()
                .items_start()
                .gap(px(8.0))
                .py(px(6.0))
                .when(i + 1 < commits.len(), |row| {
                    row.border_b_1().border_color(tx::TOKEN_GLASS_BORDER)
                })
                .child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(10.0))
                        .text_color(tx::TOKEN_ACCENT_PURPLE)
                        .bg(tx::TOKEN_ACCENT_PURPLE.opacity(0.1))
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(3.0))
                        .flex_shrink_0()
                        .child(commit.short_id.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(11.0))
                        .text_color(tx::TOKEN_TEXT_PRIMARY)
                        .truncate()
                        .child(commit.title.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(10.0))
                        .text_color(tx::TOKEN_TEXT_TERTIARY)
                        .child(commit.author_name.clone()),
                ),
        );
    }
    panel.into_any_element()
}

/// TSX `UntagProjectRow` (index.html:3755-3786): one project row. `idx` is
/// the row's position in the snapshot — the expand state keys off it, not
/// the project id (module doc). Clicking anywhere except the expand button
/// opens `projectWebUrl` (guarded: non-optional at compile time, not at
/// runtime).
///
/// The shell is `.untag-item`, NOT the shared [`super::tabs::row_card`]:
/// different
/// padding (12px 14px vs 14px 16px), radius-md, a purple hover border plus
/// a shadow, and no accent bar at all (see the module doc).
fn row(
    model: &Entity<RadarModel>,
    project: &UntagProject,
    idx: usize,
    cx: &App,
    theme: &Theme,
) -> AnyElement {
    // index.html:3756 — the age tier comes from the tag date.
    let age = project
        .last_tag_date
        .parse::<jiff::Timestamp>()
        .ok()
        .map(fmt::untag_age_class);
    // index.html:3770-3772 — guarded rather than trusting the type.
    let commits = &project.commits;
    let has_commits = !commits.is_empty();
    let expanded = model.read(cx).untag_row_expanded(idx);

    let mut content = div().flex_1().min_w_0();
    // index.html:3765 — the full projectPath, not the short projectName.
    content = content.child(
        div()
            .id(SharedString::from(format!("untag-title-{idx}")))
            .test_support()
            .aria_label(project.project_path.clone())
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tx::TOKEN_TEXT_PRIMARY)
            .truncate()
            .child(project.project_path.clone()),
    );
    content = content.child(subtitle(
        model,
        project,
        idx,
        age,
        has_commits,
        expanded,
        theme,
    ));
    if has_commits && expanded {
        content = content.child(commit_list(idx, commits, theme));
    }

    div()
        .id(SharedString::from(format!("untag-row-{idx}")))
        .test_support()
        .aria_label(project.project_path.clone())
        .flex()
        .items_start()
        .gap_3()
        .px(px(14.0))
        .py(px(12.0))
        .mb(px(8.0))
        .bg(tx::TOKEN_BG_CARD)
        .border_1()
        .border_color(tx::TOKEN_GLASS_BORDER)
        .rounded(px(tx::RADIUS_MD))
        .cursor_pointer()
        // CSS-only: hover `--shadow-sm` box-shadow.
        .hover(move |style| {
            style
                .bg(tx::TOKEN_BG_CARD_HOVER)
                .border_color(tx::TOKEN_ACCENT_PURPLE.opacity(0.3))
        })
        .on_click({
            let url = project.project_web_url.clone();
            move |_, _, cx| {
                if !url.is_empty() {
                    cx.open_url(&url);
                }
            }
        })
        .child(
            // index.html:2017-2032 — 32px orange box, white tag glyph (the
            // SVG → glyph stand-in, shell convention).
            div()
                .size(px(32.0))
                .rounded(px(tx::RADIUS_SM))
                .bg(tx::gradient_orange())
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .text_color(gpui_kit::white())
                .text_size(px(16.0))
                .child("◇"),
        )
        .child(content)
        .into_any_element()
}

/// TSX `.untag-item-subtitle` (index.html:2034-2054): the tag chip, the
/// "+N commits" chip, the age-tier time badge, and — with commits — the
/// expand toggle.
fn subtitle(
    model: &Entity<RadarModel>,
    project: &UntagProject,
    idx: usize,
    age: Option<fmt::AgeInfo>,
    has_commits: bool,
    expanded: bool,
    _theme: &Theme,
) -> AnyElement {
    // index.html:3757 — singular below 2.
    let count_label = commits_label(project.commits_ahead);
    let mut line = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(8.0))
        .mt(px(3.0));
    // index.html:2056-2066 — the orange tag chip.
    line = line.child(
        div()
            .id(SharedString::from(format!("untag-tag-{idx}")))
            .test_support()
            .aria_label(project.last_tag_name.clone())
            .min_w(px(72.0))
            .text_center()
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(tx::TOKEN_ACCENT_ORANGE)
            .bg(tx::TOKEN_ACCENT_ORANGE.opacity(0.1))
            .border_1()
            .border_color(tx::TOKEN_ACCENT_ORANGE.opacity(0.2))
            .px(px(6.0))
            .py(px(1.0))
            .rounded(px(4.0))
            .child(project.last_tag_name.clone()),
    );
    // index.html:2067-2073 — the blue "+N commits" chip.
    line = line.child(
        div()
            .id(SharedString::from(format!("untag-count-{idx}")))
            .test_support()
            .aria_label(format!("+{} {count_label}", project.commits_ahead))
            .min_w(px(80.0))
            .text_center()
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tx::TOKEN_ACCENT_BLUE)
            .bg(tx::TOKEN_ACCENT_BLUE.opacity(0.1))
            .border_1()
            .border_color(tx::TOKEN_ACCENT_BLUE.opacity(0.2))
            .px(px(6.0))
            .py(px(1.0))
            .rounded(px(4.0))
            .child(format!("+{} {count_label}", project.commits_ahead)),
    );
    // index.html:1353-1385 — the age-tier badge (TS formatTime). Unparsable
    // dates (never in real data) skip the badge rather than port TS's
    // "NaNd" — the pipelines-tab precedent.
    if let Some(age) = age {
        let (bg, border, fg) = badge_colors(age.badge_class);
        line = line.child(
            div()
                .id(SharedString::from(format!("untag-badge-{idx}")))
                .test_support()
                .aria_label(fmt::age(
                    project.last_tag_date.parse().expect("age parsed above"),
                ))
                .min_w(px(36.0))
                .text_center()
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .px(px(8.0))
                .py(px(2.0))
                .rounded(px(6.0))
                .bg(bg)
                .border_1()
                .border_color(border)
                .text_color(fg)
                .child(fmt::age(
                    project.last_tag_date.parse().expect("age parsed above"),
                )),
        );
    }
    if has_commits {
        line = line.child(
            div()
                .id(SharedString::from(format!("untag-expand-{idx}")))
                .test_support()
                .aria_label(if expanded {
                    "Hide commits"
                } else {
                    "Show commits"
                })
                .cursor_pointer()
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tx::TOKEN_ACCENT_PURPLE)
                .opacity(0.8)
                .hover(|style| style.opacity(1.0))
                .child(if expanded {
                    "Hide commits"
                } else {
                    "Show commits"
                })
                .on_click({
                    let model = model.clone();
                    move |_, _, cx| {
                        // index.html:3804 — stopPropagation keeps the row's
                        // open-url handler out of the toggle.
                        cx.stop_propagation();
                        model.update(cx, |model, cx| model.toggle_untag_row(idx, cx));
                    }
                }),
        );
    }
    line.into_any_element()
}

/// TSX `EmptyState` for a fully settled untag cadence (`untag-empty`): tag
/// icon → glyph stand-in. No action in the TSX.
fn empty_state(_theme: &Theme) -> AnyElement {
    div()
        .id("untag-empty")
        .test_support()
        .aria_label("All Tagged")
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
                .child("◇"),
        )
        .child(
            div()
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tx::TOKEN_TEXT_PRIMARY)
                .mb(px(8.0))
                .child("All Tagged"),
        )
        .child(
            div()
                .text_size(px(13.0))
                .text_color(tx::TOKEN_TEXT_SECONDARY)
                .mb(px(24.0))
                .max_w(px(260.0))
                .line_height(relative(1.5))
                .child("All watched projects are up to date with their latest tags"),
        )
        .into_any_element()
}

/// TSX loading state (`untag-loading`) — gated on the untag snapshot's own
/// flag, not the radar one (module doc).
fn loading_state(_theme: &Theme) -> AnyElement {
    // CSS-only: 0.8s linear loading-spin animation.
    div()
        .id("untag-loading")
        .test_support()
        .aria_label("Scanning unreleased commits...")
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
                .child("Scanning unreleased commits..."),
        )
        .into_any_element()
}

/// TSX `.exclusionNotice` (index.html:2157-2184): the amber "N projects
/// excluded (no tags)" banner with its bulk "Reset exclusions" action
/// (index.html:3750, `resetUntagExclusionsBtn`). Rendered even when the
/// project list itself is empty — the gate above only bails when BOTH the
/// list and the count are zero.
fn exclusion_notice(model: &Entity<RadarModel>, count: usize, _theme: &Theme) -> AnyElement {
    let label = format!(
        "{count} project{} excluded (no tags)",
        if count > 1 { "s" } else { "" }
    );
    div()
        .id("untag-exclusion-notice")
        .test_support()
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_between()
        .px(px(12.0))
        .py(px(8.0))
        .mb(px(12.0))
        .rounded(px(tx::RADIUS_SM))
        .bg(tx::TOKEN_ACCENT_ORANGE.opacity(0.08))
        .border_1()
        .border_color(tx::TOKEN_ACCENT_ORANGE.opacity(0.15))
        .text_size(px(11.0))
        .text_color(tx::TOKEN_TEXT_SECONDARY)
        .child(label)
        .child(
            div()
                .id("reset-untag-exclusions-btn")
                .test_support()
                .aria_label("Reset exclusions")
                .cursor_pointer()
                .px(px(10.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .bg(tx::TOKEN_ACCENT_ORANGE.opacity(0.15))
                .border_1()
                .border_color(tx::TOKEN_ACCENT_ORANGE.opacity(0.3))
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tx::TOKEN_ACCENT_ORANGE)
                .hover(move |style| style.bg(tx::TOKEN_ACCENT_ORANGE.opacity(0.25)))
                .child("Reset exclusions")
                .on_click({
                    let model = model.clone();
                    move |_, _, cx| {
                        // TS handlers.ts:340-344: clearExclusions() + an
                        // untag refresh; the new counts arrive with the
                        // pass's publish, not from this call.
                        model.update(cx, |model, cx| model.clear_untag_exclusions(cx));
                    }
                }),
        )
        .into_any_element()
}

/// The untag tab body: exclusion notice (when any project was auto-
/// excluded), then one row per project in snapshot order. Interactions
/// dispatch through the model so the shell (which observes the model)
/// re-renders.
pub fn render_tab(model: &Entity<RadarModel>, cx: &App) -> AnyElement {
    let theme = Theme::global(cx);
    let untag = model.read(cx).untag();
    let UntagSnapshot {
        untag_projects,
        excluded_count,
        ..
    } = untag.as_ref();
    // index.html:3726-3731 — the untag cadence's OWN loading flag.
    if untag.loading {
        return loading_state(theme);
    }
    // index.html:3735-3739 — empty only when the list AND the exclusion
    // count are both zero.
    if untag_projects.is_empty() && *excluded_count == 0 {
        return empty_state(theme);
    }

    let mut root = div()
        .id("untag-list")
        .test_support()
        .flex()
        .flex_col()
        .w_full();

    if *excluded_count > 0 {
        root = root.child(exclusion_notice(model, *excluded_count, theme));
    }

    for (idx, project) in untag_projects.iter().enumerate() {
        root = root.child(row(model, project, idx, cx, theme));
    }

    root.into_any_element()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use gitlabradar_core::models::{AppConfig, UntagCommit, UntagProject};
    use gitlabradar_core::polling::{RadarSnapshot, UntagSnapshot};
    use gitlabradar_core::store::ConfigStore;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext as _, Context, ElementId, Entity, Render, TestAppContext, Window};

    use super::*;

    // ---- fixtures -------------------------------------------------------

    /// Hermetic data dir (process id keeps parallel tests apart).
    fn data_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("gitlabradar-untag-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test data dir");
        dir
    }

    fn config_with(name: &str, configure: impl FnOnce(&mut AppConfig)) -> Arc<ConfigStore> {
        let store = ConfigStore::load(&data_dir(name)).expect("config store loads");
        store.update(configure);
        Arc::new(store)
    }

    fn commit(n: u32) -> UntagCommit {
        UntagCommit {
            id: format!("sha{n:040}"),
            short_id: format!("abc12{n}"),
            title: format!("Commit number {n}"),
            author_name: "Alice".into(),
            committed_date: "2026-12-10T10:00:00Z".into(),
        }
    }

    fn project(id: i64, path: &str, commits: Vec<UntagCommit>) -> UntagProject {
        UntagProject {
            project_id: id,
            project_name: "proj".into(),
            project_path: path.into(),
            project_web_url: format!("https://gitlab.example/{path}"),
            default_branch: "main".into(),
            last_tag_name: "v1.0.0".into(),
            // Fixed past instant — the age badge asserts presence, not text
            // (5 days old → "danger" tier).
            last_tag_date: "2026-12-09T10:00:00Z".into(),
            commits_ahead: commits.len() as i64,
            last_commit_date: "2026-12-11T10:00:00Z".into(),
            commits,
            account_id: "a1".into(),
        }
    }

    fn untag_snapshot(
        projects: Vec<UntagProject>,
        excluded_count: usize,
        last_updated: jiff::Timestamp,
    ) -> Arc<UntagSnapshot> {
        Arc::new(UntagSnapshot {
            untag_projects: projects,
            excluded_count,
            last_updated,
            loading: false,
        })
    }

    fn canned() -> (Vec<UntagProject>, usize) {
        (
            vec![
                project(1, "group/one", vec![commit(1), commit(2)]),
                project(2, "group/two", Vec::new()),
            ],
            0,
        )
    }

    /// A minimal window host rendering exactly the untag tab, re-rendering
    /// on every model notify — the same observer wiring MenubarView uses.
    struct UntagHost {
        model: Entity<RadarModel>,
    }

    impl Render for UntagHost {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(render_tab(&self.model, cx))
        }
    }

    fn host_window(
        cx: &mut TestAppContext,
        name: &str,
        projects: Vec<UntagProject>,
        excluded_count: usize,
    ) -> (gpui_kit::WindowHandle<UntagHost>, Entity<RadarModel>) {
        cx.update(gpui_kit::init);
        let _ = config_with(name, |_| {});
        let handle = gitlabradar_core::polling::spawn(data_dir(&format!("{name}-engine")));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let mut snapshot = RadarSnapshot::empty();
            snapshot.loading = false;
            model.apply_snapshots(
                Arc::new(snapshot.clone()),
                untag_snapshot(projects, excluded_count, snapshot.last_updated),
                cx,
            );
        });
        let model_clone = model.clone();
        let window = cx.open_window(
            gpui_kit::size(gpui_kit::px(420.0), gpui_kit::px(900.0)),
            move |_, cx| {
                let host = UntagHost { model: model_clone };
                cx.observe(&host.model, |_, _, cx| cx.notify()).detach();
                host
            },
        );
        (window, model)
    }

    fn element_id(id: impl Into<SharedString>) -> ElementId {
        ElementId::Name(id.into())
    }

    // ---- rows / expansion (the brief's Step 1 list) ---------------------

    #[gpui_kit::test]
    fn rows_render_chips_and_expand_shows_commits(cx: &mut TestAppContext) {
        let (handle, _model) = host_window(cx, "expand", canned().0, canned().1);
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // Row anatomy: full path title, tag chip, commits chip, age
            // badge.
            assert_eq!(
                window.find(element_id("untag-row-0")).label(),
                Some("group/one")
            );
            assert_eq!(
                window.find(element_id("untag-tag-0")).label(),
                Some("v1.0.0")
            );
            assert_eq!(
                window.find(element_id("untag-count-0")).label(),
                Some("+2 commits")
            );
            assert!(window.try_find(element_id("untag-badge-0")).is_some());
            // No commits → no expand button, no detail panel.
            assert!(window.try_find(element_id("untag-expand-1")).is_none());
            assert!(window.try_find(element_id("untag-detail-1")).is_none());
            // Expanding the first row reveals its commit list.
            assert!(window.try_find(element_id("untag-detail-0")).is_none());
            window.click(element_id("untag-expand-0"), cx);
            window.render_frame(cx);
            assert!(window.try_find(element_id("untag-detail-0")).is_some());
            assert_eq!(
                window.find(element_id("untag-commit-0-0")).label(),
                Some("abc121 Commit number 1 Alice")
            );
            assert_eq!(
                window.find(element_id("untag-commit-0-1")).label(),
                Some("abc122 Commit number 2 Alice")
            );
            // And the toggle flips its own label.
            assert_eq!(
                window.find(element_id("untag-expand-0")).label(),
                Some("Hide commits")
            );
            window.click(element_id("untag-expand-0"), cx);
            window.render_frame(cx);
            assert!(window.try_find(element_id("untag-detail-0")).is_none());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn expansion_resets_on_a_fresh_untag_publish_only(cx: &mut TestAppContext) {
        let (handle, model) = host_window(cx, "reset-expand", canned().0, canned().1);
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(element_id("untag-expand-0"), cx);
            window.render_frame(cx);
            assert!(window.try_find(element_id("untag-detail-0")).is_some());
        })
        .expect("window alive");

        // Re-applying the SAME untag Arc (no fresh publish) keeps the row
        // expanded…
        model.update(cx, |model, cx| {
            let same = model.untag();
            let snapshot = model.snapshot();
            model.apply_snapshots(snapshot, same, cx);
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("untag-detail-0")).is_some());
        })
        .expect("window alive");

        // …while a FRESH untag publish (new Arc) collapses every row, like
        // the vanilla list rebuild.
        model.update(cx, |model, cx| {
            let snapshot = model.snapshot();
            let (projects, excluded) = canned();
            model.apply_snapshots(
                snapshot,
                untag_snapshot(projects, excluded, jiff::Timestamp::now()),
                cx,
            );
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("untag-detail-0")).is_none());
        })
        .expect("window alive");
    }

    // ---- exclusion notice + reset (the brief's Step 1 list) -------------

    #[gpui_kit::test]
    fn exclusion_notice_counts_and_reset_dispatches_the_refresh(cx: &mut TestAppContext) {
        let (projects, _) = canned();
        let (handle, model) = host_window(cx, "exclusions", projects, 2);
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("untag-exclusion-notice")).label(),
                Some("2 projects excluded (no tags)")
            );
        })
        .expect("window alive");
        assert_eq!(
            model.update(cx, |model, _| model.untag_refresh_requests()),
            0
        );

        cx.update_window(handle.into(), |_, window, cx| {
            window.click(element_id("reset-untag-exclusions-btn"), cx);
        })
        .expect("window alive");
        // Spy: the command dispatched clear + untag refresh through the
        // model (the pass itself lands asynchronously on the engine).
        assert_eq!(
            model.update(cx, |model, _| model.untag_refresh_requests()),
            1
        );

        // The refreshed counts arrive with the next untag publish: the
        // notice disappears even though projects remain listed.
        model.update(cx, |model, cx| {
            let snapshot = model.snapshot();
            let (projects, _) = canned();
            model.apply_snapshots(
                snapshot,
                untag_snapshot(projects, 0, jiff::Timestamp::now()),
                cx,
            );
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window
                .try_find(element_id("untag-exclusion-notice"))
                .is_none());
            assert!(window.try_find(element_id("untag-row-0")).is_some());
        })
        .expect("window alive");
    }

    // ---- loading / empty states -----------------------------------------

    #[gpui_kit::test]
    fn untag_loading_gate_uses_the_untag_flag_not_the_radar_one(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let _ = config_with("loading", |_| {});
        let handle = gitlabradar_core::polling::spawn(data_dir("loading-engine"));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            // Radar settled (loading: false) but the untag cadence has not
            // published yet: the tab still shows ITS spinner.
            let mut snapshot = RadarSnapshot::empty();
            snapshot.loading = false;
            let untag = UntagSnapshot {
                untag_projects: Vec::new(),
                excluded_count: 0,
                last_updated: snapshot.last_updated,
                loading: true,
            };
            model.apply_snapshots(Arc::new(snapshot), Arc::new(untag), cx);
        });
        let model_clone = model.clone();
        let window = cx.open_window(
            gpui_kit::size(gpui_kit::px(420.0), gpui_kit::px(900.0)),
            move |_, cx| {
                let host = UntagHost { model: model_clone };
                cx.observe(&host.model, |_, _, cx| cx.notify()).detach();
                host
            },
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("untag-loading")).label(),
                Some("Scanning unreleased commits...")
            );
            assert!(window.try_find(element_id("untag-list")).is_none());
            assert!(window.try_find(element_id("untag-empty")).is_none());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn empty_snapshot_renders_the_all_tagged_state(cx: &mut TestAppContext) {
        let (handle, _model) = host_window(cx, "empty", Vec::new(), 0);
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("untag-empty")).label(),
                Some("All Tagged")
            );
        })
        .expect("window alive");
    }
}
