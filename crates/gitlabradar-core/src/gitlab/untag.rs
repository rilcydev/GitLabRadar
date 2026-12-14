//! Untag endpoints: latest tag, ref comparison, untag info.
//!
//! Port of `src/main/api/gitlab.ts:616-676` (`getLatestTag`, `compareRefs`,
//! `getUntagInfo`).

use super::GitLabClient;
use crate::models::wire::{GitLabCompareCommit, GitLabCompareResponse, GitLabTagResponse};
use crate::models::{UntagCommit, UntagProject};

impl GitLabClient {
    /// Newest tag by last update (TS `getLatestTag`): first entry of the
    /// 1-per-page listing; `None` when the project has no tags or on any
    /// error (TS catch).
    pub async fn latest_tag(&self, project_id: i64) -> Option<GitLabTagResponse> {
        let tags: Vec<GitLabTagResponse> = self
            .get_json(
                &format!("/projects/{project_id}/repository/tags"),
                &[
                    ("order_by".into(), "updated".into()),
                    ("sort".into(), "desc".into()),
                    ("per_page".into(), "1".into()),
                ],
            )
            .await
            .ok()?;
        tags.into_iter().next()
    }

    /// Commit range between two refs (TS `compareRefs`); `None` on error
    /// (TS catch).
    pub async fn compare_refs(
        &self,
        project_id: i64,
        from: &str,
        to: &str,
    ) -> Option<GitLabCompareResponse> {
        self.get_json(
            &format!("/projects/{project_id}/repository/compare"),
            &[("from".into(), from.into()), ("to".into(), to.into())],
        )
        .await
        .ok()
    }

    /// Everything the untag flow needs for one project (TS `getUntagInfo`):
    /// `None` when the project or its latest tag is missing, or when no
    /// commits are ahead of the default branch (TS early `null`s). The
    /// commit listing caps at 20 while `commits_ahead` keeps the full count.
    pub async fn untag_info(&self, project_id: i64) -> Option<UntagProject> {
        let project = self.get_project(project_id).await?;
        let default_branch = if project.default_branch.is_empty() {
            "main".to_string()
        } else {
            project.default_branch
        };
        let latest_tag = self.latest_tag(project_id).await?;
        let comparison = self
            .compare_refs(project_id, &latest_tag.name, &default_branch)
            .await?;
        if comparison.commits.is_empty() {
            return None;
        }
        let commits_ahead = comparison.commits.len() as i64;
        let commits: Vec<UntagCommit> = comparison
            .commits
            .into_iter()
            .take(20)
            .map(untag_commit)
            .collect();

        // TS: the last listed commit's date; the tag-date fallback branch is
        // unreachable there too (empty commits returned above), kept for
        // parity.
        let last_commit_date = commits
            .last()
            .map(|commit| commit.committed_date.clone())
            .unwrap_or_else(|| latest_tag.commit.committed_date.clone());

        Some(UntagProject {
            project_id: project.id,
            project_name: project.name,
            project_path: project.path_with_namespace,
            project_web_url: project.web_url,
            default_branch,
            last_tag_name: latest_tag.name,
            last_tag_date: latest_tag.commit.committed_date,
            commits_ahead,
            last_commit_date,
            commits,
            account_id: self.account_id().to_string(),
        })
    }
}

/// Wire → domain commit (TS inline map): `committed_date` falls back to
/// `created_at` when GitLab omits it (TS `c.committed_date || c.created_at`).
fn untag_commit(commit: GitLabCompareCommit) -> UntagCommit {
    UntagCommit {
        id: commit.id,
        short_id: commit.short_id,
        title: commit.title,
        author_name: commit.author_name,
        committed_date: if commit.committed_date.is_empty() {
            commit.created_at
        } else {
            commit.committed_date
        },
    }
}
