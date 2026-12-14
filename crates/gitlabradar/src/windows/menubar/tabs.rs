//! Menubar tab shell: [`TabKind`], the tab strip with per-tab counts, and the
//! shared list scaffolding (Section / row_card) Tasks 17-19 refine.
//!
//! Port of `MenubarApp.tsx` tab concerns: the `TABS` table, the
//! `badgeCounts` computation (with the Task 15-17 fixes — counts exclude
//! dismissed ids), and the collapse-when-empty section rule from
//! `MergeRequestsTab.tsx` (applied to sections generally).

use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::Theme;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, relative, AnyElement, App, Div, ElementId, FontWeight, IntoElement, SharedString,
    Stateful, TestSupportExt as _, Window,
};

use gitlabradar_core::polling::{RadarSnapshot, UntagSnapshot};

/// The four developer tabs, in `MenubarApp.tsx` `TABS` order
/// (`'mrs' | 'pipelines' | 'releases' | 'untag'`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabKind {
    MergeRequests,
    Pipelines,
    Releases,
    Untag,
}

impl TabKind {
    /// Tab order in the strip.
    pub const ALL: [TabKind; 4] = [
        TabKind::MergeRequests,
        TabKind::Pipelines,
        TabKind::Releases,
        TabKind::Untag,
    ];

    /// Visible label (verbatim from `TABS` in `MenubarApp.tsx`).
    pub fn label(self) -> &'static str {
        match self {
            TabKind::MergeRequests => "MRs",
            TabKind::Pipelines => "Pipelines",
            TabKind::Releases => "Releases",
            TabKind::Untag => "Untag",
        }
    }

    /// Stable element-id fragment (the TSX `TabId`).
    pub fn key(self) -> &'static str {
        match self {
            TabKind::MergeRequests => "mrs",
            TabKind::Pipelines => "pipelines",
            TabKind::Releases => "releases",
            TabKind::Untag => "untag",
        }
    }

    /// Which rewrite task replaces the shell's placeholder body.
    pub fn lands_in(self) -> &'static str {
        match self {
            TabKind::MergeRequests => "Task 17",
            TabKind::Pipelines => "Task 18",
            TabKind::Releases => "Task 19",
            TabKind::Untag => "Task 19",
        }
    }

    /// Position in [`TabKind::ALL`] (the strip order and badge index).
    pub fn ix(self) -> usize {
        TabKind::ALL
            .iter()
            .position(|k| *k == self)
            .expect("TabKind is in ALL")
    }
}

/// Badge counts per tab — `MenubarApp.tsx` `badgeCounts` with the Task
/// 15/16/17 fixes: MRs/pipelines/releases each exclude dismissed ids
/// (config `dismissedMRs`/`dismissedPipelines`/`dismissedReleases`), while
/// untag is the raw `untagProjects` collection.
pub fn tab_counts(
    snapshot: &RadarSnapshot,
    untag: &UntagSnapshot,
    dismissed_mrs: &[i64],
    dismissed_pipelines: &[i64],
    dismissed_releases: &[i64],
) -> [usize; 4] {
    [
        snapshot
            .merge_requests
            .iter()
            .filter(|mr| !dismissed_mrs.contains(&mr.id))
            .count(),
        snapshot
            .pipelines
            .iter()
            .filter(|pipeline| !dismissed_pipelines.contains(&pipeline.id))
            .count(),
        snapshot
            .releases
            .iter()
            .filter(|release| !dismissed_releases.contains(&release.id))
            .count(),
        untag.untag_projects.len(),
    ]
}

/// The tab strip: one [`Tab`] per [`TabKind`] with its count badge, the
/// active tab selected, clicks reported through `on_select` (called on the
/// GPUI thread with the app context).
pub fn tab_strip(
    active: TabKind,
    counts: [usize; 4],
    theme: &Theme,
    on_select: impl Fn(TabKind, &mut App) + 'static,
) -> impl IntoElement {
    let on_click = move |ix: &usize, _window: &mut Window, cx: &mut App| {
        if let Some(kind) = TabKind::ALL.get(*ix) {
            on_select(*kind, cx);
        }
    };
    let tabs = TabKind::ALL.into_iter().zip(counts).map(|(kind, count)| {
        Tab::new()
            .label(kind.label())
            .suffix(count_badge(kind, count, theme))
    });
    div()
        .id("menubar-tabs")
        .test_support()
        .w_full()
        .border_b_1()
        .border_color(theme.colors.border)
        .child(
            TabBar::new("menubar-tabbar")
                .underline()
                .w_full()
                .children(tabs)
                .selected_index(active.ix())
                .on_click(on_click),
        )
}

/// Small rounded count pill shown as the tab's suffix (the TSX
/// `tabBadge` span; ids `mrCount`/`pipelineCount`/`releaseCount`/`untagCount`).
fn count_badge(kind: TabKind, count: usize, theme: &Theme) -> AnyElement {
    div()
        .id(SharedString::from(format!("tab-badge-{}", kind.key())))
        .test_support()
        .aria_label(count.to_string())
        .px(px(5.0))
        .py(px(0.5))
        .min_w(px(14.0))
        .flex()
        .justify_center()
        .rounded_full()
        .bg(theme.colors.muted)
        .text_color(theme.colors.muted_foreground)
        .text_size(px(10.0))
        .line_height(relative(1.0))
        .child(count.to_string())
        .into_any_element()
}

/// Shared section block: header (title + count) above a list of rows.
///
/// TS parity (`MergeRequestsTab.tsx`): a section with nothing to show
/// collapses — it renders `None` when the count is zero and no children
/// were added. Consumers (Tasks 17-19) push their rows via [`Self::child`].
pub struct Section {
    id: SharedString,
    title: &'static str,
    count: usize,
    children: Vec<AnyElement>,
}

impl Section {
    pub fn new(id: impl Into<SharedString>, title: &'static str, count: usize) -> Self {
        Self {
            id: id.into(),
            title,
            count,
            children: Vec::new(),
        }
    }

    #[allow(dead_code)] // Tasks 17-19 push their rows through this
    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    /// Renders the section, or `None` when it collapses (TS: empty sections
    /// render nothing at all).
    pub fn render(self, theme: &Theme) -> Option<AnyElement> {
        if self.count == 0 && self.children.is_empty() {
            return None;
        }
        Some(
            div()
                .id(self.id)
                .mb_4()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .id(SharedString::from(format!("{:?}-header", self.title)))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.colors.muted_foreground)
                                .child(self.title),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(theme.colors.muted_foreground)
                                .bg(theme.colors.muted)
                                .rounded_full()
                                .px(px(5.0))
                                .child(self.count.to_string()),
                        ),
                )
                .children(self.children)
                .into_any_element(),
        )
    }
}

/// List-row wrapper with the hover background every tab's rows share
/// (Tasks 17-19 put their row contents inside).
#[allow(dead_code)]
pub fn row_card(id: impl Into<ElementId>, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .flex()
        .flex_col()
        .rounded(theme.radius)
        .px_2()
        .py_1p5()
        .hover(move |style| style.bg(theme.colors.secondary))
}

/// Placeholder body for a developer tab until its task lands: a stub header
/// plus the section scaffold fed with the tab's live count (the section
/// collapses when the count is zero, per the TS rule).
pub fn tab_placeholder(kind: TabKind, count: usize, theme: &Theme) -> AnyElement {
    let section = Section::new(
        SharedString::from(format!("section-{}", kind.key())),
        kind.label(),
        count,
    )
    .render(theme);
    div()
        .id(SharedString::from(format!("tab-body-{}", kind.key())))
        .test_support()
        .aria_label(format!("{} tab lands in {}", kind.label(), kind.lands_in()))
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.colors.muted_foreground)
                .child(format!("{} tab lands in {}", kind.label(), kind.lands_in())),
        )
        .children(section)
        .into_any_element()
}

/// Placeholder body for Product Owner mode until Task 20 implements the real
/// view (`POView.tsx`).
pub fn po_placeholder(theme: &Theme) -> AnyElement {
    div()
        .id("po-placeholder")
        .test_support()
        .aria_label("Product Owner view lands in Task 20")
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_1()
        .py(px(48.0))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.colors.foreground)
                .child("Product Owner view"),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.colors.muted_foreground)
                .child("Lands in Task 20."),
        )
        .into_any_element()
}

/// Canned domain fixtures shared by the menubar shell tests (same shapes
/// Tasks 17-19's tab tests will build on).
#[cfg(test)]
pub(crate) mod fixtures {
    use gitlabradar_core::models::{
        MergeRequest, MergeRequestAuthor, MergeRequestState, Release, UserRole,
    };

    fn author(id: i64) -> MergeRequestAuthor {
        MergeRequestAuthor {
            id,
            username: format!("user{id}"),
            name: format!("User {id}"),
            avatar_url: String::new(),
        }
    }

    pub(crate) fn mr(id: i64) -> MergeRequest {
        MergeRequest {
            id,
            iid: id,
            title: format!("MR {id}"),
            description: String::new(),
            web_url: String::new(),
            project_id: 1,
            project_name: "proj".into(),
            project_path: "group/proj".into(),
            author: author(id),
            user_role: UserRole::Assignee,
            account_id: "a1".into(),
            state: MergeRequestState::Opened,
            draft: false,
            created_at: "2026-08-04T09:00:00Z".into(),
            updated_at: "2026-08-04T09:00:00Z".into(),
            source_branch: "feature".into(),
            target_branch: "main".into(),
            merge_status: "can_be_merged".into(),
            has_conflicts: false,
            reviewers: Vec::new(),
            assignees: Vec::new(),
            user_notes_count: 0,
            user_mentioned_in_notes: false,
            approved_by: Vec::new(),
            approvals_required: 0,
        }
    }

    pub(crate) fn release(id: i64) -> Release {
        Release {
            id,
            tag_name: "v1.0.0".into(),
            name: "v1.0.0".into(),
            description: String::new(),
            released_at: "2026-08-04T09:00:00Z".into(),
            created_at: "2026-08-04T09:00:00Z".into(),
            web_url: String::new(),
            project_id: 1,
            project_name: "proj".into(),
            project_path: "group/proj".into(),
            author: author(id),
            deployments: None,
            account_id: "a1".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitlabradar_core::models::{Pipeline, UntagProject};

    #[test]
    fn tab_counts_exclude_dismissed_ids_and_count_untag_raw() {
        let mut snapshot = RadarSnapshot::empty();
        snapshot.merge_requests = vec![fixtures::mr(1), fixtures::mr(2), fixtures::mr(3)];
        snapshot.pipelines = vec![Pipeline {
            id: 10,
            ..Default::default()
        }];
        snapshot.releases = vec![fixtures::release(20)];
        let untag = UntagSnapshot {
            untag_projects: vec![UntagProject::default(), UntagProject::default()],
            excluded_count: 0,
            last_updated: snapshot.last_updated,
        };

        let counts = tab_counts(&snapshot, &untag, &[2], &[10], &[]);
        assert_eq!(counts, [2, 0, 1, 2]);
    }

    #[test]
    fn tab_kinds_carry_verbatim_labels_and_stable_keys() {
        assert_eq!(TabKind::MergeRequests.label(), "MRs");
        assert_eq!(TabKind::Pipelines.label(), "Pipelines");
        assert_eq!(TabKind::Releases.label(), "Releases");
        assert_eq!(TabKind::Untag.label(), "Untag");
        assert_eq!(TabKind::MergeRequests.key(), "mrs");
        assert_eq!(TabKind::Untag.key(), "untag");
    }
}
