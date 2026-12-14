//! Task 7 — MR enrichment: approval state, approver diff, batched best-effort
//! enrichment and user-mention detection.
//!
//! Reference: `src/main/api/approvals.ts` (`mapApprovals`, `diffApprovers`,
//! `enrichApprovals` batch 5 best-effort), `src/main/api/gitlab.ts:355-375`
//! (`getMRNotes`, `checkUserMentionedInMR`).

use gitlabradar_core::gitlab::enrich::{diff_approvers, enrich_approvals, ApprovalState};
use gitlabradar_core::gitlab::GitLabClient;
use gitlabradar_core::models::{MergeRequest, MergeRequestAuthor, MergeRequestState, UserRole};
use gitlabradar_core::CoreError;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn author_json(id: i64, username: &str) -> Value {
    json!({
        "id": id,
        "username": username,
        "name": username,
        "avatar_url": format!("https://gitlab.example/{username}.png")
    })
}

fn author(id: i64, username: &str) -> MergeRequestAuthor {
    MergeRequestAuthor {
        id,
        username: username.to_string(),
        name: username.to_string(),
        avatar_url: format!("https://gitlab.example/{username}.png"),
    }
}

fn client(server: &MockServer) -> GitLabClient {
    GitLabClient::new(&server.uri(), "token", "acc-1".to_string())
}

/// Minimal in-memory MR with the enrichment targets at their defaults
/// (`approved_by` empty, `approvals_required` 0).
fn mr(project_id: i64, iid: i64) -> MergeRequest {
    MergeRequest {
        id: iid,
        iid,
        title: format!("MR !{iid}"),
        description: String::new(),
        web_url: format!("https://gitlab.example/p{project_id}/-/merge_requests/{iid}"),
        project_id,
        project_name: format!("p{project_id}"),
        project_path: format!("group/p{project_id}"),
        author: author(9, "grace"),
        user_role: UserRole::Author,
        account_id: "acc-1".to_string(),
        state: MergeRequestState::Opened,
        draft: false,
        created_at: "2026-12-01T10:00:00Z".to_string(),
        updated_at: "2026-12-02T10:00:00Z".to_string(),
        source_branch: "feat/x".to_string(),
        target_branch: "main".to_string(),
        merge_status: "can_be_merged".to_string(),
        has_conflicts: false,
        reviewers: Vec::new(),
        assignees: Vec::new(),
        user_notes_count: 0,
        user_mentioned_in_notes: false,
        approved_by: Vec::new(),
        approvals_required: 0,
    }
}

// -- approvals: /approvals JSON -> ApprovalState --

#[tokio::test]
async fn approvals_maps_users_and_required_count() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/7/merge_requests/2/approvals"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "approved_by": [
                { "user": author_json(1, "ada") },
                { "user": author_json(2, "bob") }
            ],
            "approvals_required": 2,
            "approvals_left": 0
        })))
        .mount(&server)
        .await;
    let client = client(&server);

    let state = client.approvals(7, 2).await.unwrap();

    assert_eq!(state.approvals_required, 2);
    assert_eq!(state.approved_by, vec![author(1, "ada"), author(2, "bob")]);
}

#[tokio::test]
async fn approvals_defaults_missing_fields() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/7/merge_requests/2/approvals"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    let client = client(&server);

    let state = client.approvals(7, 2).await.unwrap();

    assert!(state.approved_by.is_empty());
    assert_eq!(state.approvals_required, 0);
}

// -- diff_approvers: only ids missing from prev --

#[test]
fn diff_approvers_returns_only_new_ids() {
    let prev = vec![author(1, "ada"), author(2, "bob")];
    let next = vec![author(2, "bob"), author(3, "carol"), author(4, "dan")];

    assert_eq!(
        diff_approvers(&prev, &next),
        vec![author(3, "carol"), author(4, "dan")]
    );
    assert_eq!(diff_approvers(&[], &next), next);
}

// -- enrich_approvals: batched, best-effort, in place --

#[tokio::test]
async fn enrich_approvals_best_effort_keeps_defaults_on_error() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut mrs = vec![mr(7, 1), mr(8, 2)];

    enrich_approvals(
        &mut mrs,
        |project_id, iid| {
            let calls = Arc::clone(&calls);
            async move {
                calls.lock().unwrap().push((project_id, iid));
                if project_id == 7 {
                    Err(CoreError::Store("boom".into()))
                } else {
                    Ok(ApprovalState {
                        approved_by: vec![author(1, "ada")],
                        approvals_required: 3,
                    })
                }
            }
        },
        5,
    )
    .await;

    assert_eq!(*calls.lock().unwrap(), vec![(7, 1), (8, 2)]);
    // Failing fetch: MR keeps its defaults.
    assert!(mrs[0].approved_by.is_empty());
    assert_eq!(mrs[0].approvals_required, 0);
    // Succeeding fetch: MR is filled in place.
    assert_eq!(mrs[1].approved_by, vec![author(1, "ada")]);
    assert_eq!(mrs[1].approvals_required, 3);
}

#[tokio::test]
async fn enrich_approvals_processes_every_batch() {
    let mut mrs: Vec<_> = (1..=5).map(|i| mr(10 + i, i)).collect();

    enrich_approvals(
        &mut mrs,
        |project_id, iid| async move {
            Ok(ApprovalState {
                approved_by: vec![author(iid, "ada")],
                approvals_required: project_id,
            })
        },
        2,
    )
    .await;

    for (index, mr) in mrs.iter().enumerate() {
        let iid = index as i64 + 1;
        assert_eq!(mr.approved_by, vec![author(iid, "ada")]);
        assert_eq!(mr.approvals_required, 10 + iid);
    }
}

// -- is_user_mentioned: newest 20 notes, non-system, @username substring --

#[tokio::test]
async fn mention_check_ignores_system_notes() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/7/merge_requests/3/notes"))
        .and(query_param("per_page", "20"))
        .and(query_param("sort", "desc"))
        .and(query_param("order_by", "created_at"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            { "system": true, "body": "assigned to @alice" },
            { "system": false, "body": "looks good to me" }
        ])))
        .expect(1)
        .mount(&server)
        .await;
    let client = client(&server);

    let mentioned = client.is_user_mentioned(7, 3, "alice").await;

    assert!(!mentioned);
    server.verify().await;
}

#[tokio::test]
async fn mention_check_matches_at_username_substring() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/7/merge_requests/3/notes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            { "system": false, "body": "cc @alicia, thoughts?" }
        ])))
        .mount(&server)
        .await;
    let client = client(&server);

    assert!(client.is_user_mentioned(7, 3, "ali").await);
}

#[tokio::test]
async fn mention_check_returns_false_on_fetch_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/7/merge_requests/3/notes"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let client = client(&server);

    assert!(!client.is_user_mentioned(7, 3, "alice").await);
}

#[tokio::test]
async fn mr_notes_filters_system_notes_and_falls_back_author_name() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/7/merge_requests/3/notes"))
        .and(query_param("per_page", "20"))
        .and(query_param("sort", "desc"))
        .and(query_param("order_by", "created_at"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {
                "id": 21,
                "system": false,
                "body": "LGTM",
                "author": author_json(4, "alicia"),
                "created_at": "2026-12-02T10:00:00Z"
            },
            {
                "id": 20,
                "system": true,
                "body": "alicia changed target branch",
                "author": author_json(9, "grace"),
                "created_at": "2026-12-01T10:00:00Z"
            },
            {
                "id": 19,
                "system": false,
                "body": "no author name here",
                "author": { "id": 5, "username": "anon", "name": "", "avatar_url": "" },
                "created_at": "2026-12-01T09:00:00Z"
            }
        ])))
        .mount(&server)
        .await;
    let client = client(&server);

    let notes = client.mr_notes(7, 3).await.expect("notes fetch");
    assert_eq!(notes.len(), 2, "system notes are dropped");
    assert_eq!(notes[0].id, 21);
    assert_eq!(notes[0].author.name, "alicia");
    assert_eq!(notes[0].created_at, "2026-12-02T10:00:00Z");
    // TS panel map: `n.author?.name || 'Unknown'`.
    assert_eq!(notes[1].author.name, "Unknown");
    assert_eq!(notes[1].author.username, "anon");
}

#[tokio::test]
async fn mr_notes_surfaces_fetch_errors() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/7/merge_requests/3/notes"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let client = client(&server);

    // Unlike the TS IPC handler (catch → []), the panel needs the error.
    assert!(client.mr_notes(7, 3).await.is_err());
}
