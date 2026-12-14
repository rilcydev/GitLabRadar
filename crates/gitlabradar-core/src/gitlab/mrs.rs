//! Merge-request endpoints: scoped lists, reviewer list, the dedup merge of
//! all three scopes, the unassigned and commented flows, and the assign /
//! add-reviewer actions.
//!
//! Port of `src/main/api/gitlab.ts:97-285` (`getMergeRequests`,
//! `getMergeRequestsAsReviewer`, `getAllMergeRequests`,
//! `getUnassignedMergeRequests`, `getCommentedMergeRequests`,
//! `transformMergeRequest`) and `src/main/api/commentedMrs.ts`
//! (`extractCommentedMrRefs`).

use std::collections::{HashMap, HashSet};

use serde_json::json;

use super::GitLabClient;
use crate::models::wire::{GitLabEvent, GitLabMergeRequestResponse, GitLabProject, MrRef};
use crate::models::{MergeRequest, MergeRequestState, UserRole};
use crate::CoreResult;

/// Scope filter of the `/merge_requests` list (TS
/// `'assigned_to_me' | 'created_by_me'`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MrScope {
    AssignedToMe,
    CreatedByMe,
}

impl MrScope {
    fn query_param(self) -> &'static str {
        match self {
            MrScope::AssignedToMe => "assigned_to_me",
            MrScope::CreatedByMe => "created_by_me",
        }
    }

    fn user_role(self) -> UserRole {
        match self {
            MrScope::AssignedToMe => UserRole::Assignee,
            MrScope::CreatedByMe => UserRole::Author,
        }
    }
}

impl GitLabClient {
    /// Open MRs in one scope (TS `getMergeRequests`): role is Assignee or
    /// Author depending on the scope.
    pub async fn merge_requests_scoped(&self, scope: MrScope) -> CoreResult<Vec<MergeRequest>> {
        let response: Vec<GitLabMergeRequestResponse> = self
            .get_json(
                "/merge_requests",
                &[
                    ("scope".into(), scope.query_param().into()),
                    ("state".into(), "opened".into()),
                    ("per_page".into(), "100".into()),
                ],
            )
            .await?;
        Ok(response
            .into_iter()
            .map(|mr| self.transform_merge_request(mr, scope.user_role()))
            .collect())
    }

    /// Open MRs the current user reviews (TS `getMergeRequestsAsReviewer`).
    /// Validates the token when the user id is not cached yet; returns an
    /// empty list when the id still cannot be determined (TS warns and
    /// returns `[]`).
    pub async fn merge_requests_as_reviewer(&self) -> CoreResult<Vec<MergeRequest>> {
        if self.current_user_id().is_none() {
            self.validate_token().await;
        }
        let Some(user_id) = self.current_user_id() else {
            return Ok(Vec::new());
        };
        let response: Vec<GitLabMergeRequestResponse> = self
            .get_json(
                "/merge_requests",
                &[
                    ("reviewer_id".into(), user_id.to_string().into()),
                    ("scope".into(), "all".into()),
                    ("state".into(), "opened".into()),
                    ("per_page".into(), "100".into()),
                ],
            )
            .await?;
        Ok(response
            .into_iter()
            .map(|mr| self.transform_merge_request(mr, UserRole::Reviewer))
            .collect())
    }

    /// The three scopes fetched concurrently, deduplicated by MR id (TS
    /// `getAllMergeRequests`). Inserts run in order created → assigned →
    /// review-requested with later inserts overwriting, so the kept role is
    /// Reviewer > Assignee > Author, and positions follow first insertion
    /// (JS `Map` semantics). A failed scope degrades to no entries, like the
    /// TS per-fetch `catch → []`.
    pub async fn all_merge_requests(&self) -> Vec<MergeRequest> {
        let (created, assigned, review_requested) = tokio::join!(
            self.merge_requests_scoped(MrScope::CreatedByMe),
            self.merge_requests_scoped(MrScope::AssignedToMe),
            self.merge_requests_as_reviewer(),
        );
        let mut order: Vec<i64> = Vec::new();
        let mut by_id: HashMap<i64, MergeRequest> = HashMap::new();
        for mr in created
            .unwrap_or_default()
            .into_iter()
            .chain(assigned.unwrap_or_default())
            .chain(review_requested.unwrap_or_default())
        {
            let id = mr.id;
            if by_id.insert(id, mr).is_none() {
                order.push(id);
            }
        }
        order
            .into_iter()
            .filter_map(|id| by_id.remove(&id))
            .collect()
    }

    /// Open MRs without reviewers across the watched projects (TS
    /// `getUnassignedMergeRequests`): per project `reviewer_id=None` listing,
    /// re-checked against an empty `reviewers` array, project info filled.
    /// A failing project degrades to no entries for that project.
    pub async fn unassigned_merge_requests(&self, project_ids: &[i64]) -> Vec<MergeRequest> {
        let mut all = Vec::new();
        for project_id in project_ids {
            let response: CoreResult<Vec<GitLabMergeRequestResponse>> = self
                .get_json(
                    &format!("/projects/{project_id}/merge_requests"),
                    &[
                        ("state".into(), "opened".into()),
                        ("reviewer_id".into(), "None".into()),
                        ("per_page".into(), "50".into()),
                    ],
                )
                .await;
            let Ok(response) = response else {
                continue;
            };
            let project = self.get_project(*project_id).await;
            for mr in response {
                if !mr.reviewers.is_empty() {
                    continue;
                }
                let mut transformed = self.transform_merge_request(mr, UserRole::Unassigned);
                if let Some(project) = &project {
                    transformed.project_name.clone_from(&project.name);
                    transformed
                        .project_path
                        .clone_from(&project.path_with_namespace);
                }
                all.push(transformed);
            }
        }
        all
    }

    /// Open MRs the current user has commented on (TS
    /// `getCommentedMergeRequests`): `/events?action=commented` yields the
    /// refs, each MR is fetched individually, merged/closed ones dropped and
    /// per-ref failures skipped — best-effort, fewer results rather than an
    /// error.
    pub async fn commented_merge_requests(&self) -> Vec<MergeRequest> {
        let Ok(events) = self
            .get_json::<Vec<GitLabEvent>>(
                "/events",
                &[
                    ("action".into(), "commented".into()),
                    ("per_page".into(), "100".into()),
                ],
            )
            .await
        else {
            return Vec::new();
        };
        let mut results = Vec::new();
        for mr_ref in extract_commented_mr_refs(events) {
            let path = format!(
                "/projects/{}/merge_requests/{}",
                mr_ref.project_id, mr_ref.iid
            );
            let Ok(mr) = self
                .get_json::<GitLabMergeRequestResponse>(&path, &[])
                .await
            else {
                continue;
            };
            if mr.state != MergeRequestState::Opened {
                continue;
            }
            let mut transformed = self.transform_merge_request(mr, UserRole::Commented);
            if let Some(project) = self.get_project(mr_ref.project_id).await {
                transformed.project_name = project.name;
                transformed.project_path = project.path_with_namespace;
            }
            results.push(transformed);
        }
        results
    }

    /// Sets the assignee list of an MR (`PUT
    /// /projects/{p}/merge_requests/{i}` with `assignee_ids`); true on 2xx.
    /// Powers the MR-tab "Assign me" action (Task 17).
    pub async fn assign_merge_request(
        &self,
        project_id: i64,
        iid: i64,
        assignee_ids: &[i64],
    ) -> bool {
        self.put_json(
            &format!("/projects/{project_id}/merge_requests/{iid}"),
            &json!({ "assignee_ids": assignee_ids }),
        )
        .await
        .is_ok()
    }

    /// Sets the reviewer list of an MR (`PUT
    /// /projects/{p}/merge_requests/{i}` with `reviewer_ids`); true on 2xx.
    /// Powers the MR-tab "Add reviewer" action (Task 17).
    pub async fn add_reviewer_to_merge_request(
        &self,
        project_id: i64,
        iid: i64,
        reviewer_ids: &[i64],
    ) -> bool {
        self.put_json(
            &format!("/projects/{project_id}/merge_requests/{iid}"),
            &json!({ "reviewer_ids": reviewer_ids }),
        )
        .await
        .is_ok()
    }

    /// Single project (TS `getProject`). Temporary home in this module until
    /// Task 9 moves it into the projects module; shared with the pipelines
    /// module, which fills batches from one call.
    pub(super) async fn get_project(&self, project_id: i64) -> Option<GitLabProject> {
        self.get_json(&format!("/projects/{project_id}"), &[])
            .await
            .ok()
    }

    /// Wire → domain (TS `transformMergeRequest`): role from the fetching
    /// scope, radar account attached, enrichment fields at their neutral
    /// defaults (`userMentionedInNotes` false, no approvals yet, project
    /// name/path empty until filled).
    fn transform_merge_request(
        &self,
        mr: GitLabMergeRequestResponse,
        user_role: UserRole,
    ) -> MergeRequest {
        MergeRequest {
            id: mr.id,
            iid: mr.iid,
            title: mr.title,
            description: mr.description,
            web_url: mr.web_url,
            project_id: mr.project_id,
            project_name: String::new(),
            project_path: String::new(),
            author: mr.author,
            user_role,
            account_id: self.account_id().to_string(),
            state: mr.state,
            draft: mr.draft,
            created_at: mr.created_at,
            updated_at: mr.updated_at,
            source_branch: mr.source_branch,
            target_branch: mr.target_branch,
            merge_status: mr.merge_status,
            has_conflicts: mr.has_conflicts,
            reviewers: mr.reviewers,
            assignees: mr.assignees,
            user_notes_count: mr.user_notes_count,
            user_mentioned_in_notes: false,
            approved_by: Vec::new(),
            approvals_required: 0,
        }
    }
}

/// Extracts the unique commented MR refs from `/events?action=commented`
/// results (TS `extractCommentedMrRefs`, `commentedMrs.ts:20-30`): only note
/// events whose target is a merge request are kept, each `project:iid`
/// appearing at most once, in encounter order. Falsy `project_id`/iid (0)
/// are skipped like in TS.
fn extract_commented_mr_refs(events: Vec<GitLabEvent>) -> Vec<MrRef> {
    let mut seen = HashSet::new();
    let mut refs = Vec::new();
    for event in events {
        let Some(note) = event.note else {
            continue;
        };
        if note.noteable_type.as_deref() != Some("MergeRequest") {
            continue;
        }
        let Some(project_id) = event.project_id.filter(|id| *id != 0) else {
            continue;
        };
        let Some(iid) = note.noteable_iid.filter(|iid| *iid != 0) else {
            continue;
        };
        if seen.insert((project_id, iid)) {
            refs.push(MrRef { project_id, iid });
        }
    }
    refs
}
