//! Developer navigation and the shared card, section and list states.

use std::time::Duration;

use gpui_kit::base::ObservedElement;
use gpui_kit::component::Theme;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, white, AnyElement, App, Background, Div, ElementId, FontWeight, IntoElement, Role,
    SharedString, Stateful, TestSupportExt as _, TimedTransformation,
};

use crate::windows::{prefs::PrefsWindow, theme_exact as tx};

/// Cards and their controls are observed under test-support only.
type ObservedRow = ObservedElement<Stateful<Div>>;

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

/// Equal-width buttons, with the label and badge centered as a single unit.
pub fn tab_strip(
    active: TabKind,
    counts: [usize; 4],
    compact: bool,
    theme: &Theme,
    on_select: impl Fn(TabKind, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let p = tx::palette(theme);
    let tabs = TabKind::ALL.into_iter().zip(counts).map(|(kind, count)| {
        let selected = active == kind;
        let select = on_select.clone();
        let count = SharedString::from(count.to_string());
        div()
            .id(kind.ix())
            .test_support()
            .role(Role::Tab)
            .aria_label(kind.label())
            .aria_selected(selected)
            .flex_1()
            .min_w_0()
            .h(px(39.))
            .rounded(px(tx::RADIUS_LG))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(if compact { 4. } else { 8. }))
            .overflow_hidden()
            .cursor_pointer()
            .border_1()
            .font_family("Arial")
            .text_size(px(12.))
            .line_height(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .when(selected, |el| {
                el.bg(tx::gradient_purple())
                    .text_color(white())
                    .border_color(p.elevated)
                    .shadow(tx::glow(p, 30.))
            })
            .when(!selected, |el| {
                el.bg(p.card)
                    .border_color(p.border)
                    .text_color(p.secondary)
                    .hover(move |style| {
                        style
                            .bg(p.card_hover)
                            .text_color(p.primary)
                            .border_color(tx::TOKEN_ACCENT_PURPLE.opacity(0.3))
                    })
            })
            .child(div().min_w_0().truncate().child(kind.label()))
            .child(
                div()
                    .id(SharedString::from(format!("tab-badge-{}", kind.key())))
                    .test_support()
                    .aria_label(count.clone())
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .px(px(if compact { 4. } else { 8. }))
                    .h(px(17.))
                    .min_w(px(if compact { 16. } else { 20. }))
                    .rounded_full()
                    .bg(white().opacity(if selected { 0.25 } else { 0.15 }))
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(px(11.))
                    .child(count),
            )
            .on_click(move |_, _, cx| select(kind, cx))
    });
    div()
        .id("menubar-tabs")
        .test_support()
        .role(Role::TabList)
        .w_full()
        .flex()
        .flex_shrink_0()
        .gap(px(8.))
        .px(px(20.))
        .py(px(12.))
        .bg(p.elevated)
        .border_b_1()
        .border_color(p.border)
        .children(tabs)
}

pub enum EmptyIcon {
    MergeRequests,
    Pipelines,
    Releases,
    Untag,
}

impl EmptyIcon {
    fn svg(self) -> &'static [u8] {
        match self {
            Self::MergeRequests => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M6 3a3 3 0 0 0-3 3v2.25a3 3 0 0 0 3 3h.75v2.25a3 3 0 0 0 3 3h1.5V18a3 3 0 0 0 3 3h3a3 3 0 0 0 3-3v-2.25a3 3 0 0 0-3-3h-.75V10.5a3 3 0 0 0-3-3h-1.5V6a3 3 0 0 0-3-3H6z"/></svg>"#,
            Self::Pipelines => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm-2 15l-5-5 1.41-1.41L10 14.17l7.59-7.59L19 8l-9 9z"/></svg>"#,
            Self::Releases => tx::DOWNLOAD,
            Self::Untag => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M21.41 11.58l-9-9C12.05 2.22 11.55 2 11 2H4c-1.1 0-2 .9-2 2v7c0 .55.22 1.05.59 1.42l9 9c.36.36.86.58 1.41.58.55 0 1.05-.22 1.41-.59l7-7c.37-.36.59-.86.59-1.41 0-.55-.23-1.06-.59-1.42zM5.5 7C4.67 7 4 6.33 4 5.5S4.67 4 5.5 4 7 4.67 7 5.5 6.33 7 5.5 7z"/></svg>"#,
        }
    }
}

pub fn empty_state(
    id: &'static str,
    title: &'static str,
    message: &'static str,
    icon: EmptyIcon,
    action: Option<(&'static str, &'static str)>,
    theme: &Theme,
) -> AnyElement {
    let p = tx::palette(theme);
    div()
        .id(id)
        .test_support()
        .aria_label(title)
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .text_center()
        .px(px(24.))
        .py(px(48.))
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(px(80.))
                .rounded_full()
                .bg(p.card)
                .border_1()
                .border_color(p.border)
                .mb(px(20.))
                .shadow(vec![tx::shadow(
                    0.,
                    22.,
                    tx::TOKEN_ACCENT_PURPLE.opacity(0.20),
                )])
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded_full()
                        .bg(tx::gradient_purple())
                        .opacity(0.16),
                )
                .child(tx::icon(icon.svg(), 32., p.tertiary)),
        )
        .child(
            div()
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.primary)
                .line_height(px(24.))
                .mb(px(8.))
                .child(title),
        )
        .child(
            div()
                .max_w(px(260.))
                .text_size(px(13.))
                .line_height(px(19.5))
                .text_color(p.secondary)
                .mb(px(24.))
                .child(message),
        )
        .children(action.map(|(button_id, label)| {
            div()
                .id(button_id)
                .test_support()
                .role(Role::Button)
                .aria_label(label)
                .cursor_pointer()
                .px(px(24.))
                .py(px(12.))
                .rounded(px(tx::RADIUS_LG))
                .bg(tx::gradient_purple())
                .shadow(tx::glow(p, 20.))
                .font_family("Arial")
                .text_size(px(13.))
                .line_height(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(white())
                .hover(move |style| {
                    style.shadow(vec![
                        tx::shadow(8., 32., p.shadow_lg),
                        tx::shadow(0., 40., tx::TOKEN_ACCENT_PURPLE_GLOW),
                    ])
                })
                .child(label)
                .on_click(|_, _, cx| PrefsWindow::open(cx))
        }))
        .into_any_element()
}

pub fn loading_state(id: &'static str, text: &'static str, theme: &Theme) -> AnyElement {
    const ARC: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40"><path fill="none" stroke="black" stroke-width="3" d="M6.92 6.92a18.5 18.5 0 0 1 26.16 0"/></svg>"#;
    let p = tx::palette(theme);
    div()
        .id(id)
        .test_support()
        .role(Role::Status)
        .aria_label(text)
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .py(px(48.))
        .gap(px(16.))
        .child(
            div()
                .relative()
                .size(px(40.))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded_full()
                        .border(px(3.))
                        .border_color(p.border),
                )
                .child(
                    tx::icon(ARC, 40., tx::TOKEN_ACCENT_PURPLE).with_timed_transformation(
                        TimedTransformation::rotation(
                            Duration::from_millis(800),
                            Default::default(),
                        )
                        .with_max_fps(30.),
                    ),
                ),
        )
        .child(
            div()
                .text_size(px(14.))
                .line_height(px(21.))
                .text_color(p.secondary)
                .child(text),
        )
        .into_any_element()
}

/// The original 24px buttons have 6px of horizontal padding on either side.
/// The row controls opacity: releases only reveal the button on card hover.
pub(super) fn dismiss_button(
    id: SharedString,
    label: &'static str,
    theme: &Theme,
    dismiss: impl Fn(&mut App) + 'static,
) -> ObservedRow {
    div()
        .id(id.clone())
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .group(id.clone())
        .size(px(24.))
        .ml(px(8.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|style| style.bg(tx::TOKEN_ACCENT_RED.opacity(0.15)))
        .child(
            tx::icon(tx::CLOSE, 14., tx::palette(theme).tertiary)
                .w(px(12.))
                .group_hover(id, |style| style.text_color(tx::TOKEN_ACCENT_RED)),
        )
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            dismiss(cx);
        })
}

pub fn dismissed_notice(
    id: &'static str,
    button_id: &'static str,
    label: String,
    theme: &Theme,
    restore: impl Fn(&mut App) + 'static,
) -> AnyElement {
    let p = tx::palette(theme);
    div()
        .id(id)
        .test_support()
        .aria_label(label.clone())
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .px(px(16.))
        .py(px(10.))
        .mb(px(12.))
        .rounded(px(tx::RADIUS_MD))
        .bg(p.card)
        .border_1()
        .border_color(p.border)
        .text_size(px(12.))
        .text_color(p.secondary)
        .child(label)
        .child(
            div()
                .id(button_id)
                .test_support()
                .role(Role::Button)
                .aria_label("Show all")
                .font_family("Arial")
                .text_size(px(11.))
                .line_height(px(12.))
                .text_color(p.primary)
                .cursor_pointer()
                .px(px(10.))
                .py(px(4.))
                .border_1()
                .rounded(px(6.))
                .border_color(p.border)
                .hover(move |style| style.bg(p.card_hover).border_color(tx::TOKEN_ACCENT_PURPLE))
                .on_click(move |_, _, cx| restore(cx))
                .child("Show all"),
        )
        .into_any_element()
}

/// Shared section block: header (colored icon box + title + count) above a
/// list of rows — `SectionHeader.tsx` anatomy (Task 17 replaced the
/// placeholder pill with the real TS header: 18px tinted icon box with the
/// white circle glyph, uppercase 11px title, right-aligned count).
///
/// TS parity (`MergeRequestsTab.tsx`): a section with nothing to show
/// collapses — it renders `None` when the count is zero and no children
/// were added. Consumers (Tasks 17-19) push their rows via [`Self::child`].
pub struct Section {
    id: SharedString,
    /// Releases (Task 19) group by `projectPath || projectName`, so the
    /// title is data, not a static literal like the MR sections'.
    title: SharedString,
    count: usize,
    icon_color: Option<Background>,
    icon: &'static [u8],
    children: Vec<AnyElement>,
}

impl Section {
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>, count: usize) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            count,
            icon_color: None,
            icon: br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="5"/></svg>"#,
            children: Vec::new(),
        }
    }

    /// Colors the header's icon box (TSX `iconBackground`; release/PO
    /// sections — Tasks 19-20 — keep a green one). Accepts either a solid
    /// [`Hsla`] or a [`Background`] gradient (`--gradient-*`).
    pub fn icon_color<C: Into<Background>>(mut self, color: C) -> Self {
        self.icon_color = Some(color.into());
        self
    }

    pub fn release_icon(mut self) -> Self {
        self.icon = tx::DOWNLOAD;
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    /// Renders the section, or `None` when it collapses (TS: empty sections
    /// render nothing at all).
    pub fn render(self, theme: &Theme) -> Option<AnyElement> {
        let p = tx::palette(theme);
        if self.count == 0 && self.children.is_empty() {
            return None;
        }
        let mut header = div()
            .id(SharedString::from(format!("{}-header", self.id)))
            .test_support()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(4.0))
            .mb(px(12.0));
        header = header.children(self.icon_color.map(|color| {
            div()
                .flex_shrink_0()
                .size(px(18.0))
                .rounded(px(5.0))
                .bg(color)
                .flex()
                .items_center()
                .justify_center()
                .child(tx::icon(self.icon, 10., white()))
        }));
        header = header.child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.tertiary)
                .min_w_0()
                .truncate()
                .child(self.title.to_uppercase()),
        );
        header = header.child(
            div()
                .ml_auto()
                .text_size(px(10.0))
                .text_color(p.muted)
                .child(self.count.to_string()),
        );
        Some(
            div()
                .id(self.id)
                // The last card contributes the other 10px of the section gap.
                .mb(px(10.0))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .child(header)
                .children(self.children)
                .into_any_element(),
        )
    }
}

/// GPUI clips children to rectangles, not the parent's corner radii.
/// Expose only the left 3px of a rounded fill inside the card's 1px border.
pub(super) fn card_accent(background: Background) -> Div {
    let radius = tx::RADIUS_LG - 1.;
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .w(px(3.))
        .overflow_hidden()
        .child(
            div()
                .w(px(2. * radius))
                .h_full()
                .rounded(px(radius))
                .bg(background),
        )
}

/// The MR age bar replaces the normal hover-only accent on an ItemCard.
pub fn row_card(
    id: impl Into<ElementId>,
    accent: Option<Background>,
    theme: &Theme,
) -> ObservedRow {
    let p = tx::palette(theme);
    div()
        .id(id)
        .test_support()
        .group("item-card")
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .relative()
        .overflow_hidden()
        .rounded(px(tx::RADIUS_LG))
        .px(px(16.0))
        .py(px(14.0))
        .mb(px(10.0))
        .bg(p.card)
        .border_1()
        .border_color(p.border)
        .hover(move |style| {
            style
                .bg(p.card_hover)
                .border_color(tx::TOKEN_ACCENT_PURPLE.opacity(0.2))
        })
        .child(match accent {
            Some(color) => card_accent(color),
            None => card_accent(tx::gradient_purple())
                .opacity(0.)
                .group_hover("item-card", |style| style.opacity(1.)),
        })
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
            loading: false,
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
