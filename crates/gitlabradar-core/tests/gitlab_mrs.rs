//! Task 6 — MR fetching: scoped lists, reviewer list, dedup
//! (Reviewer > Assignee > Author), unassigned flow and commented flow.
//!
//! Reference: `src/main/api/gitlab.ts:97-285` (`getMergeRequests`,
//! `getMergeRequestsAsReviewer`, `getAllMergeRequests`,
//! `getUnassignedMergeRequests`, `getCommentedMergeRequests`,
//! `transformMergeRequest`), `src/main/api/commentedMrs.ts:20-30`
//! (ref extraction, dedupe by `project:iid`).

use gitlabradar_core::gitlab::mrs::MrScope;
use gitlabradar_core::gitlab::GitLabClient;
use gitlabradar_core::models::UserRole;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use wiremock::matchers::{body_partial_json, method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn user_json(id: i64) -> Value {
    json!({
        "id": id,
        "username": "octocat",
        "name": "Octo Cat",
        "avatar_url": "https://gitlab.example/avatar.png",
        "web_url": "https://gitlab.example/octocat"
    })
}

fn author_json(id: i64, username: &str) -> Value {
    json!({
        "id": id,
        "username": username,
        "name": username.to_uppercase(),
        "avatar_url": format!("https://gitlab.example/{username}.png")
    })
}

/// Full wire fixture for one merge request.
fn mr_json(id: i64, iid: i64, project_id: i64, title: &str, reviewers: Value) -> Value {
    json!({
        "id": id,
        "iid": iid,
        "title": title,
        "description": format!("desc {title}"),
        "web_url": format!("https://gitlab.example/p{project_id}/-/merge_requests/{iid}"),
        "project_id": project_id,
        "author": author_json(7, "ada"),
        "state": "opened",
        "draft": false,
        "created_at": "2026-12-01T10:00:00Z",
        "updated_at": "2026-12-02T10:00:00Z",
        "source_branch": "feat/x",
        "target_branch": "main",
        "merge_status": "can_be_merged",
        "has_conflicts": false,
        "reviewers": reviewers,
        "assignees": [],
        "user_notes_count": 3
    })
}

fn project_json(id: i64, name: &str, path: &str) -> Value {
    json!({ "id": id, "name": name, "path_with_namespace": path })
}

fn client(server: &MockServer) -> GitLabClient {
    GitLabClient::new(&server.uri(), "token", "acc-1".to_string())
}

/// Response templator that counts hits, to assert exactly-one / zero fetches.
#[derive(Clone)]
struct Counted {
    hits: Arc<AtomicUsize>,
    body: Value,
}

impl Respond for Counted {
    fn respond(&self, _request: &Request) -> ResponseTemplate {
        self.hits.fetch_add(1, Ordering::Relaxed);
        ResponseTemplate::new(200).set_body_json(self.body.clone())
    }
}

/// Mounts `GET {path}?{query}` answering `body`; returns the hit counter.
async fn mock_counted_get(
    server: &MockServer,
    api_path: &str,
    query: &[(&str, &str)],
    body: Value,
) -> Arc<AtomicUsize> {
    let hits = Arc::new(AtomicUsize::new(0));
    let responder = Counted {
        hits: Arc::clone(&hits),
        body,
    };
    let mut mock = Mock::given(method("GET")).and(path(api_path));
    for (key, value) in query {
        mock = mock.and(query_param(*key, *value));
    }
    mock.respond_with(responder).mount(server).await;
    hits
}

/// Mounts `GET {path}?{query}` answering `body` with a plain template.
async fn mock_get(server: &MockServer, api_path: &str, query: &[(&str, &str)], body: Value) {
    let mut mock = Mock::given(method("GET")).and(path(api_path));
    for (key, value) in query {
        mock = mock.and(query_param(*key, *value));
    }
    mock.respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

const OPENED_PER_PAGE_100: &[(&str, &str)] = &[("state", "opened"), ("per_page", "100")];

// -- all_merge_requests: dedup with priority Reviewer > Assignee > Author --

#[tokio::test]
async fn all_merge_requests_dedups_with_reviewer_priority() {
    let server = MockServer::start().await;
    let shared = mr_json(1, 10, 100, "shared", json!([author_json(42, "me")]));
    let assigned_only = mr_json(2, 20, 200, "assigned", json!([]));
    let created_only = mr_json(3, 30, 300, "created", json!([]));

    let mut created_query = vec![("scope", "created_by_me")];
    created_query.extend_from_slice(OPENED_PER_PAGE_100);
    mock_get(
        &server,
        "/api/v4/merge_requests",
        &created_query,
        json!([shared, created_only]),
    )
    .await;
    let mut assigned_query = vec![("scope", "assigned_to_me")];
    assigned_query.extend_from_slice(OPENED_PER_PAGE_100);
    mock_get(
        &server,
        "/api/v4/merge_requests",
        &assigned_query,
        json!([shared, assigned_only]),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/merge_requests",
        &[
            ("reviewer_id", "42"),
            ("scope", "all"),
            ("state", "opened"),
            ("per_page", "100"),
        ],
        json!([shared]),
    )
    .await;
    mock_get(&server, "/api/v4/user", &[], user_json(42)).await;

    let all = client(&server).all_merge_requests().await;

    assert_eq!(all.len(), 3, "shared MR appears once");
    // JS `Map` semantics: positions follow first insertion (created's MRs,
    // then assigned's new ones); later inserts only overwrite the value.
    let ids: Vec<i64> = all.iter().map(|mr| mr.id).collect();
    assert_eq!(ids, vec![1, 3, 2]);
    let roles: Vec<UserRole> = all.iter().map(|mr| mr.user_role).collect();
    assert_eq!(
        roles,
        vec![UserRole::Reviewer, UserRole::Author, UserRole::Assignee]
    );
    assert_eq!(all[0].title, "shared");
    assert_eq!(all[0].account_id, "acc-1");
    assert_eq!(all[0].project_name, "");
}

// -- unassigned_merge_requests: reviewer_id=None, re-check, project fill --

#[tokio::test]
async fn unassigned_merge_requests_filters_reviewed_and_fills_project() {
    let server = MockServer::start().await;
    let kept = mr_json(11, 1, 10, "no reviewers", json!([]));
    let filtered = mr_json(12, 2, 20, "has reviewers", json!([author_json(9, "rev")]));
    let unassigned_query: &[(&str, &str)] = &[
        ("state", "opened"),
        ("reviewer_id", "None"),
        ("per_page", "50"),
    ];

    let kept_hits = mock_counted_get(
        &server,
        "/api/v4/projects/10/merge_requests",
        unassigned_query,
        json!([kept]),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/20/merge_requests",
        unassigned_query,
        json!([filtered]),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/10",
        &[],
        project_json(10, "Alpha", "team/alpha"),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/20",
        &[],
        project_json(20, "Beta", "team/beta"),
    )
    .await;

    let got = client(&server).unassigned_merge_requests(&[10, 20]).await;

    // MR 12 has reviewers → filtered out despite `reviewer_id=None`.
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, 11);
    assert_eq!(got[0].user_role, UserRole::Unassigned);
    assert_eq!(got[0].project_name, "Alpha");
    assert_eq!(got[0].project_path, "team/alpha");
    assert_eq!(kept_hits.load(Ordering::Relaxed), 1);
}

// -- commented_merge_requests: /events refs, MR-only, open-only --

#[tokio::test]
async fn commented_merge_requests_only_fetches_open_mr_refs() {
    let server = MockServer::start().await;
    let events = json!([
        { "project_id": 1, "note": { "noteable_type": "MergeRequest", "noteable_iid": 10 } },
        { "project_id": 2, "note": { "noteable_type": "Issue", "noteable_iid": 99 } },
        { "project_id": 1, "note": { "noteable_type": "MergeRequest", "noteable_iid": 10 } },
        { "project_id": 3, "note": { "noteable_type": "MergeRequest", "noteable_iid": 30 } },
        { "project_id": 9, "note": { "noteable_type": "MergeRequest", "noteable_iid": 90 } }
    ]);
    mock_get(
        &server,
        "/api/v4/events",
        &[("action", "commented"), ("per_page", "100")],
        events,
    )
    .await;

    // Ref 1!10: opened → kept; must be fetched exactly once (dedupe).
    let open_hits = mock_counted_get(
        &server,
        "/api/v4/projects/1/merge_requests/10",
        &[],
        mr_json(101, 10, 1, "open", json!([])),
    )
    .await;
    // Ref 2!99 is an Issue note → must never be fetched; if it were, this
    // mock would answer with an opened MR and pollute the result.
    let issue_hits = mock_counted_get(
        &server,
        "/api/v4/projects/2/merge_requests/99",
        &[],
        mr_json(999, 99, 2, "issue", json!([])),
    )
    .await;
    // Ref 3!30: merged → fetched, then dropped.
    let mut merged = mr_json(103, 30, 3, "merged", json!([]));
    merged["state"] = json!("merged");
    mock_get(&server, "/api/v4/projects/3/merge_requests/30", &[], merged).await;
    // Ref 9!90 has no mock → 404 → per-ref failure skipped silently.
    mock_get(
        &server,
        "/api/v4/projects/1",
        &[],
        project_json(1, "Alpha", "team/alpha"),
    )
    .await;

    let got = client(&server).commented_merge_requests().await;

    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, 101);
    assert_eq!(got[0].user_role, UserRole::Commented);
    assert_eq!(got[0].project_name, "Alpha");
    assert_eq!(got[0].project_path, "team/alpha");
    assert_eq!(
        open_hits.load(Ordering::Relaxed),
        1,
        "duplicate event refs must dedupe to one fetch"
    );
    assert_eq!(
        issue_hits.load(Ordering::Relaxed),
        0,
        "Issue notes must never be fetched"
    );
}

// -- assign / add reviewer actions (Task 17 will wire these up) --

#[tokio::test]
async fn assign_and_reviewer_puts_send_id_lists() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/api/v4/projects/5/merge_requests/7"))
        .and(body_partial_json(json!({ "assignee_ids": [42] })))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/v4/projects/5/merge_requests/8"))
        .and(body_partial_json(json!({ "reviewer_ids": [42, 43] })))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    // Failure path → false.
    Mock::given(method("PUT"))
        .and(path("/api/v4/projects/5/merge_requests/9"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;

    let client = client(&server);
    assert!(client.assign_merge_request(5, 7, &[42]).await);
    assert!(client.add_reviewer_to_merge_request(5, 8, &[42, 43]).await);
    assert!(!client.assign_merge_request(5, 9, &[42]).await);
}

#[tokio::test]
async fn scoped_merge_requests_maps_roles() {
    let server = MockServer::start().await;
    let mut assigned_query = vec![("scope", "assigned_to_me")];
    assigned_query.extend_from_slice(OPENED_PER_PAGE_100);
    mock_get(
        &server,
        "/api/v4/merge_requests",
        &assigned_query,
        json!([mr_json(2, 20, 200, "assigned", json!([]))]),
    )
    .await;

    let got = client(&server)
        .merge_requests_scoped(MrScope::AssignedToMe)
        .await
        .expect("fetch succeeds");

    assert_eq!(got.len(), 1);
    assert_eq!(got[0].user_role, UserRole::Assignee);
}
