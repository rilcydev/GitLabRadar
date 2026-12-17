//! Merge Requests tab (the app's primary content).
//!
//! Port of `src/renderer/features/merge-requests/`:
//! `MergeRequestsTab.tsx` (section order, visibility, collapse-when-empty,
//! dismiss/restore, floating comments panel and member picker),
//! `MergeRequestRow.tsx` (row anatomy and states) and `ApprovalBadge.tsx`
//! (approvals pill).
//!
//! Data flow: rows render from [`RadarModel`]'s published snapshot filtered
//! by the config `dismissedMRs` list; every interaction dispatches back
//! through the model — dismiss/restore update the config list and recompute
//! the tray status, the notes badge toggles a floating comments panel, and
//! the action buttons open a floating member picker that performs the
//! assign/reviewer write (`assign_me`/`add_reviewer` on the model).

use std::sync::Arc;

use crate::state::{MemberAction, MemberPicker, NotesPanel, NotesStatus, PickerStatus, RadarModel};
use gitlabradar_core::models::{MergeRequest, MergeRequestAuthor, MrNote, PipelineUser, UserRole};
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gpui_kit::component::{input::Input, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    anchored, deferred, div, point, px, relative, white, Anchor, AnchoredPositionMode, AnyElement,
    App, Background, Entity, FontWeight, HighlightStyle, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, TestSupportExt as _,
};

use super::fmt;
use super::tabs::{self, Section};
use crate::windows::theme_exact as tx;

// Original SVGs from the TSX components / index.html, passed to [`tx::icon`].
const NOTES_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M20 2H4c-1.1 0-2 .9-2 2v18l4-4h14c1.1 0 2-.9 2-2V4c0-1.1-.9-2-2-2zm0 14H6l-2 2V4h16v12z"/></svg>"#;
const CHECK_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M9 16.17L4.83 12l-1.42 1.41L9 19 21 7l-1.41-1.41z"/></svg>"#;
const ASSIGN_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M15 12c2.21 0 4-1.79 4-4s-1.79-4-4-4-4 1.79-4 4 1.79 4 4 4zm-9-2V7H4v3H1v2h3v3h2v-3h3v-2H6zm9 4c-2.67 0-8 1.34-8 4v2h16v-2c0-2.66-5.33-4-8-4z"/></svg>"#;
const REVIEWER_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 4.5C7 4.5 2.73 7.61 1 12c1.73 4.39 6 7.5 11 7.5s9.27-3.11 11-7.5c-1.73-4.39-6-7.5-11-7.5zM12 17c-2.76 0-5-2.24-5-5s2.24-5 5-5 5 2.24 5 5-2.24 5-5 5zm0-8c-1.66 0-3 1.34-3 3s1.34 3 3 3 3-1.34 3-3-1.34-3-3-3z"/></svg>"#;
const ME_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 12c2.21 0 4-1.79 4-4s-1.79-4-4-4-4 1.79-4 4 1.79 4 4 4zm0 2c-2.67 0-8 1.34-8 4v2h16v-2c0-2.66-5.33-4-8-4z"/></svg>"#;

/// One `renderSection` call of TSX `MergeRequestsTab` (`SECTIONS`): the tab
/// renders these in order, skipping sections whose role has no visible MR
/// (`.filter((section) => section.items.length > 0)`).
struct MrSection {
    title: &'static str,
    role: UserRole,
    key: &'static str,
    /// `iconBackground` gradient (TSX `--gradient-*`).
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

/// The MR tab body: loading/empty states, dismissed notice, then one
/// collapsed-when-empty section per TSX order. All interactions dispatch
/// through the model so the shell re-renders and the tray follows.
pub fn render_tab(
    model: &Entity<RadarModel>,
    config: Arc<ConfigStore>,
    accounts: Arc<AccountsStore>,
    cx: &App,
) -> AnyElement {
    let theme = Theme::global(cx);
    let snapshot = model.read(cx).snapshot();
    // TSX: the whole tab shows the loading state until the first poll
    // settles (`data.isLoading` → `RadarSnapshot.loading`).
    if snapshot.loading {
        return tabs::loading_state("mrs-loading", "Loading merge requests...", theme);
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
        let has_accounts = accounts.has_accounts();
        let message = if has_accounts {
            "No open merge requests found for your account"
        } else {
            "Add your GitLab account to track your merge requests in real-time"
        };
        let action = if has_accounts {
            None
        } else {
            Some(("add-account-btn", "Configure GitLab"))
        };
        return tabs::empty_state(
            "mrs-empty",
            "No Merge Requests",
            message,
            tabs::EmptyIcon::MergeRequests,
            action,
            theme,
        );
    }

    let mut root = div()
        .id("mrs-list")
        .test_support()
        .flex()
        .flex_col()
        .w_full();

    if dismissed_count > 0 {
        let restore_config = Arc::clone(&config);
        let restore_model = model.clone();
        root = root.child(tabs::dismissed_notice(
            "dismissed-notice",
            "restore-mrs-btn",
            format!(
                "{dismissed_count} MR{} hidden",
                if dismissed_count > 1 { "s" } else { "" }
            ),
            theme,
            move |cx| {
                restore_model.update(cx, |model, cx| model.restore_mrs(&restore_config, cx));
            },
        ));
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
        if let Some(section_el) = block.render(theme) {
            root = root.child(section_el);
        }
    }

    root.into_any_element()
}

/// One MR row — `MergeRequestRow.tsx`: age accent bar, author header
/// (avatar, name/@username, notes badge, age badge, dismiss), title with
/// draft prefix, subtitle (project !iid, conflicts, approvals), branches,
/// people stacks and action buttons. The notes panel / member picker are
/// floating deferred layers anchored to their trigger, not inline blocks.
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

    let state = model.read(cx);
    let notes_panel = state
        .notes_panel()
        .filter(|panel| panel.project_id == mr.project_id && panel.mr_iid == mr.iid);

    let accent = age.and_then(|age| age_bar_color(age.item_class));
    let card = tabs::row_card(SharedString::from(format!("mr-row-{id}")), accent, theme)
        .cursor_pointer()
        .on_click({
            let model = model.clone();
            let url = mr.web_url.clone();
            move |_, _, cx| {
                // TSX: the row click opens the MR and the document click
                // handler closes any open dropdown/notes panel.
                model.update(cx, |model, cx| {
                    model.close_notes(cx);
                    model.close_member_picker(cx);
                });
                if !url.is_empty() {
                    cx.open_url(&url);
                }
            }
        });

    let mut content = div().flex().flex_col().flex_1().min_w_0().w_full();
    content = content.child(row_header(mr, config, accounts, model, theme, notes_panel));
    content = content.child(title_row(mr, theme));
    content = content.child(subtitle_row(mr, theme));
    content = content.child(branch_row(mr, theme));
    if let Some(people) = people_row(mr, theme) {
        content = content.child(people);
    }
    if let Some(actions) = action_row(mr, accounts, model, cx, theme) {
        content = content.child(actions);
    }

    card.child(content).into_any_element()
}

/// Header: author avatar + name/@username, then right-aligned notes badge,
/// age badge and the dismiss button (TSX `.item-header`/`.headerRight`).
fn row_header(
    mr: &MergeRequest,
    config: &Arc<ConfigStore>,
    accounts: &Arc<AccountsStore>,
    model: &Entity<RadarModel>,
    theme: &Theme,
    notes_panel: Option<&NotesPanel>,
) -> AnyElement {
    let pal = tx::palette(theme);
    let name = if mr.author.name.is_empty() {
        "Unknown".to_string()
    } else {
        mr.author.name.clone()
    };
    let mut header = div().flex().items_center().gap_2p5().mb(px(8.0));
    header = header.child(tx::avatar(
        &mr.author.name,
        &mr.author.avatar_url,
        tx::AvatarKind::Author,
        theme,
    ));
    header = header.child(
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.secondary)
                    .truncate()
                    .child(name),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(pal.tertiary)
                    .child(format!("@{}", mr.author.username)),
            ),
    );
    let mut right = div().ml_auto().flex().items_center().gap_1p5();
    if mr.user_notes_count > 0 {
        right = right.child(notes_badge(mr, model, accounts, theme, notes_panel));
    }
    right = right.children(time_badge(mr, theme));
    let id = mr.id;
    right = right.child(
        tabs::dismiss_button(format!("mr-dismiss-{id}").into(), "Hide this MR", theme, {
            let config = Arc::clone(config);
            let model = model.clone();
            move |cx| model.update(cx, |model, cx| model.dismiss_mr(id, &config, cx))
        })
        .opacity(0.5),
    );
    header.child(right).into_any_element()
}

/// TSX `.notes-badge` (`index.html:2825-2827`): purple pill, amber when you
/// are mentioned; clicking toggles the floating comments panel for this MR.
fn notes_badge(
    mr: &MergeRequest,
    model: &Entity<RadarModel>,
    accounts: &Arc<AccountsStore>,
    theme: &Theme,
    notes_panel: Option<&NotesPanel>,
) -> AnyElement {
    let mentioned = mr.user_mentioned_in_notes;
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
    let open = notes_panel.is_some();
    let mut badge = div()
        .id(SharedString::from(format!("mr-notes-{}", mr.id)))
        .test_support()
        .role(Role::Button)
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
        .child(tx::icon(NOTES_SVG, 11.0, fg))
        .child(format!(
            "{}{}",
            mr.user_notes_count,
            if mentioned { " @" } else { "" }
        ))
        // Toggle on mouse-down: the panel's `on_mouse_down_out` closes on
        // mouse-down too, so by click time the model state may already be
        // closed; using the captured `open` flag keeps a click on an open
        // badge closed instead of reopening it.
        .on_mouse_down(MouseButton::Left, {
            let mr = mr.clone();
            let model = model.clone();
            let accounts = Arc::clone(accounts);
            move |_, _, cx| {
                cx.stop_propagation();
                if open {
                    model.update(cx, |model, cx| model.close_notes(cx));
                } else {
                    model.update(cx, |model, cx| model.toggle_notes(&mr, &accounts, cx));
                }
            }
        })
        // Still stop the click from reaching the row's open-url handler.
        .on_click(|_, _, cx| cx.stop_propagation());
    if let Some(panel) = notes_panel {
        // Right-align the panel to the badge's right edge (TSX `right =
        // window.innerWidth - rect.right`), zero-size anchor at the
        // badge's top-right corner so `anchored` keeps it floating.
        badge = badge.child(
            div().absolute().top_0().right_0().size(px(0.0)).child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .position_mode(AnchoredPositionMode::Local)
                        .position(point(px(0.0), px(26.0)))
                        .snap_to_window_with_margin(px(8.0))
                        .child(notes_panel_ui(panel, model, theme)),
                )
                .with_priority(1),
            ),
        );
    }
    badge.into_any_element()
}

/// TSX `MemberDropdown` (`index.html:2568-2663`): the floating member
/// picker, anchored under the action button via `deferred(anchored(...))`.
fn member_picker_ui(
    picker: &MemberPicker,
    accounts: &Arc<AccountsStore>,
    model: &Entity<RadarModel>,
    cx: &App,
    theme: &Theme,
) -> AnyElement {
    let pal = tx::palette(theme);
    let mut dropdown = div()
        .id("mr-picker")
        .test_support()
        .occlude()
        .flex()
        .flex_col()
        .min_w(px(240.0))
        .max_h(px(220.0))
        .overflow_y_scroll()
        .p(px(4.0))
        .rounded(px(tx::RADIUS_MD))
        .bg(pal.base.blend(pal.elevated))
        .font_weight(FontWeight::NORMAL)
        .border_1()
        .border_color(pal.border)
        .shadow(vec![tx::shadow(8.0, 32.0, pal.shadow_lg)])
        // Clicks inside the popup never reach the row/action button.
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_mouse_down_out({
            let model = model.clone();
            move |_, _, cx| {
                model.update(cx, RadarModel::close_member_picker);
            }
        });
    dropdown = dropdown.child(match &picker.status {
        PickerStatus::Loading => status_line("mr-picker-status", "Loading members...", theme),
        PickerStatus::Empty => status_line("mr-picker-status", "No members found", theme),
        PickerStatus::Error => status_line("mr-picker-status", "Error loading members", theme),
        PickerStatus::Updating => status_line("mr-picker-status", "Updating...", theme),
        PickerStatus::ItemError => status_line("mr-picker-status", "Error", theme),
        PickerStatus::Loaded(members) => {
            // TSX: the query filters name/username case-insensitively; the
            // "Me" row comes first and hides while searching.
            let value = picker.search.read(cx).value();
            let query = value.trim().to_lowercase();
            let mut col = div().flex().flex_col().flex_shrink_0().w_full();
            col = col.child(
                div()
                    .id("mr-picker-search")
                    .test_support()
                    .aria_label(if value.is_empty() {
                        "Search members...".into()
                    } else {
                        value
                    })
                    .w_full()
                    .h(px(28.0))
                    .flex_shrink_0()
                    .mb(px(4.0))
                    .on_key_down({
                        let model = model.clone();
                        move |event: &KeyDownEvent, _, cx| {
                            if event.keystroke.key == "escape" {
                                cx.stop_propagation();
                                model.update(cx, RadarModel::close_member_picker);
                            }
                        }
                    })
                    .child(
                        Input::new(&picker.search)
                            .size_full()
                            .rounded(px(tx::RADIUS_SM))
                            .bg(pal.input)
                            .border_color(pal.border)
                            .px(px(10.0))
                            .py(px(0.0))
                            .font_family("Arial")
                            .text_size(px(12.0))
                            .line_height(px(14.0))
                            .text_color(pal.primary),
                    ),
            );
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

/// TSX "Me" first row (`index.html:2589-2596`): person glyph, "Me",
/// "Assign to myself" — selects the current user.
fn me_item(accounts: &Arc<AccountsStore>, model: &Entity<RadarModel>, theme: &Theme) -> AnyElement {
    let pal = tx::palette(theme);
    div()
        .id("mr-picker-me")
        .test_support()
        .role(Role::Button)
        .aria_label("Me - Assign to myself")
        .flex()
        .items_center()
        .gap(px(8.0))
        .w_full()
        .px(px(10.0))
        .py(px(8.0))
        .mb(px(2.0))
        .pb(px(10.0))
        .rounded(px(tx::RADIUS_SM))
        .border_b_1()
        .border_color(pal.border)
        .cursor_pointer()
        .font_family("Arial")
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tx::TOKEN_ACCENT_PURPLE)
        .hover(move |style| style.bg(pal.card_hover))
        .child(tx::icon(ME_SVG, 22.0, tx::TOKEN_ACCENT_PURPLE))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(11.0))
                        .line_height(px(13.0))
                        .truncate()
                        .child("Me"),
                )
                .child(
                    div()
                        .text_size(px(9.0))
                        .line_height(px(10.0))
                        .text_color(pal.tertiary)
                        .child("Assign to myself"),
                ),
        )
        .on_click({
            let accounts = Arc::clone(accounts);
            let model = model.clone();
            move |_, _, cx| {
                // TSX: stopPropagation so the row does not open.
                cx.stop_propagation();
                model.update(cx, |model, cx| model.select_member(None, &accounts, cx));
            }
        })
        .into_any_element()
}

/// TSX member row: 22px avatar, name, `@username` — clicking picks that
/// member.
fn member_item(
    member: &PipelineUser,
    accounts: &Arc<AccountsStore>,
    model: &Entity<RadarModel>,
    theme: &Theme,
) -> AnyElement {
    let pal = tx::palette(theme);
    div()
        .id(SharedString::from(format!(
            "mr-picker-member-{}",
            member.id
        )))
        .test_support()
        .role(Role::Button)
        .aria_label(format!("{} @{}", member.name, member.username))
        .flex()
        .items_center()
        .gap(px(8.0))
        .w_full()
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(tx::RADIUS_SM))
        .cursor_pointer()
        .font_family("Arial")
        .text_color(pal.primary)
        .hover(move |style| style.bg(pal.card_hover))
        .child(tx::avatar(
            if member.name.is_empty() {
                "?"
            } else {
                member.name.as_str()
            },
            &member.avatar_url,
            tx::AvatarKind::Member,
            theme,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(11.0))
                        .line_height(px(13.0))
                        .truncate()
                        .child(member.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(9.0))
                        .line_height(px(10.0))
                        .text_color(pal.tertiary)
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

/// TSX `NotesPanel` (`index.html:2665-2743`): floating comments popup
/// anchored under the notes badge, states, top-10 slice, header count and
/// close button all TS-faithful.
fn notes_panel_ui(panel: &NotesPanel, model: &Entity<RadarModel>, theme: &Theme) -> AnyElement {
    let pal = tx::palette(theme);
    let mut panel_el = div()
        .id("mr-notes-panel")
        .test_support()
        .occlude()
        .flex()
        .flex_col()
        .min_w(px(300.0))
        .max_w(px(360.0))
        .max_h(px(280.0))
        .overflow_y_scroll()
        .p(px(8.0))
        .rounded(px(tx::RADIUS_MD))
        // Precompose the material so text under the panel cannot bleed through.
        .bg(pal.base.blend(pal.elevated))
        // Electron portals the notes to document.body, outside the app's system font.
        .font_family("Times New Roman")
        .font_weight(FontWeight::NORMAL)
        .border_1()
        .border_color(pal.border)
        .shadow(vec![tx::shadow(8.0, 32.0, pal.shadow_lg)])
        // Clicks inside the panel never reach the badge/row.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_mouse_down_out({
            let model = model.clone();
            move |_, _, cx| {
                model.update(cx, RadarModel::close_notes);
            }
        });
    panel_el = panel_el.child(match &panel.status {
        NotesStatus::Loading => status_line("mr-notes-status", "Loading comments...", theme),
        NotesStatus::Empty => status_line("mr-notes-status", "No comments", theme),
        NotesStatus::Error => status_line("mr-notes-status", "Error loading comments", theme),
        NotesStatus::Loaded(notes) => {
            let mut col = div().flex().flex_col().flex_shrink_0().w_full();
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
                    .border_color(pal.border)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.secondary)
                    .child(tx::icon(NOTES_SVG, 13.0, tx::TOKEN_ACCENT_PURPLE))
                    .child(format!(
                        "{} COMMENT{}",
                        notes.len(),
                        if notes.len() > 1 { "S" } else { "" }
                    ))
                    .child(
                        div()
                            .id("mr-notes-close")
                            .test_support()
                            .role(Role::Button)
                            .aria_label("Close")
                            .group("mr-notes-close-hover")
                            .ml_auto()
                            .size(px(20.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(|style| style.bg(tx::TOKEN_ACCENT_RED.opacity(0.15)))
                            .child(
                                tx::icon(tx::CLOSE, 12.0, pal.tertiary)
                                    .w(px(8.0))
                                    .group_hover("mr-notes-close-hover", |style| {
                                        style.text_color(tx::TOKEN_ACCENT_RED)
                                    }),
                            )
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
            let shown = notes.len().min(10);
            for (index, note) in notes.iter().take(10).enumerate() {
                col = col.child(note_item(index, index + 1 == shown, note, theme));
            }
            col.into_any_element()
        }
    });
    panel_el.into_any_element()
}

/// One rendered comment (TSX `.noteItem`): author avatar/name/time, then
/// the body (backtick spans → code chips, newlines → separate lines).
fn note_item(index: usize, last: bool, note: &MrNote, theme: &Theme) -> AnyElement {
    let pal = tx::palette(theme);
    let time = note
        .created_at
        .parse::<jiff::Timestamp>()
        .ok()
        .map(fmt::age);
    let mut item = div()
        .id(SharedString::from(format!("mr-note-{index}")))
        .test_support()
        .aria_label(format!("{}: {}", note.author.name, note.body))
        .flex()
        .flex_col()
        .w_full()
        .p(px(8.0))
        .rounded(px(tx::RADIUS_SM))
        .bg(pal.card)
        .border_1()
        .border_color(pal.border)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .mb(px(6.0))
                .child(tx::avatar(
                    &note.author.name,
                    &note.author.avatar_url,
                    tx::AvatarKind::Note,
                    theme,
                ))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.primary)
                        .child(note.author.name.clone()),
                )
                .children(time.map(|age| {
                    div()
                        .ml_auto()
                        .text_size(px(9.0))
                        .text_color(pal.tertiary)
                        .child(age)
                })),
        )
        .child(note_body(&note.body, theme));
    if !last {
        item = item.mb(px(4.0));
    }
    item.into_any_element()
}

/// Only paired, non-empty backtick spans become code. Ranges are UTF-8
/// offsets into the displayed text, after removing matched delimiters.
fn note_text(mut body: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let mut text = String::with_capacity(body.len());
    let mut code = Vec::new();
    while let Some((before, rest)) = body.split_once('`') {
        text.push_str(before);
        if let Some((span, after)) = rest.split_once('`').filter(|(s, _)| !s.is_empty()) {
            let start = text.len();
            text.push_str(span);
            code.push(start..text.len());
            body = after;
        } else {
            text.push('`');
            body = rest;
        }
    }
    text.push_str(body);
    (text, code)
}

fn note_body(body: &str, theme: &Theme) -> AnyElement {
    let pal = tx::palette(theme);
    let (text, code) = note_text(body);
    let highlights = code.iter().map(|range| {
        (
            range.clone(),
            HighlightStyle {
                background_color: Some(pal.base),
                ..Default::default()
            },
        )
    });
    let styled = StyledText::new(text)
        .with_highlights(highlights)
        .with_font_family_overrides(
            code.into_iter()
                .map(|r| (r, theme.mono_font_family.clone())),
        );
    div()
        .w_full()
        .line_height(relative(1.5))
        .line_clamp(4)
        .overflow_hidden()
        .text_size(px(12.0))
        .text_color(pal.secondary)
        .child(styled)
        .into_any_element()
}

/// Centered status line shared by the panel and the picker (TSX
/// `.notesPanelLoading` / `.mrDropdownLoading`).
fn status_line(id: &'static str, text: &'static str, theme: &Theme) -> AnyElement {
    let pal = tx::palette(theme);
    div()
        .id(id)
        .test_support()
        .aria_label(text)
        .flex()
        .items_center()
        .justify_center()
        .w_full()
        .p(px(16.0))
        .text_size(px(11.0))
        .text_color(pal.tertiary)
        .child(text)
        .into_any_element()
}

/// TSX `.item-time-badge` with the `getAgeInfo` color tier.
fn time_badge(mr: &MergeRequest, theme: &Theme) -> Option<AnyElement> {
    let age = created_at(mr)?;
    let info = fmt::age_class(age);
    let (bg, border, fg) = age_badge_colors(info.badge_class, theme);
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
fn title_row(mr: &MergeRequest, theme: &Theme) -> AnyElement {
    let pal = tx::palette(theme);
    div()
        .flex()
        .items_center()
        .gap_1()
        .mb(px(6.0))
        .min_w_0()
        .overflow_hidden()
        .children(mr.draft.then(|| {
            div()
                .id(SharedString::from(format!("mr-draft-{}", mr.id)))
                .test_support()
                .aria_label("Draft")
                .flex_shrink_0()
                .h(px(19.0))
                .flex()
                .items_center()
                .px(px(8.0))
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
                .min_w_0()
                .truncate()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.primary)
                .child(mr.title.clone()),
        )
        .into_any_element()
}

/// TSX subtitle: `project_path` + `!iid` code chip, conflicts and approval
/// badges (`.item-subtitle`). Its bottom margin collapses with the branch
/// row's top margin in the original block layout (8px gap, not 12px).
fn subtitle_row(mr: &MergeRequest, theme: &Theme) -> AnyElement {
    let pal = tx::palette(theme);
    let project = if mr.project_path.is_empty() {
        mr.project_name.clone()
    } else {
        mr.project_path.clone()
    };
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .min_w_0()
        .overflow_hidden()
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(11.0))
                .text_color(pal.secondary)
                .child(project),
        )
        .child(
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(pal.base)
                .font_family(theme.mono_font_family.clone())
                .text_size(px(10.0))
                .text_color(pal.tertiary)
                .child(format!("!{}", mr.iid)),
        )
        .children(mr.has_conflicts.then(|| {
            div()
                .id(SharedString::from(format!("mr-conflicts-{}", mr.id)))
                .test_support()
                .aria_label("Conflicts")
                .flex_shrink_0()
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
/// approvers.
fn approval_badge(mr: &MergeRequest, theme: &Theme) -> Option<AnyElement> {
    let pal = tx::palette(theme);
    let approvers = &mr.approved_by;
    if approvers.is_empty() {
        return None;
    }
    let progress = if mr.approvals_required > 0 {
        format!("{} / {}", approvers.len(), mr.approvals_required)
    } else {
        format!("{}", approvers.len())
    };
    let mut avatars = div().flex().items_center();
    for (ix, approver) in approvers.iter().take(3).enumerate() {
        let avatar = tx::avatar(
            &approver.name,
            &approver.avatar_url,
            tx::AvatarKind::Stack,
            theme,
        );
        avatars = avatars.child(if ix > 0 { avatar.ml(px(-6.0)) } else { avatar });
    }
    if approvers.len() > 3 {
        avatars = avatars.child(overflow_chip(approvers.len() - 3, theme));
    }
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
            .flex_shrink_0()
            .bg(pal.card)
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tx::TOKEN_ACCENT_GREEN)
            .child(tx::icon(CHECK_SVG, 14.0, tx::TOKEN_ACCENT_GREEN))
            .child(avatars)
            .child(progress)
            .into_any_element(),
    )
}

/// TSX `.branchInfo`: source → target tags with the blue/green tint pair.
fn branch_row(mr: &MergeRequest, theme: &Theme) -> AnyElement {
    let pal = tx::palette(theme);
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
        .child(div().text_size(px(10.0)).text_color(pal.muted).child("→"))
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
        .flex_shrink_0()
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
            .into_any_element()
    });
    if assigned.is_none() && reviewers.is_none() {
        return None;
    }
    Some(
        div()
            .id(SharedString::from(format!("mr-people-{}", mr.id)))
            .test_support()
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
    let pal = tx::palette(theme);
    let mut avatars = div().flex().items_center();
    for (ix, person) in people.iter().take(3).enumerate() {
        let avatar = tx::avatar(
            &person.name,
            &person.avatar_url,
            tx::AvatarKind::Stack,
            theme,
        );
        avatars = avatars.child(if ix > 0 { avatar.ml(px(-6.0)) } else { avatar });
    }
    if people.len() > 3 {
        avatars = avatars.child(overflow_chip(people.len() - 3, theme));
    }
    Some(
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(9.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.muted)
                    .child(label.to_uppercase()),
            )
            .child(avatars)
            .into_any_element(),
    )
}

/// TSX `AvatarOverflow`: the "+N" chip reusing the mini placeholder look.
fn overflow_chip(count: usize, theme: &Theme) -> impl IntoElement {
    let pal = tx::palette(theme);
    div()
        .size(px(20.0))
        .ml(px(-6.0))
        .flex_shrink_0()
        .rounded_full()
        .border_2()
        .border_color(pal.card)
        .bg(tx::gradient_blue())
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(8.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(white())
        .child(format!("+{count}"))
}

/// TSX `.mr-actions`: "+ Assign" and "+ Reviewer" when their respective
/// lists are empty, each opening the floating member picker. A
/// just-completed action flashes the green "Done" state until the refresh
/// repopulates the lists (TSX `doneKinds`/`DoneContent`).
fn action_row(
    mr: &MergeRequest,
    accounts: &Arc<AccountsStore>,
    model: &Entity<RadarModel>,
    cx: &App,
    theme: &Theme,
) -> Option<AnyElement> {
    let assign = mr.assignees.is_empty();
    let review = mr.reviewers.is_empty();
    if !assign && !review {
        return None;
    }

    let state = model.read(cx);
    let picker = state
        .member_picker()
        .filter(|picker| picker.mr_id == mr.id && picker.account_id == mr.account_id);
    let button = |action| {
        let menu = picker
            .filter(|picker| picker.action == action)
            .map(|picker| member_picker_ui(picker, accounts, model, cx, theme));
        member_action_button(
            mr,
            action,
            state.is_done(mr.id, action),
            accounts,
            model,
            theme,
            menu,
        )
    };
    let mut actions = div().flex().items_center().gap(px(6.0)).mt(px(8.0));
    if assign {
        actions = actions.child(button(MemberAction::Assign));
    }
    if review {
        actions = actions.child(button(MemberAction::AddReviewer));
    }
    Some(actions.into_any_element())
}

/// TSX `.mr-action-btn` (+ `DONE_STYLE`/`DoneContent` while the action's
/// success is flashing): small dashed-border ghost button, purple on hover,
/// green "✓ Done" while done. Clicking opens the floating member picker.
fn member_action_button(
    mr: &MergeRequest,
    action: MemberAction,
    done: bool,
    accounts: &Arc<AccountsStore>,
    model: &Entity<RadarModel>,
    theme: &Theme,
    picker: Option<AnyElement>,
) -> AnyElement {
    let pal = tx::palette(theme);
    let (key, icon) = match action {
        MemberAction::Assign => ("assign", ASSIGN_SVG),
        MemberAction::AddReviewer => ("reviewer", REVIEWER_SVG),
    };
    let group = SharedString::from(format!("mr-{key}-me-{}", mr.id));
    let (border, fg) = if done {
        (tx::TOKEN_ACCENT_GREEN, tx::TOKEN_ACCENT_GREEN)
    } else {
        (pal.border, pal.secondary)
    };
    let display = if done {
        SharedString::from("Done")
    } else {
        SharedString::from(format!("+ {}", action.label()))
    };
    let icon_el = if done {
        div()
            .size(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .child(tx::icon(CHECK_SVG, 12.0, tx::TOKEN_ACCENT_GREEN))
            .into_any_element()
    } else {
        div()
            .relative()
            .size(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .child(tx::icon(icon, 12.0, pal.secondary))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(0.0)
                    .group_hover(group.clone(), |style| style.opacity(1.0))
                    .child(tx::icon(icon, 12.0, tx::TOKEN_ACCENT_PURPLE)),
            )
            .into_any_element()
    };

    let mut button = div()
        .id(group.clone())
        .test_support()
        .role(Role::Button)
        .aria_label(display.clone())
        .group(group)
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(4.0))
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .border_1()
        .when(!done, |el| el.border_dashed())
        .border_color(border)
        .font_family("Arial")
        .text_size(px(10.0))
        .line_height(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .hover(move |style| {
            if done {
                style.bg(tx::TOKEN_ACCENT_PURPLE.opacity(0.1))
            } else {
                style
                    .bg(tx::TOKEN_ACCENT_PURPLE.opacity(0.1))
                    .border_color(tx::TOKEN_ACCENT_PURPLE)
                    .text_color(tx::TOKEN_ACCENT_PURPLE)
            }
        })
        .child(icon_el)
        .child(display)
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
        });

    if let Some(picker) = picker {
        // Anchor to the button, not its centered flex line: filtering the
        // list must not move the search field. Absolute insets start inside
        // the 1px border; the TSX places the menu 4px below the outer edge.
        button = button.child(
            div().absolute().bottom_0().left_0().size(px(0.0)).child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .position_mode(AnchoredPositionMode::Local)
                        .position(point(px(-1.0), px(5.0)))
                        .snap_to_window_with_margin(px(8.0))
                        .child(picker),
                )
                .with_priority(2),
            ),
        );
    }
    button.into_any_element()
}

/// The MR's creation instant, or `None` when the stored string does not
/// parse (real GitLab data always parses).
fn created_at(mr: &MergeRequest) -> Option<jiff::Timestamp> {
    mr.created_at.parse().ok()
}

/// Age-accent bar gradient per `getAgeInfo` item class
/// (`MergeRequestRow.module.css` `.age*`).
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
/// lighter `#f87171` text.
fn age_badge_colors(badge_class: &str, theme: &Theme) -> (Hsla, Hsla, Hsla) {
    let pal = tx::palette(theme);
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
        _ => (pal.card, pal.border, pal.secondary),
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
            assert_eq!(
                window.find(element_id("mrs-empty")).label(),
                Some("No Merge Requests")
            );
            assert!(window.try_find(element_id("add-account-btn")).is_none());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn no_accounts_empty_state_offers_configure_gitlab(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let config = config_with("empty-no-account", |_| {});
        let accounts = Arc::new(
            AccountsStore::with_keychain(&data_dir("empty-no-account"))
                .expect("accounts store loads"),
        );
        let handle = gitlabradar_core::polling::spawn(data_dir("empty-no-account-engine"));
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
            assert_eq!(
                window.find(element_id("mrs-empty")).label(),
                Some("No Merge Requests")
            );
            assert!(window.try_find(element_id("add-account-btn")).is_some());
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
            // "+ Assign" wherever the assignee list is empty (TSX
            // `showAssignBtn = !mr.assignees || mr.assignees.length === 0`).
            assert_eq!(
                window.find(element_id("mr-assign-me-105")).label(),
                Some("+ Assign")
            );
            assert_eq!(
                window.find(element_id("mr-assign-me-103")).label(),
                Some("+ Assign")
            );
            assert_eq!(
                window.find(element_id("mr-assign-me-104")).label(),
                Some("+ Assign")
            );
            // "+ Reviewer" wherever the reviewer list is empty.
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

    #[test]
    fn notes_only_style_paired_backticks_and_preserve_unmatched_text() {
        let (text, ranges) = note_text("é `one` and `two`\nunfinished `three");
        assert_eq!(text, "é one and two\nunfinished `three");
        assert_eq!(ranges, [3..6, 11..14]);
        assert_eq!(note_text("keep ``"), ("keep ``".to_string(), vec![]));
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
            let action = window.find(element_id("mr-assign-me-105")).bounds();
            let picker = window.find(element_id("mr-picker")).bounds();
            assert!((picker.left() - action.left()).abs() <= px(1.0));
            assert!((picker.top() - action.bottom() - px(4.0)).abs() <= px(1.0));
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
            // Filtering changes the height, not the top-left anchor.
            let action = window.find(element_id("mr-assign-me-105")).bounds();
            let picker = window.find(element_id("mr-picker")).bounds();
            assert!((picker.top() - action.bottom() - px(4.0)).abs() <= px(1.0));
            // Select and replace the query, as when pasting a different name.
            window.press("cmd-a", cx);
            window.input("Alice", cx);
        })
        .expect("window alive");
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("mr-picker-member-7")).is_some());
            assert!(window.try_find(element_id("mr-picker-member-8")).is_none());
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
