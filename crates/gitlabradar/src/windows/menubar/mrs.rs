//! Merge Requests tab (the app's primary content).
//!
//! Port of `src/renderer/features/merge-requests/`:
//! `MergeRequestsTab.tsx` (section order, visibility, collapse-when-empty,
//! dismiss/restore), `MergeRequestRow.tsx` (row anatomy) and
//! `ApprovalBadge.tsx` (approvals pill). Mount point:
//! `MenubarView::render_body` swaps this in for `TabKind::MergeRequests`
//! (Task 17); Pipelines/Releases/Untag stay on the shell placeholder until
//! Tasks 18-19.
//!
//! Data flow: rows render from [`RadarModel`]'s published snapshot filtered
//! by the config `dismissedMRs` list (the same two inputs TSX
//! `useMRDismissal` + `data.mergeRequests` combine); every interaction
//! dispatches back through the model — `dismiss_mr`/`restore_mrs` update
//! the config list and recompute the tray status, `assign_me`/
//! `add_me_reviewer` run the GitLab write on the background executor and
//! trigger a refresh on success (TS `GITLAB_ASSIGN_MR`/`GITLAB_ADD_REVIEWER`
//! handlers, handlers.ts:205-238).
//!
//! Deliberately not ported (documented in task-17-report.md): the notes
//! panel and the assign/reviewer member-picker dropdown (TSX portal
//! popovers fed by `getMRNotes`/`getProjectMembers`) — the brief scopes
//! this task to sections, rows, badges, dismiss/restore and the two
//! "me" actions, so the comments badge renders read-only and the action
//! buttons attach the current user directly.

use std::sync::Arc;

use crate::state::RadarModel;
use gitlabradar_core::models::{MergeRequest, MergeRequestAuthor, UserRole};
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::{Sizable as _, Size as ComponentSize, Theme};
use gpui_kit::{
    div, px, AnyElement, App, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _,
};

use super::fmt;
use super::tabs::{self, Section};

/// One `renderSection` call of TSX `MergeRequestsTab` (`SECTIONS`): the tab
/// renders these in order, skipping sections whose role has no visible MR
/// (`.filter((section) => section.items.length > 0)`).
struct MrSection {
    title: &'static str,
    role: UserRole,
    key: &'static str,
    /// `iconBackground` gradient hue (TSX `--gradient-*`), as a theme-token
    /// accessor — no orange/purple base tokens exist in gpui-kit, so orange
    /// ≈ `yellow` and purple ≈ `magenta` (approximations noted in the task
    /// report).
    accent: fn(&Theme) -> Hsla,
}

const SECTIONS: [MrSection; 5] = [
    MrSection {
        title: "To review",
        role: UserRole::Reviewer,
        key: "reviewer",
        accent: orange,
    },
    MrSection {
        title: "No reviewer",
        role: UserRole::Unassigned,
        key: "unassigned",
        accent: red,
    },
    MrSection {
        title: "Assigned",
        role: UserRole::Assignee,
        key: "assignee",
        accent: blue,
    },
    MrSection {
        title: "Created by me",
        role: UserRole::Author,
        key: "author",
        accent: green,
    },
    MrSection {
        title: "Commented",
        role: UserRole::Commented,
        key: "commented",
        accent: magenta,
    },
];

fn orange(theme: &Theme) -> Hsla {
    theme.colors.yellow
}

fn red(theme: &Theme) -> Hsla {
    theme.colors.red
}

fn blue(theme: &Theme) -> Hsla {
    theme.colors.blue
}

fn green(theme: &Theme) -> Hsla {
    theme.colors.green
}

fn magenta(theme: &Theme) -> Hsla {
    theme.colors.magenta
}

/// The MR tab body: dismissed notice, then one collapsed-when-empty section
/// per TSX order. All interactions dispatch through the model so the shell
/// (which observes the model) re-renders and the tray follows.
pub fn render_tab(
    model: &Entity<RadarModel>,
    config: Arc<ConfigStore>,
    accounts: Arc<AccountsStore>,
    cx: &App,
) -> AnyElement {
    let theme = Theme::global(cx);
    let snapshot = model.read(cx).snapshot();
    // TSX `visibleMRs = data.mergeRequests.filter(mr => !dismissedMRIds.includes(mr.id))`.
    let dismissed: Vec<i64> = config.get().dismissed_mrs.clone();
    let visible: Vec<&MergeRequest> = snapshot
        .merge_requests
        .iter()
        .filter(|mr| !dismissed.contains(&mr.id))
        .collect();
    let dismissed_count = snapshot.merge_requests.len() - visible.len();

    // TSX: the empty state wins over everything (including the notice).
    if visible.is_empty() && dismissed_count == 0 {
        return empty_state(accounts.has_accounts(), theme);
    }

    let mut root = div()
        .id("mrs-list")
        .test_support()
        .flex()
        .flex_col()
        .gap_2()
        .w_full();

    if dismissed_count > 0 {
        root = root.child(dismissed_notice(dismissed_count, &config, model, theme));
    }

    for section in &SECTIONS {
        let items: Vec<&MergeRequest> = visible
            .iter()
            .copied()
            .filter(|mr| mr.user_role == section.role)
            .collect();
        // TSX: `.filter((section) => section.items.length > 0)` — a section
        // with nothing to show renders nothing at all, not an empty header.
        if items.is_empty() {
            continue;
        }
        let mut block = Section::new(
            SharedString::from(format!("section-{}", section.key)),
            section.title,
            items.len(),
        )
        .icon_color((section.accent)(theme));
        for mr in &items {
            block = block.child(row(mr, &config, &accounts, model, theme));
        }
        root = root.children(block.render(theme));
    }

    root.into_any_element()
}

/// "N hidden — Show all" notice above the sections (TSX `dismissedNotice`).
fn dismissed_notice(
    count: usize,
    config: &Arc<ConfigStore>,
    model: &Entity<RadarModel>,
    theme: &Theme,
) -> AnyElement {
    div()
        .id("dismissed-notice")
        .test_support()
        .aria_label(format!(
            "{count} MR{} hidden",
            if count > 1 { "s" } else { "" }
        ))
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .px_4()
        .py(px(10.))
        .rounded(theme.radius)
        .bg(theme.colors.background)
        .border_1()
        .border_color(theme.colors.border)
        .text_size(px(12.))
        .text_color(theme.colors.muted_foreground)
        .child(format!(
            "{count} MR{} hidden",
            if count > 1 { "s" } else { "" }
        ))
        .child(
            div()
                .id("restore-mrs-btn")
                .test_support()
                .aria_label("Show all")
                .cursor_pointer()
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme.colors.border)
                .text_size(px(11.))
                .text_color(theme.colors.foreground)
                .hover(move |style| {
                    style
                        .bg(theme.colors.secondary)
                        .border_color(theme.colors.magenta)
                })
                .child("Show all")
                .on_click({
                    let config = Arc::clone(config);
                    let model = model.clone();
                    move |_, _, cx| {
                        model.update(cx, |model, cx| model.restore_mrs(&config, cx));
                    }
                }),
        )
        .into_any_element()
}

/// TSX `EmptyState` for a fully empty tab. The shell gates no-accounts out
/// before any tab body renders, so the "Configure GitLab" action of the
/// TSX empty state is unreachable here and not ported.
fn empty_state(has_accounts: bool, theme: &Theme) -> AnyElement {
    let message = if has_accounts {
        "No open merge requests found for your account"
    } else {
        "Add your GitLab account to track your merge requests in real-time"
    };
    div()
        .id("mrs-empty")
        .test_support()
        .aria_label("No Merge Requests")
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .py(px(48.0))
        .px_6()
        .child(
            div()
                .size(px(40.0))
                .rounded_full()
                .bg(theme.colors.muted)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(18.0))
                .text_color(theme.colors.muted_foreground)
                // Glyph stands in for the TSX SVG; icons/assets are wired
                // in Task 23.
                .child("⧉"),
        )
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.colors.foreground)
                .child("No Merge Requests"),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.colors.muted_foreground)
                .child(message),
        )
        .into_any_element()
}

/// One MR row — `MergeRequestRow.tsx` transcribed: age accent bar, author
/// header (avatar, name/@username, notes badge, age badge, dismiss), title
/// with draft prefix, subtitle (project !iid, conflicts, approvals),
/// branches, people stacks and the "me" action buttons. Clicking anywhere
/// outside an interactive child opens the MR (TS `onOpen`).
fn row(
    mr: &MergeRequest,
    config: &Arc<ConfigStore>,
    accounts: &Arc<AccountsStore>,
    model: &Entity<RadarModel>,
    theme: &Theme,
) -> AnyElement {
    let id = mr.id;
    // index.html:1326-1346 / TSX getAgeInfo: the age tier drives both the
    // accent bar and the time badge. Unparsable dates (never in real data)
    // skip both, like the TS falsy path.
    let age = created_at(mr).map(fmt::age_class);

    let show_assign_me = mr.user_role == UserRole::Unassigned && mr.assignees.is_empty();
    // index.html:2858-2860 — the + Reviewer button gates on its own list
    // being empty, for every role.
    let show_reviewer_me = mr.reviewers.is_empty();

    let mut card = tabs::row_card(SharedString::from(format!("mr-row-{id}")), theme)
        .on_click({
            let url = mr.web_url.clone();
            move |_, _, cx| cx.open_url(&url)
        })
        .relative();

    if let Some(bar_color) = age.and_then(|age| age_bar_color(theme, age.item_class)) {
        card = card.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(px(3.0))
                .h_full()
                .bg(bar_color),
        );
    }

    let mut content = div().flex().flex_col().flex_1().min_w_0().w_full();
    content = content.child(row_header(mr, model, config, theme));
    content = content.child(title_row(mr, theme));
    content = content.child(subtitle_row(mr, theme));
    content = content.child(branch_row(mr, theme));
    if let Some(people) = people_row(mr, theme) {
        content = content.child(people);
    }
    if show_assign_me || show_reviewer_me {
        content = content.child(action_row(
            mr,
            show_assign_me,
            show_reviewer_me,
            accounts,
            model,
            theme,
        ));
    }

    card = card.child(content);
    card.into_any_element()
}

/// Header: author avatar + name/@username, then right-aligned notes badge,
/// age badge and the dismiss button (TSX `.item-header`/`.headerRight`).
fn row_header(
    mr: &MergeRequest,
    model: &Entity<RadarModel>,
    config: &Arc<ConfigStore>,
    theme: &Theme,
) -> AnyElement {
    let id = mr.id;
    let mut header = div().flex().items_center().gap_2p5().mb(px(8.0));
    header = header.child(author_avatar(&mr.author, theme));
    header = header.child(
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.colors.muted_foreground)
                    .truncate()
                    .child(if mr.author.name.is_empty() {
                        "Unknown".to_string()
                    } else {
                        mr.author.name.clone()
                    }),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(theme.colors.muted_foreground)
                    .child(format!("@{}", mr.author.username)),
            ),
    );
    let mut right = div().ml_auto().flex().items_center().gap_1p5();
    if mr.user_notes_count > 0 {
        right = right.child(notes_badge(mr, theme));
    }
    right = right.children(time_badge(mr, theme));
    right = right.child(
        div()
            .id(SharedString::from(format!("mr-dismiss-{id}")))
            .test_support()
            .aria_label("Hide this MR")
            .size(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .text_size(px(11.0))
            .text_color(theme.colors.muted_foreground)
            .opacity(0.5)
            .hover(move |style| {
                style
                    .bg(theme.colors.red.opacity(0.15))
                    .text_color(theme.colors.red)
                    .opacity(1.0)
            })
            // Glyph stands in for the TSX SVG; icons/assets are wired in
            // Task 23.
            .child("✕")
            .on_click({
                let config = Arc::clone(config);
                let model = model.clone();
                move |_, _, cx| {
                    // TSX: stopPropagation so the row's open-url handler
                    // does not fire.
                    cx.stop_propagation();
                    model.update(cx, |model, cx| model.dismiss_mr(id, &config, cx));
                }
            }),
    );
    header.child(right).into_any_element()
}

/// TSX `.item-avatar`: the 28px author avatar with the initial fallback.
fn author_avatar(author: &MergeRequestAuthor, theme: &Theme) -> impl IntoElement {
    let mut avatar =
        Avatar::new()
            .with_size(ComponentSize::Size(px(28.0)))
            .name(if author.name.is_empty() {
                "?".to_string()
            } else {
                author.name.clone()
            });
    if !author.avatar_url.is_empty() {
        // Remote URLs async-load through gpui's image asset pipeline; a
        // failed/401 load falls back to the initials (Avatar's error view).
        avatar = avatar.src(author.avatar_url.clone());
    }
    div()
        .flex()
        .flex_shrink_0()
        .text_color(theme.colors.foreground)
        .child(avatar)
}

/// TSX `.notes-badge`: purple pill, amber when you are mentioned. The TSX
/// badge opens the notes panel — not ported (see module doc) — so this
/// renders read-only.
fn notes_badge(mr: &MergeRequest, theme: &Theme) -> AnyElement {
    let mentioned = mr.user_mentioned_in_notes;
    let (bg, border, fg) = if mentioned {
        (
            theme.colors.yellow.opacity(0.2),
            theme.colors.yellow.opacity(0.4),
            theme.colors.yellow,
        )
    } else {
        (
            theme.colors.magenta.opacity(0.12),
            theme.colors.magenta.opacity(0.25),
            theme.colors.magenta,
        )
    };
    div()
        .id(SharedString::from(format!("mr-notes-{}", mr.id)))
        .test_support()
        // TSX `title` attr, verbatim.
        .aria_label(if mentioned {
            "You are mentioned - click to view"
        } else {
            "Click to view comments"
        })
        .flex()
        .items_center()
        .gap(px(3.0))
        .px(px(7.0))
        .py(px(2.0))
        .rounded_full()
        .flex_shrink_0()
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        // Glyph stands in for the TSX chat SVG; icons/assets are wired in
        // Task 23.
        .child(format!(
            "💬 {}{}",
            mr.user_notes_count,
            if mentioned { " @" } else { "" }
        ))
        .into_any_element()
}

/// TSX `.item-time-badge` with the `getAgeInfo` color tier.
fn time_badge(mr: &MergeRequest, theme: &Theme) -> Option<AnyElement> {
    let age = created_at(mr)?;
    let info = fmt::age_class(age);
    let (bg, fg) = age_badge_colors(theme, info.badge_class);
    Some(
        div()
            .id(SharedString::from(format!("mr-age-{}", mr.id)))
            .test_support()
            .aria_label(fmt::age(age))
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(6.0))
            .flex_shrink_0()
            .bg(bg)
            .text_size(px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(fg)
            .child(fmt::age(age))
            .into_any_element(),
    )
}

/// TSX title line: "Draft" prefix badge + title (`.item-title`).
fn title_row(mr: &MergeRequest, theme: &Theme) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_1()
        .mb(px(6.0))
        .overflow_hidden()
        .children(mr.draft.then(|| {
            div()
                .id(SharedString::from(format!("mr-draft-{}", mr.id)))
                .test_support()
                .aria_label("Draft")
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .bg(theme.colors.yellow.opacity(0.15))
                .border_1()
                .border_color(theme.colors.yellow.opacity(0.3))
                .text_size(px(9.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.colors.yellow)
                .child("Draft")
        }))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.colors.foreground)
                .truncate()
                .child(mr.title.clone()),
        )
        .into_any_element()
}

/// TSX subtitle: `project_path` + `!iid` code chip, conflicts and approval
/// badges (`.item-subtitle`).
fn subtitle_row(mr: &MergeRequest, theme: &Theme) -> AnyElement {
    let project = if mr.project_path.is_empty() {
        mr.project_name.clone()
    } else {
        mr.project_path.clone()
    };
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .mb(px(4.0))
        .overflow_hidden()
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.colors.muted_foreground)
                .truncate()
                .child(project),
        )
        .child(
            div()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(theme.colors.muted)
                .font_family(theme.mono_font_family.clone())
                .text_size(px(10.0))
                .text_color(theme.colors.muted_foreground)
                .child(format!("!{}", mr.iid)),
        )
        .children(mr.has_conflicts.then(|| {
            div()
                .id(SharedString::from(format!("mr-conflicts-{}", mr.id)))
                .test_support()
                .aria_label("Conflicts")
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .bg(theme.colors.red.opacity(0.15))
                .border_1()
                .border_color(theme.colors.red.opacity(0.3))
                .text_size(px(9.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.colors.red)
                .child("Conflicts")
        }))
        .children(approval_badge(mr, theme))
        .into_any_element()
}

/// `ApprovalBadge.tsx`: green pill with the check glyph, up to three
/// approver avatars and the "approved / required" count. Hidden without
/// approvers. The TSX CSS colors the badge green unconditionally (no
/// pending/amber variant exists in ApprovalBadge.module.css), so the port
/// does too.
fn approval_badge(mr: &MergeRequest, theme: &Theme) -> Option<AnyElement> {
    let approvers = &mr.approved_by;
    if approvers.is_empty() {
        return None;
    }
    let progress = if mr.approvals_required > 0 {
        format!("{} / {}", approvers.len(), mr.approvals_required)
    } else {
        format!("{}", approvers.len())
    };
    Some(
        div()
            .id(SharedString::from(format!("mr-approvals-{}", mr.id)))
            .test_support()
            .aria_label(progress.clone())
            .flex()
            .items_center()
            .gap_1()
            .px(px(8.0))
            .py(px(2.0))
            .rounded(theme.radius)
            .bg(theme.colors.background)
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.colors.green)
            .child("✓")
            .child(
                div().flex().items_center().children(
                    approvers
                        .iter()
                        .take(3)
                        .enumerate()
                        .map(|(ix, approver)| mini_avatar(approver, ix > 0)),
                ),
            )
            .children((approvers.len() > 3).then(|| overflow_chip(approvers.len() - 3, theme)))
            .child(progress)
            .into_any_element(),
    )
}

/// TSX `.branchInfo`: source → target tags with the blue/green tint pair.
fn branch_row(mr: &MergeRequest, theme: &Theme) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .mt(px(8.0))
        .flex_wrap()
        .child(branch_tag(
            SharedString::from(format!("mr-branch-source-{}", mr.id)),
            &mr.source_branch,
            theme.colors.blue,
            theme,
        ))
        .child(
            div()
                .text_size(px(10.0))
                .text_color(theme.colors.muted_foreground)
                .child("→"),
        )
        .child(branch_tag(
            SharedString::from(format!("mr-branch-target-{}", mr.id)),
            &mr.target_branch,
            theme.colors.green,
            theme,
        ))
        .into_any_element()
}

fn branch_tag(id: SharedString, branch: &str, accent: Hsla, theme: &Theme) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .aria_label(branch.to_string())
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .max_w(px(120.0))
        .bg(accent.opacity(0.1))
        .border_1()
        .border_color(accent.opacity(0.3))
        .font_family(theme.mono_font_family.clone())
        .text_size(px(10.0))
        .text_color(accent)
        .truncate()
        .child(branch.to_string())
        .into_any_element()
}

/// TSX `.peopleRow`: "Assigned"/"Reviewers" mini-avatar stacks, present
/// only when either list is non-empty.
fn people_row(mr: &MergeRequest, theme: &Theme) -> Option<AnyElement> {
    let assigned = people_group("Assigned", &mr.assignees, theme);
    let reviewers = people_group("Reviewers", &mr.reviewers, theme).map(|el| {
        div()
            .id(SharedString::from(format!("mr-reviewers-{}", mr.id)))
            .test_support()
            .child(el)
    });
    if assigned.is_none() && reviewers.is_none() {
        return None;
    }
    Some(
        div()
            .id(SharedString::from(format!("mr-people-{}", mr.id)))
            .flex()
            .items_center()
            .gap_3()
            .mt(px(10.0))
            .flex_wrap()
            .children(assigned)
            .children(reviewers)
            .into_any_element(),
    )
}

/// TSX `PeopleGroup`: uppercase label + up to three mini avatars + "+N".
fn people_group(
    label: &'static str,
    people: &[MergeRequestAuthor],
    theme: &Theme,
) -> Option<AnyElement> {
    if people.is_empty() {
        return None;
    }
    Some(
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .text_size(px(9.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.colors.muted_foreground)
                    .child(label.to_uppercase()),
            )
            .child(
                div().flex().items_center().children(
                    people
                        .iter()
                        .take(3)
                        .enumerate()
                        .map(|(ix, person)| mini_avatar(person, ix > 0)),
                ),
            )
            .children((people.len() > 3).then(|| overflow_chip(people.len() - 3, theme)))
            .into_any_element(),
    )
}

/// TSX mini avatar (20px, `-6px` overlap from the second one on).
fn mini_avatar(person: &MergeRequestAuthor, overlap: bool) -> impl IntoElement {
    let mut avatar =
        Avatar::new()
            .with_size(ComponentSize::Size(px(20.0)))
            .name(if person.name.is_empty() {
                "?".to_string()
            } else {
                person.name.clone()
            });
    if !person.avatar_url.is_empty() {
        avatar = avatar.src(person.avatar_url.clone());
    }
    if overlap {
        avatar = avatar.ml(px(-6.0));
    }
    avatar
}

/// TSX `AvatarOverflow`: the "+N" chip reusing the mini placeholder look.
fn overflow_chip(count: usize, theme: &Theme) -> impl IntoElement {
    div()
        .size(px(20.0))
        .ml(px(-6.0))
        .rounded_full()
        .border_2()
        .border_color(theme.colors.background)
        .bg(theme.colors.blue.opacity(0.85))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(gpui_kit::white())
        .child(format!("+{count}"))
}

/// TSX `.mr-actions`: the "me" action buttons — "Assign me" only on
/// Unassigned-role rows (brief's gate) that also have no assignees (the
/// TSX button's own gate), "Add me as reviewer" wherever the reviewer list
/// is empty (the TSX `+ Reviewer` gate).
fn action_row(
    mr: &MergeRequest,
    show_assign_me: bool,
    show_reviewer_me: bool,
    accounts: &Arc<AccountsStore>,
    model: &Entity<RadarModel>,
    theme: &Theme,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .mt(px(8.0))
        .children(show_assign_me.then(|| {
            member_action_button(
                SharedString::from(format!("mr-assign-me-{}", mr.id)),
                "+ Assign me",
                {
                    let mr = mr.clone();
                    let accounts = Arc::clone(accounts);
                    let model = model.clone();
                    move |_, _, cx| {
                        // TSX: stopPropagation so the row does not open.
                        cx.stop_propagation();
                        model.update(cx, |model, cx| model.assign_me(&mr, &accounts, cx));
                    }
                },
                theme,
            )
        }))
        .children(show_reviewer_me.then(|| {
            member_action_button(
                SharedString::from(format!("mr-reviewer-me-{}", mr.id)),
                "+ Add me as reviewer",
                {
                    let mr = mr.clone();
                    let accounts = Arc::clone(accounts);
                    let model = model.clone();
                    move |_, _, cx| {
                        cx.stop_propagation();
                        model.update(cx, |model, cx| model.add_me_reviewer(&mr, &accounts, cx));
                    }
                },
                theme,
            )
        }))
        .into_any_element()
}

/// TSX `.mr-action-btn`: small dashed-border ghost button, purple on hover.
fn member_action_button(
    id: SharedString,
    label: &'static str,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut App) + 'static,
    theme: &Theme,
) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .aria_label(label)
        .cursor_pointer()
        .flex()
        .items_center()
        .gap_1()
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .border_1()
        .border_dashed()
        .border_color(theme.colors.border)
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.colors.muted_foreground)
        .hover(move |style| {
            style
                .bg(theme.colors.magenta.opacity(0.1))
                .border_color(theme.colors.magenta)
                .text_color(theme.colors.magenta)
        })
        .child(label)
        .on_click(on_click)
        .into_any_element()
}

/// The MR's creation instant, or `None` when the stored string does not
/// parse (real GitLab data always parses).
fn created_at(mr: &MergeRequest) -> Option<jiff::Timestamp> {
    mr.created_at.parse().ok()
}

/// Age accent bar hue per `getAgeInfo` item class (`MergeRequestRow.module.css`
/// gradients). Orange has no base token — the alert tier shares yellow with
/// warning (approximation noted in the task report).
fn age_bar_color(theme: &Theme, item_class: &str) -> Option<Hsla> {
    match item_class {
        "mr-age-fresh" => Some(theme.colors.green),
        "mr-age-warning" | "mr-age-alert" => Some(theme.colors.yellow),
        "mr-age-danger" | "mr-age-critical" => Some(theme.colors.red),
        _ => None,
    }
}

/// Time-badge (bg, text) per `getAgeInfo` badge class; critical keeps the
/// lighter red text of `.badgeCritical` (`#f87171` ≈ `red_light`).
fn age_badge_colors(theme: &Theme, badge_class: &str) -> (Hsla, Hsla) {
    match badge_class {
        "fresh" => (theme.colors.green.opacity(0.15), theme.colors.green),
        "warning" | "alert" => (theme.colors.yellow.opacity(0.15), theme.colors.yellow),
        "danger" => (theme.colors.red.opacity(0.15), theme.colors.red),
        "critical" => (theme.colors.red.opacity(0.2), theme.colors.red_light),
        _ => (theme.colors.muted, theme.colors.muted_foreground),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gitlabradar_core::polling::{RadarSnapshot, TrayStatus, UntagSnapshot};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext as _, Context, ElementId, Render, TestAppContext, Window};

    use super::*;

    // ---- fixtures -------------------------------------------------------

    /// Hermetic data dir (process id keeps parallel tests apart).
    fn data_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("gitlabradar-mrs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test data dir");
        dir
    }

    fn config_with(
        name: &str,
        configure: impl FnOnce(&mut gitlabradar_core::models::AppConfig),
    ) -> Arc<ConfigStore> {
        let store = ConfigStore::load(&data_dir(name)).expect("config store loads");
        store.update(configure);
        Arc::new(store)
    }

    /// Account pointing at a port that refuses connections: the assign-me
    /// test's background job fails fast offline (validate_token → None).
    const ACCOUNTS_JSON: &str = r#"{"accounts":[{"id":"a1","name":"Test","instanceUrl":"http://127.0.0.1:1","username":"user","avatarUrl":null,"isActive":true}]}"#;

    fn accounts_store(name: &str) -> Arc<AccountsStore> {
        let dir = data_dir(name);
        std::fs::write(dir.join("accounts.json"), ACCOUNTS_JSON).expect("accounts fixture");
        Arc::new(AccountsStore::load(&dir).expect("accounts store loads"))
    }

    fn person(id: i64, name: &str) -> MergeRequestAuthor {
        MergeRequestAuthor {
            id,
            username: name.to_lowercase(),
            name: name.to_string(),
            avatar_url: String::new(),
        }
    }

    fn mr(id: i64, role: UserRole) -> MergeRequest {
        let mut mr = tabs::fixtures::mr(id);
        mr.user_role = role;
        mr.web_url = format!("https://gitlab.example/group/proj/-/merge_requests/{id}");
        mr
    }

    /// The brief's canned snapshot: 2 reviewer MRs, 1 plain assignee, 1
    /// author, 1 unassigned, 1 commented, 1 draft assignee MR with
    /// conflicts and a 1/2 approval count, plus notes on one reviewer MR.
    fn canned_snapshot() -> Arc<RadarSnapshot> {
        let mut snapshot = RadarSnapshot::empty();

        let mut to_review = mr(101, UserRole::Reviewer);
        to_review.reviewers = vec![person(9, "Reviewer Nine")];
        to_review.user_notes_count = 3;
        to_review.user_mentioned_in_notes = true;

        let dismissed = mr(102, UserRole::Reviewer);

        let mut draft = mr(107, UserRole::Assignee);
        draft.draft = true;
        draft.has_conflicts = true;
        draft.approved_by = vec![person(5, "Alice Approver")];
        draft.approvals_required = 2;

        snapshot.merge_requests = vec![
            to_review,
            dismissed,
            mr(103, UserRole::Assignee),
            mr(104, UserRole::Author),
            mr(105, UserRole::Unassigned),
            mr(106, UserRole::Commented),
            draft,
        ];
        Arc::new(snapshot)
    }

    fn canned_untag(snapshot: &RadarSnapshot) -> Arc<UntagSnapshot> {
        Arc::new(UntagSnapshot {
            untag_projects: Vec::new(),
            excluded_count: 0,
            last_updated: snapshot.last_updated,
        })
    }

    /// A minimal window host rendering exactly the MR tab (no tab strip,
    /// no other shells), re-rendering on every model notify — the same
    /// observer wiring MenubarView uses.
    struct MrsHost {
        model: Entity<RadarModel>,
        config: Arc<ConfigStore>,
        accounts: Arc<AccountsStore>,
    }

    impl Render for MrsHost {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .bg(Theme::global(cx).colors.background)
                .child(render_tab(
                    &self.model,
                    Arc::clone(&self.config),
                    Arc::clone(&self.accounts),
                    cx,
                ))
        }
    }

    fn open_host(
        cx: &mut TestAppContext,
        model: &Entity<RadarModel>,
        config: &Arc<ConfigStore>,
        accounts: &Arc<AccountsStore>,
    ) -> gpui_kit::WindowHandle<MrsHost> {
        let config = Arc::clone(config);
        let accounts = Arc::clone(accounts);
        let model = model.clone();
        cx.open_window(
            gpui_kit::size(gpui_kit::px(420.0), gpui_kit::px(560.0)),
            move |_, cx| {
                let host = MrsHost {
                    model: model.clone(),
                    config,
                    accounts,
                };
                cx.observe(&model, |_, _, cx| cx.notify()).detach();
                host
            },
        )
    }

    /// Boots the host over the canned snapshot with one dismissed MR id and
    /// both "show" flags on, per the brief's fixture.
    fn host_window(
        cx: &mut TestAppContext,
        name: &str,
    ) -> (
        gpui_kit::WindowHandle<MrsHost>,
        Entity<RadarModel>,
        Arc<ConfigStore>,
        Arc<AccountsStore>,
    ) {
        cx.update(gpui_kit::init);
        let config = config_with(name, |config| {
            config.show_unassigned_mrs = true;
            config.show_commented_mrs = true;
            config.dismissed_mrs.push(102);
        });
        let accounts = accounts_store(name);
        let handle = gitlabradar_core::polling::spawn(data_dir(&format!("{name}-engine")));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let snapshot = canned_snapshot();
            model.apply_snapshots(Arc::clone(&snapshot), canned_untag(&snapshot), cx);
        });
        let window = open_host(cx, &model, &config, &accounts);
        (window, model, config, accounts)
    }

    // ---- failing UI tests (Step 1) ---------------------------------------

    #[gpui_kit::test]
    fn sections_render_in_ts_order_with_the_right_rows(cx: &mut TestAppContext) {
        let (handle, _model, _config, _accounts) = host_window(cx, "sections");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // One header per non-empty role, in TSX SECTIONS order.
            for key in ["reviewer", "unassigned", "assignee", "author", "commented"] {
                assert!(
                    window
                        .try_find(element_id(format!("section-{key}-header")))
                        .is_some(),
                    "section {key} must render"
                );
            }
            let y = |key: &str| {
                window
                    .find(element_id(format!("section-{key}-header")))
                    .bounds()
                    .origin
                    .y
            };
            assert!(y("reviewer") < y("unassigned"));
            assert!(y("unassigned") < y("assignee"));
            assert!(y("assignee") < y("author"));
            assert!(y("author") < y("commented"));

            // Correct rows per section: reviewer holds only the visible MR
            // (102 is dismissed), assigned holds the plain + draft ones.
            assert!(window.try_find(element_id("mr-row-101")).is_some());
            assert!(window.try_find(element_id("mr-row-102")).is_none());
            assert!(window.try_find(element_id("mr-row-103")).is_some());
            assert!(window.try_find(element_id("mr-row-104")).is_some());
            assert!(window.try_find(element_id("mr-row-105")).is_some());
            assert!(window.try_find(element_id("mr-row-106")).is_some());
            assert!(window.try_find(element_id("mr-row-107")).is_some());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn row_anatomy_renders_draft_conflicts_approvals_and_notes(cx: &mut TestAppContext) {
        let (handle, _model, _config, _accounts) = host_window(cx, "anatomy");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // Draft prefix badge on the draft MR only.
            assert_eq!(
                window.find(element_id("mr-draft-107")).label(),
                Some("Draft")
            );
            assert!(window.try_find(element_id("mr-draft-103")).is_none());
            // Conflicts badge.
            assert_eq!(
                window.find(element_id("mr-conflicts-107")).label(),
                Some("Conflicts")
            );
            // Approvals "approved / required".
            assert_eq!(
                window.find(element_id("mr-approvals-107")).label(),
                Some("1 / 2")
            );
            assert!(window.try_find(element_id("mr-approvals-103")).is_none());
            // Notes badge with the TS mention title.
            assert_eq!(
                window.find(element_id("mr-notes-101")).label(),
                Some("You are mentioned - click to view")
            );
            // Branches source → target.
            assert!(window
                .try_find(element_id("mr-branch-source-107"))
                .is_some());
            assert!(window
                .try_find(element_id("mr-branch-target-107"))
                .is_some());
            // People row: the reviewer MR shows its Reviewers stack; the
            // plain assignee MR (no people) shows none.
            assert!(window.try_find(element_id("mr-reviewers-101")).is_some());
            assert!(window.try_find(element_id("mr-people-103")).is_none());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn dismissed_mr_is_absent_with_a_restore_footer(cx: &mut TestAppContext) {
        let (handle, _model, _config, _accounts) = host_window(cx, "dismissed");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("dismissed-notice")).label(),
                Some("1 MR hidden")
            );
            assert!(window.try_find(element_id("restore-mrs-btn")).is_some());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn dismiss_click_moves_id_to_config_and_recomputes_tray_status(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        // Minimal state: one reviewer MR — visible it turns the tray green,
        // dismissing it must drop the status back to gray.
        let config = config_with("dismiss-click", |_| {});
        let accounts = accounts_store("dismiss-click");
        let handle = gitlabradar_core::polling::spawn(data_dir("dismiss-click-engine"));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let mut snapshot = RadarSnapshot::empty();
            snapshot.merge_requests = vec![mr(1, UserRole::Reviewer)];
            snapshot.status = TrayStatus::Green;
            model.apply_snapshots(
                Arc::new(snapshot),
                canned_untag(&RadarSnapshot::empty()),
                cx,
            );
        });
        let window = open_host(cx, &model, &config, &accounts);
        cx.update_window(window.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find(element_id("mr-row-1")).is_some());
            w.click(element_id("mr-dismiss-1"), cx);
            w.render_frame(cx);
            // Row gone, notice up…
            assert!(w.try_find(element_id("mr-row-1")).is_none());
            assert_eq!(
                w.find(element_id("dismissed-notice")).label(),
                Some("1 MR hidden")
            );
        })
        .expect("window alive");
        // …id in config, tray input recalculated, status recomputed green → gray.
        assert_eq!(config.get().dismissed_mrs, vec![1]);
        let (recalcs, status) = model.update(cx, |model, _| {
            (model.status_recalculations(), model.snapshot().status)
        });
        assert_eq!(recalcs, 1);
        assert_eq!(status, TrayStatus::Gray);
    }

    #[gpui_kit::test]
    fn restore_click_clears_the_dismissed_list_and_brings_rows_back(cx: &mut TestAppContext) {
        let (handle, _model, config, _accounts) = host_window(cx, "restore");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("mr-row-102")).is_none());
            window.click(element_id("restore-mrs-btn"), cx);
            window.render_frame(cx);
            assert!(window.try_find(element_id("mr-row-102")).is_some());
            assert!(window.try_find(element_id("dismissed-notice")).is_none());
        })
        .expect("window alive");
        assert!(config.get().dismissed_mrs.is_empty());
    }

    #[gpui_kit::test]
    fn assign_me_button_dispatches_without_network(cx: &mut TestAppContext) {
        let (handle, model, _config, _accounts) = host_window(cx, "assign-me");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // "Assign me" only on Unassigned-role rows…
            assert!(window.try_find(element_id("mr-assign-me-105")).is_some());
            assert!(window.try_find(element_id("mr-assign-me-103")).is_none());
            assert!(window.try_find(element_id("mr-assign-me-104")).is_none());
            // …"add me as reviewer" wherever the reviewer list is empty.
            assert!(window.try_find(element_id("mr-reviewer-me-103")).is_some());
            assert!(window.try_find(element_id("mr-reviewer-me-101")).is_none());
            window.click(element_id("mr-assign-me-105"), cx);
        })
        .expect("window alive");
        // Dispatch observed through the model's counter; the network job
        // itself fails fast against the refused port (no real traffic).
        cx.run_until_parked();
        let (assigns, reviews) = model.update(cx, |model, _| {
            (model.assign_me_requests(), model.add_reviewer_requests())
        });
        assert_eq!(assigns, 1);
        assert_eq!(reviews, 0);
    }

    #[gpui_kit::test]
    fn empty_snapshot_renders_the_empty_state(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let config = config_with("empty", |_| {});
        let accounts = accounts_store("empty");
        let handle = gitlabradar_core::polling::spawn(data_dir("empty-engine"));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let snapshot = RadarSnapshot::empty();
            model.apply_snapshots(
                Arc::new(snapshot),
                canned_untag(&RadarSnapshot::empty()),
                cx,
            );
        });
        let window = open_host(cx, &model, &config, &accounts);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find(element_id("mrs-empty")).label().is_some());
        })
        .expect("window alive");
    }

    fn element_id(id: impl Into<SharedString>) -> ElementId {
        ElementId::Name(id.into())
    }
}
