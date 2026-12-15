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

use crate::state::{MemberAction, MemberPicker, NotesPanel, NotesStatus, PickerStatus, RadarModel};
use gitlabradar_core::models::{MergeRequest, MergeRequestAuthor, MrNote, PipelineUser, UserRole};
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::{Sizable as _, Size as ComponentSize, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, AnyElement, App, Background, Entity, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use super::fmt;
use super::tabs::{self, Section};
use crate::windows::theme_exact as tx;

/// One `renderSection` call of TSX `MergeRequestsTab` (`SECTIONS`): the tab
/// renders these in order, skipping sections whose role has no visible MR
/// (`.filter((section) => section.items.length > 0)`).
struct MrSection {
    title: &'static str,
    role: UserRole,
    key: &'static str,
    /// `iconBackground` gradient (TSX `--gradient-*`), ported exactly from
    /// `tokens.css`.
    accent: fn() -> Background,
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

/// TSX loading state (`mrs-loading`): centered "Loading merge requests…"
/// with the spinner glyph standing in for the CSS-animated ring (no
/// animations in gpui — noted in the task report).
fn loading_state(_theme: &Theme) -> AnyElement {
    // MergeRequestsTab.module.css `.loadingState`/`.loadingSpinner`/
    // `.loadingText`: 40px ring, 3px glass-border, accent-purple top, 14px
    // text-secondary. Since 0.3 resolves one border colour, the purple top
    // is a short arc overlay; the CSS spin animation is a known gap.
    div()
        .id("mrs-loading")
        .test_support()
        .aria_label("Loading merge requests...")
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
                .child("Loading merge requests..."),
        )
        .into_any_element()
}

fn orange() -> Background {
    tx::gradient_orange()
}

fn red() -> Background {
    tx::gradient_red()
}

fn blue() -> Background {
    tx::gradient_blue()
}

fn green() -> Background {
    tx::gradient_green()
}

fn magenta() -> Background {
    tx::gradient_purple()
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
    // TSX: the whole tab shows the loading state until the first poll
    // settles (TS `data.isLoading` → `RadarSnapshot.loading`).
    if snapshot.loading {
        return loading_state(theme);
    }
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
        .icon_color((section.accent)());
        for mr in &items {
            block = block.child(row(mr, &config, &accounts, model, cx, theme));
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
    _theme: &Theme,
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
            "{count} MR{} hidden",
            if count > 1 { "s" } else { "" }
        ))
        .child(
            div()
                .id("restore-mrs-btn")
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
                        model.update(cx, |model, cx| model.restore_mrs(&config, cx));
                    }
                }),
        )
        .into_any_element()
}

/// TSX `EmptyState` for a fully empty tab. The shell gates no-accounts out
/// before any tab body renders, so the "Configure GitLab" action of the
/// TSX empty state is unreachable here and not ported.
fn empty_state(has_accounts: bool, _theme: &Theme) -> AnyElement {
    let message = if has_accounts {
        "No open merge requests found for your account"
    } else {
        "Add your GitLab account to track your merge requests in real-time"
    };
    // EmptyState.module.css: 48px 24px padding, 80px glass circle (20px
    // margin-bottom), 16px semibold title (8px mb), 13px secondary desc
    // (24px mb, max-width 260px, line-height 1.5). The blurred purple halo
    // (`::before` + `filter: blur(10px)`) is CSS-only.
    div()
        .id("mrs-empty")
        .test_support()
        .aria_label("No Merge Requests")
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
                // Glyph stands in for the TSX SVG; icons/assets are wired
                // in Task 23.
                .child("⧉"),
        )
        .child(
            div()
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tx::TOKEN_TEXT_PRIMARY)
                .mb(px(8.0))
                .child("No Merge Requests"),
        )
        .child(
            div()
                .text_size(px(13.0))
                .text_color(tx::TOKEN_TEXT_SECONDARY)
                .mb(px(24.0))
                .max_w(px(260.0))
                .line_height(relative(1.5))
                .child(message),
        )
        .into_any_element()
}

/// One MR row — `MergeRequestRow.tsx` transcribed: age accent bar, author
/// header (avatar, name/@username, notes badge, age badge, dismiss), title
/// with draft prefix, subtitle (project !iid, conflicts, approvals),
/// branches, people stacks, action buttons, and — when open for this MR —
/// the comments panel / member picker rendered inline beneath the row (the
/// TS portals them to `document.body`; a GPUI window has no DOM to portal
/// to, so they anchor under the owning row instead — interaction details
/// unchanged). Clicking anywhere outside an interactive child opens the MR
/// and closes both overlays (TS row `onOpen` + the document-click closer).
fn row(
    mr: &MergeRequest,
    config: &Arc<ConfigStore>,
    accounts: &Arc<AccountsStore>,
    model: &Entity<RadarModel>,
    cx: &App,
    theme: &Theme,
) -> AnyElement {
    let id = mr.id;
    // index.html:1326-1346 / TSX getAgeInfo: the age tier drives both the
    // accent bar and the time badge. Unparsable dates (never in real data)
    // skip both, like the TS falsy path.
    let age = created_at(mr).map(fmt::age_class);

    // index.html:2858,2860,2866 — the actions block renders when EITHER
    // list is empty; each button independently gates on its own list.
    let show_assign_btn = mr.assignees.is_empty() && mr.user_role == UserRole::Unassigned;
    let show_reviewer_btn = mr.reviewers.is_empty();
    let show_actions = show_assign_btn || show_reviewer_btn;

    let model_state = model.read(cx);
    let notes_open = matches!(
        model_state.notes_panel(),
        Some(panel) if panel.project_id == mr.project_id && panel.mr_iid == mr.iid
    );
    let picker_open = matches!(
        model_state.member_picker(),
        Some(picker) if picker.project_id == mr.project_id && picker.mr_iid == mr.iid
    );

    let mut card = tabs::row_card(SharedString::from(format!("mr-row-{id}")), theme)
        .on_click({
            let model = model.clone();
            let url = mr.web_url.clone();
            move |_, _, cx| {
                // TS: the click bubbles to `document`, whose handler closes
                // the open dropdown and notes panel.
                model.update(cx, |model, cx| {
                    model.close_notes(cx);
                    model.close_member_picker(cx);
                });
                cx.open_url(&url);
            }
        })
        .relative();

    if let Some(bar_color) = age.and_then(|age| age_bar_color(age.item_class)) {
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
    content = content.child(row_header(mr, model, config, accounts, theme));
    content = content.child(title_row(mr, theme));
    content = content.child(subtitle_row(mr, theme));
    content = content.child(branch_row(mr, theme));
    if let Some(people) = people_row(mr, theme) {
        content = content.child(people);
    }
    if show_actions {
        content = content.child(action_row(
            mr,
            show_assign_btn,
            show_reviewer_btn,
            accounts,
            model,
            cx,
            theme,
        ));
    }

    card = card.child(content);

    // Inline overlays for this MR (TSX portal popovers, anchored under the
    // owning row instead — see the module doc).
    if notes_open {
        if let Some(panel) = model_state.notes_panel() {
            card = card.child(notes_panel_ui(panel, model, theme));
        }
    }
    if picker_open {
        if let Some(picker) = model_state.member_picker() {
            card = card.child(member_picker_ui(picker, accounts, model, theme));
        }
    }

    card.into_any_element()
}

/// Header: author avatar + name/@username, then right-aligned notes badge,
/// age badge and the dismiss button (TSX `.item-header`/`.headerRight`).
fn row_header(
    mr: &MergeRequest,
    model: &Entity<RadarModel>,
    config: &Arc<ConfigStore>,
    accounts: &Arc<AccountsStore>,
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
                    .text_color(tx::TOKEN_TEXT_SECONDARY)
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
                    .text_color(tx::TOKEN_TEXT_TERTIARY)
                    .child(format!("@{}", mr.author.username)),
            ),
    );
    let mut right = div().ml_auto().flex().items_center().gap_1p5();
    if mr.user_notes_count > 0 {
        right = right.child(notes_badge(mr, model, accounts, theme));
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
            .ml(px(8.0))
            .cursor_pointer()
            .text_size(px(11.0))
            .text_color(tx::TOKEN_TEXT_TERTIARY)
            .opacity(0.5)
            .hover(move |style| {
                style
                    .bg(tx::TOKEN_ACCENT_RED.opacity(0.15))
                    .text_color(tx::TOKEN_ACCENT_RED)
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
fn author_avatar(author: &MergeRequestAuthor, _theme: &Theme) -> impl IntoElement {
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
        .text_color(tx::TOKEN_TEXT_PRIMARY)
        .child(avatar)
}

/// TSX `.notes-badge` (`index.html:2825-2827`): purple pill, amber when you
/// are mentioned; clicking toggles the comments panel for this MR (TSX
/// `onToggleNotes`).
fn notes_badge(
    mr: &MergeRequest,
    model: &Entity<RadarModel>,
    accounts: &Arc<AccountsStore>,
    _theme: &Theme,
) -> AnyElement {
    let mentioned = mr.user_mentioned_in_notes;
    // MergeRequestRow.module.css `.notesBadge` / `.notesBadgeMentioned`:
    // purple `#8B5CF6` tint `.12`/border `.25`; mentioned amber `#F59E0B`
    // `.2`/border `.4`. The mention pulse animation is CSS-only.
    let (bg, border, fg) = if mentioned {
        (
            tx::TOKEN_ACCENT_ORANGE.opacity(0.2),
            tx::TOKEN_ACCENT_ORANGE.opacity(0.4),
            tx::TOKEN_ACCENT_ORANGE,
        )
    } else {
        (
            tx::TOKEN_ACCENT_PURPLE.opacity(0.12),
            tx::TOKEN_ACCENT_PURPLE.opacity(0.25),
            tx::TOKEN_ACCENT_PURPLE,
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
        .rounded(px(10.0))
        .flex_shrink_0()
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .cursor_pointer()
        // Glyph stands in for the TSX chat SVG; icons/assets are wired in
        // Task 23.
        .child(format!(
            "💬 {}{}",
            mr.user_notes_count,
            if mentioned { " @" } else { "" }
        ))
        .on_click({
            let mr = mr.clone();
            let model = model.clone();
            let accounts = Arc::clone(accounts);
            move |_, _, cx| {
                // TSX: stopPropagation — the row must not open, and the
                // document-click closer must not run.
                cx.stop_propagation();
                model.update(cx, |model, cx| model.toggle_notes(&mr, &accounts, cx));
            }
        })
        .into_any_element()
}

/// TSX `MemberDropdown` (`index.html:2568-2663`), rendered inline under the
/// owning row's action buttons instead of a `document.body` portal. States,
/// the auto-focused search field, the "Me" shortcut (hidden while
/// searching) and the client-side filter are TS-faithful.
fn member_picker_ui(
    picker: &MemberPicker,
    accounts: &Arc<AccountsStore>,
    model: &Entity<RadarModel>,
    theme: &Theme,
) -> AnyElement {
    let mut dropdown = div()
        .id("mr-picker")
        .test_support()
        .mt_1()
        .w_full()
        .flex()
        .flex_col()
        .gap_0p5()
        .p(px(4.0))
        .rounded(px(tx::RADIUS_MD))
        .bg(tx::TOKEN_BG_ELEVATED)
        .border_1()
        .border_color(tx::TOKEN_GLASS_BORDER)
        // TSX: clicks inside the dropdown never reach the document-click
        // closer (or the row's open-url).
        .on_click(|_, _, cx| cx.stop_propagation());
    dropdown = dropdown.child(match &picker.status {
        PickerStatus::Loading => status_line("mr-picker-status", "Loading members...", theme),
        PickerStatus::Empty => status_line("mr-picker-status", "No members found", theme),
        PickerStatus::Error => status_line("mr-picker-status", "Error loading members", theme),
        PickerStatus::Updating => status_line("mr-picker-status", "Updating...", theme),
        PickerStatus::ItemError => status_line("mr-picker-status", "Error", theme),
        PickerStatus::Loaded(members) => {
            // TSX: the query filters name/username case-insensitively; the
            // "Me" row comes first and hides while searching (index.html:
            // 2589-2596); an emptied filter shows "No members match".
            let query = picker.query.trim().to_lowercase();
            let mut col = div().flex().flex_col().gap_0p5();
            col = col.child(search_field(&picker.focus, &picker.query, model, theme));
            if query.is_empty() {
                col = col.child(me_item(accounts, model, theme));
            }
            let mut matched = 0;
            for member in members {
                if !query.is_empty()
                    && !member.name.to_lowercase().contains(&query)
                    && !member.username.to_lowercase().contains(&query)
                {
                    continue;
                }
                matched += 1;
                col = col.child(member_item(member, accounts, model, theme));
            }
            if matched == 0 {
                col = col.child(status_line("mr-picker-status", "No members match", theme));
            }
            col.into_any_element()
        }
    });
    dropdown.into_any_element()
}

/// TSX search input (`autoFocus`, placeholder "Search members...") as a
/// focus-tracking field: the picker's focus handle receives the keystrokes,
/// which edit the model's query (backspace deletes, Escape closes).
fn search_field(
    focus: &FocusHandle,
    query: &str,
    model: &Entity<RadarModel>,
    _theme: &Theme,
) -> AnyElement {
    div()
        .id("mr-picker-search")
        .test_support()
        .aria_label(if query.is_empty() {
            "Search members...".to_string()
        } else {
            query.to_string()
        })
        .track_focus(focus)
        .flex()
        .items_center()
        .px(px(10.0))
        .py(px(6.0))
        .mb(px(4.0))
        .rounded(px(tx::RADIUS_SM))
        .bg(tx::TOKEN_BG_INPUT)
        .border_1()
        .border_color(tx::TOKEN_GLASS_BORDER)
        .text_size(px(12.0))
        .text_color(if query.is_empty() {
            tx::TOKEN_TEXT_TERTIARY
        } else {
            tx::TOKEN_TEXT_PRIMARY
        })
        .child(if query.is_empty() {
            "Search members...".to_string()
        } else {
            query.to_string()
        })
        .on_key_down({
            let model = model.clone();
            move |event: &KeyDownEvent, _window, cx| {
                let keystroke = &event.keystroke;
                match keystroke.key.as_str() {
                    "backspace" => model.update(cx, RadarModel::backspace_member_query),
                    "escape" => {
                        // Consume Esc so the popup's HideMenubar binding
                        // does not fire while the picker is open.
                        cx.stop_propagation();
                        model.update(cx, RadarModel::close_member_picker);
                    }
                    _ => {
                        if keystroke.modifiers.control
                            || keystroke.modifiers.alt
                            || keystroke.modifiers.platform
                            || keystroke.modifiers.function
                        {
                            return;
                        }
                        if let Some(text) = &keystroke.key_char {
                            if !text.chars().any(char::is_control) {
                                model.update(cx, |model, cx| model.push_member_query(text, cx));
                            }
                        }
                    }
                }
            }
        })
        .into_any_element()
}

/// TSX "Me" first row (`index.html:2589-2596`): person glyph, "Me",
/// "Assign to myself" — selects the current user.
fn me_item(
    accounts: &Arc<AccountsStore>,
    model: &Entity<RadarModel>,
    _theme: &Theme,
) -> AnyElement {
    div()
        .id("mr-picker-me")
        .test_support()
        .aria_label("Me - Assign to myself")
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(8.0))
        .mb(px(2.0))
        .pb(px(10.0))
        .rounded(px(tx::RADIUS_SM))
        .border_b_1()
        .border_color(tx::TOKEN_GLASS_BORDER)
        .cursor_pointer()
        .text_color(tx::TOKEN_ACCENT_PURPLE)
        .hover(move |style| style.bg(tx::TOKEN_BG_CARD_HOVER))
        // Glyph stands in for the TSX person SVG; icons/assets are wired
        // in Task 23.
        .child("👤")
        .child(
            div().flex().flex_col().child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Me"),
            ),
        )
        .child(
            div()
                .text_size(px(9.0))
                .text_color(tx::TOKEN_TEXT_TERTIARY)
                .child("Assign to myself"),
        )
        .on_click({
            let accounts = Arc::clone(accounts);
            let model = model.clone();
            move |_, _, cx| {
                // TSX: a member pick keeps the dropdown open (Updating /
                // itemError feedback render inside it).
                cx.stop_propagation();
                model.update(cx, |model, cx| model.select_member(None, &accounts, cx));
            }
        })
        .into_any_element()
}

/// TSX member row: avatar, name, `@username` — clicking picks that member.
fn member_item(
    member: &PipelineUser,
    accounts: &Arc<AccountsStore>,
    model: &Entity<RadarModel>,
    _theme: &Theme,
) -> AnyElement {
    div()
        .id(SharedString::from(format!(
            "mr-picker-member-{}",
            member.id
        )))
        .test_support()
        .aria_label(format!("{} @{}", member.name, member.username))
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(tx::RADIUS_SM))
        .cursor_pointer()
        .text_color(tx::TOKEN_TEXT_PRIMARY)
        .hover(move |style| style.bg(tx::TOKEN_BG_CARD_HOVER))
        .child(mini_avatar(
            if member.name.is_empty() {
                "?"
            } else {
                &member.name
            },
            &member.avatar_url,
            false,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tx::TOKEN_TEXT_PRIMARY)
                        .truncate()
                        .child(member.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(9.0))
                        .text_color(tx::TOKEN_TEXT_TERTIARY)
                        .child(format!("@{}", member.username)),
                ),
        )
        .on_click({
            let member_id = member.id;
            let accounts = Arc::clone(accounts);
            let model = model.clone();
            move |_, _, cx| {
                cx.stop_propagation();
                model.update(cx, |model, cx| {
                    model.select_member(Some(member_id), &accounts, cx)
                });
            }
        })
        .into_any_element()
}

/// TSX `NotesPanel` (`index.html:2665-2743`), rendered inline under the
/// owning row instead of a `document.body` portal — states, top-10 slice,
/// header count and close button all TS-faithful.
fn notes_panel_ui(panel: &NotesPanel, model: &Entity<RadarModel>, theme: &Theme) -> AnyElement {
    let mut panel_el = div()
        .id("mr-notes-panel")
        .test_support()
        .mt_1()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(8.0))
        .rounded(px(tx::RADIUS_MD))
        .bg(tx::TOKEN_BG_ELEVATED)
        .border_1()
        .border_color(tx::TOKEN_GLASS_BORDER)
        // TSX: clicking inside the panel must not reach the document-click
        // closer (or the row's open-url).
        .on_click(|_, _, cx| cx.stop_propagation());
    panel_el = panel_el.child(match &panel.status {
        NotesStatus::Loading => status_line("mr-notes-status", "Loading comments...", theme),
        NotesStatus::Empty => status_line("mr-notes-status", "No comments", theme),
        NotesStatus::Error => status_line("mr-notes-status", "Error loading comments", theme),
        NotesStatus::Loaded(notes) => {
            let mut col = div().flex().flex_col().gap_1();
            // index.html:2700-2706 — header with count + close button.
            col = col.child(
                div()
                    .id("mr-notes-header")
                    .test_support()
                    .aria_label(format!(
                        "{} comment{}",
                        notes.len(),
                        if notes.len() > 1 { "s" } else { "" }
                    ))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(6.0))
                    .pt(px(4.0))
                    .pb(px(8.0))
                    .mb(px(6.0))
                    .border_b_1()
                    .border_color(tx::TOKEN_GLASS_BORDER)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tx::TOKEN_TEXT_SECONDARY)
                    .child(div().text_color(tx::TOKEN_ACCENT_PURPLE).child("💬"))
                    .child(format!(
                        "{} comment{}",
                        notes.len(),
                        if notes.len() > 1 { "s" } else { "" }
                    ))
                    .child(
                        div()
                            .id("mr-notes-close")
                            .test_support()
                            .aria_label("Close")
                            .ml_auto()
                            .size(px(20.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_color(tx::TOKEN_TEXT_TERTIARY)
                            .hover(move |style| {
                                style
                                    .bg(tx::TOKEN_ACCENT_RED.opacity(0.15))
                                    .text_color(tx::TOKEN_ACCENT_RED)
                            })
                            .child("✕")
                            .on_click({
                                let model = model.clone();
                                move |_, _, cx| {
                                    cx.stop_propagation();
                                    model.update(cx, RadarModel::close_notes);
                                }
                            }),
                    ),
            );
            // index.html:2708-2728 — only the first 10 notes are shown.
            for (index, note) in notes.iter().take(10).enumerate() {
                col = col.child(note_item(index, note, theme));
            }
            col.into_any_element()
        }
    });
    panel_el.into_any_element()
}

/// One rendered comment (TSX `.noteItem`): author avatar/name/time, then
/// the body (backtick spans → code chips, newlines → separate lines).
fn note_item(index: usize, note: &MrNote, theme: &Theme) -> AnyElement {
    let time = note
        .created_at
        .parse::<jiff::Timestamp>()
        .ok()
        .map(fmt::age);
    div()
        .id(SharedString::from(format!("mr-note-{index}")))
        .test_support()
        .aria_label(format!("{}: {}", note.author.name, note.body))
        .flex()
        .flex_col()
        .gap_0p5()
        .p(px(8.0))
        .mb(px(4.0))
        .rounded(px(tx::RADIUS_SM))
        .bg(tx::TOKEN_BG_CARD)
        .border_1()
        .border_color(tx::TOKEN_GLASS_BORDER)
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(mini_avatar(
                    &note.author.name,
                    &note.author.avatar_url,
                    false,
                ))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tx::TOKEN_TEXT_PRIMARY)
                        .child(note.author.name.clone()),
                )
                .children(time.map(|age| {
                    div()
                        .ml_auto()
                        .text_size(px(9.0))
                        .text_color(tx::TOKEN_TEXT_TERTIARY)
                        .child(age)
                })),
        )
        .child(note_body(&note.body, theme))
        .into_any_element()
}

/// TSX note-body transform (index.html:2713-2716): backtick spans become
/// code chips, newlines become separate lines — no other markdown.
fn note_body(body: &str, theme: &Theme) -> AnyElement {
    let mut lines = div().flex().flex_col().line_height(relative(1.5));
    for line in body.split('\n') {
        let mut row = div().flex().flex_wrap().items_center().gap_0p5();
        for (position, segment) in line.split('`').enumerate() {
            if segment.is_empty() {
                continue;
            }
            row = row.child(if position % 2 == 1 {
                // Backtick-delimited code span.
                div()
                    .px(px(4.0))
                    .py(px(1.0))
                    .rounded(px(3.0))
                    .bg(tx::TOKEN_BG_BASE)
                    .font_family(theme.mono_font_family.clone())
                    .text_size(px(10.0))
                    .child(segment.to_string())
            } else {
                div()
                    .text_size(px(12.0))
                    .text_color(tx::TOKEN_TEXT_SECONDARY)
                    .child(segment.to_string())
            });
        }
        lines = lines.child(row);
    }
    lines.into_any_element()
}

/// Centered status line shared by the panel and the picker (TSX
/// `.notesPanelLoading` / `.mrDropdownLoading`).
fn status_line(id: &'static str, text: &'static str, _theme: &Theme) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .aria_label(text)
        .py(px(16.0))
        .text_size(px(11.0))
        .text_color(tx::TOKEN_TEXT_TERTIARY)
        .child(text)
        .into_any_element()
}

/// TSX `.item-time-badge` with the `getAgeInfo` color tier.
fn time_badge(mr: &MergeRequest, _theme: &Theme) -> Option<AnyElement> {
    let age = created_at(mr)?;
    let info = fmt::age_class(age);
    let (bg, border, fg) = age_badge_colors(info.badge_class);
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
            .border_1()
            .border_color(border)
            .text_size(px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(fg)
            .child(fmt::age(age))
            .into_any_element(),
    )
}

/// TSX title line: "Draft" prefix badge + title (`.item-title`).
fn title_row(mr: &MergeRequest, _theme: &Theme) -> AnyElement {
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
                .bg(tx::TOKEN_ACCENT_ORANGE.opacity(0.15))
                .border_1()
                .border_color(tx::TOKEN_ACCENT_ORANGE.opacity(0.3))
                .text_size(px(9.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tx::TOKEN_ACCENT_ORANGE)
                .child("DRAFT")
        }))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tx::TOKEN_TEXT_PRIMARY)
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
                .text_color(tx::TOKEN_TEXT_SECONDARY)
                .truncate()
                .child(project),
        )
        .child(
            div()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(tx::TOKEN_BG_BASE)
                .font_family(theme.mono_font_family.clone())
                .text_size(px(10.0))
                .text_color(tx::TOKEN_TEXT_TERTIARY)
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
                .bg(tx::TOKEN_ACCENT_RED.opacity(0.15))
                .border_1()
                .border_color(tx::TOKEN_ACCENT_RED.opacity(0.3))
                .text_size(px(9.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tx::TOKEN_ACCENT_RED)
                .child("CONFLICTS")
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
            .gap(px(4.0))
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(tx::RADIUS_SM))
            .bg(tx::TOKEN_BG_CARD)
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tx::TOKEN_ACCENT_GREEN)
            .child(div().text_size(px(14.0)).child("✓"))
            .child(div().flex().items_center().children(
                approvers.iter().take(3).enumerate().map(|(ix, approver)| {
                    mini_avatar(&approver.name, &approver.avatar_url, ix > 0)
                }),
            ))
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
            tx::TOKEN_ACCENT_BLUE,
            theme,
        ))
        .child(
            div()
                .text_size(px(10.0))
                .text_color(tx::TOKEN_TEXT_MUTED)
                .child("→"),
        )
        .child(branch_tag(
            SharedString::from(format!("mr-branch-target-{}", mr.id)),
            &mr.target_branch,
            tx::TOKEN_ACCENT_GREEN,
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
                    .text_color(tx::TOKEN_TEXT_MUTED)
                    .child(label.to_uppercase()),
            )
            .child(
                div().flex().items_center().children(
                    people
                        .iter()
                        .take(3)
                        .enumerate()
                        .map(|(ix, person)| mini_avatar(&person.name, &person.avatar_url, ix > 0)),
                ),
            )
            .children((people.len() > 3).then(|| overflow_chip(people.len() - 3, theme)))
            .into_any_element(),
    )
}

/// TSX mini avatar (20px, `-6px` overlap from the second one on) — shared
/// by the people stacks, the approvers and the picker rows.
fn mini_avatar(name: &str, avatar_url: &str, overlap: bool) -> impl IntoElement {
    let mut avatar =
        Avatar::new()
            .with_size(ComponentSize::Size(px(20.0)))
            .name(if name.is_empty() {
                "?".to_string()
            } else {
                name.to_string()
            });
    if !avatar_url.is_empty() {
        avatar = avatar.src(avatar_url.to_string());
    }
    if overlap {
        avatar = avatar.ml(px(-6.0));
    }
    avatar
}

/// TSX `AvatarOverflow`: the "+N" chip reusing the mini placeholder look.
fn overflow_chip(count: usize, _theme: &Theme) -> impl IntoElement {
    div()
        .size(px(20.0))
        .ml(px(-6.0))
        .rounded_full()
        .border_2()
        .border_color(tx::TOKEN_BG_CARD)
        .bg(tx::gradient_blue())
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(8.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(gpui_kit::white())
        .child(format!("+{count}"))
}

/// TSX `.mr-actions`: "+ Assign" (Unassigned-role rows without assignees —
/// the brief's role gate intersected with the TSX button's own empty-list
/// gate) and "+ Reviewer" (reviewer list empty, every role). Both open the
/// member picker; a just-completed action flashes the green "Done" state
/// until the refresh repopulates the lists (TSX `doneKinds`/`DoneContent`).
fn action_row(
    mr: &MergeRequest,
    show_assign_btn: bool,
    show_reviewer_btn: bool,
    accounts: &Arc<AccountsStore>,
    model: &Entity<RadarModel>,
    cx: &App,
    theme: &Theme,
) -> AnyElement {
    let state = model.read(cx);
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .mt(px(8.0))
        .children(show_assign_btn.then(|| {
            member_action_button(
                SharedString::from(format!("mr-assign-me-{}", mr.id)),
                mr,
                MemberAction::Assign,
                state.is_done(mr.id, MemberAction::Assign),
                accounts,
                model,
                theme,
            )
        }))
        .children(show_reviewer_btn.then(|| {
            member_action_button(
                SharedString::from(format!("mr-reviewer-me-{}", mr.id)),
                mr,
                MemberAction::AddReviewer,
                state.is_done(mr.id, MemberAction::AddReviewer),
                accounts,
                model,
                theme,
            )
        }))
        .into_any_element()
}

/// TSX `.mr-action-btn` (+ `DONE_STYLE`/`DoneContent` while the action's
/// success is flashing): small dashed-border ghost button, purple on hover,
/// green "✓ Done" while done. Clicking opens the member picker for the
/// action.
fn member_action_button(
    id: SharedString,
    mr: &MergeRequest,
    action: MemberAction,
    done: bool,
    accounts: &Arc<AccountsStore>,
    model: &Entity<RadarModel>,
    _theme: &Theme,
) -> AnyElement {
    // The done flash pins green; otherwise purple-on-hover (TSX
    // `DONE_STYLE` inline override wins over the hover rule in the TS too —
    // it re-renders the button with inline green styling).
    let (border, fg) = if done {
        (tx::TOKEN_ACCENT_GREEN, tx::TOKEN_ACCENT_GREEN)
    } else {
        (tx::TOKEN_GLASS_BORDER, tx::TOKEN_TEXT_SECONDARY)
    };
    let label = action.label();
    div()
        .id(id)
        .test_support()
        .aria_label(if done {
            "Done".to_string()
        } else {
            format!("+ {label}")
        })
        .cursor_pointer()
        .flex()
        .items_center()
        .gap_1()
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .border_1()
        .when(!done, |el| el.border_dashed())
        .border_color(border)
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .hover(move |style| {
            if done {
                style
            } else {
                style
                    .bg(tx::TOKEN_ACCENT_PURPLE.opacity(0.1))
                    .border_color(tx::TOKEN_ACCENT_PURPLE)
                    .text_color(tx::TOKEN_ACCENT_PURPLE)
            }
        })
        // TSX `DoneContent`: check glyph + " Done"; else the "+ …" label.
        .child(if done {
            "✓ Done".to_string()
        } else {
            format!("+ {label}")
        })
        .on_click({
            let mr = mr.clone();
            let accounts = Arc::clone(accounts);
            let model = model.clone();
            move |_, window, cx| {
                // TSX: stopPropagation so the row does not open.
                cx.stop_propagation();
                model.update(cx, |model, cx| {
                    model.open_member_picker(&mr, action, &accounts, window, cx)
                });
            }
        })
        .into_any_element()
}

/// The MR's creation instant, or `None` when the stored string does not
/// parse (real GitLab data always parses).
fn created_at(mr: &MergeRequest) -> Option<jiff::Timestamp> {
    mr.created_at.parse().ok()
}

/// Age-accent bar gradient per `getAgeInfo` item class
/// (`MergeRequestRow.module.css` `.age*`). `.ageCritical`'s pulse animation
/// is CSS-only.
fn age_bar_color(item_class: &str) -> Option<Background> {
    match item_class {
        "mr-age-fresh" => Some(tx::gradient_vertical(
            tx::TOKEN_ACCENT_GREEN,
            tx::GRADIENT_GREEN_END,
        )),
        "mr-age-warning" => Some(tx::gradient_vertical(
            tx::TOKEN_ACCENT_ORANGE,
            tx::GRADIENT_ORANGE_END,
        )),
        "mr-age-alert" => Some(tx::gradient_vertical(
            tx::ALERT_ORANGE,
            tx::ALERT_ORANGE_DARK,
        )),
        "mr-age-danger" => Some(tx::gradient_vertical(
            tx::TOKEN_ACCENT_RED,
            tx::GRADIENT_RED_END,
        )),
        "mr-age-critical" => Some(tx::gradient_vertical(
            tx::TOKEN_ACCENT_RED,
            tx::CRITICAL_RED_DARK,
        )),
        _ => None,
    }
}

/// Time-badge (bg, border, text) per `getAgeInfo` badge class
/// (`MergeRequestRow.module.css` `.badge*`); `.badgeCritical` keeps the
/// lighter `#f87171` text. `.badgePulse` animation is CSS-only.
fn age_badge_colors(badge_class: &str) -> (Hsla, Hsla, Hsla) {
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
        "critical" => (
            tx::TOKEN_ACCENT_RED.opacity(0.2),
            tx::TOKEN_ACCENT_RED.opacity(0.4),
            tx::CRITICAL_RED_LIGHT,
        ),
        _ => (
            tx::TOKEN_BG_CARD,
            tx::TOKEN_GLASS_BORDER,
            tx::TOKEN_TEXT_SECONDARY,
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gitlabradar_core::models::AppConfig;
    use gitlabradar_core::polling::{RadarSnapshot, TrayStatus, UntagSnapshot};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext as _, Context, ElementId, Render, TestAppContext, Window};
    use wiremock::matchers::{method, path, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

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

    fn config_with(name: &str, configure: impl FnOnce(&mut AppConfig)) -> Arc<ConfigStore> {
        let store = ConfigStore::load(&data_dir(name)).expect("config store loads");
        store.update(configure);
        Arc::new(store)
    }

    /// Account JSON at `instance_url` in a fresh data dir, returned so
    /// callers can adjust the file before loading the store (`data_dir`
    /// wipes the directory on every call).
    fn write_accounts(name: &str, instance_url: &str) -> PathBuf {
        let dir = data_dir(name);
        std::fs::write(
            dir.join("accounts.json"),
            format!(
                r#"{{"accounts":[{{"id":"a1","name":"Test","instanceUrl":"{instance_url}","username":"user","avatarUrl":null,"isActive":true}}]}}"#
            ),
        )
        .expect("accounts fixture");
        dir
    }

    /// Offline account: the port refuses connections instantly.
    fn accounts_store(name: &str) -> Arc<AccountsStore> {
        Arc::new(
            AccountsStore::with_keychain(&write_accounts(name, "http://127.0.0.1:1"))
                .expect("accounts store loads"),
        )
    }

    /// Account pointing at a local wiremock GitLab, holding a keychain
    /// token so `client_for` succeeds. The account id doubles as the
    /// keychain key — unique per test so parallel tests never share one.
    /// The tokio runtime must outlive the server (wiremock serves from its
    /// background threads).
    fn wiremock_accounts(
        name: &str,
        server: &MockServer,
    ) -> (Arc<AccountsStore>, KeychainTokenGuard) {
        let id = format!("wiremock-{name}");
        let dir = write_accounts(name, &server.uri());
        gitlabradar_core::store::keychain::save_token(&id, "test-token").expect("token saved");
        let path = dir.join("accounts.json");
        let json = std::fs::read_to_string(&path)
            .expect("accounts json")
            .replace("\"a1\"", &format!("\"{id}\""));
        std::fs::write(&path, json).expect("accounts json");
        let accounts = Arc::new(AccountsStore::with_keychain(&dir).expect("accounts store loads"));
        (accounts, KeychainTokenGuard(id))
    }

    /// Removes the test's keychain token on drop.
    struct KeychainTokenGuard(String);

    impl Drop for KeychainTokenGuard {
        fn drop(&mut self) {
            let _ = gitlabradar_core::store::keychain::delete_token(&self.0);
        }
    }

    /// Base mocks every picker/notes happy path needs: the authenticated
    /// user (the "Me" resolution) and the project member list. The PUT
    /// merge_request mocks stay per-test so failure cases simply omit them.
    fn gitlab_mock(rt: &tokio::runtime::Runtime) -> MockServer {
        rt.block_on(async {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/api/v4/user"))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "id": 42, "username": "me", "name": "Me Myself",
                    "avatar_url": "", "web_url": ""
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v4/projects/1/members/all"))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
                    {"id": 7, "username": "alice", "name": "Alice Member", "avatar_url": ""},
                    {"id": 8, "username": "bob", "name": "Bob Member", "avatar_url": ""}
                ])))
                .mount(&server)
                .await;
            server
        })
    }

    fn put_mock(rt: &tokio::runtime::Runtime, server: &MockServer, reviewer: bool, status: u16) {
        rt.block_on(async {
            Mock::given(method("PUT"))
                .and(path_regex(r"/api/v4/projects/1/merge_requests/\d+$"))
                .respond_with(ResponseTemplate::new(status).set_body_json(serde_json::json!({})))
                .mount(server)
                .await;
            let _ = reviewer;
        });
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

    /// Re-attributes every canned MR to `account_id` (wiremock tests use
    /// one account per test so keychain tokens never collide).
    fn owned_by(snapshot: &RadarSnapshot, account_id: &str) -> Arc<RadarSnapshot> {
        let mut snapshot = snapshot.clone();
        for mr in &mut snapshot.merge_requests {
            mr.account_id = account_id.to_string();
        }
        Arc::new(snapshot)
    }

    /// Post-publish canned snapshot (`loading` false — the engine clears it
    /// on the first publish; tests simulate the settled state).
    fn canned_snapshot() -> Arc<RadarSnapshot> {
        let mut snapshot = RadarSnapshot::empty();
        snapshot.loading = false;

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
            loading: false,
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
        // Tall enough that the lower sections' rows are on screen — clicks
        // require visibility (find works for offscreen elements, not clicks).
        cx.open_window(
            gpui_kit::size(gpui_kit::px(420.0), gpui_kit::px(1200.0)),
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

    fn element_id(id: impl Into<SharedString>) -> ElementId {
        ElementId::Name(id.into())
    }

    /// Waits (bounded) for a model condition. The GitLab fetches run on the
    /// dedicated tokio runtime, NOT the GPUI executor, so
    /// `cx.run_until_parked()` cannot wait for them — poll the model until
    /// the response landed, then flush the executor.
    fn wait_until(
        cx: &mut TestAppContext,
        model: &Entity<RadarModel>,
        check: impl Fn(&RadarModel) -> bool,
    ) {
        // Sleep lets the tokio-side HTTP finish; run_until_parked drains the
        // GPUI continuations (the channel recv → model update) afterwards.
        for _ in 0..500 {
            cx.run_until_parked();
            if model.update(cx, |model, _| check(model)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("condition not reached within 5s");
    }

    /// Applies the canned snapshot and re-renders (the Done flash and the
    /// picker close on data updates — tests reuse this to simulate the
    /// post-refresh push).
    fn republish(model: &Entity<RadarModel>, cx: &mut TestAppContext, account_id: &str) {
        model.update(cx, |model, cx| {
            let snapshot = owned_by(&canned_snapshot(), account_id);
            model.apply_snapshots(Arc::clone(&snapshot), canned_untag(&snapshot), cx);
        });
    }

    // ---- sections / anatomy / dismiss (Task 17 core) --------------------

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

            assert!(window.try_find(element_id("mr-row-101")).is_some());
            assert!(window.try_find(element_id("mr-row-102")).is_none());
            assert!(window.try_find(element_id("mr-row-103")).is_some());
            assert!(window.try_find(element_id("mr-row-107")).is_some());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn row_anatomy_renders_draft_conflicts_approvals_and_notes(cx: &mut TestAppContext) {
        let (handle, _model, _config, _accounts) = host_window(cx, "anatomy");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("mr-draft-107")).label(),
                Some("Draft")
            );
            assert!(window.try_find(element_id("mr-draft-103")).is_none());
            assert_eq!(
                window.find(element_id("mr-conflicts-107")).label(),
                Some("Conflicts")
            );
            assert_eq!(
                window.find(element_id("mr-approvals-107")).label(),
                Some("1 / 2")
            );
            assert!(window.try_find(element_id("mr-approvals-103")).is_none());
            assert_eq!(
                window.find(element_id("mr-notes-101")).label(),
                Some("You are mentioned - click to view")
            );
            assert!(window
                .try_find(element_id("mr-branch-source-107"))
                .is_some());
            assert!(window
                .try_find(element_id("mr-branch-target-107"))
                .is_some());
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
            snapshot.loading = false;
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
            assert!(w.try_find(element_id("mr-row-1")).is_none());
            assert_eq!(
                w.find(element_id("dismissed-notice")).label(),
                Some("1 MR hidden")
            );
        })
        .expect("window alive");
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

    // ---- loading / empty states (fix 4) ----------------------------------

    #[gpui_kit::test]
    fn loading_snapshot_renders_the_loading_state(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        // The pre-first-poll state: `RadarSnapshot::empty()` starts loading.
        let config = config_with("loading", |_| {});
        let accounts = accounts_store("loading");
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
        let window = open_host(cx, &model, &config, &accounts);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("mrs-loading")).label(),
                Some("Loading merge requests...")
            );
            // Loading wins over the section list and the empty state.
            assert!(window.try_find(element_id("mrs-list")).is_none());
            assert!(window.try_find(element_id("mrs-empty")).is_none());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn empty_snapshot_renders_the_empty_state(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let config = config_with("empty", |_| {});
        let accounts = accounts_store("empty");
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
        let window = open_host(cx, &model, &config, &accounts);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find(element_id("mrs-empty")).label().is_some());
        })
        .expect("window alive");
    }

    // ---- notes panel (fix 1) ---------------------------------------------

    #[gpui_kit::test]
    fn notes_badge_shows_error_when_the_fetch_cannot_start(cx: &mut TestAppContext) {
        // Offline fixture (no token) — toggle_notes surfaces its error state.
        let (handle, _model, _config, _accounts) = host_window(cx, "notes-error");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(element_id("mr-notes-101"), cx);
            window.render_frame(cx);
            assert!(window.try_find(element_id("mr-notes-panel")).is_some());
            assert_eq!(
                window.find(element_id("mr-notes-status")).label(),
                Some("Error loading comments")
            );
            // Toggle closed again.
            window.click(element_id("mr-notes-101"), cx);
            window.render_frame(cx);
            assert!(window.try_find(element_id("mr-notes-panel")).is_none());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn notes_badge_renders_comments_with_system_notes_filtered(cx: &mut TestAppContext) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let server = rt.block_on(async {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/api/v4/projects/1/merge_requests/101/notes"))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
                    {"id": 3, "system": false, "body": "first `code` line",
                     "author": {"id": 4, "username": "alicia", "name": "Alicia", "avatar_url": ""},
                     "created_at": "2026-12-14T09:00:00Z"},
                    {"id": 2, "system": true, "body": "changed the branch",
                     "author": {"id": 9, "username": "grace", "name": "Grace", "avatar_url": ""},
                     "created_at": "2026-12-14T08:00:00Z"},
                    {"id": 1, "system": false, "body": "no name here",
                     "author": {"id": 5, "username": "anon", "name": "", "avatar_url": ""},
                     "created_at": "2026-12-14T07:00:00Z"}
                ])))
                .mount(&server)
                .await;
            server
        });
        let (accounts, _token) = wiremock_accounts("notes-ok", &server);
        let config = config_with("notes-ok", |config| {
            config.show_unassigned_mrs = true;
            config.show_commented_mrs = true;
        });
        cx.update(gpui_kit::init);
        let handle = gitlabradar_core::polling::spawn(data_dir("notes-ok-engine"));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let snapshot = owned_by(&canned_snapshot(), "wiremock-notes-ok");
            model.apply_snapshots(Arc::clone(&snapshot), canned_untag(&snapshot), cx);
        });
        let window = open_host(cx, &model, &config, &accounts);
        // The fetch results cross back from the dedicated tokio runtime (real
        // I/O) — allow parking so the test scheduler tolerates the
        // foreign-thread wake instead of flagging it as non-determinism.
        cx.executor().allow_parking();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(element_id("mr-notes-101"), cx);
        })
        .expect("window alive");
        wait_until(cx, &model, |model| {
            matches!(
                model.notes_panel(),
                Some(panel) if matches!(panel.status, NotesStatus::Loaded(_))
            )
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("mr-notes-panel")).is_some());
            // Header counts human comments only.
            assert_eq!(
                window.find(element_id("mr-notes-header")).label(),
                Some("2 comments")
            );
            // Note bodies render with the author names (fallback included).
            assert!(window.try_find(element_id("mr-note-0")).is_some());
            assert!(window.try_find(element_id("mr-note-1")).is_some());
            assert!(window.try_find(element_id("mr-note-2")).is_none());
            assert_eq!(
                window.find(element_id("mr-note-1")).label(),
                Some("Unknown: no name here")
            );
        })
        .expect("window alive");
        cx.update_window(window.into(), |_, window, cx| {
            // Close via the panel's close button (TSX notesPanelClose).
            window.click(element_id("mr-notes-close"), cx);
            window.render_frame(cx);
            assert!(window.try_find(element_id("mr-notes-panel")).is_none());
        })
        .expect("window alive");
    }

    // ---- member picker (fix 2) + done flash (fix 3) ----------------------

    #[gpui_kit::test]
    fn assign_button_opens_picker_shows_error_offline(cx: &mut TestAppContext) {
        let (handle, model, _config, _accounts) = host_window(cx, "picker-error");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // "+ Assign" only on Unassigned-role rows without assignees…
            assert_eq!(
                window.find(element_id("mr-assign-me-105")).label(),
                Some("+ Assign")
            );
            assert!(window.try_find(element_id("mr-assign-me-103")).is_none());
            assert!(window.try_find(element_id("mr-assign-me-104")).is_none());
            // …"+ Reviewer" wherever the reviewer list is empty.
            assert_eq!(
                window.find(element_id("mr-reviewer-me-103")).label(),
                Some("+ Reviewer")
            );
            assert!(window.try_find(element_id("mr-reviewer-me-101")).is_none());
            window.click(element_id("mr-assign-me-105"), cx);
            window.render_frame(cx);
            assert!(window.try_find(element_id("mr-picker")).is_some());
            // No usable account/token → the fetch-error state.
            assert_eq!(
                window.find(element_id("mr-picker-status")).label(),
                Some("Error loading members")
            );
        })
        .expect("window alive");
        // The fetch-error state auto-closes after the 2s timer (TSX
        // setTimeout), exactly like the empty and itemError states. The
        // test executor's timers are virtual — advance the clock to fire.
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(2));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("mr-picker")).is_none());
        })
        .expect("window alive");
        assert!(model.update(cx, |model, _| model.member_picker().is_none()));
    }

    #[gpui_kit::test]
    fn assign_me_flow_picks_me_flashes_done_and_refreshes(cx: &mut TestAppContext) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let server = gitlab_mock(&rt);
        put_mock(&rt, &server, false, 200);
        let (accounts, _token) = wiremock_accounts("assign-ok", &server);
        let config = config_with("assign-ok", |config| {
            config.show_unassigned_mrs = true;
            config.show_commented_mrs = true;
        });
        cx.update(gpui_kit::init);
        let handle = gitlabradar_core::polling::spawn(data_dir("assign-ok-engine"));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let snapshot = owned_by(&canned_snapshot(), "wiremock-assign-ok");
            model.apply_snapshots(Arc::clone(&snapshot), canned_untag(&snapshot), cx);
        });
        let window = open_host(cx, &model, &config, &accounts);
        // The fetch results cross back from the dedicated tokio runtime (real
        // I/O) — allow parking so the test scheduler tolerates the
        // foreign-thread wake instead of flagging it as non-determinism.
        cx.executor().allow_parking();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(element_id("mr-assign-me-105"), cx);
        })
        .expect("window alive");
        wait_until(cx, &model, |model| {
            matches!(
                model.member_picker(),
                Some(picker) if matches!(picker.status, PickerStatus::Loaded(_))
            )
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            // Dropdown loaded: Me first, then the searchable members.
            assert!(window.try_find(element_id("mr-picker-me")).is_some());
            assert!(window.try_find(element_id("mr-picker-member-7")).is_some());
            assert!(window.try_find(element_id("mr-picker-member-8")).is_some());
            // Pick "Me" → write succeeds → dropdown closes, button flashes.
            window.click(element_id("mr-picker-me"), cx);
        })
        .expect("window alive");
        wait_until(cx, &model, |model| model.member_picker().is_none());
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("mr-picker")).is_none());
            // Done flash: aria "Done", visible "✓ Done" (DoneContent).
            assert_eq!(
                window.find(element_id("mr-assign-me-105")).label(),
                Some("Done")
            );
        })
        .expect("window alive");
        let (assigns, reviews, refreshes) = model.update(cx, |model, _| {
            (
                model.assign_me_requests(),
                model.add_reviewer_requests(),
                model.refresh_requests(),
            )
        });
        assert_eq!(assigns, 1);
        assert_eq!(reviews, 0);
        assert!(refreshes >= 1, "successful write triggers the refresh");
        // A new snapshot clears the flash (TSX data-change effect).
        republish(&model, cx, "wiremock-assign-ok");
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("mr-assign-me-105")).label(),
                Some("+ Assign")
            );
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn done_marker_is_absent_before_any_write(cx: &mut TestAppContext) {
        let (handle, model, _config, _accounts) = host_window(cx, "done-none");
        assert!(!model.update(cx, |model, _| model.is_done(105, MemberAction::Assign)));
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("mr-assign-me-105")).label(),
                Some("+ Assign")
            );
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn add_reviewer_flow_picks_a_member_symmetrically(cx: &mut TestAppContext) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let server = gitlab_mock(&rt);
        put_mock(&rt, &server, false, 200);
        let (accounts, _token) = wiremock_accounts("review-ok", &server);
        let config = config_with("review-ok", |config| {
            config.show_unassigned_mrs = true;
            config.show_commented_mrs = true;
        });
        cx.update(gpui_kit::init);
        let handle = gitlabradar_core::polling::spawn(data_dir("review-ok-engine"));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let snapshot = owned_by(&canned_snapshot(), "wiremock-review-ok");
            model.apply_snapshots(Arc::clone(&snapshot), canned_untag(&snapshot), cx);
        });
        let window = open_host(cx, &model, &config, &accounts);
        // The fetch results cross back from the dedicated tokio runtime (real
        // I/O) — allow parking so the test scheduler tolerates the
        // foreign-thread wake instead of flagging it as non-determinism.
        cx.executor().allow_parking();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            // The AddReviewer arm: open from the assignee MR, pick a real
            // member (not Me) — same success path.
            window.click(element_id("mr-reviewer-me-103"), cx);
        })
        .expect("window alive");
        wait_until(cx, &model, |model| {
            matches!(
                model.member_picker(),
                Some(picker) if matches!(picker.status, PickerStatus::Loaded(_))
            )
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("mr-picker-me")).is_some());
            window.click(element_id("mr-picker-member-7"), cx);
        })
        .expect("window alive");
        wait_until(cx, &model, |model| model.member_picker().is_none());
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("mr-picker")).is_none());
            assert_eq!(
                window.find(element_id("mr-reviewer-me-103")).label(),
                Some("Done")
            );
        })
        .expect("window alive");
        let (assigns, reviews) = model.update(cx, |model, _| {
            (model.assign_me_requests(), model.add_reviewer_requests())
        });
        assert_eq!(assigns, 0);
        assert_eq!(reviews, 1);
    }

    #[gpui_kit::test]
    fn failed_member_write_shows_the_picker_error_state(cx: &mut TestAppContext) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        // Members load, the PUT is not mocked → 404/405 → itemError.
        let server = gitlab_mock(&rt);
        let (accounts, _token) = wiremock_accounts("write-fail", &server);
        let config = config_with("write-fail", |config| {
            config.show_unassigned_mrs = true;
            config.show_commented_mrs = true;
        });
        cx.update(gpui_kit::init);
        let handle = gitlabradar_core::polling::spawn(data_dir("write-fail-engine"));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let snapshot = owned_by(&canned_snapshot(), "wiremock-write-fail");
            model.apply_snapshots(Arc::clone(&snapshot), canned_untag(&snapshot), cx);
        });
        let window = open_host(cx, &model, &config, &accounts);
        // The fetch results cross back from the dedicated tokio runtime (real
        // I/O) — allow parking so the test scheduler tolerates the
        // foreign-thread wake instead of flagging it as non-determinism.
        cx.executor().allow_parking();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(element_id("mr-assign-me-105"), cx);
        })
        .expect("window alive");
        wait_until(cx, &model, |model| {
            matches!(
                model.member_picker(),
                Some(picker) if matches!(picker.status, PickerStatus::Loaded(_))
            )
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(element_id("mr-picker-me"), cx);
        })
        .expect("window alive");
        wait_until(cx, &model, |model| {
            matches!(
                model.member_picker(),
                Some(picker) if matches!(picker.status, PickerStatus::ItemError)
            )
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            // The write failed: the dropdown stays open with its error state.
            assert!(window.try_find(element_id("mr-picker")).is_some());
            assert_eq!(
                window.find(element_id("mr-picker-status")).label(),
                Some("Error")
            );
        })
        .expect("window alive");
        // No refresh dispatched on failure (TS refreshes only on success).
        let (assigns, refreshes) = model.update(cx, |model, _| {
            (model.assign_me_requests(), model.refresh_requests())
        });
        assert_eq!(assigns, 1);
        assert_eq!(refreshes, 0);
    }

    #[gpui_kit::test]
    fn search_filters_members_and_escape_closes(cx: &mut TestAppContext) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let server = gitlab_mock(&rt);
        let (accounts, _token) = wiremock_accounts("search", &server);
        let config = config_with("search", |config| {
            config.show_unassigned_mrs = true;
            config.show_commented_mrs = true;
        });
        cx.update(gpui_kit::init);
        let handle = gitlabradar_core::polling::spawn(data_dir("search-engine"));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let snapshot = owned_by(&canned_snapshot(), "wiremock-search");
            model.apply_snapshots(Arc::clone(&snapshot), canned_untag(&snapshot), cx);
        });
        let window = open_host(cx, &model, &config, &accounts);
        // The fetch results cross back from the dedicated tokio runtime (real
        // I/O) — allow parking so the test scheduler tolerates the
        // foreign-thread wake instead of flagging it as non-determinism.
        cx.executor().allow_parking();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(element_id("mr-assign-me-105"), cx);
        })
        .expect("window alive");
        wait_until(cx, &model, |model| {
            matches!(
                model.member_picker(),
                Some(picker) if matches!(picker.status, PickerStatus::Loaded(_))
            )
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            // The search field is focused on open (TSX autoFocus); typing
            // "bo" hides Me and Alice ("Alice Member" contains a lone "b"),
            // keeps Bob.
            window.press("b", cx);
            window.press("o", cx);
        })
        .expect("window alive");
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("mr-picker-search")).label(),
                Some("bo")
            );
            assert!(window.try_find(element_id("mr-picker-me")).is_none());
            assert!(window.try_find(element_id("mr-picker-member-7")).is_none());
            assert!(window.try_find(element_id("mr-picker-member-8")).is_some());
            // Escape closes the picker instead of hiding the popup.
            window.press("escape", cx);
        })
        .expect("window alive");
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("mr-picker")).is_none());
        })
        .expect("window alive");
        assert!(model.update(cx, |model, _| model.member_picker().is_none()));
    }
}
