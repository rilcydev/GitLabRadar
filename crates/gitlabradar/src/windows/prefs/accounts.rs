//! Preferences "Accounts" page — port of
//! `src/renderer/features/preferences/AccountsPage/AccountsPage.tsx` plus
//! the brief's token re-entry flow for migrated accounts.
//!
//! TSX mapping (TSX wins where the brief differs — the list has NO active
//! switch in the TSX port, just avatar letter / name / URL / delete):
//! - List: `(name || 'G')[0].toUpperCase()` avatar div, name, instance URL,
//!   delete button with confirmation and "Account deleted" after removal.
//! - Add form: name / instance URL (default `https://gitlab.com`) / token
//!   (masked), placeholders verbatim; submit validates against
//!   `/api/v4/user` first (bug-lot #4 behavior: gate on the validation
//!   result, never add on failure), then `AccountsStore::add` (token →
//!   TokenStore/Keychain) and fills `username`/`avatarUrl` from the
//!   validated user, exactly like the TS `ACCOUNTS_ADD` handler. A success
//!   clears name + token (instance URL stays), shows "Account added
//!   successfully!" and triggers an immediate poll (TS restarts polling;
//!   the Rust engine picks accounts up per pass, so one immediate pass is
//!   the equivalent).
//! - Status line: message + success/error coloring, cleared after 5 s
//!   (TSX `showStatus`), copy verbatim.
//! - Token re-entry (brief-added, no TSX counterpart): an account whose
//!   token is missing (the legacy migration imports accounts Electron had
//!   safeStorage-encrypted — `MigrationReport::tokens_required`) shows
//!   "Token required — edit to re-enter" with an "Enter token" inline
//!   form; saving validates against the account's own instance, stores the
//!   token via `AccountsStore::set_token` and triggers a poll.

use std::sync::Arc;
use std::time::Duration;

use crate::state::{RadarModel, GITLAB_RUNTIME};
use crate::windows::prefs::{
    form_group, input_box, page_header, primary_button, secondary_button, section_title,
    PrimarySize,
};
use crate::windows::theme_exact as tx;
use gitlabradar_core::gitlab::GitLabClient;
use gitlabradar_core::models::GitLabUser;
use gitlabradar_core::store::AccountsStore;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::Theme;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, white, AnyElement, AppContext as _, Context, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window,
};

/// How long the status line stays visible (TSX `setTimeout(…, 5000)`).
const STATUS_VISIBLE: Duration = Duration::from_secs(5);

/// Original 24×24 SVG paths from `AccountsPage.tsx`.
const TRASH_ICON_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M6 19c0 1.1.9 2 2 2h8c1.1 0 2-.9 2-2V7H6v12zM19 4h-3.5l-1-1h-5l-1 1H5v2h14V4z"/></svg>"#;
const USER_ICON_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 12c2.21 0 4-1.79 4-4s-1.79-4-4-4-4 1.79-4 4 1.79 4 4 4zm0 2c-2.67 0-8 1.34-8 4v2h16v-2c0-2.66-5.33-4-8-4z"/></svg>"#;

/// Paste guard: `GitLabClient::new` panics on a token that is not a valid
/// HTTP header value (interior control characters, non-ASCII) — on the main
/// thread that is an app crash. The engine validates before constructing a
/// client (polling.rs does the same); the paste forms get that guard too,
/// so a bad paste shows the inline error and nothing else happens.
fn token_is_valid_header(token: &str) -> bool {
    reqwest::header::HeaderValue::from_str(token).is_ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusKind {
    Success,
    Error,
}

/// The Accounts page entity.
pub struct AccountsPageView {
    accounts: Arc<AccountsStore>,
    /// Immediate-poll dispatch after add/remove/re-entry (TS restarts
    /// polling through the same three handlers).
    model: Entity<RadarModel>,
    name_input: Entity<InputState>,
    url_input: Entity<InputState>,
    token_input: Entity<InputState>,
    /// Shared input of the inline token re-entry form.
    reentry_input: Entity<InputState>,
    submitting: bool,
    status: Option<(String, StatusKind)>,
    /// Account whose token re-entry form is open (`Some(id)`).
    token_edit: Option<String>,
    /// Ids of accounts that HAVE a token. Presence is all the render needs
    /// (the "Token required — edit to re-enter" state); caching it keeps
    /// the per-render path free of blocking Keychain reads — TSX never
    /// reads tokens here. Refreshed on add/remove/re-entry.
    token_presence: std::collections::HashSet<String>,
}

impl AccountsPageView {
    pub(crate) fn new(
        accounts: Arc<AccountsStore>,
        model: Entity<RadarModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("E.g.: Personal GitLab"));
        let url_input = cx.new(|cx| InputState::new(window, cx).placeholder("https://gitlab.com"));
        url_input.update(cx, |input, cx| {
            input.set_value("https://gitlab.com", window, cx);
        });
        let token_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("glpat-xxxxxxxxxxxx")
                .masked(true)
        });
        let reentry_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("glpat-xxxxxxxxxxxx")
                .masked(true)
        });
        // Focus/blur repaint so the wrapper can show the purple focus ring.
        for input in [&name_input, &url_input, &token_input, &reentry_input] {
            cx.subscribe(input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                    cx.notify();
                }
            })
            .detach();
        }
        // One Keychain presence read per account, at mount — never per
        // render (see the `token_presence` field doc).
        let token_presence = accounts
            .get_all()
            .into_iter()
            .filter(|account| accounts.token(&account.id).is_some())
            .map(|account| account.id)
            .collect();
        Self {
            accounts,
            model,
            name_input,
            url_input,
            token_input,
            reentry_input,
            submitting: false,
            status: None,
            token_edit: None,
            token_presence,
        }
    }

    /// TSX `showStatus`: message + kind, cleared after 5 s (the TSX quirk of
    /// keeping the hidden text around is invisible here, so the port drops
    /// the whole line).
    fn show_status(&mut self, message: &str, kind: StatusKind, cx: &mut Context<Self>) {
        self.status = Some((message.to_string(), kind));
        cx.notify();
        cx.spawn(async move |page, cx| {
            cx.background_executor().timer(STATUS_VISIBLE).await;
            let _ = page.update(cx, |page, cx| {
                if page.status.take().is_some() {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// TSX `handleAddAccount`: fill check → validate → add → status.
    fn submit_add(&mut self, cx: &mut Context<Self>) {
        let name = self.name_input.read(cx).value().trim().to_string();
        let url = self.url_input.read(cx).value().trim().to_string();
        let token = self.token_input.read(cx).value().trim().to_string();

        if name.is_empty() || url.is_empty() || token.is_empty() {
            self.show_status("Please fill in all fields", StatusKind::Error, cx);
            return;
        }
        if !token_is_valid_header(&token) {
            self.show_status("Token contains invalid characters", StatusKind::Error, cx);
            return;
        }

        self.submitting = true;
        cx.notify();

        // TS ACCOUNTS_ADD: `new GitLabClient(instanceUrl, token, 'temp')` +
        // `validateToken()` before touching the store.
        let client = GitLabClient::new(&url, &token, "temp".to_string());
        let (tx, rx) = async_channel::bounded(1);
        GITLAB_RUNTIME.spawn(async move {
            let _ = tx.send(client.validate_token().await).await;
        });
        cx.spawn(async move |page, cx| {
            let Ok(user) = rx.recv().await else {
                return;
            };
            let _ = page.update_in(cx, |page, window, cx| {
                page.finish_add(user, name, url, token, window, cx)
            });
        })
        .detach();
    }

    /// Second half of TSX `handleAddAccount`, after the validation lands.
    fn finish_add(
        &mut self,
        user: Option<GitLabUser>,
        name: String,
        url: String,
        token: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.submitting = false;
        let Some(user) = user else {
            self.show_status("Invalid token or incorrect URL", StatusKind::Error, cx);
            return;
        };
        match self.accounts.add(&name, &url, &token) {
            Ok(account) => {
                // TS `accounts.add` receives username/avatar from the
                // validated /user response; here the store adds first, the
                // profile fields follow through `update`.
                let username = user.username.clone();
                let avatar_url = (!user.avatar_url.is_empty()).then(|| user.avatar_url.clone());
                self.accounts.update(&account.id, |account| {
                    account.username = username;
                    account.avatar_url = avatar_url;
                });
                self.token_presence.insert(account.id.clone());
                // TS restarts polling so the new account is fetched now.
                self.model.update(cx, |model, _| model.refresh_now());
                self.show_status("Account added successfully!", StatusKind::Success, cx);
                // TSX clears name + token, keeps the instance URL.
                Self::clear_input(&self.name_input, window, cx);
                Self::clear_input(&self.token_input, window, cx);
                cx.notify();
            }
            Err(_) => {
                self.show_status("Error saving account", StatusKind::Error, cx);
            }
        }
    }

    /// Remove the account and its token only after explicit confirmation.
    fn remove_account(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.accounts.remove(id) {
            self.token_edit = None;
            self.token_presence.remove(id);
            self.model.update(cx, |model, _| model.refresh_now());
            self.show_status("Account deleted", StatusKind::Success, cx);
        }
    }

    /// Opens the inline token re-entry form for one account.
    fn open_token_edit(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.token_edit = Some(id);
        Self::clear_input(&self.reentry_input, window, cx);
        cx.notify();
    }

    /// Token re-entry save: validate against the account's own instance,
    /// store the token, backfill the profile (the same shape a fresh add
    /// produces) and trigger a poll.
    fn save_token(&mut self, cx: &mut Context<Self>) {
        let Some(account) = self
            .token_edit
            .as_ref()
            .and_then(|id| self.accounts.get_by_id(id))
        else {
            return;
        };
        let token = self.reentry_input.read(cx).value().trim().to_string();
        if token.is_empty() {
            self.show_status("Please fill in all fields", StatusKind::Error, cx);
            return;
        }
        if !token_is_valid_header(&token) {
            self.show_status("Token contains invalid characters", StatusKind::Error, cx);
            return;
        }
        self.submitting = true;
        cx.notify();
        let client = GitLabClient::new(&account.instance_url, &token, account.id.clone());
        let (tx, rx) = async_channel::bounded(1);
        GITLAB_RUNTIME.spawn(async move {
            let _ = tx.send(client.validate_token().await).await;
        });
        cx.spawn(async move |page, cx| {
            let Ok(user) = rx.recv().await else {
                return;
            };
            let _ = page.update_in(cx, |page, _window, cx| {
                page.finish_token_save(user, token, cx)
            });
        })
        .detach();
    }

    fn finish_token_save(
        &mut self,
        user: Option<GitLabUser>,
        token: String,
        cx: &mut Context<Self>,
    ) {
        self.submitting = false;
        let Some(account) = self
            .token_edit
            .clone()
            .and_then(|id| self.accounts.get_by_id(&id))
        else {
            return;
        };
        let Some(user) = user else {
            self.show_status("Invalid token or incorrect URL", StatusKind::Error, cx);
            return;
        };
        if let Err(err) = self.accounts.set_token(&account.id, &token) {
            eprintln!(
                "prefs: token re-entry save failed for {}: {err}",
                account.id
            );
            self.show_status("Error saving account", StatusKind::Error, cx);
            return;
        }
        let username = user.username.clone();
        let avatar_url = (!user.avatar_url.is_empty()).then(|| user.avatar_url.clone());
        self.accounts.update(&account.id, |account| {
            account.username = username;
            account.avatar_url = avatar_url;
        });
        self.token_presence.insert(account.id.clone());
        self.token_edit = None;
        self.model.update(cx, |model, _| model.refresh_now());
        self.show_status("Token saved", StatusKind::Success, cx);
    }

    /// TSX `setAccountName('')`-style clear after a successful add.
    fn clear_input(input: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        input.update(cx, |input, cx| input.set_value("", window, cx));
    }
}

impl Render for AccountsPageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        let p = tx::palette(theme);
        let accounts = self.accounts.get_all();
        let submitting = self.submitting;
        let token_edit = self.token_edit.clone();
        let name_focused = self.name_input.read(cx).focus_handle(cx).is_focused(window);
        let url_focused = self.url_input.read(cx).focus_handle(cx).is_focused(window);
        let token_focused = self
            .token_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let reentry_focused = self
            .reentry_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let has_status = self.status.is_some();

        let status_line = self.status.as_ref().map(|(message, kind)| {
            let (fg, bg, border) = match kind {
                StatusKind::Success => (
                    tx::TOKEN_ACCENT_GREEN,
                    tx::TOKEN_ACCENT_GREEN.opacity(0.15),
                    tx::TOKEN_ACCENT_GREEN.opacity(0.3),
                ),
                StatusKind::Error => (
                    tx::TOKEN_ACCENT_RED,
                    tx::TOKEN_ACCENT_RED.opacity(0.15),
                    tx::TOKEN_ACCENT_RED.opacity(0.3),
                ),
            };
            div()
                .id("accounts-status")
                .mt(px(32.0))
                .mb(px(20.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(18.0))
                .py(px(14.0))
                .rounded(px(tx::RADIUS_MD))
                .bg(bg)
                .border_1()
                .border_color(border)
                .text_size(px(13.0))
                .line_height(px(16.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .child(message.clone())
                .into_any_element()
        });

        let mut list_children: Vec<AnyElement> = Vec::new();
        if accounts.is_empty() {
            list_children.push(
                div()
                    .id("accounts-empty")
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .py(px(40.0))
                    .px(px(24.0))
                    .bg(p.prefs_card)
                    .border_1()
                    .border_dashed()
                    .border_color(p.border)
                    .rounded(px(tx::RADIUS_LG))
                    .text_size(px(13.0))
                    .line_height(px(16.0))
                    .text_color(p.secondary)
                    .child(div().mb(px(16.0)).opacity(0.5).child(tx::icon(
                        USER_ICON_SVG,
                        48.0,
                        p.tertiary,
                    )))
                    .child("No accounts configured")
                    .into_any_element(),
            );
        } else {
            let total = accounts.len();
            for (ix, account) in accounts.iter().enumerate() {
                let has_token = self.token_presence.contains(&account.id);
                let delete_group = SharedString::from(format!("account-delete-{ix}"));
                let weak_delete: WeakEntity<Self> = cx.entity().downgrade();
                let delete_id = account.id.clone();
                let mut item = div()
                    .id(SharedString::from(format!("account-{ix}")))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .p(px(16.0))
                    .bg(p.prefs_card)
                    .border_1()
                    .border_color(p.border)
                    .rounded(px(tx::RADIUS_LG))
                    .hover(|s| {
                        s.bg(p.prefs_card_hover)
                            .border_color(tx::TOKEN_ACCENT_PURPLE.opacity(0.2))
                    })
                    .child(
                        // TSX `.account-avatar`: letter, no <img> ever.
                        div()
                            .id(SharedString::from(format!("account-avatar-{ix}")))
                            .size(px(48.0))
                            .flex_shrink_0()
                            .rounded(px(tx::RADIUS_MD))
                            .bg(tx::gradient_purple())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(white())
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(18.0))
                            .line_height(px(22.0))
                            .shadow(vec![tx::shadow(4.0, 12.0, tx::TOKEN_ACCENT_PURPLE_GLOW)])
                            .child(
                                account
                                    .name
                                    .chars()
                                    .next()
                                    .unwrap_or('G')
                                    .to_uppercase()
                                    .to_string(),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .mb(px(4.0))
                                    .text_size(px(15.0))
                                    .line_height(px(18.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.primary)
                                    .child(account.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(16.0))
                                    .font_family(theme.mono_font_family.clone())
                                    .text_color(p.secondary)
                                    .truncate()
                                    .child(account.instance_url.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("account-delete-{ix}")))
                            .test_support()
                            .role(Role::Button)
                            .aria_label("Delete")
                            .group(delete_group.clone())
                            .p(px(10.0))
                            .flex_shrink_0()
                            .rounded(px(tx::RADIUS_SM))
                            .bg(p.input)
                            .border_1()
                            .border_color(p.border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(tx::TOKEN_ACCENT_RED)
                                    .border_color(tx::TOKEN_ACCENT_RED)
                                    .shadow(vec![tx::shadow(4.0, 12.0, tx::TOKEN_ACCENT_RED_GLOW)])
                            })
                            .child(
                                tx::icon(TRASH_ICON_SVG, 16.0, p.tertiary)
                                    .group_hover(delete_group, |s| s.text_color(white())),
                            )
                            .on_click(move |_, window, cx| {
                                let answer = window.prompt(
                                    gpui_kit::PromptLevel::Warning,
                                    "Delete this account?",
                                    None,
                                    &[
                                        gpui_kit::PromptButton::cancel("Cancel"),
                                        gpui_kit::PromptButton::ok("Delete"),
                                    ],
                                    cx,
                                );
                                let id = delete_id.clone();
                                let page = weak_delete.clone();
                                cx.spawn(async move |cx| {
                                    if let Ok(1) = answer.await {
                                        let _ = page
                                            .update(cx, |page, cx| page.remove_account(&id, cx));
                                    }
                                })
                                .detach();
                            }),
                    );
                if ix + 1 < total {
                    item = item.mb(px(12.0));
                }
                list_children.push(item.into_any_element());

                if !has_token {
                    let weak_edit = cx.entity().downgrade();
                    let edit_id = account.id.clone();
                    let mut tokenless = div()
                        .id(SharedString::from(format!("account-tokenless-{ix}")))
                        .test_support()
                        .aria_label("Token required — edit to re-enter")
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .px(px(16.0))
                        .py(px(8.0))
                        .mb(px(12.0))
                        .rounded(px(tx::RADIUS_MD))
                        .bg(p.input)
                        .border_1()
                        .border_color(tx::TOKEN_ACCENT_ORANGE.opacity(0.3))
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(tx::TOKEN_ACCENT_ORANGE)
                        .child("Token required — edit to re-enter");
                    if token_edit.as_deref() != Some(account.id.as_str()) {
                        tokenless = tokenless.child(secondary_button(
                            SharedString::from(format!("account-token-edit-{ix}")),
                            "Enter token",
                            theme,
                            move |_, window, cx| {
                                let edit_id = edit_id.clone();
                                let _ = weak_edit.update(cx, |page, cx| {
                                    page.open_token_edit(edit_id, window, cx)
                                });
                            },
                        ));
                    }
                    list_children.push(tokenless.into_any_element());
                    if token_edit.as_deref() == Some(account.id.as_str()) {
                        let weak_save = cx.entity().downgrade();
                        list_children.push(
                            div()
                                .id(SharedString::from(format!("account-token-form-{ix}")))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .px(px(16.0))
                                .pb(px(12.0))
                                .mb(px(12.0))
                                .child(div().flex_1().min_w_0().child(input_box(
                                    &self.reentry_input,
                                    reentry_focused,
                                    theme,
                                    16.0,
                                )))
                                .child(primary_button(
                                    SharedString::from(format!("account-token-save-{ix}")),
                                    if submitting {
                                        "Validating..."
                                    } else {
                                        "Save token"
                                    },
                                    PrimarySize::Standard,
                                    !submitting,
                                    theme,
                                    move |_, _, cx| {
                                        let _ =
                                            weak_save.update(cx, |page, cx| page.save_token(cx));
                                    },
                                ))
                                .into_any_element(),
                        );
                    }
                }
            }
        }

        let weak_add: WeakEntity<Self> = cx.entity().downgrade();
        div()
            .id("prefs-accounts")
            .w_full()
            .max_w(px(480.0))
            .flex()
            .flex_col()
            .child(page_header(
                "GitLab Accounts",
                "Manage your GitLab connections to track your merge requests and pipelines.",
                theme,
            ))
            .children(status_line)
            .child(
                div()
                    .id("accounts-list")
                    .w_full()
                    .flex()
                    .flex_col()
                    .when(!has_status, |d| d.mt(px(32.0)))
                    .children(list_children),
            )
            .child(section_title("New account", theme))
            .child(div().mb(px(20.0)).child(form_group(
                "Account name",
                input_box(&self.name_input, name_focused, theme, 16.0),
                None,
                theme,
            )))
            .child(div().mb(px(20.0)).child(form_group(
                "Instance URL",
                input_box(&self.url_input, url_focused, theme, 16.0),
                Some("URL of your GitLab instance (gitlab.com or self-hosted)"),
                theme,
            )))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .mb(px(8.0))
                            .text_size(px(12.0))
                            .line_height(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.secondary)
                            .child("PERSONAL ACCESS TOKEN"),
                    )
                    .child(input_box(&self.token_input, token_focused, theme, 16.0))
                    .child(
                        div()
                            .mt(px(6.0))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .text_size(px(11.0))
                            .line_height(px(15.4))
                            .text_color(p.tertiary)
                            .child("Create a token with scope: ")
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("api"))
                            .child(" (required for assign & reviewer actions)"),
                    ),
            )
            .child(
                div()
                    .mt(px(24.0))
                    .flex()
                    .gap(px(12.0))
                    .child(primary_button(
                        "add-account-btn",
                        if submitting {
                            "Validating..."
                        } else {
                            "Add account"
                        },
                        PrimarySize::Standard,
                        !submitting,
                        theme,
                        move |_, _, cx| {
                            let _ = weak_add.update(cx, AccountsPageView::submit_add);
                        },
                    )),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use gitlabradar_core::store::{ConfigStore, TokenStore};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::TestAppContext;
    use gpui_kit::{div, WindowHandle};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn data_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gitlabradar-prefs-accounts-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test data dir");
        dir
    }

    /// In-memory token backend; clones share the map.
    #[derive(Default, Clone)]
    struct TestTokens(Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>);

    impl TokenStore for TestTokens {
        fn save(&self, account_id: &str, token: &str) -> gitlabradar_core::CoreResult<()> {
            self.0
                .lock()
                .expect("tokens mutex")
                .insert(account_id.to_string(), token.to_string());
            Ok(())
        }

        fn get(&self, account_id: &str) -> gitlabradar_core::CoreResult<Option<String>> {
            Ok(self
                .0
                .lock()
                .expect("tokens mutex")
                .get(account_id)
                .cloned())
        }

        fn delete(&self, account_id: &str) -> gitlabradar_core::CoreResult<()> {
            self.0.lock().expect("tokens mutex").remove(account_id);
            Ok(())
        }
    }

    impl TestTokens {
        fn entry(&self, id: &str) -> Option<String> {
            self.0.lock().expect("tokens mutex").get(id).cloned()
        }
    }

    struct AccountsHost {
        page: Entity<AccountsPageView>,
    }

    impl Render for AccountsHost {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.page.clone())
        }
    }

    fn element_id(id: &str) -> gpui_kit::ElementId {
        gpui_kit::ElementId::Name(SharedString::from(id))
    }

    fn user_body(username: &str) -> serde_json::Value {
        serde_json::json!({
            "id": 42, "username": username, "name": "Test User",
            "avatar_url": "", "web_url": ""
        })
    }

    fn open(
        cx: &mut TestAppContext,
        name: &str,
        accounts: Arc<AccountsStore>,
    ) -> (WindowHandle<AccountsHost>, Entity<RadarModel>) {
        cx.update(gpui_kit::init);
        let config = Arc::new(
            ConfigStore::load(&data_dir(&format!("{name}-config"))).expect("config store loads"),
        );
        let handle =
            gitlabradar_core::polling::spawn_with(Arc::clone(&accounts), Arc::clone(&config));
        let model = cx.new(|_| RadarModel::seeded(handle));
        let window = {
            let accounts = Arc::clone(&accounts);
            let model = model.clone();
            cx.open_window(gpui_kit::size(gpui_kit::px(700.0), gpui_kit::px(2200.0)), {
                move |window, cx| {
                    let host = AccountsHost {
                        page: cx.new(|cx| AccountsPageView::new(accounts, model, window, cx)),
                    };
                    cx.observe(&host.page, |_, _, cx| cx.notify()).detach();
                    host
                }
            })
        };
        (window, model)
    }

    fn wait_for(
        cx: &mut TestAppContext,
        page: &Entity<AccountsPageView>,
        check: impl Fn(&AccountsPageView) -> bool,
    ) {
        // Real sleep BEFORE draining: the fetch settles on the tokio
        // runtime while this thread is parked, not inside the scheduler.
        for _ in 0..2000 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            cx.run_until_parked();
            if page.update(cx, |page, _| check(page)) {
                return;
            }
        }
        panic!("condition not reached within 20s");
    }

    /// Fills the three add-form inputs (the page handlers read the values
    /// from the input states, exactly like real typing).
    fn fill_add_form(page: &Entity<AccountsPageView>, window: &mut Window, cx: &mut gpui_kit::App) {
        page.update(cx, |page, cx| {
            page.name_input
                .update(cx, |input, cx| input.set_value("Work", window, cx));
            page.url_input.update(cx, |input, cx| {
                input.set_value("http://localhost:1", window, cx)
            });
            page.token_input
                .update(cx, |input, cx| input.set_value("glpat-test", window, cx));
        });
    }

    /// The brief's Step 1 list: a 401 `/user` shows the inline error and
    /// adds no account.
    #[gpui_kit::test]
    fn add_with_invalid_token_shows_error_and_adds_nothing(cx: &mut TestAppContext) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let server = rt.block_on(async {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/api/v4/user"))
                .respond_with(ResponseTemplate::new(401))
                .mount(&server)
                .await;
            server
        });
        // Prime the server's runtime outside the test scheduler so its
        // worker threads are parked before the GPUI interaction begins.
        rt.block_on(async {
            // Prime: a client call parks the server runtime's workers
            // before the GPUI test scheduler interaction begins.
            let _ = GitLabClient::new(&server.uri(), "x", "prime".to_string())
                .validate_token()
                .await;
        });
        let (tokens, accounts) = {
            let tokens = TestTokens::default();
            let store =
                AccountsStore::with_token_store(&data_dir("invalid"), Box::new(tokens.clone()))
                    .expect("accounts store loads");
            (tokens, Arc::new(store))
        };
        let (window, model) = open(cx, "invalid", Arc::clone(&accounts));
        // Real I/O crosses back from the tokio runtime; see po.rs.
        cx.executor().allow_parking();
        let page = cx
            .update_window(window.into(), |root, window, cx| {
                let page = root
                    .downcast::<AccountsHost>()
                    .expect("AccountsHost root")
                    .read(cx)
                    .page
                    .clone();
                fill_add_form(&page, window, cx);
                window.render_frame(cx);
                window.click(element_id("add-account-btn"), cx);
                page.clone()
            })
            .expect("window alive");
        wait_for(cx, &page, |page| {
            page.status.as_ref().is_some_and(|(message, kind)| {
                *kind == StatusKind::Error && message == "Invalid token or incorrect URL"
            })
        });
        assert!(accounts.get_all().is_empty(), "no account on invalid token");
        assert_eq!(tokens.entry("anything"), None);
        assert_eq!(model.update(cx, |model, _| model.refresh_requests()), 0);
    }

    /// A 200 `/user` adds the account with the validated profile and stores
    /// the token in the injected map backend.
    #[gpui_kit::test]
    fn add_with_valid_token_creates_account_and_stores_token(cx: &mut TestAppContext) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let server = rt.block_on(async {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/api/v4/user"))
                .respond_with(ResponseTemplate::new(200).set_body_json(user_body("workuser")))
                .mount(&server)
                .await;
            server
        });
        rt.block_on(async {
            // Prime: a client call parks the server runtime's workers
            // before the GPUI test scheduler interaction begins.
            let _ = GitLabClient::new(&server.uri(), "x", "prime".to_string())
                .validate_token()
                .await;
        });
        let (tokens, accounts) = {
            let tokens = TestTokens::default();
            let store =
                AccountsStore::with_token_store(&data_dir("valid"), Box::new(tokens.clone()))
                    .expect("accounts store loads");
            (tokens, Arc::new(store))
        };
        let (window, model) = open(cx, "valid", Arc::clone(&accounts));
        // Real I/O crosses back from the tokio runtime; see po.rs.
        cx.executor().allow_parking();
        let page = cx
            .update_window(window.into(), |root, window, cx| {
                let page = root
                    .downcast::<AccountsHost>()
                    .expect("AccountsHost root")
                    .read(cx)
                    .page
                    .clone();
                page.update(cx, |p, cx| {
                    p.name_input
                        .update(cx, |input, cx| input.set_value("Work", window, cx));
                    p.url_input
                        .update(cx, |input, cx| input.set_value(server.uri(), window, cx));
                    p.token_input
                        .update(cx, |input, cx| input.set_value("glpat-test", window, cx));
                });
                window.render_frame(cx);
                window.click(element_id("add-account-btn"), cx);
                page.clone()
            })
            .expect("window alive");
        wait_for(cx, &page, |page| {
            page.status.as_ref().is_some_and(|(message, kind)| {
                *kind == StatusKind::Success && message == "Account added successfully!"
            })
        });
        let all = accounts.get_all();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].name, "Work");
        assert_eq!(all[0].username, "workuser", "profile filled from /user");
        assert!(all[0].is_active);
        assert_eq!(
            tokens.entry(&all[0].id).as_deref(),
            Some("glpat-test"),
            "token went to the TokenStore backend"
        );
        assert_eq!(accounts.token(&all[0].id).as_deref(), Some("glpat-test"));
        assert!(
            model.update(cx, |model, _| model.refresh_requests()) >= 1,
            "a poll is dispatched so the engine picks the account up"
        );
        // The name + token inputs were cleared (instance URL stays).
        page.update(cx, |page, cx| {
            assert_eq!(page.name_input.read(cx).value(), "");
            assert_eq!(page.token_input.read(cx).value(), "");
            assert_eq!(page.url_input.read(cx).value(), server.uri());
        });
    }

    /// The brief's token re-entry flow: a migrated tokenless account shows
    /// "Token required — edit to re-enter"; the inline form validates and
    /// stores the token for the EXISTING account.
    #[gpui_kit::test]
    fn token_re_entry_stores_token_for_existing_account(cx: &mut TestAppContext) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let server = rt.block_on(async {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/api/v4/user"))
                .respond_with(ResponseTemplate::new(200).set_body_json(user_body("reuser")))
                .mount(&server)
                .await;
            server
        });
        let instance = server.uri();
        let (tokens, accounts) = {
            let dir = data_dir("reentry");
            std::fs::write(
                dir.join("accounts.json"),
                format!(
                    r#"{{"accounts":[{{"id":"mig-1","name":"Migrated","instanceUrl":"{instance}","username":"","avatarUrl":null,"isActive":true}}]}}"#
                ),
            )
            .expect("accounts fixture");
            let tokens = TestTokens::default();
            let store = AccountsStore::with_token_store(&dir, Box::new(tokens.clone()))
                .expect("accounts store loads");
            (tokens, Arc::new(store))
        };
        assert_eq!(accounts.token("mig-1"), None, "migrated account, no token");
        let (window, _model) = open(cx, "reentry", Arc::clone(&accounts));
        // Real I/O crosses back from the tokio runtime; see po.rs.
        cx.executor().allow_parking();
        let page = cx
            .update_window(window.into(), |root, window, cx| {
                let page = root
                    .downcast::<AccountsHost>()
                    .expect("AccountsHost root")
                    .read(cx)
                    .page
                    .clone();
                window.render_frame(cx);
                assert_eq!(
                    window.find(element_id("account-tokenless-0")).label(),
                    Some("Token required — edit to re-enter")
                );
                window.click(element_id("account-token-edit-0"), cx);
                window.render_frame(cx);
                page.update(cx, |p, cx| {
                    p.reentry_input
                        .update(cx, |input, cx| input.set_value("glpat-fixed", window, cx));
                });
                window.click(element_id("account-token-save-0"), cx);
                page.clone()
            })
            .expect("window alive");
        wait_for(cx, &page, |page| {
            page.status.as_ref().is_some_and(|(message, kind)| {
                *kind == StatusKind::Success && message == "Token saved"
            })
        });
        assert_eq!(tokens.entry("mig-1").as_deref(), Some("glpat-fixed"));
        assert_eq!(accounts.token("mig-1").as_deref(), Some("glpat-fixed"));
        assert_eq!(
            accounts.get_by_id("mig-1").expect("still there").username,
            "reuser"
        );
        // The cached token-presence refreshed: the "Token required" state
        // is gone from the rendered list.
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("account-tokenless-0")).is_none());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn only_confirmed_deletion_removes_account_and_token(cx: &mut TestAppContext) {
        let (tokens, accounts) = {
            let tokens = TestTokens::default();
            let store =
                AccountsStore::with_token_store(&data_dir("delete"), Box::new(tokens.clone()))
                    .expect("accounts store loads");
            (tokens, Arc::new(store))
        };
        let added = accounts
            .add("Work", "http://localhost:1", "glpat-gone")
            .expect("add");
        let (window, model) = open(cx, "delete", Arc::clone(&accounts));
        let click_delete = |cx: &mut TestAppContext| {
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click(element_id("account-delete-0"), cx);
            })
            .expect("window alive");
        };
        click_delete(cx);
        assert!(accounts.get_by_id(&added.id).is_some());
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(accounts.get_by_id(&added.id).is_some());
        assert_eq!(tokens.entry(&added.id).as_deref(), Some("glpat-gone"));
        assert_eq!(model.read_with(cx, |m, _| m.refresh_requests()), 0);
        click_delete(cx);
        cx.simulate_prompt_answer("Delete");
        cx.run_until_parked();
        assert_eq!(model.read_with(cx, |m, _| m.refresh_requests()), 1);
        assert!(accounts.get_all().is_empty());
        assert_eq!(tokens.entry(&added.id), None, "backend token deleted");
        cx.update_window(window.into(), |root, _window, cx| {
            let page = root
                .downcast::<AccountsHost>()
                .expect("AccountsHost root")
                .read(cx)
                .page
                .clone();
            assert!(page.read(cx).status.is_some());
        })
        .expect("window alive");
    }

    /// The guard rejects exactly what the engine rejects: header-invalid
    /// characters (interior control characters, non-ASCII), accepts a normal
    /// token.
    #[test]
    fn token_is_valid_header_mirrors_the_engine_check() {
        // Interior control characters (LF) and non-ASCII bytes are rejected;
        // HTAB is legal in a field value and stays accepted.
        assert!(!token_is_valid_header("glpat\nnot-a-header"));
        assert!(!token_is_valid_header("glpat-pasté"));
        assert!(token_is_valid_header("glpat\ttabbed"));
        assert!(token_is_valid_header("glpat-valid-token"));
    }

    /// A pasted token that is not a valid HTTP header value (non-ASCII
    /// here; the single-line input strips interior newlines before the
    /// value is read) is rejected inline before any client construction:
    /// no panic, no account, no stored token, no poll.
    #[gpui_kit::test]
    fn add_with_unpasteable_token_shows_inline_error_and_adds_nothing(cx: &mut TestAppContext) {
        let tokens = TestTokens::default();
        let accounts = Arc::new(
            AccountsStore::with_token_store(&data_dir("bad-paste"), Box::new(tokens.clone()))
                .expect("accounts store loads"),
        );
        let (window, model) = open(cx, "bad-paste", Arc::clone(&accounts));
        // Real I/O would cross back from the tokio runtime; see po.rs.
        cx.executor().allow_parking();
        let page = cx
            .update_window(window.into(), |root, window, cx| {
                let page = root
                    .downcast::<AccountsHost>()
                    .expect("AccountsHost root")
                    .read(cx)
                    .page
                    .clone();
                fill_add_form(&page, window, cx);
                page.update(cx, |p, cx| {
                    p.token_input
                        .update(cx, |input, cx| input.set_value("glpat-pasté", window, cx))
                });
                window.render_frame(cx);
                window.click(element_id("add-account-btn"), cx);
                page.clone()
            })
            .expect("window alive");
        wait_for(cx, &page, |page| {
            page.status.as_ref().is_some_and(|(message, kind)| {
                *kind == StatusKind::Error && message == "Token contains invalid characters"
            })
        });
        assert!(accounts.get_all().is_empty(), "no account on bad paste");
        assert_eq!(tokens.entry("anything"), None);
        assert_eq!(model.update(cx, |model, _| model.refresh_requests()), 0);
    }

    /// Same guard on the re-entry form: a paste with a non-ASCII character
    /// is rejected inline and the existing account stays tokenless.
    #[gpui_kit::test]
    fn token_re_entry_with_unpasteable_token_shows_inline_error_and_stores_nothing(
        cx: &mut TestAppContext,
    ) {
        let (tokens, accounts) = {
            let dir = data_dir("reentry-bad-paste");
            std::fs::write(
                dir.join("accounts.json"),
                r#"{"accounts":[{"id":"mig-1","name":"Migrated","instanceUrl":"https://gitlab.com","username":"","avatarUrl":null,"isActive":true}]}"#,
            )
            .expect("accounts fixture");
            let tokens = TestTokens::default();
            let store = AccountsStore::with_token_store(&dir, Box::new(tokens.clone()))
                .expect("accounts store loads");
            (tokens, Arc::new(store))
        };
        let (window, _model) = open(cx, "reentry-bad-paste", Arc::clone(&accounts));
        let page = cx
            .update_window(window.into(), |root, window, cx| {
                let page = root
                    .downcast::<AccountsHost>()
                    .expect("AccountsHost root")
                    .read(cx)
                    .page
                    .clone();
                window.render_frame(cx);
                window.click(element_id("account-token-edit-0"), cx);
                window.render_frame(cx);
                page.update(cx, |p, cx| {
                    p.reentry_input
                        .update(cx, |input, cx| input.set_value("glpat-pasté", window, cx));
                });
                window.click(element_id("account-token-save-0"), cx);
                page.clone()
            })
            .expect("window alive");
        let status = page.update(cx, |page, _| page.status.clone());
        assert_eq!(
            status,
            Some((
                "Token contains invalid characters".to_string(),
                StatusKind::Error
            ))
        );
        assert_eq!(tokens.entry("mig-1"), None, "nothing stored");
        assert_eq!(accounts.token("mig-1"), None, "account unchanged");
    }
}
