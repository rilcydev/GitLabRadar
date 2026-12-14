//! Release endpoints: releases with per-tag deployments and the
//! TS-compatible release id hash.
//!
//! Port of `src/main/api/gitlab.ts:442-530` (`getReleases` with the hash at
//! :453-457, `getDeploymentsForTag`, `getReleasesWithDeployments`).

use futures::future::join_all;

use super::GitLabClient;
use crate::models::wire::GitLabReleaseResponse;
use crate::models::{Deployment, DeploymentTriggeredBy, Release};

/// Stable release id (TS `getReleases`): the djb2-style hash over
/// `` `${projectId}-${tag_name}` `` — `((acc << 5) - acc) + charCode` where
/// JS `<<` is a 32-bit SIGNED shift (the accumulator is masked through `i32`
/// every iteration) and `Math.abs` runs at the end. Iterating UTF-16 code
/// units mirrors TS `.split('')` + `.charCodeAt(0)` for astral characters.
pub fn release_id(project_id: i64, tag: &str) -> i64 {
    let mut key = project_id.to_string();
    key.push('-');
    key.push_str(tag);
    let mut hash: i64 = 0;
    for unit in key.encode_utf16() {
        hash = (((hash as i32) << 5) as i64) - hash + i64::from(unit);
    }
    hash.abs()
}

impl GitLabClient {
    /// Releases of one project (TS `getReleases`): newest first by
    /// `released_at`, ids from [`release_id`], project name/path from one
    /// `get_project` call. Any error degrades to an empty list (TS catch).
    pub async fn releases(&self, project_id: i64, limit: u32, page: u32) -> Vec<Release> {
        let response: Vec<GitLabReleaseResponse> = match self
            .get_json(
                &format!("/projects/{project_id}/releases"),
                &[
                    ("per_page".into(), limit.to_string().into()),
                    ("page".into(), page.to_string().into()),
                    ("order_by".into(), "released_at".into()),
                    ("sort".into(), "desc".into()),
                ],
            )
            .await
        {
            Ok(response) => response,
            Err(_) => return Vec::new(),
        };
        let project = self.get_project(project_id).await;
        response
            .into_iter()
            .map(|release| {
                let GitLabReleaseResponse {
                    tag_name,
                    name,
                    description,
                    released_at,
                    created_at,
                    links,
                    author,
                    ..
                } = release;
                Release {
                    id: release_id(project_id, &tag_name),
                    tag_name: tag_name.clone(),
                    name: if name.is_empty() { tag_name } else { name },
                    description,
                    released_at,
                    created_at,
                    web_url: links.self_url,
                    project_id,
                    project_name: project.as_ref().map_or(String::new(), |p| p.name.clone()),
                    project_path: project
                        .as_ref()
                        .map_or(String::new(), |p| p.path_with_namespace.clone()),
                    author,
                    deployments: None,
                    account_id: self.account_id().to_string(),
                }
            })
            .collect()
    }

    /// Deployments that ran exactly `tag_name` (TS `getDeploymentsForTag`):
    /// newest 20 by creation, kept only when `deployable.ref` matches AND
    /// `deployable.tag` is true. Environment falls back to `production` when
    /// GitLab omits it; there is no deployment web URL (TS comment). Any
    /// error degrades to an empty list (TS catch).
    pub async fn deployments_for_tag(&self, project_id: i64, tag_name: &str) -> Vec<Deployment> {
        let response: Vec<crate::models::wire::GitLabDeploymentResponse> = match self
            .get_json(
                &format!("/projects/{project_id}/deployments"),
                &[
                    ("per_page".into(), "20".into()),
                    ("order_by".into(), "created_at".into()),
                    ("sort".into(), "desc".into()),
                ],
            )
            .await
        {
            Ok(response) => response,
            Err(_) => return Vec::new(),
        };
        response
            .into_iter()
            .filter(|deployment| {
                deployment
                    .deployable
                    .as_ref()
                    .is_some_and(|deployable| deployable.r#ref == tag_name && deployable.tag)
            })
            .map(|deployment| Deployment {
                id: deployment.id,
                status: deployment.status,
                environment: if deployment.environment.name.is_empty() {
                    "production".to_string()
                } else {
                    deployment.environment.name
                },
                deployed_at: Some(deployment.updated_at),
                web_url: String::new(),
                triggered_by: deployment.user.map(|user| DeploymentTriggeredBy {
                    name: user.name,
                    username: user.username,
                    avatar_url: user.avatar_url,
                }),
            })
            .collect()
    }

    /// Releases with their per-tag deployments attached (TS
    /// `getReleasesWithDeployments`): one deployments call per release, all
    /// fetched concurrently (TS `Promise.all`).
    pub async fn releases_with_deployments(
        &self,
        project_id: i64,
        limit: u32,
        page: u32,
    ) -> Vec<Release> {
        let releases = self.releases(project_id, limit, page).await;
        let with_deployments = releases.into_iter().map(|mut release| async move {
            let deployments = self
                .deployments_for_tag(project_id, &release.tag_name)
                .await;
            release.deployments = Some(deployments);
            release
        });
        join_all(with_deployments).await
    }
}
