//! MR enrichment: approval state and user-mention detection, consumed by the
//! polling engine (Task 10).
//!
//! Port of `src/main/api/approvals.ts` (`mapApprovals`, `diffApprovers`,
//! `enrichApprovals` — batched 5, best-effort) and `src/main/api/gitlab.ts`
//! `getMRNotes` / `checkUserMentionedInMR` (newest 20 notes, non-system only,
//! `@username` substring).

use std::collections::HashSet;
use std::future::Future;

use futures::future::join_all;

use super::GitLabClient;
use crate::models::wire::{GitLabApprovalsResponse, GitLabNoteResponse};
use crate::models::{MergeRequest, MergeRequestAuthor};
use crate::CoreResult;

/// Approval state of one merge request (TS `ApprovalState`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ApprovalState {
    pub approved_by: Vec<MergeRequestAuthor>,
    pub approvals_required: i64,
}

impl GitLabClient {
    /// `GET /projects/{p}/merge_requests/{i}/approvals` (TS
    /// `getMergeRequestApprovals` + `mapApprovals`): flattens the
    /// `approved_by` wrappers to their users. Missing fields default to
    /// `[]` / `0` like the TS `??` fallbacks (serde defaults on the wire
    /// models).
    pub async fn approvals(&self, project_id: i64, iid: i64) -> CoreResult<ApprovalState> {
        let res: GitLabApprovalsResponse = self
            .get_json(
                &format!("/projects/{project_id}/merge_requests/{iid}/approvals"),
                &[],
            )
            .await?;
        Ok(ApprovalState {
            approved_by: res.approved_by.into_iter().map(|a| a.user).collect(),
            approvals_required: res.approvals_required,
        })
    }

    /// Fetches the newest 20 notes of an MR (TS `getMRNotes`) and reports
    /// whether any non-system note contains `@{username}` (TS
    /// `checkUserMentionedInMR`): plain substring match on note bodies. A
    /// failed fetch counts as "not mentioned" (TS catch → `[]`).
    pub async fn is_user_mentioned(&self, project_id: i64, iid: i64, username: &str) -> bool {
        let notes: Vec<GitLabNoteResponse> = self
            .get_json(
                &format!("/projects/{project_id}/merge_requests/{iid}/notes"),
                &[
                    ("per_page".into(), "20".into()),
                    ("sort".into(), "desc".into()),
                    ("order_by".into(), "created_at".into()),
                ],
            )
            .await
            .unwrap_or_default();
        let mention = format!("@{username}");
        notes
            .iter()
            .filter(|note| !note.system)
            .any(|note| note.body.contains(&mention))
    }
}

/// Approvers present in `next` but not `prev`, compared by user id (TS
/// `diffApprovers`); encounter order preserved.
pub fn diff_approvers(
    prev: &[MergeRequestAuthor],
    next: &[MergeRequestAuthor],
) -> Vec<MergeRequestAuthor> {
    let prev_ids: HashSet<i64> = prev.iter().map(|a| a.id).collect();
    next.iter()
        .filter(|a| !prev_ids.contains(&a.id))
        .cloned()
        .collect()
}

/// Enriches each MR in place with its approval state. Best-effort: a failed
/// fetch leaves the MR's defaults and never fails (TS `enrichApprovals`).
/// Runs `batch` fetches concurrently at a time (`batch = 5` at the call
/// sites), mirroring the mention-detection loop in `polling.ts`.
pub async fn enrich_approvals<F, Fut>(mrs: &mut [MergeRequest], fetch: F, batch: usize)
where
    F: Fn(i64, i64) -> Fut,
    Fut: Future<Output = CoreResult<ApprovalState>>,
{
    let fetch = &fetch;
    for chunk in mrs.chunks_mut(batch) {
        join_all(chunk.iter_mut().map(|mr| async move {
            // Best-effort: a failed fetch leaves the MR's defaults.
            if let Ok(state) = fetch(mr.project_id, mr.iid).await {
                mr.approved_by = state.approved_by;
                mr.approvals_required = state.approvals_required;
            }
        }))
        .await;
    }
}
