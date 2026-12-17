//! Preferences "Projects" page — port of
//! `src/renderer/features/preferences/ProjectsPage/ProjectsPage.tsx`, plus
//! the brief's untag-exclusions sub-list.
//!
//! TSX mapping (TSX wins on details — the TSX has no group browse, so the
//! `get_groups`/`group_projects` browsing the brief called "optional" is
//! not ported; see the task report):
//! - Search input ("Search for a project...") debounced 300 ms, minimum 2
//!   characters (TSX gates on `query.length < 2`, not on empty); the
//!   "Searching..." typing indicator shows the instant 2+ characters are
//!   present (vanilla behavior, task-9 ruling); monotonic generation
//!   counter drops out-of-order responses (TSX bug-lot #5). Search runs on
//!   every active account with a token, merged and deduped by project id —
//!   TS `GITLAB_SEARCH_PROJECTS`.
//! - List states, copy verbatim: "Load your projects by typing in the
//!   search...", "Type at least 2 characters...", "Searching...", "No
//!   projects found" (the TSX "Error during search" state is unreachable
//!   here — `search_projects` degrades errors to an empty list, like the
//!   TS catch); result rows show `name` over
//!   `path_with_namespace`, clicked to toggle watching.
//! - Watched chips show the full `path` (namespace/path, bug-lot #3) with
//!   per-chip remove; every toggle/remove writes BOTH `watchedProjectIds`
//!   and `watchedProjectsData` (TSX `saveWatchedProjects`).
//! - Untag exclusions (brief-added, no TSX counterpart): the
//!   `untagExcludedProjectIds` list (tagless projects auto-excluded by the
//!   untag engine) with per-project re-include and "Clear all" (the TS
//!   `GITLAB_CLEAR_UNTAG_EXCLUSIONS` behavior, via
//!   `RadarModel::clear_untag_exclusions`). The engine stores ids only —
//!   excluded projects are never fetched, so rows are labeled `Project
//!   {id}`.

use std::sync::Arc;
use std::time::Duration;

use crate::state::{RadarModel, GITLAB_RUNTIME};
use crate::windows::prefs::{input_box, page_header, secondary_button, section_title};
use crate::windows::theme_exact as tx;
use gitlabradar_core::gitlab::GitLabClient;
use gitlabradar_core::models::wire::GitLabProject;
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::Theme;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, white, AnyElement, AppContext as _, Context, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

/// Search debounce (TSX `setTimeout(…, 300)`).
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);

/// Original 24×24 SVG paths from `ProjectsPage.tsx`.
const SEARCH_ICON_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M15.5 14h-.79l-.28-.27C15.41 12.59 16 11.11 16 9.5 16 5.91 13.09 3 9.5 3S3 5.91 3 9.5 5.91 16 9.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14z"/></svg>"#;
const CHECK_ICON_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M9 16.17L4.83 12l-1.42 1.41L9 19 21 7l-1.41-1.41z"/></svg>"#;

/// The search-result list state (TSX `ListState`).
#[derive(Debug, Clone, PartialEq, Default)]
enum SearchState {
    #[default]
    Initial,
    TooShort,
    Searching,
    Empty,
    Results(Vec<GitLabProject>),
}

/// The Projects page entity.
pub struct ProjectsPageView {
    config: Arc<ConfigStore>,
    accounts: Arc<AccountsStore>,
    /// Untag-exclusion commands (clear all / per-project re-include).
    model: Entity<RadarModel>,
    search: Entity<InputState>,
    list_state: SearchState,
    /// Monotonic request counter (TSX `searchGenerationRef`): the debounce
    /// timer and the fetch continuation both check it, so a stale response
    /// can never overwrite a fresher one's results.
    generation: u64,
}

impl ProjectsPageView {
    pub(crate) fn new(
        config: Arc<ConfigStore>,
        accounts: Arc<AccountsStore>,
        model: Entity<RadarModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search for a project..."));
        cx.subscribe(&search, |this, _input, event, cx| match event {
            InputEvent::Change => this.on_query_changed(cx),
            InputEvent::Focus | InputEvent::Blur => cx.notify(),
            _ => {}
        })
        .detach();
        Self {
            config,
            accounts,
            model,
            search,
            list_state: SearchState::Initial,
            generation: 0,
        }
    }

    /// TSX `handleSearchChange`: trim, gate on 2+ chars, show the typing
    /// indicator immediately, debounce the actual request.
    fn on_query_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_string();
        // Invalidate whatever is pending (TSX `clearTimeout`).
        self.generation += 1;
        if query.chars().count() < 2 {
            self.list_state = SearchState::TooShort;
            cx.notify();
            return;
        }
        self.list_state = SearchState::Searching;
        let generation = self.generation;
        cx.notify();
        cx.spawn(async move |page, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            let _ = page.update_in(cx, |page, _window, cx| {
                if page.generation == generation {
                    page.perform_search(&query, generation, cx);
                }
            });
        })
        .detach();
    }

    /// TSX `performSearch`: one merged search across every active account
    /// with a token (TS `GITLAB_SEARCH_PROJECTS`), deduped by project id.
    fn perform_search(&mut self, query: &str, generation: u64, cx: &mut Context<Self>) {
        let accounts = Arc::clone(&self.accounts);
        let query = query.to_string();
        let (tx, rx) = async_channel::bounded(1);
        GITLAB_RUNTIME.spawn(async move {
            let mut all: Vec<GitLabProject> = Vec::new();
            for account in accounts.get_active() {
                let Some(token) = accounts.token(&account.id) else {
                    continue;
                };
                let client = GitLabClient::new(&account.instance_url, &token, account.id);
                for project in client.search_projects(&query).await {
                    if !all.iter().any(|seen| seen.id == project.id) {
                        all.push(project);
                    }
                }
            }
            let _ = tx.send(all).await;
        });
        cx.spawn(async move |page, cx| {
            let Ok(projects) = rx.recv().await else {
                return;
            };
            let _ = page.update(cx, |page, cx| {
                // Bug-lot #5: a stale response must not overwrite a fresher
                // state (a newer keystroke already re-debounced).
                if page.generation == generation {
                    page.list_state = if projects.is_empty() {
                        SearchState::Empty
                    } else {
                        SearchState::Results(projects)
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// TSX `toggleProject`: add/remove from the watched list, writing both
    /// `watchedProjectIds` and `watchedProjectsData` (TSX
    /// `saveWatchedProjects` writes the two keys separately — kept).
    fn toggle_watch(&mut self, project: GitLabProject, cx: &mut Context<Self>) {
        let id = project.id;
        let name = project.name.clone();
        let path = project.path_with_namespace.clone();
        self.config.update(|config| {
            if config.watched_project_ids.contains(&id) {
                config.watched_project_ids.retain(|&seen| seen != id);
                config.watched_projects_data.retain(|seen| seen.id != id);
            } else {
                config.watched_project_ids.push(id);
                config
                    .watched_projects_data
                    .push(gitlabradar_core::models::WatchedProject { id, name, path });
            }
        });
        cx.notify();
    }

    /// TSX `removeWatchedProject`.
    fn remove_watched(&mut self, id: i64, cx: &mut Context<Self>) {
        self.config.update(|config| {
            config.watched_project_ids.retain(|&seen| seen != id);
            config.watched_projects_data.retain(|seen| seen.id != id);
        });
        cx.notify();
    }
}

impl Render for ProjectsPageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        let p = tx::palette(theme);
        let page = cx.entity().downgrade();
        let watched = self.config.get().watched_projects_data.clone();
        let excluded = self.config.get().untag_excluded_project_ids.clone();
        let search_focused = self.search.read(cx).focus_handle(cx).is_focused(window);

        // TSX `listContent` switch.
        let list_content: AnyElement = match &self.list_state {
            SearchState::Initial => list_note(
                "prefs-search-initial",
                "Load your projects by typing in the search...",
                theme,
            ),
            SearchState::TooShort => {
                list_note("prefs-search-short", "Type at least 2 characters...", theme)
            }
            SearchState::Searching => list_note("prefs-search-busy", "Searching...", theme),
            SearchState::Empty => list_note("prefs-search-empty", "No projects found", theme),
            SearchState::Results(projects) => {
                let weak = page.clone();
                let total = projects.len();
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .children(projects.iter().enumerate().map(|(ix, project)| {
                        let weak = weak.clone();
                        let selected = watched.iter().any(|w| w.id == project.id);
                        let name = project.name.clone();
                        let path_ns = project.path_with_namespace.clone();
                        let project = project.clone();
                        let checkbox = div()
                            .size(px(20.0))
                            .flex_shrink_0()
                            .rounded(px(6.0))
                            .border_2()
                            .border_color(if selected {
                                p.border.opacity(0.0)
                            } else {
                                p.border
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(selected, |d| {
                                d.bg(tx::gradient_purple()).shadow(vec![tx::shadow(
                                    2.0,
                                    8.0,
                                    tx::TOKEN_ACCENT_PURPLE_GLOW,
                                )])
                            })
                            .when(selected, |d| {
                                d.child(tx::icon(CHECK_ICON_SVG, 12.0, white()))
                            });
                        div()
                            .id(SharedString::from(format!("project-row-{ix}")))
                            .test_support()
                            .aria_label(project.name.clone())
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(14.0))
                            .px(px(16.0))
                            .py(px(14.0))
                            .when(ix + 1 < total, |d| d.border_b_1().border_color(p.border))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.prefs_card_hover))
                            .on_click(move |_, _, cx| {
                                let project = project.clone();
                                let _ = weak.update(cx, |page, cx| page.toggle_watch(project, cx));
                            })
                            .child(checkbox)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .line_height(px(17.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.primary)
                                            .truncate()
                                            .child(name),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .line_height(px(14.0))
                                            .font_family(theme.mono_font_family.clone())
                                            .text_color(p.tertiary)
                                            .truncate()
                                            .child(path_ns),
                                    ),
                            )
                            .into_any_element()
                    }))
                    .into_any_element()
            }
        };

        let watched_section = if watched.is_empty() {
            None
        } else {
            let chips: Vec<AnyElement> = watched
                .iter()
                .enumerate()
                .map(|(ix, project)| {
                    let weak = page.clone();
                    let id = project.id;
                    div()
                        .id(SharedString::from(format!("watched-chip-{ix}")))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(12.0))
                        .py(px(6.0))
                        .mr(px(6.0))
                        .mb(px(6.0))
                        .rounded(px(20.0))
                        .bg(p.prefs_card)
                        .border_1()
                        .border_color(p.border)
                        .text_size(px(12.0))
                        .line_height(px(15.0))
                        .text_color(p.primary)
                        .child(project.path.clone())
                        .child(
                            div()
                                .id(SharedString::from(format!("watched-remove-{ix}")))
                                .test_support()
                                .aria_label(format!("Remove {}", project.path))
                                .cursor_pointer()
                                .opacity(0.5)
                                .hover(|s| s.opacity(1.0))
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |page, cx| page.remove_watched(id, cx));
                                })
                                .child(tx::icon(tx::CLOSE, 14.0, p.primary)),
                        )
                        .into_any_element()
                })
                .collect();
            Some(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .mt(px(32.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .mb(px(12.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(16.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.secondary)
                                    .child("Watched projects"),
                            )
                            .child(
                                div()
                                    .id("watched-count")
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(10.0))
                                    .bg(tx::gradient_purple())
                                    .text_color(white())
                                    .text_size(px(10.0))
                                    .line_height(px(12.0))
                                    .child(watched.len().to_string()),
                            ),
                    )
                    .child(div().flex().flex_wrap().children(chips))
                    .into_any_element(),
            )
        };

        let exclusions_section = if excluded.is_empty() {
            None
        } else {
            let weak = page.clone();
            Some(
                div()
                    .w_full()
                    .child(section_title("Untag exclusions", theme))
                    .child(
                        div()
                            .w_full()
                            .rounded(px(tx::RADIUS_LG))
                            .border_1()
                            .border_color(p.border)
                            .bg(p.prefs_card)
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(16.0))
                                    .py(px(14.0))
                                    .child(
                                        div()
                                            .id("untag-exclusions-count")
                                            .test_support()
                                            .aria_label(format!(
                                                "{} project{} excluded from untag scans (no tags found)",
                                                excluded.len(),
                                                if excluded.len() == 1 { "" } else { "s" }
                                            ))
                                            .text_size(px(12.0))
                                            .line_height(px(16.0))
                                            .text_color(p.secondary)
                                            .child(format!(
                                                "{} project{} excluded from untag scans (no tags found)",
                                                excluded.len(),
                                                if excluded.len() == 1 { "" } else { "s" }
                                            )),
                                    )
                                    .child(secondary_button(
                                        "untag-exclusions-clear",
                                        "Clear all",
                                        theme,
                                        move |_, _, cx| {
                                            let _ = weak.update(cx, |page, cx| {
                                                page.model.update(cx, |model, cx| {
                                                    model.clear_untag_exclusions(cx)
                                                });
                                            });
                                        },
                                    )),
                            )
                            .children(excluded.iter().enumerate().map(|(ix, id)| {
                                let weak = page.clone();
                                let id = *id;
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(16.0))
                                    .py(px(10.0))
                                    .border_t_1()
                                    .border_color(p.border)
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .line_height(px(16.0))
                                            .text_color(p.primary)
                                            .child(format!("Project {id}")),
                                    )
                                    .child(secondary_button(
                                        SharedString::from(format!(
                                            "untag-exclusion-remove-{ix}"
                                        )),
                                        "Include",
                                        theme,
                                        move |_, _, cx| {
                                            let _ = weak.update(cx, |page, cx| {
                                                let config = page.config.clone();
                                                page.model.update(cx, |model, cx| {
                                                    model.remove_untag_exclusion(
                                                        id, &config, cx,
                                                    )
                                                });
                                            });
                                        },
                                    ))
                                    .into_any_element()
                            })),
                    )
                    .into_any_element(),
            )
        };

        div()
            .id("prefs-projects")
            .w_full()
            .max_w(px(480.0))
            .flex()
            .flex_col()
            .child(page_header(
                "Watched projects",
                "Select projects whose pipelines you want to follow.",
                theme,
            ))
            .children(watched_section)
            .child(section_title("Search for a project", theme))
            .child(
                div()
                    .id("project-search")
                    .relative()
                    .w_full()
                    .mb(px(16.0))
                    .child(input_box(&self.search, search_focused, theme, 42.0))
                    .child(
                        tx::icon(SEARCH_ICON_SVG, 16.0, p.tertiary)
                            .absolute()
                            .left(px(14.0))
                            .top(px(13.0)),
                    ),
            )
            .child(
                div()
                    .id("prefs-search-list")
                    .w_full()
                    .rounded(px(tx::RADIUS_LG))
                    .border_1()
                    .border_color(p.border)
                    .bg(p.prefs_card)
                    .max_h(px(320.0))
                    .overflow_y_scroll()
                    .child(list_content),
            )
            .children(exclusions_section)
    }
}

/// A one-line list note (the TSX `projectLoading`/`projectEmpty` states).
fn list_note(id: &str, text: &str, theme: &Theme) -> AnyElement {
    let p = tx::palette(theme);
    div()
        .id(SharedString::from(id))
        .test_support()
        .aria_label(text.to_string())
        .w_full()
        .text_center()
        .p(px(40.0))
        .text_size(px(13.0))
        .line_height(px(16.0))
        .text_color(p.tertiary)
        .child(text.to_string())
        .into_any_element()
}
#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::TestAppContext;
    use gpui_kit::{div, WindowHandle};
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn data_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gitlabradar-prefs-projects-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test data dir");
        dir
    }

    struct ProjectsHost {
        page: Entity<ProjectsPageView>,
    }

    impl Render for ProjectsHost {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.page.clone())
        }
    }

    fn element_id(id: &str) -> gpui_kit::ElementId {
        gpui_kit::ElementId::Name(SharedString::from(id))
    }

    fn open(
        cx: &mut TestAppContext,
        _name: &str,
        config: Arc<ConfigStore>,
        accounts: Arc<AccountsStore>,
    ) -> (WindowHandle<ProjectsHost>, Entity<RadarModel>) {
        cx.update(gpui_kit::init);
        let handle =
            gitlabradar_core::polling::spawn_with(Arc::clone(&accounts), Arc::clone(&config));
        let model = cx.new(|_| RadarModel::seeded(handle));
        let window = {
            let config = Arc::clone(&config);
            let accounts = Arc::clone(&accounts);
            let model = model.clone();
            cx.open_window(gpui_kit::size(gpui_kit::px(700.0), gpui_kit::px(2200.0)), {
                move |window, cx| {
                    let host = ProjectsHost {
                        page: cx
                            .new(|cx| ProjectsPageView::new(config, accounts, model, window, cx)),
                    };
                    cx.observe(&host.page, |_, _, cx| cx.notify()).detach();
                    host
                }
            })
        };
        (window, model)
    }

    fn project_body() -> serde_json::Value {
        serde_json::json!([
            {"id": 11, "name": "Radar", "name_with_namespace": "A / Radar",
             "path_with_namespace": "a/radar", "web_url": "", "default_branch": "main",
             "namespace": {"id": 1, "name": "a", "path": "a", "kind": "group"}},
            {"id": 12, "name": "Radar Web", "name_with_namespace": "A / Radar Web",
             "path_with_namespace": "a/radar-web", "web_url": "", "default_branch": "main",
             "namespace": {"id": 1, "name": "a", "path": "a", "kind": "group"}}
        ])
    }

    fn tokened_account(
        name: &str,
        server: &MockServer,
    ) -> (Arc<AccountsStore>, String, KeychainTokenGuard) {
        let dir = data_dir(name);
        let id = format!("wiremock-{name}");
        std::fs::write(
            dir.join("accounts.json"),
            format!(
                r#"{{"accounts":[{{"id":"{id}","name":"Test","instanceUrl":"{}","username":"u","avatarUrl":null,"isActive":true}}]}}"#,
                server.uri()
            ),
        )
        .expect("accounts fixture");
        gitlabradar_core::store::keychain::save_token(&id, "test-token").expect("token saved");
        (
            Arc::new(AccountsStore::with_keychain(&dir).expect("accounts store loads")),
            id.clone(),
            KeychainTokenGuard(id),
        )
    }

    struct KeychainTokenGuard(String);

    impl Drop for KeychainTokenGuard {
        fn drop(&mut self) {
            let _ = gitlabradar_core::store::keychain::delete_token(&self.0);
        }
    }

    fn wait_for(
        cx: &mut TestAppContext,
        page: &Entity<ProjectsPageView>,
        check: impl Fn(&ProjectsPageView) -> bool,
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

    /// The brief's Step 1 list: the debounced search hits the wiremock and
    /// clicking a result row adds it to the watched lists (both config
    /// keys, TSX `saveWatchedProjects`).
    #[gpui_kit::test]
    fn search_adds_project_to_watched(cx: &mut TestAppContext) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let server = rt.block_on(async {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/api/v4/projects"))
                .and(query_param("search", "radar"))
                .respond_with(ResponseTemplate::new(200).set_body_json(project_body()))
                .mount(&server)
                .await;
            server
        });
        let (accounts, _id, _guard) = tokened_account("search", &server);
        let config = Arc::new(ConfigStore::load(&data_dir("search-cfg")).expect("config"));
        let (window, _model) = open(cx, "search", Arc::clone(&config), accounts);
        // The fetch crosses back from the dedicated tokio runtime (real
        // I/O) — allow parking so the scheduler tolerates the
        // foreign-thread wake (repo pattern, po.rs load-more tests).
        cx.executor().allow_parking();
        let page = cx
            .update_window(window.into(), |root, window, cx| {
                let page = root
                    .downcast::<ProjectsHost>()
                    .expect("ProjectsHost root")
                    .read(cx)
                    .page
                    .clone();
                // Type "radar" (set_value suppresses Change; the handler is the
                // same one the Change subscription dispatches).
                page.update(cx, |p, cx| {
                    p.search
                        .update(cx, |input, cx| input.set_value("radar", window, cx));
                    p.on_query_changed(cx);
                });
                // The typing indicator shows immediately (vanilla behavior).
                window.render_frame(cx);
                assert_eq!(
                    window.find(element_id("prefs-search-busy")).label(),
                    Some("Searching...")
                );
                page.clone()
            })
            .expect("window alive");
        // Fire the 300 ms debounce timer (virtual clock), then let the
        // fetch settle in real time BEFORE re-entering the scheduler —
        // waking the test scheduler from the tokio worker mid-advance is
        // flagged as non-deterministic (see mrs.rs's notes fetch for the
        // same run_until_parked + real-sleep wait shape).
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(400));
        std::thread::sleep(std::time::Duration::from_millis(100));
        wait_for(cx, &page, |page| {
            matches!(page.list_state, SearchState::Results(_))
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("project-row-0")).label(),
                Some("Radar")
            );
            window.click(element_id("project-row-0"), cx);
        })
        .expect("window alive");
        let watched = config.get().watched_projects_data.clone();
        assert_eq!(watched.len(), 1);
        assert_eq!(watched[0].id, 11);
        assert_eq!(
            watched[0].path, "a/radar",
            "chip path is the full namespace"
        );
        assert_eq!(config.get().watched_project_ids, vec![11]);

        // Removing the chip empties both lists.
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(element_id("watched-remove-0"), cx);
        })
        .expect("window alive");
        assert!(config.get().watched_project_ids.is_empty());
        assert!(config.get().watched_projects_data.is_empty());
    }

    /// Under two characters: no search scheduled, "Type at least 2
    /// characters..." shown (TSX gates on length, not emptiness).
    #[gpui_kit::test]
    fn short_query_never_searches(cx: &mut TestAppContext) {
        let (accounts, _guard) = {
            let dir = data_dir("short-accts");
            (
                Arc::new(AccountsStore::with_keychain(&dir).expect("accounts store loads")),
                0,
            )
        };
        let config = Arc::new(ConfigStore::load(&data_dir("short-cfg")).expect("config"));
        let (window, _model) = open(cx, "short", Arc::clone(&config), accounts);
        let page = cx
            .update_window(window.into(), |root, window, cx| {
                let page = root
                    .downcast::<ProjectsHost>()
                    .expect("ProjectsHost root")
                    .read(cx)
                    .page
                    .clone();
                page.update(cx, |p, cx| {
                    p.search
                        .update(cx, |input, cx| input.set_value("r", window, cx));
                    p.on_query_changed(cx);
                });
                page.clone()
            })
            .expect("window alive");
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(400));
        cx.run_until_parked();
        assert_eq!(
            page.update(cx, |page, _| page.list_state.clone()),
            SearchState::TooShort
        );
    }

    /// Untag exclusions: per-project "Include" removes one id and
    /// "Clear all" empties the list; both dispatch the untag refresh.
    #[gpui_kit::test]
    fn untag_exclusions_clear_and_remove(cx: &mut TestAppContext) {
        let (accounts, _guard) = {
            let dir = data_dir("excl-accts");
            (
                Arc::new(AccountsStore::with_keychain(&dir).expect("accounts store loads")),
                0,
            )
        };
        let config = Arc::new(ConfigStore::load(&data_dir("excl-cfg")).expect("config"));
        config.update(|config| {
            config.untag_excluded_project_ids = vec![7, 9];
        });
        let (window, model) = open(cx, "excl", Arc::clone(&config), accounts);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("untag-exclusions-count")).label(),
                Some("2 projects excluded from untag scans (no tags found)")
            );
            window.click(element_id("untag-exclusion-remove-0"), cx);
            window.render_frame(cx);
        })
        .expect("window alive");
        assert_eq!(config.get().untag_excluded_project_ids, vec![9]);
        assert_eq!(
            model.update(cx, |model, _| model.untag_refresh_requests()),
            1
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.click(element_id("untag-exclusions-clear"), cx);
        })
        .expect("window alive");
        assert!(config.get().untag_excluded_project_ids.is_empty());
        assert_eq!(
            model.update(cx, |model, _| model.untag_refresh_requests()),
            2
        );
    }
}
