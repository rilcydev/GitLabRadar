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
use crate::windows::prefs::{form_group, page_header, section_title};
use gitlabradar_core::gitlab::GitLabClient;
use gitlabradar_core::models::wire::GitLabProject;
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::Theme;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

/// Search debounce (TSX `setTimeout(…, 300)`).
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);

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
        cx.subscribe(&search, |this, _input, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_query_changed(cx);
            }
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        let page = cx.entity().downgrade();
        let watched = self.config.get().watched_projects_data.clone();
        let excluded = self.config.get().untag_excluded_project_ids.clone();

        // TSX `listContent` switch.
        let list_content: gpui_kit::AnyElement = match &self.list_state {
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
                div()
                    .children(projects.iter().enumerate().map(|(ix, project)| {
                        let weak = weak.clone();
                        let selected = watched.iter().any(|w| w.id == project.id);
                        let name = project.name.clone();
                        let path_ns = project.path_with_namespace.clone();
                        let project = project.clone();
                        div()
                            .id(SharedString::from(format!("project-row-{ix}")))
                            .test_support()
                            .aria_label(project.name.clone())
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_0p5()
                            .cursor_pointer()
                            .rounded_sm()
                            .when(selected, |row| row.bg(theme.colors.accent))
                            .hover(move |style| style.bg(theme.colors.accent))
                            .on_click(move |_, _, cx| {
                                let project = project.clone();
                                let _ = weak.update(cx, |page, cx| page.toggle_watch(project, cx));
                            })
                            .child(
                                div()
                                    .text_color(if selected {
                                        theme.colors.primary
                                    } else {
                                        theme.colors.muted_foreground
                                    })
                                    .text_size(px(13.0))
                                    .child(if selected { "✓" } else { "" }),
                            )
                            .child(
                                div()
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(name),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(theme.colors.muted_foreground)
                                            .child(path_ns),
                                    ),
                            )
                            .into_any_element()
                    }))
                    .into_any_element()
            }
        };

        let mut watched_section = div();
        if !watched.is_empty() {
            let chips: Vec<gpui_kit::AnyElement> = watched
                .iter()
                .enumerate()
                .map(|(ix, project)| {
                    let weak = page.clone();
                    let id = project.id;
                    div()
                        .id(SharedString::from(format!("watched-chip-{ix}")))
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_0p5()
                        .mr_1()
                        .mb_1()
                        .rounded_full()
                        .bg(theme.colors.secondary)
                        .text_size(px(11.0))
                        .child(project.path.clone())
                        .child(
                            div()
                                .id(SharedString::from(format!("watched-remove-{ix}")))
                                .test_support()
                                .aria_label(format!("Remove {}", project.path))
                                .cursor_pointer()
                                .text_color(theme.colors.muted_foreground)
                                .child("✕")
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |page, cx| page.remove_watched(id, cx));
                                }),
                        )
                        .into_any_element()
                })
                .collect();
            watched_section = watched_section
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .pb_1()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child("Watched projects"),
                        )
                        .child(
                            div()
                                .id("watched-count")
                                .px(px(5.0))
                                .rounded_full()
                                .bg(theme.colors.muted)
                                .text_color(theme.colors.muted_foreground)
                                .text_size(px(10.0))
                                .child(watched.len().to_string()),
                        ),
                )
                .child(div().flex().flex_wrap().children(chips));
        }

        let exclusions_section = if excluded.is_empty() {
            None
        } else {
            let weak = page.clone();
            Some(
                div()
                    .child(section_title("Untag exclusions", theme))
                    .child(
                        div()
                            .w_full()
                            .rounded_md()
                            .border_1()
                            .border_color(theme.colors.border)
                            .bg(theme.colors.popover)
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_3()
                                    .py_2()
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
                                            .text_color(theme.colors.muted_foreground)
                                            .child(format!(
                                                "{} project{} excluded from untag scans (no tags found)",
                                                excluded.len(),
                                                if excluded.len() == 1 { "" } else { "s" }
                                            )),
                                    )
                                    .child(
                                        Button::new(
                                            "untag-exclusions-clear",
                                        )
                                        .label("Clear all")
                                        .on_click(move |_, _, cx| {
                                            let _ = weak.update(cx, |page, cx| {
                                                page.model.update(cx, |model, cx| {
                                                    model.clear_untag_exclusions(cx)
                                                });
                                            });
                                        }),
                                    ),
                            )
                            .children(excluded.iter().enumerate().map(|(ix, id)| {
                                let weak = page.clone();
                                let id = *id;
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_3()
                                    .py_0p5()
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .child(format!("Project {id}")),
                                    )
                                    .child(
                                        Button::new(
                                            SharedString::from(format!(
                                                "untag-exclusion-remove-{ix}"
                                            )),
                                        )
                                        .label("Include")
                                        .ghost()
                                        .on_click(move |_, _, cx| {
                                            let _ = weak.update(cx, |page, cx| {
                                                let config = page.config.clone();
                                                page.model.update(cx, |model, cx| {
                                                    model.remove_untag_exclusion(
                                                        id, &config, cx,
                                                    )
                                                });
                                            });
                                        }),
                                    )
                                    .into_any_element()
                            })),
                    ),
            )
        };

        div()
            .id("prefs-projects")
            .size_full()
            .p_4()
            .max_w(px(640.0))
            .child(page_header(
                "Watched projects",
                "Select projects whose pipelines you want to follow.",
                theme,
            ))
            .child(watched_section)
            .child(section_title("Search for a project", theme))
            .child(form_group(
                "",
                div().child(Input::new(&self.search)).into_any_element(),
                None,
                theme,
            ))
            .child(
                div()
                    .id("prefs-search-list")
                    .w_full()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.colors.border)
                    .bg(theme.colors.popover)
                    .overflow_hidden()
                    .child(list_content),
            )
            .children(exclusions_section)
            .into_element()
    }
}

/// A one-line list note (the TSX `projectLoading`/`projectEmpty` states).
fn list_note(id: &str, text: &str, theme: &Theme) -> gpui_kit::AnyElement {
    div()
        .id(SharedString::from(id))
        .test_support()
        .aria_label(text.to_string())
        .px_3()
        .py_3()
        .text_size(px(12.0))
        .text_color(theme.colors.muted_foreground)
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
