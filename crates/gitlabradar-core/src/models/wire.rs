//! GitLab API wire models, transcribed 1:1 from the TS interfaces under
//! `src/shared/types/*.ts` (GitLab* types), `src/main/api/commentedMrs.ts` and
//! `src/main/api/approvals.ts`. Tolerant by design: unknown fields are ignored
//! and any missing field falls back to `Default`.

use serde::{Deserialize, Serialize};

use super::MergeRequestAuthor;

/// Transcribed from `mergeRequest.ts` `GitLabMergeRequestResponse`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabMergeRequestResponse {
    pub id: i64,
    pub iid: i64,
    pub title: String,
    pub description: String,
    pub web_url: String,
    pub project_id: i64,
    pub author: MergeRequestAuthor,
    pub state: super::MergeRequestState,
    pub draft: bool,
    pub created_at: String,
    pub updated_at: String,
    pub source_branch: String,
    pub target_branch: String,
    pub merge_status: String,
    pub has_conflicts: bool,
    pub reviewers: Vec<MergeRequestAuthor>,
    pub assignees: Vec<MergeRequestAuthor>,
    pub user_notes_count: i64,
}

/// Transcribed from `pipeline.ts` `GitLabPipelineResponse`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabPipelineResponse {
    pub id: i64,
    pub status: super::PipelineStatus,
    #[serde(rename = "ref")]
    pub r#ref: String,
    pub sha: String,
    pub web_url: String,
    pub project_id: i64,
    pub created_at: String,
    pub updated_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub duration: Option<f64>,
    pub source: String,
}

/// Transcribed from `pipeline.ts` `GitLabPipelineDetailResponse`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabPipelineDetailResponse {
    pub id: i64,
    pub status: super::PipelineStatus,
    #[serde(rename = "ref")]
    pub r#ref: String,
    pub sha: String,
    pub web_url: String,
    pub project_id: i64,
    pub created_at: String,
    pub updated_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub duration: Option<f64>,
    pub source: String,
    pub user: super::PipelineUser,
}

/// Transcribed from `pipeline.ts` `GitLabJobResponse`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabJobResponse {
    pub id: i64,
    pub name: String,
    pub stage: String,
    pub status: super::JobStatus,
    pub web_url: String,
    pub duration: Option<f64>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

/// `_links` nested object of `GitLabReleaseResponse` in `release.ts`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabReleaseLinks {
    #[serde(rename = "self")]
    pub self_url: String,
}

/// Transcribed from `release.ts` `GitLabReleaseResponse`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabReleaseResponse {
    pub id: i64,
    pub tag_name: String,
    pub name: String,
    pub description: String,
    pub released_at: String,
    pub created_at: String,
    #[serde(rename = "_links")]
    pub links: GitLabReleaseLinks,
    pub author: MergeRequestAuthor,
}

/// `environment` nested object of `GitLabDeploymentResponse` in `release.ts`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabDeploymentEnvironment {
    pub id: i64,
    pub name: String,
    pub external_url: Option<String>,
}

/// `deployable` nested object of `GitLabDeploymentResponse` in `release.ts`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabDeploymentDeployable {
    pub id: i64,
    #[serde(rename = "ref")]
    pub r#ref: String,
    pub tag: bool,
}

/// Transcribed from `release.ts` `GitLabDeploymentResponse`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabDeploymentResponse {
    pub id: i64,
    pub status: super::DeploymentStatus,
    pub environment: GitLabDeploymentEnvironment,
    pub deployable: Option<GitLabDeploymentDeployable>,
    pub user: Option<super::PipelineUser>,
    pub created_at: String,
    pub updated_at: String,
}

/// `note` nested object of `GitLabEvent` in `commentedMrs.ts`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabEventNote {
    pub noteable_type: Option<String>,
    pub noteable_iid: Option<i64>,
}

/// Minimal shape of a GitLab `action=commented` event, from `commentedMrs.ts`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabEvent {
    pub project_id: Option<i64>,
    pub note: Option<GitLabEventNote>,
}

/// `approved_by` entry of `GitLabApprovalsResponse` in `approvals.ts`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabApprovalApprover {
    pub user: MergeRequestAuthor,
}

/// Transcribed from `approvals.ts` `GitLabApprovalsResponse`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabApprovalsResponse {
    pub approved_by: Vec<GitLabApprovalApprover>,
    pub approvals_required: i64,
    pub approvals_left: i64,
}

/// Note object of `/projects/{p}/merge_requests/{i}/notes`, consumed by
/// `checkUserMentionedInMR` (only `system` and `body`) and by
/// [`crate::gitlab::GitLabClient::mr_notes`] (Task 17 fix: the full shape
/// the comments panel renders — `id`, `body`, `system`, `author`,
/// `created_at`; snake_case GitLab wire, `default` for lenient parsing).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabNoteResponse {
    pub id: i64,
    pub system: bool,
    pub body: String,
    pub author: crate::models::MergeRequestAuthor,
    pub created_at: String,
}

/// `namespace` nested object of `GitLabProject` in `src/main/api/gitlab.ts`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabProjectNamespace {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub kind: String,
}

/// Transcribed from `gitlab.ts` `GitLabProject`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabProject {
    pub id: i64,
    pub name: String,
    pub name_with_namespace: String,
    pub path_with_namespace: String,
    pub web_url: String,
    pub default_branch: String,
    pub namespace: GitLabProjectNamespace,
}

/// Transcribed from `gitlab.ts` `GitLabGroup`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabGroup {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub full_name: String,
    pub full_path: String,
    pub web_url: String,
    pub parent_id: Option<i64>,
}

/// `commit` nested object of `GitLabTagResponse` in `untag.ts`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabTagCommit {
    pub id: String,
    pub short_id: String,
    pub title: String,
    pub created_at: String,
    pub parent_ids: Vec<String>,
    pub message: String,
    pub author_name: String,
    pub author_email: String,
    pub authored_date: String,
    pub committer_name: String,
    pub committer_email: String,
    pub committed_date: String,
}

/// `release` nested object of `GitLabTagResponse` in `untag.ts` (nullable).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabTagRelease {
    pub tag_name: String,
    pub description: String,
}

/// Transcribed from `untag.ts` `GitLabTagResponse`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabTagResponse {
    pub name: String,
    pub message: String,
    pub target: String,
    pub commit: GitLabTagCommit,
    pub release: Option<GitLabTagRelease>,
    pub protected: bool,
}

/// Transcribed from `untag.ts` `GitLabCompareCommit`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabCompareCommit {
    pub id: String,
    pub short_id: String,
    pub title: String,
    pub author_name: String,
    pub author_email: String,
    pub created_at: String,
    pub committed_date: String,
    pub message: String,
}

/// `commit` nested object of `GitLabCompareResponse` in `untag.ts` (nullable).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabCompareHead {
    pub id: String,
    pub short_id: String,
    pub title: String,
}

/// Transcribed from `untag.ts` `GitLabCompareResponse`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct GitLabCompareResponse {
    pub commit: Option<GitLabCompareHead>,
    pub commits: Vec<GitLabCompareCommit>,
    /// Unstructured diff entries (`unknown[]` in TS).
    pub diffs: Vec<serde_json::Value>,
    pub compare_timeout: bool,
    pub compare_same_ref: bool,
}

/// `MrRef` from `commentedMrs.ts`; TS-facing, hence camelCase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MrRef {
    pub project_id: i64,
    pub iid: i64,
}
