//! Preferences "Accounts" page — port of
//! `src/renderer/features/preferences/AccountsPage/AccountsPage.tsx` plus
//! the brief's token re-entry flow for migrated accounts.
//!
//! TSX mapping (TSX wins where the brief differs — the list has NO active
//! switch in the TSX port, just avatar letter / name / URL / delete):
//! - List: `(name || 'G')[0].toUpperCase()` avatar div, name, instance URL,
//!   delete button ("Account deleted" status after removal, no `confirm()`
//!   in the port — a window-modal confirm does not exist in GPUI; removal
//!   is immediate).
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
use crate::windows::prefs::{form_group, page_header, section_title};
use gitlabradar_core::gitlab::GitLabClient;
use gitlabradar_core::models::GitLabUser;
use gitlabradar_core::store::AccountsStore;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Disableable as _, Theme};
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, WeakEntity, Window,
};

/// How long the status line stays visible (TSX `setTimeout(…, 5000)`).
const STATUS_VISIBLE: Duration = Duration::from_secs(5);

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

    /// TSX `handleDeleteAccount` minus the window-modal `confirm` (see the
    /// module doc): remove + status + poll.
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        let accounts = self.accounts.get_all();
        let submitting = self.submitting;
        let token_edit = self.token_edit.clone();

        let status_line = self
            .status
            .as_ref()
            .map(|(message, kind)| {
                let color = match kind {
                    StatusKind::Success => theme.colors.green,
                    StatusKind::Error => theme.colors.red,
                };
                div()
                    .id("accounts-status")
                    .mb_2()
                    .rounded_sm()
                    .border_1()
                    .border_color(color)
                    .text_color(color)
                    .px_2()
                    .py_1()
                    .text_size(px(12.0))
                    .child(message.clone())
                    .into_any_element()
            })
            .unwrap_or_else(|| div().into_any_element());

        let list: Vec<gpui_kit::AnyElement> = if accounts.is_empty() {
            vec![div()
                .id("accounts-empty")
                .px_3()
                .py_4()
                .text_size(px(12.0))
                .text_color(theme.colors.muted_foreground)
                .child("No accounts configured")
                .into_any_element()]
        } else {
            accounts
                .iter()
                .enumerate()
                .flat_map(|(ix, account)| {
                    let weak: WeakEntity<Self> = cx.entity().downgrade();
                    let has_token = self.token_presence.contains(&account.id);
                    let account_id = account.id.clone();
                    let mut rows = vec![div()
                        .id(SharedString::from(format!("account-{ix}")))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .child(
                            // TSX `.account-avatar`: letter, no <img> ever.
                            div()
                                .id(SharedString::from(format!("account-avatar-{ix}")))
                                .size(px(28.0))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(theme.colors.primary)
                                .text_color(theme.colors.primary_foreground)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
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
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(account.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(theme.colors.muted_foreground)
                                        .child(account.instance_url.clone()),
                                ),
                        )
                        .child(
                            Button::new(SharedString::from(format!("account-delete-{ix}")))
                                .label("Delete")
                                .ghost()
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |page, cx| {
                                        page.remove_account(&account_id, cx)
                                    });
                                })
                                .into_any_element(),
                        )
                        .into_any_element()];
                    if !has_token {
                        let weak = cx.entity().downgrade();
                        let account_id = account.id.clone();
                        let mut tokenless = div()
                            .id(SharedString::from(format!("account-tokenless-{ix}")))
                            .aria_label("Token required — edit to re-enter")
                            .test_support()
                            .px_3()
                            .pb_2()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme.colors.yellow)
                                    .child("Token required — edit to re-enter"),
                            );
                        if token_edit.as_deref() != Some(account.id.as_str()) {
                            tokenless = tokenless.child(
                                Button::new(SharedString::from(format!("account-token-edit-{ix}")))
                                    .label("Enter token")
                                    .ghost()
                                    .on_click(move |_, window, cx| {
                                        let _ = weak.update(cx, |page, cx| {
                                            page.open_token_edit(account_id.clone(), window, cx)
                                        });
                                    }),
                            );
                        }
                        rows.push(tokenless.into_any_element());
                        if token_edit.as_deref() == Some(account.id.as_str()) {
                            let weak = cx.entity().downgrade();
                            rows.push(
                                div()
                                    .id(SharedString::from(format!("account-token-form-{ix}")))
                                    .px_3()
                                    .pb_2()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(Input::new(&self.reentry_input))
                                            .into_any_element(),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "account-token-save-{ix}"
                                        )))
                                        .label(if submitting {
                                            "Validating..."
                                        } else {
                                            "Save token"
                                        })
                                        .primary()
                                        .disabled(submitting)
                                        .on_click(move |_, _, cx| {
                                            let _ = weak.update(cx, |page, cx| page.save_token(cx));
                                        })
                                        .into_any_element(),
                                    )
                                    .into_any_element(),
                            );
                        }
                    }
                    rows
                })
                .collect()
        };

        div()
            .id("prefs-accounts")
            .size_full()
            .p_4()
            .max_w(px(640.0))
            .child(page_header(
                "GitLab Accounts",
                "Manage your GitLab connections to track your merge requests and pipelines.",
                theme,
            ))
            .child(status_line)
            .child(
                div()
                    .w_full()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.colors.border)
                    .bg(theme.colors.popover)
                    .overflow_hidden()
                    .children(list),
            )
            .child(section_title("New account", theme))
            .child(form_group(
                "Account name",
                div().child(Input::new(&self.name_input)).into_any_element(),
                None,
                theme,
            ))
            .child(form_group(
                "Instance URL",
                div().child(Input::new(&self.url_input)).into_any_element(),
                Some("URL of your GitLab instance (gitlab.com or self-hosted)"),
                theme,
            ))
            .child(form_group(
                "Personal access token",
                div()
                    .child(Input::new(&self.token_input))
                    .into_any_element(),
                Some("Create a token with scope: api (required for assign & reviewer actions)"),
                theme,
            ))
            .child({
                let weak: WeakEntity<Self> = cx.entity().downgrade();
                Button::new("add-account-btn")
                    .label(if submitting {
                        "Validating..."
                    } else {
                        "Add account"
                    })
                    .primary()
                    .disabled(submitting)
                    .on_click(move |_, _, cx| {
                        let _ = weak.update(cx, AccountsPageView::submit_add);
                    })
                    .into_any_element()
            })
            .into_element()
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

    /// Delete removes the account AND its backend token.
    #[gpui_kit::test]
    fn delete_removes_account_and_token(cx: &mut TestAppContext) {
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
        let (window, _model) = open(cx, "delete", Arc::clone(&accounts));
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(element_id("account-delete-0"), cx);
            window.render_frame(cx);
        })
        .expect("window alive");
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
