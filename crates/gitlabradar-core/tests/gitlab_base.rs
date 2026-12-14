//! Task 5 — GitLab client base: token validation, 429 retry-once, URL
//! normalisation, `get_json`/`put_json` plumbing.
//!
//! Reference: `src/main/api/gitlab.ts:28-95` (constructor, 429 interceptor,
//! `validateToken`).

use gitlabradar_core::gitlab::GitLabClient;
use gitlabradar_core::models::GitLabUser;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn user_json(id: i64) -> serde_json::Value {
    json!({
        "id": id,
        "username": "octocat",
        "name": "Octo Cat",
        "avatar_url": "https://gitlab.example/avatar.png",
        "web_url": "https://gitlab.example/octocat"
    })
}

#[tokio::test]
async fn validate_token_returns_user_and_caches_id() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/user"))
        .and(header("PRIVATE-TOKEN", "token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(user_json(42)))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "token", "acc-1".to_string());
    let user = client.validate_token().await.expect("token is valid");

    assert_eq!(
        user,
        GitLabUser {
            id: 42,
            username: "octocat".into(),
            name: "Octo Cat".into(),
            avatar_url: "https://gitlab.example/avatar.png".into(),
            web_url: "https://gitlab.example/octocat".into(),
        }
    );
    assert_eq!(
        client.current_user_id(),
        Some(42),
        "id cached after success"
    );
}

#[tokio::test]
async fn rate_limited_request_retries_once() {
    let server = MockServer::start().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&hits);
    Mock::given(method("GET"))
        .and(path("/api/v4/user"))
        .respond_with(move |_req: &Request| {
            if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                ResponseTemplate::new(429).insert_header("Retry-After", "0")
            } else {
                ResponseTemplate::new(200).set_body_json(user_json(7))
            }
        })
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "token", "acc-1".to_string());
    let user = client
        .validate_token()
        .await
        .expect("retry after 429 succeeds");

    assert_eq!(user.id, 7);
    assert_eq!(client.current_user_id(), Some(7));
    assert_eq!(
        hits.load(Ordering::SeqCst),
        2,
        "exactly one retry after 429"
    );
}

#[tokio::test]
async fn persistent_rate_limit_surfaces_error_after_single_retry() {
    let server = MockServer::start().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&hits);
    Mock::given(method("GET"))
        .and(path("/api/v4/user"))
        .respond_with(move |_req: &Request| {
            seen.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(429).insert_header("Retry-After", "0")
        })
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "token", "acc-1".to_string());
    assert!(
        client.validate_token().await.is_none(),
        "second 429 is not retried again"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 2, "retry-once, no loop");
}

#[tokio::test]
async fn unauthorized_token_returns_none() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/user"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "token", "acc-1".to_string());
    assert!(client.validate_token().await.is_none());
    assert_eq!(client.current_user_id(), None, "no id cached on failure");
}

#[tokio::test]
async fn trailing_slash_is_stripped_from_instance_url() {
    let server = MockServer::start().await;
    // The mock matches the normalised path exactly; an un-stripped trailing
    // slash would produce `//api/v4/user`, miss the mock (404) and yield None.
    Mock::given(method("GET"))
        .and(path("/api/v4/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(user_json(1)))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&format!("{}/", server.uri()), "token", "acc-1".to_string());
    assert!(client.validate_token().await.is_some());

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].url.path(),
        "/api/v4/user",
        "seen path normalised"
    );
}

#[tokio::test]
async fn get_json_sends_query_and_put_json_sends_body() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects"))
        .and(query_param("membership", "true"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{ "id": 9 }])))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/v4/projects/9/merge_requests/3"))
        .and(body_partial_json(json!({ "assignee_ids": [42] })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;

    let client = GitLabClient::new(&server.uri(), "token", "acc-1".to_string());
    let projects: Vec<serde_json::Value> = client
        .get_json("/projects", &[("membership".into(), "true".into())])
        .await
        .expect("get_json parses the body");
    assert_eq!(projects[0]["id"], 9);

    #[derive(serde::Serialize)]
    struct AssignBody<'a> {
        assignee_ids: &'a [i64],
    }
    client
        .put_json(
            "/projects/9/merge_requests/3",
            &AssignBody {
                assignee_ids: &[42],
            },
        )
        .await
        .expect("put_json succeeds on 2xx");
}
