//! Task 8 — Pipelines: batched project pipelines, the active sweep across
//! recent projects, jobs/details enrichment, and the watched/age filters.
//!
//! Reference: `src/main/api/gitlab.ts:395-560` (`getPipelines` per_page=20,
//! `getPipelineJobs` per_page=100, `getPipelineDetails` user,
//! `getUserActivePipelines` running+pending per project) and
//! `src/main/services/polling.ts:157-200` (watched filter, 7-day cap,
//! failed window with `0` = no limit, dedup by id).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use gitlabradar_core::gitlab::pipelines::{
    dedup_by_id, failed_within, failed_within_at, filter_recent, filter_recent_at,
};
use gitlabradar_core::gitlab::GitLabClient;
use gitlabradar_core::models::{JobStatus, Pipeline, PipelineStatus};
use jiff::Timestamp;
use serde_json::{json, Value};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SEVEN_DAYS: u64 = 7 * 24 * 3600;

fn client(server: &MockServer) -> GitLabClient {
    GitLabClient::new(&server.uri(), "token", "acc-1".to_string())
}

/// Response templator that counts hits, to assert exactly-one fetches.
#[derive(Clone)]
struct Counted {
    hits: Arc<AtomicUsize>,
    body: Value,
}

impl wiremock::Respond for Counted {
    fn respond(&self, _request: &wiremock::Request) -> ResponseTemplate {
        self.hits.fetch_add(1, Ordering::Relaxed);
        ResponseTemplate::new(200).set_body_json(self.body.clone())
    }
}

/// Mounts `GET {api_path}?{query}` answering `body`; returns the hit counter.
async fn mock_counted_get(
    server: &MockServer,
    api_path: &str,
    query: &[(&str, &str)],
    body: Value,
) -> Arc<AtomicUsize> {
    let hits = Arc::new(AtomicUsize::new(0));
    let mut mock = Mock::given(method("GET")).and(path(api_path));
    for (key, value) in query {
        mock = mock.and(query_param(*key, *value));
    }
    mock.respond_with(Counted {
        hits: Arc::clone(&hits),
        body,
    })
    .mount(server)
    .await;
    hits
}

/// Mounts `GET {api_path}?{query}` answering `body` with a plain template.
async fn mock_get(server: &MockServer, api_path: &str, query: &[(&str, &str)], body: Value) {
    let mut mock = Mock::given(method("GET")).and(path(api_path));
    for (key, value) in query {
        mock = mock.and(query_param(*key, *value));
    }
    mock.respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

/// `now - secs`, so tests control freshness against the real clock.
fn ago(now: Timestamp, secs: u64) -> Timestamp {
    now.checked_sub(Duration::from_secs(secs)).unwrap()
}

/// RFC 3339 rendering of `now - secs`, round-trips through the wire.
fn ago_str(now: Timestamp, secs: u64) -> String {
    ago(now, secs).to_string()
}

/// GitLab listing entry for `/projects/{id}/pipelines`.
fn pipeline_json(id: i64, project_id: i64, status: &str, created_at: &str) -> Value {
    json!({
        "id": id,
        "status": status,
        "ref": "main",
        "sha": format!("sha{id}"),
        "web_url": format!("https://gitlab.example/p/-/pipelines/{id}"),
        "project_id": project_id,
        "created_at": created_at,
        "updated_at": created_at,
        "source": "push"
    })
}

fn project_json(id: i64, name: &str, path: &str) -> Value {
    json!({ "id": id, "name": name, "path_with_namespace": path })
}

/// Domain pipeline for the pure-filter tests; only the compared fields set.
fn pipe(id: i64, project_id: i64, status: PipelineStatus, created_at: Timestamp) -> Pipeline {
    Pipeline {
        id,
        status,
        project_id,
        created_at: created_at.to_string(),
        ..Pipeline::default()
    }
}

// -- pipelines: /projects/{p}/pipelines?per_page=20 -> Vec<Pipeline> --

#[tokio::test]
async fn pipelines_maps_batch_with_single_project_call() {
    let server = MockServer::start().await;
    let fresh = ago_str(Timestamp::now(), 3600);
    mock_get(
        &server,
        "/api/v4/projects/7/pipelines",
        &[("per_page", "20")],
        json!([
            pipeline_json(1, 7, "running", &fresh),
            pipeline_json(2, 7, "success", &fresh)
        ]),
    )
    .await;
    let project_hits = mock_counted_get(
        &server,
        "/api/v4/projects/7",
        &[],
        project_json(7, "Radar", "grp/radar"),
    )
    .await;

    let pipes = client(&server).pipelines(7, None).await;

    assert_eq!(pipes.len(), 2);
    assert_eq!(pipes[0].id, 1);
    assert_eq!(pipes[0].status, PipelineStatus::Running);
    assert_eq!(pipes[0].r#ref, "main");
    assert_eq!(pipes[0].sha, "sha1");
    assert_eq!(pipes[0].web_url, "https://gitlab.example/p/-/pipelines/1");
    assert_eq!(pipes[0].project_id, 7);
    assert_eq!(pipes[0].project_name, "Radar");
    assert_eq!(pipes[0].project_path, "grp/radar");
    assert_eq!(pipes[0].account_id, "acc-1");
    assert_eq!(pipes[0].created_at, fresh);
    assert_eq!(pipes[1].status, PipelineStatus::Success);
    assert!(pipes[1].jobs.is_none());
    assert!(pipes[1].user.is_none());
    assert_eq!(
        project_hits.load(Ordering::Relaxed),
        1,
        "one get_project fills the whole batch"
    );
}

#[tokio::test]
async fn pipelines_forwards_optional_status_filter() {
    let server = MockServer::start().await;
    let fresh = ago_str(Timestamp::now(), 60);
    // The status query param is part of the matcher: a client that drops it
    // gets a 404 and an empty result, failing the assertion below.
    mock_get(
        &server,
        "/api/v4/projects/7/pipelines",
        &[("per_page", "20"), ("status", "running")],
        json!([pipeline_json(1, 7, "running", &fresh)]),
    )
    .await;

    let pipes = client(&server).pipelines(7, Some("running")).await;

    assert_eq!(pipes.len(), 1);
    assert_eq!(pipes[0].status, PipelineStatus::Running);
}

#[tokio::test]
async fn pipelines_degrades_to_empty_on_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/7/pipelines"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let pipes = client(&server).pipelines(7, None).await;

    assert!(pipes.is_empty());
}

// -- user_active_pipelines: running+pending sweep over recent projects --

#[tokio::test]
async fn user_active_pipelines_sweeps_running_and_pending_per_project() {
    let server = MockServer::start().await;
    let now = Timestamp::now();
    let fresh = ago_str(now, 3600);
    mock_get(
        &server,
        "/api/v4/projects",
        &[
            ("membership", "true"),
            ("order_by", "last_activity_at"),
            ("per_page", "50"),
        ],
        json!([
            project_json(11, "Alpha", "grp/alpha"),
            project_json(22, "Beta", "grp/beta")
        ]),
    )
    .await;
    let p11_running_hits = mock_counted_get(
        &server,
        "/api/v4/projects/11/pipelines",
        &[("status", "running"), ("per_page", "10")],
        json!([pipeline_json(1, 11, "running", &fresh)]),
    )
    .await;
    let p11_pending_hits = mock_counted_get(
        &server,
        "/api/v4/projects/11/pipelines",
        &[("status", "pending"), ("per_page", "10")],
        json!([pipeline_json(2, 11, "pending", &fresh)]),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/22/pipelines",
        &[("status", "running"), ("per_page", "10")],
        json!([]),
    )
    .await;
    let p22_pending_hits = mock_counted_get(
        &server,
        "/api/v4/projects/22/pipelines",
        &[("status", "pending"), ("per_page", "10")],
        json!([pipeline_json(3, 22, "pending", &fresh)]),
    )
    .await;

    let pipes = client(&server).user_active_pipelines().await;

    let mut ids: Vec<i64> = pipes.iter().map(|p| p.id).collect();
    ids.sort_unstable();
    assert_eq!(ids, [1, 2, 3]);
    assert_eq!(pipes[0].project_name, "Alpha");
    assert_eq!(pipes[0].project_path, "grp/alpha");
    assert_eq!(p11_running_hits.load(Ordering::Relaxed), 1, "running seen");
    assert_eq!(p11_pending_hits.load(Ordering::Relaxed), 1, "pending seen");
    assert_eq!(p22_pending_hits.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn user_active_pipelines_drops_project_when_one_side_fails() {
    let server = MockServer::start().await;
    let fresh = ago_str(Timestamp::now(), 3600);
    mock_get(
        &server,
        "/api/v4/projects",
        &[
            ("membership", "true"),
            ("order_by", "last_activity_at"),
            ("per_page", "50"),
        ],
        json!([
            project_json(11, "Alpha", "grp/alpha"),
            project_json(22, "Beta", "grp/beta")
        ]),
    )
    .await;
    // TS wraps the running+pending pair in one try/catch: a failing side
    // drops the whole project's contribution.
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/11/pipelines"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    mock_get(
        &server,
        "/api/v4/projects/22/pipelines",
        &[("status", "running"), ("per_page", "10")],
        json!([pipeline_json(9, 22, "running", &fresh)]),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/22/pipelines",
        &[("status", "pending"), ("per_page", "10")],
        json!([]),
    )
    .await;

    let pipes = client(&server).user_active_pipelines().await;

    let ids: Vec<i64> = pipes.iter().map(|p| p.id).collect();
    assert_eq!(ids, [9]);
}

/// The polling composition (polling.ts:157-177): the sweep feeds
/// `filter_recent`, which keeps only watched projects and drops stuck
/// running/pending pipelines older than the 7-day cap.
#[tokio::test]
async fn active_flow_keeps_only_watched_and_drops_eight_day_old_running() {
    let server = MockServer::start().await;
    let now = Timestamp::now();
    mock_get(
        &server,
        "/api/v4/projects",
        &[
            ("membership", "true"),
            ("order_by", "last_activity_at"),
            ("per_page", "50"),
        ],
        json!([project_json(11, "Alpha", "grp/alpha")]),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/11/pipelines",
        &[("status", "running"), ("per_page", "10")],
        json!([
            pipeline_json(1, 11, "running", &ago_str(now, 3600)),
            pipeline_json(2, 11, "running", &ago_str(now, 8 * 24 * 3600))
        ]),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/11/pipelines",
        &[("status", "pending"), ("per_page", "10")],
        json!([]),
    )
    .await;

    let active = client(&server).user_active_pipelines().await;
    assert_eq!(active.len(), 2, "sweep itself is unfiltered");

    let recent = filter_recent(&active, &[11], Duration::from_secs(SEVEN_DAYS));

    let ids: Vec<i64> = recent.iter().map(|p| p.id).collect();
    assert_eq!(ids, [1], "8-day-old running dropped, watched kept");
}

// -- filter_recent: watched set + age cap --

#[test]
fn filter_recent_keeps_only_watched_and_fresh() {
    let now = Timestamp::now();
    let fresh = pipe(1, 7, PipelineStatus::Running, ago(now, 6 * 24 * 3600));
    let stale = pipe(2, 7, PipelineStatus::Running, ago(now, 8 * 24 * 3600));
    let stranger = pipe(3, 99, PipelineStatus::Running, ago(now, 3600));
    let pending = pipe(4, 7, PipelineStatus::Pending, ago(now, 3600));

    let out = filter_recent(
        &[fresh, stale, stranger, pending],
        &[7],
        Duration::from_secs(SEVEN_DAYS),
    );

    let ids: Vec<i64> = out.iter().map(|p| p.id).collect();
    assert_eq!(ids, [1, 4]);
}

#[test]
fn filter_recent_keeps_exactly_at_limit_and_drops_older_and_unparseable() {
    let now = Timestamp::now();
    let max = Duration::from_secs(SEVEN_DAYS);
    let at_limit = pipe(1, 7, PipelineStatus::Running, ago(now, SEVEN_DAYS));
    let one_ns_older = pipe(
        2,
        7,
        PipelineStatus::Running,
        ago(now, SEVEN_DAYS)
            .checked_sub(Duration::from_nanos(1))
            .unwrap(),
    );
    let mut unparseable = pipe(3, 7, PipelineStatus::Running, now);
    unparseable.created_at = "not-a-timestamp".to_string();

    let out = filter_recent_at(&[at_limit, one_ns_older, unparseable], &[7], max, now);

    let ids: Vec<i64> = out.iter().map(|p| p.id).collect();
    // Boundary is inclusive (TS `pipelineAge <= maxRunningAgeMs`); an
    // unparseable created_at counts as expired (TS `NaN <= x` is false).
    assert_eq!(ids, [1]);
}

// -- failed_within: failed status + optional age window --

#[test]
fn failed_within_keeps_only_failed_within_window() {
    let now = Timestamp::now();
    let recent_failed = pipe(1, 7, PipelineStatus::Failed, ago(now, 3600));
    let fresh_success = pipe(2, 7, PipelineStatus::Success, ago(now, 3600));
    let old_failed = pipe(3, 7, PipelineStatus::Failed, ago(now, 25 * 3600));
    let mut unparseable = pipe(4, 7, PipelineStatus::Failed, now);
    unparseable.created_at = "not-a-timestamp".to_string();

    let out = failed_within(&[recent_failed, fresh_success, old_failed, unparseable], 24);

    let ids: Vec<i64> = out.iter().map(|p| p.id).collect();
    assert_eq!(ids, [1]);
}

#[test]
fn failed_within_zero_disables_limit_even_for_unparseable() {
    let now = Timestamp::now();
    let ancient = pipe(1, 7, PipelineStatus::Failed, ago(now, 100 * 24 * 3600));
    let mut unparseable = pipe(2, 7, PipelineStatus::Failed, now);
    unparseable.created_at = "not-a-timestamp".to_string();
    let success = pipe(3, 7, PipelineStatus::Success, now);

    let out = failed_within(&[ancient, unparseable, success], 0);

    let ids: Vec<i64> = out.iter().map(|p| p.id).collect();
    // TS checks `maxAgeHours === 0` before parsing createdAt, so a failed
    // pipeline with an unparseable date survives the no-limit case too.
    assert_eq!(ids, [1, 2]);
}

#[test]
fn failed_within_keeps_exactly_at_limit() {
    let now = Timestamp::now();
    let at_limit = pipe(1, 7, PipelineStatus::Failed, ago(now, 3600));
    let one_ns_older = pipe(
        2,
        7,
        PipelineStatus::Failed,
        ago(now, 3600).checked_sub(Duration::from_nanos(1)).unwrap(),
    );

    let out = failed_within_at(&[at_limit, one_ns_older], 1, now);

    let ids: Vec<i64> = out.iter().map(|p| p.id).collect();
    assert_eq!(
        ids,
        [1],
        "TS `pipelineAge <= maxAgeMs`: exactly-at-limit kept"
    );
}

// -- dedup_by_id: JS Map semantics --

#[test]
fn dedup_by_id_keeps_last_value_at_first_position() {
    let now = Timestamp::now();
    let first = pipe(1, 7, PipelineStatus::Running, ago(now, 3600));
    let other = pipe(2, 8, PipelineStatus::Failed, ago(now, 3600));
    let duplicate = pipe(1, 7, PipelineStatus::Success, ago(now, 60));

    let out = dedup_by_id(vec![first, other, duplicate]);

    assert_eq!(out.len(), 2);
    assert_eq!(out[0].id, 1);
    assert_eq!(
        out[0].status,
        PipelineStatus::Success,
        "later entry wins (Map.set)"
    );
    assert_eq!(out[1].id, 2);
}

// -- pipeline_jobs: /projects/{p}/pipelines/{id}/jobs?per_page=100 --

#[tokio::test]
async fn pipeline_jobs_maps_fields() {
    let server = MockServer::start().await;
    mock_get(
        &server,
        "/api/v4/projects/7/pipelines/99/jobs",
        &[("per_page", "100")],
        json!([{
            "id": 5,
            "name": "build",
            "stage": "test",
            "status": "success",
            "web_url": "https://gitlab.example/p/-/jobs/5",
            "duration": 12.5,
            "started_at": "2026-12-14T00:00:00Z",
            "finished_at": null
        }]),
    )
    .await;

    let jobs = client(&server).pipeline_jobs(7, 99).await;

    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].id, 5);
    assert_eq!(jobs[0].name, "build");
    assert_eq!(jobs[0].stage, "test");
    assert_eq!(jobs[0].status, JobStatus::Success);
    assert_eq!(jobs[0].web_url, "https://gitlab.example/p/-/jobs/5");
    assert_eq!(jobs[0].duration, Some(12.5));
    assert_eq!(jobs[0].started_at.as_deref(), Some("2026-12-14T00:00:00Z"));
    assert_eq!(jobs[0].finished_at, None);
}

#[tokio::test]
async fn pipeline_jobs_degrades_to_empty_on_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/7/pipelines/99/jobs"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let jobs = client(&server).pipeline_jobs(7, 99).await;

    assert!(jobs.is_empty());
}

// -- pipeline_with_jobs: jobs + details user, both best-effort --

#[tokio::test]
async fn pipeline_with_jobs_fills_jobs_and_user() {
    let server = MockServer::start().await;
    mock_get(
        &server,
        "/api/v4/projects/7/pipelines/99/jobs",
        &[("per_page", "100")],
        json!([{
            "id": 5,
            "name": "build",
            "stage": "test",
            "status": "running",
            "web_url": "https://gitlab.example/p/-/jobs/5"
        }]),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/7/pipelines/99",
        &[],
        json!({
            "id": 99,
            "user": {
                "id": 42,
                "username": "ada",
                "name": "Ada",
                "avatar_url": "https://gitlab.example/ada.png"
            }
        }),
    )
    .await;

    let out = client(&server)
        .pipeline_with_jobs(pipe(99, 7, PipelineStatus::Running, Timestamp::now()))
        .await;

    let jobs = out.jobs.expect("jobs filled");
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].id, 5);
    let user = out.user.expect("details user filled");
    assert_eq!(user.id, 42);
    assert_eq!(user.username, "ada");
}

#[tokio::test]
async fn pipeline_with_jobs_details_failure_keeps_jobs() {
    let server = MockServer::start().await;
    mock_get(
        &server,
        "/api/v4/projects/7/pipelines/99/jobs",
        &[("per_page", "100")],
        json!([{
            "id": 5,
            "name": "build",
            "stage": "test",
            "status": "running",
            "web_url": "https://gitlab.example/p/-/jobs/5"
        }]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/7/pipelines/99"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let out = client(&server)
        .pipeline_with_jobs(pipe(99, 7, PipelineStatus::Running, Timestamp::now()))
        .await;

    assert_eq!(out.jobs.expect("jobs survive a details failure").len(), 1);
    assert!(out.user.is_none(), "failed details leave user empty");
}
