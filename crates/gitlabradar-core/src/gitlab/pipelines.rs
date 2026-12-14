//! Pipeline endpoints and the watched/age filters consumed by the polling
//! engine (Task 10).
//!
//! Port of `src/main/api/gitlab.ts:395-560` (`getPipelines`, `getPipelineJobs`,
//! `getPipelineWithJobs`, `getPipelineDetails`, `getRecentActiveProjects`,
//! `getUserActivePipelines`, `transformPipeline`) and
//! `src/main/services/polling.ts:157-200` (watched filter, 7-day cap on
//! running/pending, failed-window filter, dedup by id).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use futures::future::join_all;
use jiff::Timestamp;

use super::GitLabClient;
use crate::models::wire::{
    GitLabJobResponse, GitLabPipelineDetailResponse, GitLabPipelineResponse, GitLabProject,
};
use crate::models::{Pipeline, PipelineJob, PipelineStatus, PipelineUser};

impl GitLabClient {
    /// Pipelines of one project (TS `getPipelines`): newest 20, optional
    /// status filter, each filled with the project name/path from ONE
    /// `get_project` call. Any error degrades to an empty list (TS catch).
    pub async fn pipelines(&self, project_id: i64, status: Option<&str>) -> Vec<Pipeline> {
        let mut query = vec![("per_page".into(), "20".into())];
        if let Some(status) = status {
            query.push(("status".into(), status.into()));
        }
        let response: Vec<GitLabPipelineResponse> = match self
            .get_json(&format!("/projects/{project_id}/pipelines"), &query)
            .await
        {
            Ok(response) => response,
            Err(_) => return Vec::new(),
        };
        let project = self.get_project(project_id).await;
        response
            .into_iter()
            .map(|pipeline| self.transform_pipeline(pipeline, project.as_ref()))
            .collect()
    }

    /// Running/pending pipelines across the 50 most recently active projects
    /// (TS `getUserActivePipelines`): per project the running and pending
    /// listings (10 each) are fetched concurrently and must BOTH succeed —
    /// a failing side drops the whole project's contribution (TS per-project
    /// catch around `Promise.all`). Project name/path come from the listing,
    /// no extra per-pipeline fetch.
    pub async fn user_active_pipelines(&self) -> Vec<Pipeline> {
        let projects = self.recent_active_projects().await;
        let per_project = projects.iter().map(|project| async move {
            let pipelines_path = format!("/projects/{}/pipelines", project.id);
            let running_query = [
                ("status".into(), "running".into()),
                ("per_page".into(), "10".into()),
            ];
            let pending_query = [
                ("status".into(), "pending".into()),
                ("per_page".into(), "10".into()),
            ];
            let (running, pending) = tokio::join!(
                self.get_json::<Vec<GitLabPipelineResponse>>(&pipelines_path, &running_query),
                self.get_json::<Vec<GitLabPipelineResponse>>(&pipelines_path, &pending_query),
            );
            let (Ok(running), Ok(pending)) = (running, pending) else {
                return Vec::new();
            };
            running
                .into_iter()
                .chain(pending)
                .map(|pipeline| self.transform_pipeline(pipeline, Some(project)))
                .collect()
        });
        join_all(per_project).await.into_iter().flatten().collect()
    }

    /// Recently active projects (TS `getRecentActiveProjects`): the user's
    /// memberships, newest activity first, up to 50. Errors degrade to an
    /// empty list (TS catch).
    async fn recent_active_projects(&self) -> Vec<GitLabProject> {
        self.get_json(
            "/projects",
            &[
                ("membership".into(), "true".into()),
                ("order_by".into(), "last_activity_at".into()),
                ("per_page".into(), "50".into()),
            ],
        )
        .await
        .unwrap_or_default()
    }

    /// Jobs of one pipeline (TS `getPipelineJobs`), up to 100. A failed fetch
    /// degrades to an empty list (TS catch).
    pub async fn pipeline_jobs(&self, project_id: i64, pipeline_id: i64) -> Vec<PipelineJob> {
        let jobs: Vec<GitLabJobResponse> = self
            .get_json(
                &format!("/projects/{project_id}/pipelines/{pipeline_id}/jobs"),
                &[("per_page".into(), "100".into())],
            )
            .await
            .unwrap_or_default();
        jobs.into_iter()
            .map(|job| PipelineJob {
                id: job.id,
                name: job.name,
                stage: job.stage,
                status: job.status,
                web_url: job.web_url,
                duration: job.duration,
                started_at: job.started_at,
                finished_at: job.finished_at,
            })
            .collect()
    }

    /// One pipeline with its jobs and triggering user (TS
    /// `getPipelineWithJobs`): both fetches run concurrently, each
    /// best-effort — a failed jobs fetch yields an empty list, a failed
    /// details fetch leaves `user` empty.
    pub async fn pipeline_with_jobs(&self, mut pipeline: Pipeline) -> Pipeline {
        let (jobs, user) = tokio::join!(
            self.pipeline_jobs(pipeline.project_id, pipeline.id),
            self.pipeline_details_user(pipeline.project_id, pipeline.id),
        );
        pipeline.jobs = Some(jobs);
        pipeline.user = user;
        pipeline
    }

    /// Triggering user of one pipeline (TS `getPipelineDetails`, which
    /// returns `{ user }` or null); `None` on failure like the TS catch.
    async fn pipeline_details_user(
        &self,
        project_id: i64,
        pipeline_id: i64,
    ) -> Option<PipelineUser> {
        let details: GitLabPipelineDetailResponse = self
            .get_json(
                &format!("/projects/{project_id}/pipelines/{pipeline_id}"),
                &[],
            )
            .await
            .ok()?;
        Some(details.user)
    }

    /// Wire → domain (TS `transformPipeline`): radar account attached,
    /// project name/path empty when the project fetch failed
    /// (`project?.name || ''`), enrichment fields at their neutral defaults
    /// (no stage/commit/user/jobs — the TS transform does not set them
    /// either).
    fn transform_pipeline(
        &self,
        pipeline: GitLabPipelineResponse,
        project: Option<&GitLabProject>,
    ) -> Pipeline {
        Pipeline {
            id: pipeline.id,
            status: pipeline.status,
            r#ref: pipeline.r#ref,
            sha: pipeline.sha,
            web_url: pipeline.web_url,
            project_id: pipeline.project_id,
            project_name: project.map_or(String::new(), |p| p.name.clone()),
            project_path: project.map_or(String::new(), |p| p.path_with_namespace.clone()),
            account_id: self.account_id().to_string(),
            current_stage: None,
            commit: None,
            user: None,
            created_at: pipeline.created_at,
            updated_at: pipeline.updated_at,
            started_at: pipeline.started_at,
            finished_at: pipeline.finished_at,
            duration: pipeline.duration,
            source: pipeline.source,
            jobs: None,
        }
    }
}

/// Keeps pipelines from watched projects whose age is within
/// `max_running_age` (TS polling.ts:170-177: watched-set filter, then the
/// 7-day cap on running/pending). The boundary is inclusive: exactly-at-limit
/// is kept (TS `pipelineAge <= maxRunningAgeMs`).
pub fn filter_recent(
    pipes: &[Pipeline],
    watched: &[i64],
    max_running_age: Duration,
) -> Vec<Pipeline> {
    filter_recent_at(pipes, watched, max_running_age, Timestamp::now())
}

/// [`filter_recent`] against an explicit `now`, so the inclusive boundary is
/// deterministic (the polling engine passes its captured tick time).
pub fn filter_recent_at(
    pipes: &[Pipeline],
    watched: &[i64],
    max_running_age: Duration,
    now: Timestamp,
) -> Vec<Pipeline> {
    let watched: HashSet<i64> = watched.iter().copied().collect();
    age_filter(
        pipes.iter().filter(|p| watched.contains(&p.project_id)),
        max_running_age,
        now,
    )
}

/// Keeps failed pipelines newer than `max_age_hours` (TS polling.ts:186-191);
/// `0` disables the limit entirely — every failed pipeline is kept, before
/// any date parsing, so an unparseable `created_at` survives too. Boundary is
/// inclusive: exactly-at-limit is kept (TS `pipelineAge <= maxAgeMs`).
pub fn failed_within(pipes: &[Pipeline], max_age_hours: u32) -> Vec<Pipeline> {
    failed_within_at(pipes, max_age_hours, Timestamp::now())
}

/// [`failed_within`] against an explicit `now`, so the inclusive boundary is
/// deterministic (the polling engine passes its captured tick time).
pub fn failed_within_at(pipes: &[Pipeline], max_age_hours: u32, now: Timestamp) -> Vec<Pipeline> {
    let failed = pipes.iter().filter(|p| p.status == PipelineStatus::Failed);
    if max_age_hours == 0 {
        return failed.cloned().collect();
    }
    age_filter(
        failed,
        Duration::from_secs(u64::from(max_age_hours) * 3600),
        now,
    )
}

/// Shared age window: keeps entries whose `created_at` parses to a timestamp
/// at or after `now - max_age`. An unparseable `created_at` counts as
/// EXPIRED (filtered out) — porting the TS outcome where
/// `now - NaN.getTime()` is `NaN` and `NaN <= maxAgeMs` is false.
fn age_filter<'a>(
    pipes: impl Iterator<Item = &'a Pipeline>,
    max_age: Duration,
    now: Timestamp,
) -> Vec<Pipeline> {
    // Overflow can only mean the limit exceeds the representable time range,
    // i.e. nothing can be older than the cutoff → keep everything.
    let Ok(cutoff) = now.checked_sub(max_age) else {
        return pipes.cloned().collect();
    };
    pipes
        .filter(|p| {
            p.created_at
                .parse::<Timestamp>()
                .is_ok_and(|created| created >= cutoff)
        })
        .cloned()
        .collect()
}

/// Deduplicates pipelines by id (TS polling.ts:195-200): the LAST entry with
/// a given id wins (JS `Map.set` overwrites the value), at the position of
/// its FIRST insertion (JS `Map` insertion-order semantics).
pub fn dedup_by_id(pipes: Vec<Pipeline>) -> Vec<Pipeline> {
    let mut order: Vec<i64> = Vec::new();
    let mut by_id: HashMap<i64, Pipeline> = HashMap::new();
    for pipeline in pipes {
        let id = pipeline.id;
        if by_id.insert(id, pipeline).is_none() {
            order.push(id);
        }
    }
    order
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect()
}
