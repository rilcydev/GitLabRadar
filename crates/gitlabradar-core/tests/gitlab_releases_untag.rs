//! Task 9 — Releases, deployments, untag: release listing with the TS id
//! hash, per-tag deployment filtering, the untag flow (latest tag, ref
//! comparison, top-20 commits), and the project lookups (search, groups,
//! group projects, members).
//!
//! Reference: `src/main/api/gitlab.ts:442-530` (`getReleases` with the id
//! hash at :453-457, `getDeploymentsForTag`, `getReleasesWithDeployments`),
//! `:616-676` (`getLatestTag`, `compareRefs`, `getUntagInfo`), `:678-730`
//! (`searchProjects`, `getGroups`, `getGroupProjects`) and `:276-292`
//! (`getProjectMembers`).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use gitlabradar_core::gitlab::releases::release_id;
use gitlabradar_core::gitlab::GitLabClient;
use gitlabradar_core::models::{DeploymentStatus, PipelineUser};
use serde_json::{json, Value};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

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

fn project_json(id: i64, name: &str, path: &str, default_branch: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "name_with_namespace": format!("Acme / {name}"),
        "path_with_namespace": format!("acme/{path}"),
        "web_url": format!("https://gitlab.example/acme/{path}"),
        "default_branch": default_branch,
        "namespace": { "id": 1, "name": "Acme", "path": "acme", "kind": "group" }
    })
}

/// Release entry; `name`/`_links` omitted entirely when `None`.
fn release_json(tag: &str, name: Option<&str>, links_self: Option<&str>) -> Value {
    let mut body = json!({
        "id": 501,
        "tag_name": tag,
        "description": "notes",
        "released_at": "2026-01-02T10:00:00Z",
        "created_at": "2026-01-01T09:00:00Z",
        "author": { "id": 3, "username": "ada", "name": "Ada", "avatar_url": "a.png" }
    });
    if let Some(name) = name {
        body["name"] = json!(name);
    }
    if let Some(self_url) = links_self {
        body["_links"] = json!({ "self": self_url });
    }
    body
}

/// Deployment entry; `deployable`/`environment`/`user` omitted when `None`.
fn deployment_json(
    id: i64,
    status: &str,
    deployable: Option<(&str, bool)>,
    environment: Option<&str>,
    user: Option<&str>,
    updated_at: &str,
) -> Value {
    let mut body = json!({
        "id": id,
        "status": status,
        "created_at": "2026-02-01T00:00:00Z",
        "updated_at": updated_at,
    });
    if let Some((tag_ref, is_tag)) = deployable {
        body["deployable"] = json!({ "id": id + 1, "ref": tag_ref, "tag": is_tag });
    }
    if let Some(name) = environment {
        body["environment"] = json!({ "id": 1, "name": name, "external_url": null });
    }
    if let Some(username) = user {
        body["user"] =
            json!({ "id": 4, "username": username, "name": "Bob", "avatar_url": "b.png" });
    }
    body
}

/// Tag entry for `/repository/tags`.
fn tag_json(name: &str, committed_date: &str) -> Value {
    json!({
        "name": name,
        "message": format!("tag {name}"),
        "target": "abc123",
        "commit": {
            "id": "abc123def456",
            "short_id": "abc123de",
            "title": "Tag point",
            "created_at": committed_date,
            "parent_ids": [],
            "message": "Tag point",
            "author_name": "Ada",
            "author_email": "ada@example.com",
            "authored_date": committed_date,
            "committer_name": "Ada",
            "committer_email": "ada@example.com",
            "committed_date": committed_date
        },
        "release": null,
        "protected": false
    })
}

// -- release_id: the TS hash over `${projectId}-${tag_name}` --

#[test]
fn release_id_pins_the_ts_hash_literals() {
    // TS formula (gitlab.ts:453-457):
    //   uniqueKey = `${projectId}-${tag_name}`
    //   hash = uniqueKey.split('').reduce((acc, ch) => ((acc << 5) - acc) + ch.charCodeAt(0), 0)
    //   uniqueId = Math.abs(hash)   — `<<` is a 32-bit signed shift.
    //
    // Hand-run for (42, "v1.0.0"), key "42-v1.0.0" (acc after each char;
    // `x<<5` denotes the int32-wrapped shift):
    //   '4' (52):  0<<5  - 0         + 52  = 52
    //   '2' (50):  52<<5 - 52        + 50  = 1662
    //   '-' (45):  1662<<5 - 1662    + 45  = 51_567
    //   'v' (118): 51_567<<5 - 51_567   + 118 = 1_598_695
    //   '1' (49):  1_598_695<<5 - 1_598_695 + 49  = 49_559_594
    //   '.' (46):  49_559_594<<5 - 49_559_594 + 46  = 1_536_347_460
    //   '0' (48):  1_536_347_460<<5 wraps to 1_918_478_464 - 1_536_347_460 + 48 = 382_131_052
    //   '.' (46):  382_131_052<<5 wraps to -656_708_224 - 382_131_052 + 46 = -1_038_839_230
    //   '0' (48):  -1_038_839_230<<5 wraps to 1_116_883_008 + 1_038_839_230 + 48 = 2_155_722_286
    //   Math.abs(-…) — the final acc is positive: 2_155_722_286
    assert_eq!(release_id(42, "v1.0.0"), 2_155_722_286);
    assert_eq!(release_id(42, "v0.9.0"), 2_154_807_414);
    assert_eq!(release_id(7, "v2.3.1"), 1_779_117_338);
    assert_eq!(release_id(1, "release-candidate-2024"), 711_140_692);
    // Empty tag: key "5-" → '5'(53)=53, '-'(45): 53<<5 - 53 + 45 = 1688.
    assert_eq!(release_id(5, ""), 1688);
    // Astral-plane char: JS `.split('')` iterates UTF-16 code units, so the
    // rocket emoji hashes as its two surrogate halves (0xD83D, 0xDE80).
    assert_eq!(release_id(42, "v1-🚀"), 1_037_068_698);
}

// -- releases: /projects/{p}/releases?per_page&page&order_by&sort --

#[tokio::test]
async fn releases_map_with_hashed_ids_and_project_info() {
    let server = MockServer::start().await;
    mock_get(
        &server,
        "/api/v4/projects/42/releases",
        &[
            ("per_page", "5"),
            ("page", "1"),
            ("order_by", "released_at"),
            ("sort", "desc"),
        ],
        json!([
            release_json(
                "v1.0.0",
                Some("First stable"),
                Some("https://gitlab.example/acme/radar/-/releases/v1.0.0"),
            ),
            release_json("v0.9.0", None, None),
        ]),
    )
    .await;
    let project_hits = mock_counted_get(
        &server,
        "/api/v4/projects/42",
        &[],
        project_json(42, "radar", "radar", "main"),
    )
    .await;

    let releases = client(&server).releases(42, 5, 1).await;

    assert_eq!(releases.len(), 2);
    assert_eq!(releases[0].id, 2_155_722_286);
    assert_eq!(releases[0].tag_name, "v1.0.0");
    assert_eq!(releases[0].name, "First stable");
    assert_eq!(releases[0].description, "notes");
    assert_eq!(releases[0].released_at, "2026-01-02T10:00:00Z");
    assert_eq!(releases[0].created_at, "2026-01-01T09:00:00Z");
    assert_eq!(
        releases[0].web_url,
        "https://gitlab.example/acme/radar/-/releases/v1.0.0"
    );
    assert_eq!(releases[0].project_id, 42);
    assert_eq!(releases[0].project_name, "radar");
    assert_eq!(releases[0].project_path, "acme/radar");
    assert_eq!(releases[0].author.username, "ada");
    assert_eq!(releases[0].account_id, "acc-1");
    assert!(releases[0].deployments.is_none());
    // Empty `name` falls back to the tag (TS `release.name || release.tag_name`);
    // missing `_links` yields an empty web URL (TS `_links?.self || ''`).
    assert_eq!(releases[1].id, 2_154_807_414);
    assert_eq!(releases[1].tag_name, "v0.9.0");
    assert_eq!(releases[1].name, "v0.9.0");
    assert_eq!(releases[1].web_url, "");
    assert_eq!(releases[1].project_name, "radar");
    // One shared get_project for the whole listing (TS: fetched once).
    assert_eq!(project_hits.load(Ordering::Relaxed), 1);
}

// -- deployments_for_tag: /projects/{p}/deployments?per_page=20&order_by=created_at&sort=desc --

#[tokio::test]
async fn deployments_filter_keeps_only_matching_tag_runs() {
    let server = MockServer::start().await;
    mock_get(
        &server,
        "/api/v4/projects/7/deployments",
        &[
            ("per_page", "20"),
            ("order_by", "created_at"),
            ("sort", "desc"),
        ],
        json!([
            deployment_json(
                900,
                "success",
                Some(("v2.3.1", true)),
                Some("staging"),
                Some("bob"),
                "2026-02-01T01:00:00Z",
            ),
            // Same ref but a branch deploy, not a tag deploy → dropped.
            deployment_json(
                911,
                "success",
                Some(("v2.3.1", false)),
                Some("staging"),
                Some("bob"),
                "2026-02-01T02:00:00Z",
            ),
            // Tag deploy of another release → dropped.
            deployment_json(
                921,
                "success",
                Some(("other", true)),
                Some("staging"),
                Some("bob"),
                "2026-02-01T03:00:00Z",
            ),
            // No deployable at all → dropped.
            deployment_json(
                931,
                "running",
                None,
                Some("staging"),
                Some("bob"),
                "2026-02-01T04:00:00Z"
            ),
            // Matching, without environment/user → 'production' default.
            deployment_json(
                902,
                "created",
                Some(("v2.3.1", true)),
                None,
                None,
                "2026-02-03T01:00:00Z"
            ),
        ]),
    )
    .await;

    let deployments = client(&server).deployments_for_tag(7, "v2.3.1").await;

    assert_eq!(deployments.len(), 2);
    assert_eq!(deployments[0].id, 900);
    assert_eq!(deployments[0].status, DeploymentStatus::Success);
    assert_eq!(deployments[0].environment, "staging");
    assert_eq!(
        deployments[0].deployed_at.as_deref(),
        Some("2026-02-01T01:00:00Z")
    );
    assert_eq!(deployments[0].web_url, "");
    let triggered = deployments[0].triggered_by.as_ref().unwrap();
    assert_eq!(triggered.username, "bob");
    assert_eq!(triggered.name, "Bob");
    assert_eq!(triggered.avatar_url, "b.png");
    assert_eq!(deployments[1].id, 902);
    assert_eq!(deployments[1].status, DeploymentStatus::Created);
    assert_eq!(deployments[1].environment, "production");
    assert!(deployments[1].triggered_by.is_none());
}

// -- releases_with_deployments: releases + per-release deployments --

#[tokio::test]
async fn releases_with_deployments_attaches_per_release() {
    let server = MockServer::start().await;
    mock_get(
        &server,
        "/api/v4/projects/42/releases",
        &[
            ("per_page", "2"),
            ("page", "1"),
            ("order_by", "released_at"),
            ("sort", "desc"),
        ],
        json!([
            release_json("v1.0.0", Some("First stable"), None),
            release_json("v0.9.0", None, None),
        ]),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/42/deployments",
        &[
            ("per_page", "20"),
            ("order_by", "created_at"),
            ("sort", "desc"),
        ],
        json!([
            deployment_json(
                900,
                "success",
                Some(("v1.0.0", true)),
                Some("staging"),
                Some("bob"),
                "2026-02-01T01:00:00Z",
            ),
            deployment_json(
                910,
                "success",
                Some(("v0.9.0", true)),
                Some("production"),
                Some("bob"),
                "2026-02-02T01:00:00Z",
            ),
            // Noise the filter must drop for both releases.
            deployment_json(
                920,
                "success",
                Some(("v0.9.0", false)),
                Some("staging"),
                Some("bob"),
                "2026-02-03T01:00:00Z",
            ),
            deployment_json(
                930,
                "success",
                Some(("unrelated", true)),
                Some("staging"),
                Some("bob"),
                "2026-02-04T01:00:00Z",
            ),
        ]),
    )
    .await;

    let releases = client(&server).releases_with_deployments(42, 2, 1).await;

    assert_eq!(releases.len(), 2);
    assert_eq!(releases[0].id, 2_155_722_286);
    assert_eq!(releases[0].tag_name, "v1.0.0");
    let first = releases[0].deployments.as_ref().unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].id, 900);
    assert_eq!(first[0].environment, "staging");
    let second = releases[1].deployments.as_ref().unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].id, 910);
    assert_eq!(second[0].environment, "production");
}

// -- untag_info --

#[tokio::test]
async fn untag_info_returns_none_without_tags() {
    let server = MockServer::start().await;
    mock_get(
        &server,
        "/api/v4/projects/42",
        &[],
        project_json(42, "radar", "radar", "main"),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/42/repository/tags",
        &[("order_by", "updated"), ("sort", "desc"), ("per_page", "1")],
        json!([]),
    )
    .await;

    assert!(client(&server).untag_info(42).await.is_none());
}

#[tokio::test]
async fn untag_info_returns_none_when_no_commits_ahead() {
    let server = MockServer::start().await;
    mock_get(
        &server,
        "/api/v4/projects/42",
        &[],
        project_json(42, "radar", "radar", "main"),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/42/repository/tags",
        &[("order_by", "updated"), ("sort", "desc"), ("per_page", "1")],
        json!([tag_json("v3.0.0", "2026-03-01T00:00:00Z")]),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/42/repository/compare",
        &[("from", "v3.0.0"), ("to", "main")],
        json!({
            "commit": null,
            "commits": [],
            "diffs": [],
            "compare_timeout": false,
            "compare_same_ref": false
        }),
    )
    .await;

    assert!(client(&server).untag_info(42).await.is_none());
}

#[tokio::test]
async fn untag_info_caps_commits_at_20_and_fills_fields() {
    let server = MockServer::start().await;
    let project_hits = mock_counted_get(
        &server,
        "/api/v4/projects/42",
        &[],
        project_json(42, "radar", "radar", "main"),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/42/repository/tags",
        &[("order_by", "updated"), ("sort", "desc"), ("per_page", "1")],
        json!([tag_json("v3.0.0", "2026-03-01T00:00:00Z")]),
    )
    .await;
    // 25 commits ahead — the info caps the listing at 20 but reports the
    // full ahead count. Commit 5 omits `committed_date`, falling back to
    // `created_at` (TS `c.committed_date || c.created_at`).
    let commits: Vec<Value> = (0..25)
        .map(|i| {
            let mut commit = json!({
                "id": format!("sha{i:040}"),
                "short_id": format!("sha{i:08}"),
                "title": format!("commit {i}"),
                "author_name": format!("Author {i}"),
                "author_email": "dev@example.com",
                "created_at": format!("2026-02-{:02}T00:00:00Z", i + 1),
                "committed_date": format!("2026-03-{:02}T00:00:00Z", i + 1),
                "message": format!("commit {i}\n"),
            });
            if i == 5 {
                commit.as_object_mut().unwrap().remove("committed_date");
            }
            commit
        })
        .collect();
    mock_get(
        &server,
        "/api/v4/projects/42/repository/compare",
        &[("from", "v3.0.0"), ("to", "main")],
        json!({
            "commit": null,
            "commits": commits,
            "diffs": [],
            "compare_timeout": false,
            "compare_same_ref": false
        }),
    )
    .await;

    let info = client(&server).untag_info(42).await.expect("untag info");

    assert_eq!(info.project_id, 42);
    assert_eq!(info.project_name, "radar");
    assert_eq!(info.project_path, "acme/radar");
    assert_eq!(info.project_web_url, "https://gitlab.example/acme/radar");
    assert_eq!(info.default_branch, "main");
    assert_eq!(info.last_tag_name, "v3.0.0");
    assert_eq!(info.last_tag_date, "2026-03-01T00:00:00Z");
    // Full ahead count, not the capped listing size.
    assert_eq!(info.commits_ahead, 25);
    assert_eq!(info.commits.len(), 20);
    assert_eq!(info.commits[0].id, format!("sha{0:040}", 0));
    assert_eq!(info.commits[0].short_id, "sha00000000");
    assert_eq!(info.commits[0].title, "commit 0");
    assert_eq!(info.commits[0].author_name, "Author 0");
    // committed_date → created_at fallback.
    assert_eq!(info.commits[5].committed_date, "2026-02-06T00:00:00Z");
    // lastCommitDate is the LAST listed commit's date (TS: commits non-empty
    // here, so the tag-date fallback branch is unreachable).
    assert_eq!(info.last_commit_date, "2026-03-20T00:00:00Z");
    assert_eq!(info.account_id, "acc-1");
    // One get_project per untag_info (TS: single getProject call).
    assert_eq!(project_hits.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn untag_info_defaults_branch_to_main() {
    let server = MockServer::start().await;
    mock_get(
        &server,
        "/api/v4/projects/42",
        &[],
        project_json(42, "radar", "radar", ""),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/projects/42/repository/tags",
        &[("order_by", "updated"), ("sort", "desc"), ("per_page", "1")],
        json!([tag_json("v3.0.0", "2026-03-01T00:00:00Z")]),
    )
    .await;
    // `to=main` pinned: an empty branch sent instead would 404 → None.
    mock_get(
        &server,
        "/api/v4/projects/42/repository/compare",
        &[("from", "v3.0.0"), ("to", "main")],
        json!({
            "commit": null,
            "commits": [json!({
                "id": "sha1",
                "short_id": "sha1",
                "title": "one",
                "author_name": "Ada",
                "author_email": "ada@example.com",
                "created_at": "2026-02-01T00:00:00Z",
                "committed_date": "2026-02-01T00:00:00Z",
                "message": "one"
            })],
            "diffs": [],
            "compare_timeout": false,
            "compare_same_ref": false
        }),
    )
    .await;

    let info = client(&server).untag_info(42).await.expect("untag info");

    assert_eq!(info.default_branch, "main");
    assert_eq!(info.commits_ahead, 1);
    assert_eq!(info.last_commit_date, "2026-02-01T00:00:00Z");
}

// -- project lookups: search, groups, group projects, members --

#[tokio::test]
async fn search_projects_pins_params_and_maps() {
    let server = MockServer::start().await;
    mock_get(
        &server,
        "/api/v4/projects",
        &[
            ("search", "backend"),
            ("search_namespaces", "true"),
            ("membership", "true"),
            ("per_page", "50"),
            ("order_by", "last_activity_at"),
        ],
        json!([
            project_json(42, "radar", "radar", "main"),
            json!({
                "id": 7,
                "name": "backend-api",
                "path_with_namespace": "acme/backend-api"
            }),
        ]),
    )
    .await;

    let projects = client(&server).search_projects("backend").await;

    assert_eq!(projects.len(), 2);
    assert_eq!(projects[0].id, 42);
    assert_eq!(projects[0].name, "radar");
    assert_eq!(projects[0].path_with_namespace, "acme/radar");
    assert_eq!(projects[1].id, 7);
    assert_eq!(projects[1].name, "backend-api");
    // Omitted fields fall back to wire defaults.
    assert_eq!(projects[1].default_branch, "");
}

#[tokio::test]
async fn groups_and_group_projects_pin_params() {
    let server = MockServer::start().await;
    mock_get(
        &server,
        "/api/v4/groups",
        &[("per_page", "100"), ("all_available", "false")],
        json!([{
            "id": 9,
            "name": "Acme",
            "path": "acme",
            "full_name": "Acme",
            "full_path": "acme",
            "web_url": "https://gitlab.example/groups/acme",
            "parent_id": null
        }]),
    )
    .await;
    mock_get(
        &server,
        "/api/v4/groups/9/projects",
        &[("per_page", "100"), ("include_subgroups", "true")],
        json!([project_json(7, "backend-api", "backend-api", "main")]),
    )
    .await;

    let client = client(&server);
    let groups = client.get_groups().await;
    let group_projects = client.group_projects(9).await;

    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].id, 9);
    assert_eq!(groups[0].name, "Acme");
    assert_eq!(groups[0].full_path, "acme");
    assert_eq!(groups[0].parent_id, None);
    assert_eq!(group_projects.len(), 1);
    assert_eq!(group_projects[0].id, 7);
    assert_eq!(group_projects[0].name, "backend-api");
}

#[tokio::test]
async fn project_members_maps_the_members_all_listing() {
    let server = MockServer::start().await;
    mock_get(
        &server,
        "/api/v4/projects/42/members/all",
        &[("per_page", "100")],
        json!([{
            "id": 11,
            "username": "mem",
            "name": "Mem",
            "avatar_url": "m.png",
            "state": "active",
            "access_level": 30
        }]),
    )
    .await;

    let members = client(&server).project_members(42).await;

    assert_eq!(
        members,
        vec![PipelineUser {
            id: 11,
            username: "mem".to_string(),
            name: "Mem".to_string(),
            avatar_url: "m.png".to_string(),
        }]
    );
}
