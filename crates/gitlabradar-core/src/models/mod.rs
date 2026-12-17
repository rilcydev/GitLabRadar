//! Domain models facing the UI layer, transcribed 1:1 from `src/shared/types/*.ts`.
//! Serialized in camelCase to match the TypeScript contracts.

pub mod wire;

use serde::{Deserialize, Serialize};

/// Transcribed from `mergeRequest.ts`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct MergeRequestAuthor {
    pub id: i64,
    pub username: String,
    pub name: String,
    pub avatar_url: String,
}

/// `'author' | 'assignee' | 'reviewer' | 'mentioned' | 'unassigned' | 'commented'`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserRole {
    Author,
    #[default]
    Assignee,
    Reviewer,
    Mentioned,
    Unassigned,
    Commented,
}

/// `'opened' | 'closed' | 'merged'`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeRequestState {
    #[default]
    Opened,
    Closed,
    Merged,
}

/// One human comment of an MR, as the comments panel renders it (Task 17
/// fix). Domain shape of `GitLabNoteResponse` after the TS panel's filter —
/// `GITLAB_GET_MR_NOTES` (handlers.ts:164-187) drops system notes and maps
/// the author with `'Unknown'`/`''` fallbacks, so this struct carries no
/// `system` flag. Single snake_case struct (GitLab wire == domain here;
/// no camelCase rename needed, unlike `MergeRequest`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct MrNote {
    pub id: i64,
    pub body: String,
    pub author: MergeRequestAuthor,
    pub created_at: String,
}

/// Transcribed from `mergeRequest.ts` `MergeRequest`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeRequest {
    pub id: i64,
    pub iid: i64,
    pub title: String,
    pub description: String,
    pub web_url: String,
    pub project_id: i64,
    pub project_name: String,
    pub project_path: String,
    pub author: MergeRequestAuthor,
    pub user_role: UserRole,
    pub account_id: String,
    pub state: MergeRequestState,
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
    #[serde(default)]
    pub user_mentioned_in_notes: bool,
    #[serde(default)]
    pub approved_by: Vec<MergeRequestAuthor>,
    #[serde(default)]
    pub approvals_required: i64,
}

/// `'created' | 'waiting_for_resource' | 'preparing' | 'pending' | 'running' | 'success'
/// | 'failed' | 'canceled' | 'skipped' | 'manual' | 'scheduled'`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PipelineStatus {
    #[default]
    Created,
    WaitingForResource,
    Preparing,
    Pending,
    Running,
    Success,
    Failed,
    Canceled,
    Skipped,
    Manual,
    Scheduled,
}

/// Transcribed from `pipeline.ts` `PipelineCommit`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct PipelineCommit {
    pub id: String,
    pub short_id: String,
    pub title: String,
    pub message: String,
    pub author_name: String,
    pub author_email: String,
}

/// Transcribed from `pipeline.ts` `PipelineUser`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct PipelineUser {
    pub id: i64,
    pub username: String,
    pub name: String,
    pub avatar_url: String,
}

/// Transcribed from `pipeline.ts` `Pipeline`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pipeline {
    pub id: i64,
    pub status: PipelineStatus,
    #[serde(rename = "ref")]
    pub r#ref: String,
    pub sha: String,
    pub web_url: String,
    pub project_id: i64,
    pub project_name: String,
    pub project_path: String,
    pub current_stage: Option<String>,
    pub commit: Option<PipelineCommit>,
    pub user: Option<PipelineUser>,
    pub account_id: String,
    pub created_at: String,
    pub updated_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub duration: Option<f64>,
    pub source: String,
    pub jobs: Option<Vec<PipelineJob>>,
}

/// `'created' | 'pending' | 'running' | 'success' | 'failed' | 'canceled' | 'skipped' | 'manual'`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    #[default]
    Created,
    Pending,
    Running,
    Success,
    Failed,
    Canceled,
    Skipped,
    Manual,
}

/// Transcribed from `pipeline.ts` `PipelineJob`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineJob {
    pub id: i64,
    pub name: String,
    pub stage: String,
    pub status: JobStatus,
    pub web_url: String,
    pub duration: Option<f64>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

/// Transcribed from `release.ts` `Release`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    /// Hash computed by the TS port (Task 9); defaults to 0 until set.
    #[serde(default)]
    pub id: i64,
    pub tag_name: String,
    pub name: String,
    pub description: String,
    pub released_at: String,
    pub created_at: String,
    pub web_url: String,
    pub project_id: i64,
    pub project_name: String,
    pub project_path: String,
    pub author: MergeRequestAuthor,
    pub deployments: Option<Vec<Deployment>>,
    pub account_id: String,
}

/// `'created' | 'running' | 'success' | 'failed' | 'canceled'`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentStatus {
    #[default]
    Created,
    Running,
    Success,
    Failed,
    Canceled,
}

/// Transcribed from `release.ts` `Deployment`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deployment {
    pub id: i64,
    pub status: DeploymentStatus,
    pub environment: String,
    pub deployed_at: Option<String>,
    /// GitLab does not expose a deployment web URL; always empty (TS comment).
    pub web_url: String,
    pub triggered_by: Option<DeploymentTriggeredBy>,
}

/// `Deployment.triggeredBy` anonymous shape in `release.ts`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct DeploymentTriggeredBy {
    pub name: String,
    pub username: String,
    pub avatar_url: String,
}

/// Transcribed from `untag.ts` `UntagCommit`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UntagCommit {
    /// Commit SHA, stays a String.
    pub id: String,
    pub short_id: String,
    pub title: String,
    pub author_name: String,
    pub committed_date: String,
}

/// Transcribed from `untag.ts` `UntagProject`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UntagProject {
    pub project_id: i64,
    pub project_name: String,
    pub project_path: String,
    pub project_web_url: String,
    pub default_branch: String,
    pub last_tag_name: String,
    pub last_tag_date: String,
    pub commits_ahead: i64,
    pub last_commit_date: String,
    pub commits: Vec<UntagCommit>,
    pub account_id: String,
}

/// Transcribed from `config.ts` `WatchedProject`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchedProject {
    pub id: i64,
    pub name: String,
    pub path: String,
}

/// Transcribed from `account.ts` `GitLabAccount`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitLabAccount {
    /// Account UUID, stays a String.
    pub id: String,
    pub name: String,
    pub instance_url: String,
    pub username: String,
    pub avatar_url: Option<String>,
    pub is_active: bool,
}

/// Transcribed from `account.ts` `GitLabAccountInput`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitLabAccountInput {
    pub name: String,
    pub instance_url: String,
    pub token: String,
}

/// Transcribed from `account.ts` `GitLabUser`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct GitLabUser {
    pub id: i64,
    pub username: String,
    pub name: String,
    pub avatar_url: String,
    pub web_url: String,
}

/// Transcribed from `config.ts` `NotificationConfig`.
///
/// `Default` mirrors `DEFAULT_CONFIG.notifications`, not all-`false`: serde field
/// defaults on `AppConfig.notifications` pull from here when a legacy file omits it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationConfig {
    pub enabled: bool,
    #[serde(rename = "newMRAssigned")]
    pub new_mr_assigned: bool,
    pub mr_mentioned: bool,
    pub pipeline_started: bool,
    pub pipeline_failed: bool,
    pub pipeline_success: bool,
    pub mr_approved: bool,
}

impl Default for NotificationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            new_mr_assigned: true,
            mr_mentioned: true,
            pipeline_started: false,
            pipeline_failed: true,
            pipeline_success: false,
            mr_approved: true,
        }
    }
}

/// `'system' | 'light' | 'dark'`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// `'developer' | 'productOwner'`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ViewMode {
    #[default]
    Developer,
    ProductOwner,
}

/// Transcribed from `config.ts` `AppConfig`.
///
/// Every field carries a serde default and the container defaults as a whole, so
/// partial legacy `config.json` files deserialize to `DEFAULT_CONFIG` values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    /// In milliseconds, default 60000.
    #[serde(default = "default_refresh_interval")]
    pub refresh_interval: i64,
    #[serde(default)]
    pub launch_at_startup: bool,
    #[serde(default)]
    pub notifications: NotificationConfig,
    #[serde(default)]
    pub watched_project_ids: Vec<i64>,
    #[serde(default)]
    pub watched_projects_data: Vec<WatchedProject>,
    #[serde(default)]
    pub theme: Theme,
    /// In hours, 0 = no limit.
    #[serde(default = "default_failed_pipeline_max_age")]
    pub failed_pipeline_max_age: i64,
    #[serde(rename = "showUnassignedMRs", default)]
    pub show_unassigned_mrs: bool,
    /// Show open MRs you have commented on.
    #[serde(rename = "showCommentedMRs", default)]
    pub show_commented_mrs: bool,
    /// IDs of hidden pipelines.
    #[serde(default)]
    pub dismissed_pipelines: Vec<i64>,
    /// IDs of hidden MRs.
    #[serde(rename = "dismissedMRs", default)]
    pub dismissed_mrs: Vec<i64>,
    /// IDs of hidden releases.
    #[serde(default)]
    pub dismissed_releases: Vec<i64>,
    #[serde(default)]
    pub view_mode: ViewMode,
    #[serde(default)]
    pub untag_excluded_project_ids: Vec<i64>,
    /// Menubar popup width in points, persisted on resize (Electron's
    /// `menuWindowSize`), default 500.
    #[serde(default = "default_menubar_window_width")]
    pub menubar_window_width: f64,
    /// Menubar popup height in points, persisted on resize, default 650.
    #[serde(default = "default_menubar_window_height")]
    pub menubar_window_height: f64,
}

impl Default for AppConfig {
    /// Mirrors `DEFAULT_CONFIG` in `src/shared/types/config.ts`.
    fn default() -> Self {
        Self {
            refresh_interval: 60_000,
            launch_at_startup: false,
            notifications: NotificationConfig::default(),
            watched_project_ids: Vec::new(),
            watched_projects_data: Vec::new(),
            theme: Theme::System,
            failed_pipeline_max_age: 24,
            show_unassigned_mrs: false,
            show_commented_mrs: false,
            dismissed_pipelines: Vec::new(),
            dismissed_mrs: Vec::new(),
            dismissed_releases: Vec::new(),
            view_mode: ViewMode::Developer,
            untag_excluded_project_ids: Vec::new(),
            menubar_window_width: default_menubar_window_width(),
            menubar_window_height: default_menubar_window_height(),
        }
    }
}

fn default_refresh_interval() -> i64 {
    60_000
}

fn default_failed_pipeline_max_age() -> i64 {
    24
}

pub const DEFAULT_MENUBAR_WINDOW_WIDTH: f64 = 500.0;
pub const DEFAULT_MENUBAR_WINDOW_HEIGHT: f64 = 650.0;

fn default_menubar_window_width() -> f64 {
    DEFAULT_MENUBAR_WINDOW_WIDTH
}

fn default_menubar_window_height() -> f64 {
    DEFAULT_MENUBAR_WINDOW_HEIGHT
}

/// Transcribed from `update.ts` `UpdateInfo`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    /// The released version, without a leading `v` (e.g. "0.2.4").
    pub version: String,
    /// The GitHub release page URL to open.
    pub url: String,
}
