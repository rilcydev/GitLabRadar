//! Task 10 — polling engine: seeding, diff events, tray status, releases
//! limit and the spawned handle.
//!
//! Port evidence for `src/main/services/polling.ts` (whole file) and
//! `src/main/services/notifications.ts:44-241` (diff rules + dedupe sets).

use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde_json::{json, Value};
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use gitlabradar_core::models::{MergeRequest, Pipeline, PipelineStatus, UserRole, ViewMode};
use gitlabradar_core::notifications::{NotifyState, RadarEvent};
use gitlabradar_core::polling::{
    calculate_status, spawn, PollingEngine, RadarSnapshot, TrayStatus,
};
use gitlabradar_core::store::keychain;
use gitlabradar_core::store::{AccountsStore, ConfigStore};

// ---------- wire JSON helpers ----------

fn author_json(id: i64) -> Value {
    json!({
        "id": id,
        "username": format!("user{id}"),
        "name": format!("User {id}"),
        "avatar_url": ""
    })
}

fn user_json() -> Value {
    json!({
        "id": 42,
        "username": "octo",
        "name": "Octo",
        "avatar_url": "",
        "web_url": "https://gitlab.example/octo"
    })
}

fn mr_json(id: i64) -> Value {
    json!({
        "id": id,
        "iid": id,
        "title": format!("MR {id}"),
        "project_id": 10,
        "author": author_json(7),
        "state": "opened",
        "user_notes_count": 0
    })
}

fn project_json() -> Value {
    json!({
        "id": 10,
        "name": "Radar",
        "path_with_namespace": "grp/radar",
        "default_branch": "main",
        "web_url": "https://gitlab.example/grp/radar"
    })
}

fn pipeline_json(id: i64, status: &str) -> Value {
    let now = jiff::Timestamp::now().to_string();
    json!({
        "id": id,
        "status": status,
        "ref": "main",
        "sha": "abc123",
        "web_url": "",
        "project_id": 10,
        "created_at": now,
        "updated_at": now
    })
}

fn release_json(i: i64) -> Value {
    let now = jiff::Timestamp::now().to_string();
    json!({
        "id": i,
        "tag_name": format!("v0.{i}.0"),
        "name": format!("v0.{i}.0"),
        "created_at": now,
        "released_at": now,
        "author": author_json(7)
    })
}

/// Serves a JSON body (array or object) from shared state, honoring
/// `per_page` on arrays the way the real GitLab listing endpoints do.
struct Stateful(Arc<RwLock<Value>>);

impl Respond for Stateful {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body = self.0.read().expect("state lock").clone();
        let per_page: Option<usize> = request
            .url
            .query_pairs()
            .find(|(key, _)| key == "per_page")
            .and_then(|(_, value)| value.parse().ok());
        let body = match (body, per_page) {
            (Value::Array(items), Some(limit)) => {
                Value::Array(items.into_iter().take(limit).collect())
            }
            (body, _) => body,
        };
        ResponseTemplate::new(200).set_body_json(body)
    }
}

fn static_json(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

/// Deletes the account (and its Keychain token) even when an assertion
/// panics mid-test.
struct TokenGuard {
    accounts: Arc<AccountsStore>,
    id: String,
}

impl Drop for TokenGuard {
    fn drop(&mut self) {
        self.accounts.remove(&self.id);
    }
}

/// Deletes a raw Keychain token written for the spawn test.
struct RawTokenGuard(String);

impl Drop for RawTokenGuard {
    fn drop(&mut self) {
        let _ = keychain::delete_token(&self.0);
    }
}

// ---------- fixture ----------

struct Fixture {
    _accounts_guard: TokenGuard,
    accounts: Arc<AccountsStore>,
    config: Arc<ConfigStore>,
    assigned: Arc<RwLock<Value>>,
    running_pipelines: Arc<RwLock<Value>>,
    other_pipelines: Arc<RwLock<Value>>,
    releases: Arc<RwLock<Value>>,
    engine: PollingEngine,
}

async fn fixture(watched: &[i64]) -> Fixture {
    let server = MockServer::start().await;
    let assigned: Arc<RwLock<Value>> = Arc::new(RwLock::new(json!([])));
    let running_pipelines: Arc<RwLock<Value>> = Arc::new(RwLock::new(json!([])));
    let other_pipelines: Arc<RwLock<Value>> = Arc::new(RwLock::new(json!([])));
    let releases: Arc<RwLock<Value>> = Arc::new(RwLock::new(json!([])));

    // Mount order matters where paths overlap: the status-filtered pipeline
    // listings must win over the unfiltered one.
    Mock::given(method("GET"))
        .and(path("/api/v4/user"))
        .respond_with(static_json(user_json()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/merge_requests"))
        .and(query_param("scope", "assigned_to_me"))
        .respond_with(Stateful(Arc::clone(&assigned)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/merge_requests"))
        .and(query_param("scope", "created_by_me"))
        .respond_with(static_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/merge_requests"))
        .and(query_param("reviewer_id", "42"))
        .respond_with(static_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/events"))
        .and(query_param("action", "commented"))
        .respond_with(static_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects"))
        .and(query_param("membership", "true"))
        .respond_with(static_json(json!([{ "id": 10 }])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/10"))
        .respond_with(static_json(project_json()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/10/pipelines"))
        .and(query_param("status", "running"))
        .respond_with(Stateful(Arc::clone(&running_pipelines)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/10/pipelines"))
        .and(query_param("status", "pending"))
        .respond_with(static_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/10/pipelines"))
        .respond_with(Stateful(Arc::clone(&other_pipelines)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex("^/api/v4/projects/10/pipelines/[0-9]+/jobs$"))
        .respond_with(static_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex("^/api/v4/projects/10/pipelines/[0-9]+$"))
        .respond_with(static_json(json!({ "user": author_json(7) })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(
            "^/api/v4/projects/10/merge_requests/[0-9]+/approvals$",
        ))
        .respond_with(static_json(
            json!({ "approved_by": [], "approvals_required": 0 }),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(
            "^/api/v4/projects/10/merge_requests/[0-9]+/notes$",
        ))
        .respond_with(static_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/10/merge_requests"))
        .and(query_param("reviewer_id", "None"))
        .respond_with(static_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/10/releases"))
        .respond_with(Stateful(Arc::clone(&releases)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/10/deployments"))
        .respond_with(static_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/projects/10/repository/tags"))
        .respond_with(static_json(json!([])))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().expect("tempdir");
    let accounts = Arc::new(AccountsStore::with_keychain(dir.path()).expect("accounts store"));
    // add() stores the token in the real Keychain; TokenGuard removes both.
    let account = accounts
        .add("Test", &server.uri(), "test-token")
        .expect("add account");
    let config = Arc::new(ConfigStore::load(dir.path()).expect("config store"));
    config.update(|config| config.watched_project_ids = watched.to_vec());
    let engine = PollingEngine::new(
        Arc::clone(&accounts),
        Arc::clone(&config),
        NotifyState::default(),
    );

    Fixture {
        _accounts_guard: TokenGuard {
            accounts: Arc::clone(&accounts),
            id: account.id,
        },
        accounts,
        config,
        assigned,
        running_pipelines,
        other_pipelines,
        releases,
        engine,
    }
}

impl Fixture {
    fn set_assigned(&self, mrs: Vec<Value>) {
        *self.assigned.write().expect("state lock") = json!(mrs);
    }

    fn set_running(&self, pipelines: Vec<Value>) {
        *self.running_pipelines.write().expect("state lock") = json!(pipelines);
    }

    fn set_other_pipelines(&self, pipelines: Vec<Value>) {
        *self.other_pipelines.write().expect("state lock") = json!(pipelines);
    }

    fn set_releases(&self, releases: Vec<Value>) {
        *self.releases.write().expect("state lock") = json!(releases);
    }

    async fn refresh(&self) -> (RadarSnapshot, Vec<RadarEvent>) {
        self.engine.refresh_with_events().await
    }
}

/// A token that is not a valid HTTP header value must not unwind the untag
/// pass (GitLabClient::new panics on such tokens; collect() pre-validates,
/// collect_untag must too — Task 10 review finding).
#[tokio::test]
async fn untag_pass_skips_invalid_header_token_without_panicking() {
    let fixture = fixture(&[10]).await;
    let bad = fixture
        .accounts
        .add("Bad", "https://gitlab.example", "glpat\ninvalid-header")
        .expect("add bad account");
    let _bad_guard = TokenGuard {
        accounts: Arc::clone(&fixture.accounts),
        id: bad.id.clone(),
    };
    assert!(
        reqwest::header::HeaderValue::from_str("glpat\ninvalid-header").is_err(),
        "test premise: the token is rejected as a header value"
    );

    // Only the bad account is active: the untag pass must run to completion
    // (no panic) and simply skip it — no client built, nothing fetched,
    // nothing auto-excluded, previous state untouched.
    let healthy_id = fixture.accounts.get_all()[0].id.clone();
    fixture
        .accounts
        .update(&healthy_id, |account| account.is_active = false);
    let snapshot = fixture.engine.refresh_untag_once().await;
    assert!(snapshot.untag_projects.is_empty());
    assert_eq!(snapshot.excluded_count, 0);
    assert_eq!(
        fixture.config.get().untag_excluded_project_ids,
        Vec::<i64>::new()
    );

    // The cycle keeps working: with the healthy account back, the pass
    // auto-excludes the tagless watched project as usual, and the radar
    // refresh still runs.
    fixture
        .accounts
        .update(&healthy_id, |account| account.is_active = true);
    let again = fixture.engine.refresh_untag_once().await;
    assert_eq!(
        again.excluded_count, 1,
        "healthy account's pass still auto-excludes the tagless project"
    );

    // Radar side, same account: collect() treats the invalid token as the TS
    // top-level catch — previous data kept, error flagged, gray — and once
    // the bad account is gone the tray recovers.
    let (snapshot, _events) = fixture.refresh().await;
    assert_eq!(snapshot.status, TrayStatus::Gray);
    assert!(
        snapshot
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("Bad"),
        "error names the offending account: {:?}",
        snapshot.error
    );
    fixture
        .accounts
        .update(&bad.id, |account| account.is_active = false);
    let (snapshot, _events) = fixture.refresh().await;
    // Nothing is visible in this fixture, so gray is the correct tray; the
    // recovery signal is the error flag clearing.
    assert_eq!(snapshot.error, None, "tray recovers");
}
// ---------- (a) seeding + (b) disappearance ----------

#[tokio::test]
async fn seeding_poll_emits_nothing_then_new_assigned_mr_emits_exactly_once() {
    let fixture = fixture(&[]).await;
    fixture.set_assigned(vec![mr_json(101)]);

    let (snapshot, events) = fixture.refresh().await;
    assert!(events.is_empty(), "first poll seeds only: {events:?}");
    assert_eq!(snapshot.merge_requests.len(), 1);
    assert_eq!(snapshot.error, None);
    assert_eq!(snapshot.status, TrayStatus::Green, "one visible MR → green");

    fixture.set_assigned(vec![mr_json(101), mr_json(102)]);
    let (_snapshot, events) = fixture.refresh().await;
    assert_eq!(events.len(), 1, "exactly one event: {events:?}");
    assert!(
        matches!(&events[0], RadarEvent::MrAssigned(mr) if mr.id == 102),
        "event is MrAssigned for the new MR: {events:?}"
    );

    // (b) an MR disappearing is NOT an event.
    fixture.set_assigned(vec![mr_json(101)]);
    let (_snapshot, events) = fixture.refresh().await;
    assert!(events.is_empty(), "disappearance emits nothing: {events:?}");
}

// ---------- (c) pipeline transitions + dedupe ----------

#[tokio::test]
async fn pipeline_running_to_failed_emits_failed_exactly_once() {
    let fixture = fixture(&[10]).await;
    fixture.set_running(vec![pipeline_json(1, "running")]);

    let (snapshot, events) = fixture.refresh().await;
    assert!(events.is_empty(), "seeding poll: {events:?}");
    assert_eq!(
        snapshot.status,
        TrayStatus::Orange,
        "visible running → orange"
    );

    fixture.set_running(vec![]);
    fixture.set_other_pipelines(vec![pipeline_json(1, "failed")]);
    let (snapshot, events) = fixture.refresh().await;
    assert_eq!(events.len(), 1, "exactly one failure event: {events:?}");
    assert!(
        matches!(&events[0], RadarEvent::PipelineFailed(pipeline) if pipeline.id == 1),
        "event is PipelineFailed: {events:?}"
    );
    assert_eq!(snapshot.status, TrayStatus::Red, "visible failed → red");

    let (_snapshot, events) = fixture.refresh().await;
    assert!(
        events.is_empty(),
        "dedupe key blocks the repeat notification: {events:?}"
    );
}

// ---------- (d) calculate_status matrix ----------

fn pipe(id: i64, status: PipelineStatus) -> Pipeline {
    Pipeline {
        id,
        status,
        ..Default::default()
    }
}

fn mr_role(id: i64, role: UserRole) -> MergeRequest {
    // MergeRequest is the domain model: no serde container defaults, so
    // every non-Option field must be present.
    serde_json::from_value(json!({
        "id": id,
        "iid": id,
        "title": format!("MR {id}"),
        "description": "",
        "webUrl": "",
        "projectId": 10,
        "projectName": "Radar",
        "projectPath": "grp/radar",
        "author": author_json(7),
        "userRole": role,
        "accountId": "acc",
        "state": "opened",
        "draft": false,
        "createdAt": "2026-12-14T00:00:00Z",
        "updatedAt": "2026-12-14T00:00:00Z",
        "sourceBranch": "main",
        "targetBranch": "main",
        "mergeStatus": "can_be_merged",
        "hasConflicts": false,
        "reviewers": [],
        "assignees": [],
        "userNotesCount": 0
    }))
    .expect("MR from json")
}

#[test]
fn calculate_status_matrix() {
    let failed = pipe(5, PipelineStatus::Failed);
    assert_eq!(
        calculate_status(&[], std::slice::from_ref(&failed), &[], &[]),
        TrayStatus::Red,
        "any visible failed → red"
    );
    // Dismissed failed is not visible: nothing else left → gray.
    assert_eq!(
        calculate_status(&[], &[failed], &[], &[5]),
        TrayStatus::Gray,
        "dismissed failed → not red"
    );

    assert_eq!(
        calculate_status(&[], &[pipe(1, PipelineStatus::Running)], &[], &[]),
        TrayStatus::Orange,
        "visible running → orange"
    );
    // TS parity (polling.ts calculateStatus checks 'running' only):
    // pending does NOT turn the tray orange.
    // NOTE: the task brief guessed "pending-only → Gray (TS parity)", but
    // polling.ts's calculateStatus gives GREEN here: pending is not failed
    // and not running, yet the any-visible-MR/pipeline fallback fires. The
    // "not pending" note in the spec concerns the ORANGE rule only.
    assert_eq!(
        calculate_status(&[], &[pipe(1, PipelineStatus::Pending)], &[], &[]),
        TrayStatus::Green,
        "pending-only → green via the any-visible fallback (TS parity)"
    );

    assert_eq!(
        calculate_status(&[mr_role(1, UserRole::Reviewer)], &[], &[], &[]),
        TrayStatus::Green,
        "reviewer MR → green"
    );
    assert_eq!(
        calculate_status(&[mr_role(1, UserRole::Assignee)], &[], &[], &[]),
        TrayStatus::Green,
        "any visible MR → green"
    );
    assert_eq!(
        calculate_status(&[], &[], &[], &[]),
        TrayStatus::Gray,
        "nothing visible → gray"
    );
    assert_eq!(
        calculate_status(&[mr_role(1, UserRole::Assignee)], &[], &[1], &[]),
        TrayStatus::Gray,
        "dismissed MR is invisible"
    );
}

// ---------- (e) releases limit by view mode ----------

#[tokio::test]
async fn releases_limit_switches_with_view_mode() {
    let fixture = fixture(&[10]).await;
    fixture.set_releases((1..=5).map(release_json).collect());

    let (snapshot, _events) = fixture.refresh().await;
    assert_eq!(
        snapshot.releases.len(),
        3,
        "developer mode fetches 3 releases per project"
    );

    fixture
        .config
        .update(|config| config.view_mode = ViewMode::ProductOwner);
    let (snapshot, _events) = fixture.refresh().await;
    assert_eq!(
        snapshot.releases.len(),
        5,
        "productOwner mode fetches 5 releases per project"
    );
}

// ---------- spawn handle smoke test ----------

#[tokio::test]
async fn spawn_handle_polls_publishes_and_emits_events() {
    let fixture = fixture(&[10]).await;
    fixture.set_assigned(vec![mr_json(900)]);
    let server_uri = fixture.accounts.get_all()[0].instance_url.clone();

    let dir = tempfile::tempdir().expect("tempdir");
    let account_id = "polling-spawn-test-account";
    std::fs::write(
        dir.path().join("accounts.json"),
        json!({
            "accounts": [{
                "id": account_id,
                "name": "Spawn",
                "instanceUrl": server_uri,
                "username": "",
                "avatarUrl": null,
                "isActive": true
            }]
        })
        .to_string(),
    )
    .expect("write accounts.json");
    std::fs::write(
        dir.path().join("config.json"),
        json!({ "refreshInterval": 100, "watchedProjectIds": [10] }).to_string(),
    )
    .expect("write config.json");
    keychain::save_token(account_id, "spawn-token").expect("keychain save");
    let _token_guard = RawTokenGuard(account_id.to_string());

    let handle = spawn(dir.path().to_path_buf());
    let events = handle.events();

    // The interval fires immediately at startup (TS start() → refresh()).
    tokio::time::timeout(Duration::from_secs(10), async {
        // Either independent feed can finish first.
        loop {
            let first = events.recv().await.expect("events channel open");
            assert!(first.is_empty(), "seeding poll emits no events: {first:?}");
            if !handle.snapshot().loading {
                break;
            }
        }
    })
    .await
    .expect("first radar poll within timeout");
    assert_eq!(
        handle.snapshot().merge_requests.len(),
        1,
        "snapshot published before its events are delivered"
    );

    // refresh_now triggers an immediate cycle.
    fixture.set_assigned(vec![mr_json(900), mr_json(901)]);
    handle.refresh_now();
    let deadline = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let poll = events.recv().await.expect("events channel open");
            if !poll.is_empty() {
                break poll;
            }
        }
    })
    .await
    .expect("refresh_now poll within timeout");
    assert!(
        deadline
            .iter()
            .any(|event| matches!(event, RadarEvent::MrAssigned(mr) if mr.id == 901)),
        "refresh_now picked up the new MR: {deadline:?}"
    );
    assert_eq!(handle.snapshot().merge_requests.len(), 2);

    // The interval keeps firing on its own afterwards (100 ms cadence).
    tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("interval tick produces another poll")
        .expect("events channel open");

    // The untag cadence ran at startup too: project 10 has no tags in the
    // fixture, so it is auto-excluded (port of untagPolling.autoExcludeProject).
    let deadline = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if handle.untag_snapshot().excluded_count == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(
        deadline.is_ok(),
        "untag snapshot eventually reports the auto-exclusion"
    );
    handle.stop();

    // The spawn instance loaded its own ConfigStore from the tempdir; the
    // persisted file must carry the auto-exclusion.
    let persisted: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("config.json")).expect("read config"),
    )
    .expect("parse config");
    assert_eq!(
        persisted["untagExcludedProjectIds"],
        json!([10]),
        "auto-exclusion persisted to config: {persisted}"
    );
}

/// The handle's `clear_untag_exclusions()` + `refresh_untag()` pair (TS
/// `clearExclusions()` + `refresh()`, handlers.ts:340-344): the exclusion
/// list empties through the handle, and the control-triggered pass
/// re-evaluates every watched project from scratch — the tagless project
/// is re-auto-excluded (its fetch fails against 127.0.0.1:9, which the
/// untag endpoint degrades to "no tags"; the port refuses instantly, no
/// DNS stall).
#[tokio::test]
async fn clear_exclusions_then_refresh_untag_reruns_the_pass() {
    let dir = tempfile::tempdir().expect("tempdir");
    let account_id = "untag-control-test-account";
    std::fs::write(
        dir.path().join("accounts.json"),
        json!({
            "accounts": [{
                "id": account_id,
                "name": "Untag control",
                "instanceUrl": "http://127.0.0.1:9",
                "username": "",
                "avatarUrl": null,
                "isActive": true
            }]
        })
        .to_string(),
    )
    .expect("write accounts.json");
    std::fs::write(
        dir.path().join("config.json"),
        json!({
            "refreshInterval": 3_600_000,
            "watchedProjectIds": [10],
            "untagExcludedProjectIds": [10]
        })
        .to_string(),
    )
    .expect("write config.json");
    keychain::save_token(account_id, "untag-control-token").expect("keychain save");
    let _token_guard = RawTokenGuard(account_id.to_string());

    let handle = spawn(dir.path().to_path_buf());

    let events = handle.events();
    tokio::time::timeout(Duration::from_secs(5), async {
        for _ in 0..2 {
            events.recv().await.expect("startup update");
        }
    })
    .await
    .expect("both the radar and Untag must wake the UI");
    assert!(!handle.untag_snapshot().loading);
    assert_eq!(
        handle.untag_snapshot().excluded_count,
        1,
        "test premise: the pre-seeded exclusion is counted"
    );

    // The clear empties the engine's own list and persists it.
    handle.clear_untag_exclusions();
    let persisted: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("config.json")).expect("read config"),
    )
    .expect("parse config");
    assert_eq!(
        persisted["untagExcludedProjectIds"],
        json!([]),
        "the clear persists through the engine's own config: {persisted}"
    );

    // The control-triggered pass re-evaluates from scratch: the tagless
    // project is re-auto-excluded (count re-read after the pass, so a
    // wedged pass would never flip this).
    let before = handle.untag_snapshot();
    handle.refresh_untag();
    let batch = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("Untag refresh wakes the UI without waiting for the hourly radar poll")
        .expect("events channel open");
    assert!(batch.is_empty());
    let after = handle.untag_snapshot();
    assert!(!Arc::ptr_eq(&before, &after));
    assert_eq!(after.excluded_count, 1, "tagless project re-excluded");
    handle.stop();
}

#[test]
fn snapshot_starts_loading_until_the_first_poll_publishes() {
    // index.html:2331: isLoading starts true and flips false once the first
    // loadData settles — success OR failure — never flipping back.
    assert!(RadarSnapshot::empty().loading);

    let dir = tempfile::tempdir().expect("tempdir");
    // No accounts → the engine's earliest possible settle (NoAccounts path).
    let accounts = Arc::new(AccountsStore::with_keychain(dir.path()).expect("accounts store"));
    let config = Arc::new(ConfigStore::load(dir.path()).expect("config store"));
    let engine = PollingEngine::new(accounts, config, NotifyState::default());

    let snapshot = futures::executor::block_on(engine.refresh_once());
    assert!(!snapshot.loading);
}

#[tokio::test]
async fn empty_untag_scan_stops_loading_without_accounts_or_watched_projects() {
    let dir = tempfile::tempdir().unwrap();
    let accounts = Arc::new(AccountsStore::with_keychain(dir.path()).unwrap());
    let config = Arc::new(ConfigStore::load(dir.path()).unwrap());
    let engine = PollingEngine::new(accounts, config, NotifyState::default());
    assert!(engine.untag_snapshot().loading);
    assert!(!engine.refresh_untag_once().await.loading);

    let with_account = fixture(&[]).await;
    let scan = with_account.engine.refresh_untag_once().await;
    assert!(!scan.loading);
    assert!(scan.untag_projects.is_empty());
}
