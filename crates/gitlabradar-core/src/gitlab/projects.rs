//! Project endpoints: single project, search, groups and members.
//!
//! Port of `src/main/api/gitlab.ts` (`getProject`, `searchProjects`,
//! `getGroups`, `getGroupProjects`, `getProjectMembers`).

use super::GitLabClient;
use crate::models::wire::{GitLabGroup, GitLabProject};
use crate::models::PipelineUser;

impl GitLabClient {
    /// Single project (TS `getProject`); `None` on any error (TS catch).
    /// Shared by the MR, pipeline, release and untag flows — moved here from
    /// its temporary `mrs.rs` home (Task 6).
    pub async fn get_project(&self, project_id: i64) -> Option<GitLabProject> {
        self.get_json(&format!("/projects/{project_id}"), &[])
            .await
            .ok()
    }

    /// Project search (TS `searchProjects`): membership-scoped, matches
    /// group/subgroup paths too (`search_namespaces`, so searching a folder
    /// like "backend" finds projects inside it), newest activity first, up
    /// to 50. Errors degrade to an empty list (TS catch).
    pub async fn search_projects(&self, search: &str) -> Vec<GitLabProject> {
        self.get_json(
            "/projects",
            &[
                ("search".into(), search.into()),
                ("search_namespaces".into(), "true".into()),
                ("membership".into(), "true".into()),
                ("per_page".into(), "50".into()),
                ("order_by".into(), "last_activity_at".into()),
            ],
        )
        .await
        .unwrap_or_default()
    }

    /// Groups (TS `getGroups`): only those the user is a member of
    /// (`all_available=false`), 100 per page. Errors degrade to an empty
    /// list (TS catch).
    pub async fn get_groups(&self) -> Vec<GitLabGroup> {
        self.get_json(
            "/groups",
            &[
                ("per_page".into(), "100".into()),
                ("all_available".into(), "false".into()),
            ],
        )
        .await
        .unwrap_or_default()
    }

    /// A group's projects, subgroups' included (TS `getGroupProjects`), 100
    /// per page. Errors degrade to an empty list (TS catch).
    pub async fn group_projects(&self, group_id: i64) -> Vec<GitLabProject> {
        self.get_json(
            &format!("/groups/{group_id}/projects"),
            &[
                ("per_page".into(), "100".into()),
                ("include_subgroups".into(), "true".into()),
            ],
        )
        .await
        .unwrap_or_default()
    }

    /// All members of a project, inherited included (TS `getProjectMembers`,
    /// `/members/all`), 100 per page. Errors degrade to an empty list (TS
    /// catch). The TS inline member shape (`id`/`username`/`name`/
    /// `avatar_url`) is exactly [`PipelineUser`].
    pub async fn project_members(&self, project_id: i64) -> Vec<PipelineUser> {
        self.get_json(
            &format!("/projects/{project_id}/members/all"),
            &[("per_page".into(), "100".into())],
        )
        .await
        .unwrap_or_default()
    }
}
