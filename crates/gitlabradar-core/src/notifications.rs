//! Diff-based notification events: the port of
//! `src/main/services/notifications.ts:44-241` (check functions, dedupe sets,
//! clean cache), decoupled from macOS notification display.
//!
//! Divergence by design: the TS `notify*` functions both gate on the
//! `NotificationConfig` toggles AND present the system notification. Here the
//! engine only decides WHICH changes are new — typed [`RadarEvent`]s, deduped
//! through [`NotifyState`] — and the GPUI layer (Task 13+) applies the config
//! toggles when mapping events to system notifications.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;

use crate::gitlab::enrich::diff_approvers;
use crate::models::{MergeRequest, MergeRequestAuthor, Pipeline, PipelineStatus, UserRole};

/// One radar change worth surfacing (the TS notification kinds, minus the
/// config-gated display step).
#[derive(Debug, Clone, PartialEq)]
pub enum RadarEvent {
    MrAssigned(MergeRequest),
    MrApproved {
        mr: MergeRequest,
        approver: MergeRequestAuthor,
    },
    PipelineStarted(Pipeline),
    PipelineFailed(Pipeline),
    PipelineSuccess(Pipeline),
}

/// Insertion-ordered string set (TS `Set` keeps insertion order) carrying the
/// notifications.ts clean rule: past 1000 keys, everything but the newest 500
/// is dropped.
#[derive(Default)]
struct OrderedKeySet {
    seen: HashSet<String>,
    order: VecDeque<String>,
}

impl OrderedKeySet {
    /// Inserts `key`; `true` when it was new (TS `Set.add` has no return, the
    /// callers re-check membership — this is the same observable behavior).
    fn insert(&mut self, key: String) -> bool {
        if self.seen.insert(key.clone()) {
            self.order.push_back(key);
            true
        } else {
            false
        }
    }

    /// `cleanNotificationCache`: once a set grows past 1000 entries, drop the
    /// oldest `len - 500` so exactly the newest 500 survive.
    fn clean(&mut self) {
        if self.order.len() > 1000 {
            let excess = self.order.len() - 500;
            for _ in 0..excess {
                if let Some(oldest) = self.order.pop_front() {
                    self.seen.remove(&oldest);
                }
            }
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.order.len()
    }

    fn clear(&mut self) {
        self.seen.clear();
        self.order.clear();
    }
}

/// Dedupe state for radar events — the port of the three module-level TS sets
/// (`notifiedMRs`, `notifiedPipelines`, `notifiedApprovals`). Keys:
/// `mr-assigned-{id}`, `pipeline-{kind}-{id}` (kind = started | failed |
/// success), `mr-approved-{mr_id}-{approver_id}`. An event is emitted only
/// when its key is absent; the key is inserted right after.
pub struct NotifyState {
    mr_keys: Mutex<OrderedKeySet>,
    pipeline_keys: Mutex<OrderedKeySet>,
    approval_keys: Mutex<OrderedKeySet>,
}

impl NotifyState {
    pub fn new() -> Self {
        Self::default()
    }

    /// TS `checkNewMRs`: a not-previously-seen MR notifies only in the
    /// assignee role.
    pub fn check_new_mrs(&self, old: &[MergeRequest], new: &[MergeRequest]) -> Vec<RadarEvent> {
        let old_ids: HashSet<i64> = old.iter().map(|mr| mr.id).collect();
        let mut events = Vec::new();
        for mr in new {
            if old_ids.contains(&mr.id) {
                continue;
            }
            match mr.user_role {
                UserRole::Assignee => {
                    let key = format!("mr-assigned-{}", mr.id);
                    if insert(&self.mr_keys, key) {
                        events.push(RadarEvent::MrAssigned(mr.clone()));
                    }
                }
                // TS-parity quirk: the original also checks
                // `userRole === 'mentioned'` here, but transformMergeRequest
                // never produces that role, so notifyMRMentioned is DEAD in
                // polling.ts. The variant exists in our models and is
                // deliberately left un-notified, exactly like the original.
                UserRole::Mentioned => {}
                _ => {}
            }
        }
        events
    }

    /// TS `checkNewApprovals`: author-role MRs only; each approver new since
    /// the previous poll notifies once.
    pub fn check_new_approvals(
        &self,
        old: &[MergeRequest],
        new: &[MergeRequest],
    ) -> Vec<RadarEvent> {
        let old_by_id: HashMap<i64, &MergeRequest> = old.iter().map(|mr| (mr.id, mr)).collect();
        let mut events = Vec::new();
        for mr in new {
            if mr.user_role != UserRole::Author {
                continue;
            }
            let previous = old_by_id
                .get(&mr.id)
                .map(|prev| prev.approved_by.as_slice())
                .unwrap_or(&[]);
            for approver in diff_approvers(previous, &mr.approved_by) {
                let key = format!("mr-approved-{}-{}", mr.id, approver.id);
                if insert(&self.approval_keys, key) {
                    events.push(RadarEvent::MrApproved {
                        mr: mr.clone(),
                        approver,
                    });
                }
            }
        }
        events
    }

    /// TS `checkPipelineStatusChange`: a not-previously-seen pipeline
    /// notifies only while running; a known pipeline notifies on running /
    /// failed / success transitions.
    pub fn check_pipeline_status_change(
        &self,
        old: &[Pipeline],
        new: &[Pipeline],
    ) -> Vec<RadarEvent> {
        let old_by_id: HashMap<i64, &Pipeline> = old.iter().map(|p| (p.id, p)).collect();
        let mut events = Vec::new();
        for pipeline in new {
            let Some(previous) = old_by_id.get(&pipeline.id) else {
                if pipeline.status == PipelineStatus::Running
                    && insert(&self.pipeline_keys, pipeline_key("started", pipeline.id))
                {
                    events.push(RadarEvent::PipelineStarted(pipeline.clone()));
                }
                continue;
            };
            if previous.status == pipeline.status {
                continue;
            }
            let (kind, event) = match pipeline.status {
                PipelineStatus::Running => {
                    ("started", RadarEvent::PipelineStarted(pipeline.clone()))
                }
                PipelineStatus::Failed => ("failed", RadarEvent::PipelineFailed(pipeline.clone())),
                PipelineStatus::Success => {
                    ("success", RadarEvent::PipelineSuccess(pipeline.clone()))
                }
                _ => continue,
            };
            if insert(&self.pipeline_keys, pipeline_key(kind, pipeline.id)) {
                events.push(event);
            }
        }
        events
    }

    /// TS `cleanNotificationCache`, run after every successful poll.
    pub fn clean(&self) {
        for set in [&self.mr_keys, &self.pipeline_keys, &self.approval_keys] {
            set.lock().expect("notify mutex poisoned").clean();
        }
    }

    /// TS `resetNotificationCache` (test hook).
    pub fn reset(&self) {
        for set in [&self.mr_keys, &self.pipeline_keys, &self.approval_keys] {
            set.lock().expect("notify mutex poisoned").clear();
        }
    }
}

impl Default for NotifyState {
    fn default() -> Self {
        Self {
            mr_keys: Mutex::new(OrderedKeySet::default()),
            pipeline_keys: Mutex::new(OrderedKeySet::default()),
            approval_keys: Mutex::new(OrderedKeySet::default()),
        }
    }
}

fn insert(set: &Mutex<OrderedKeySet>, key: String) -> bool {
    set.lock().expect("notify mutex poisoned").insert(key)
}

fn pipeline_key(kind: &str, id: i64) -> String {
    format!("pipeline-{kind}-{id}")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn mr(id: i64, role: UserRole) -> MergeRequest {
        // MergeRequest is the domain model: no serde container defaults.
        serde_json::from_value(json!({
            "id": id,
            "iid": id,
            "title": format!("MR {id}"),
            "description": "",
            "webUrl": "",
            "projectId": 1,
            "projectName": "Radar",
            "projectPath": "grp/radar",
            "author": { "id": 3, "username": "u3", "name": "User 3", "avatar_url": "" },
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

    fn approver(id: i64) -> MergeRequestAuthor {
        MergeRequestAuthor {
            id,
            username: format!("user{id}"),
            name: format!("User {id}"),
            avatar_url: String::new(),
        }
    }

    #[test]
    fn clean_keeps_newest_500() {
        let mut set = OrderedKeySet::default();
        for i in 0..1001 {
            set.insert(format!("k{i}"));
        }
        set.clean();
        assert_eq!(set.len(), 500);
        assert!(!set.seen.contains("k0"), "oldest dropped");
        assert!(!set.seen.contains("k500"));
        assert!(set.seen.contains("k1000"), "newest kept");
        assert!(set.insert("k0".into()), "dropped key can be re-inserted");
    }

    #[test]
    fn clean_below_threshold_is_noop() {
        let mut set = OrderedKeySet::default();
        for i in 0..1000 {
            set.insert(format!("k{i}"));
        }
        set.clean();
        assert_eq!(set.len(), 1000);
    }

    #[test]
    fn assigned_mr_notifies_once_per_key() {
        let state = NotifyState::default();
        let events = state.check_new_mrs(&[], &[mr(5, UserRole::Assignee)]);
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], RadarEvent::MrAssigned(mr) if mr.id == 5));
        assert!(
            state
                .check_new_mrs(&[], &[mr(5, UserRole::Assignee)])
                .is_empty(),
            "same key never notifies twice"
        );
    }

    #[test]
    fn mentioned_role_is_dead_like_in_ts() {
        let state = NotifyState::default();
        assert!(
            state
                .check_new_mrs(&[], &[mr(6, UserRole::Mentioned)])
                .is_empty(),
            "TS parity: the 'mentioned' branch is unreachable in polling.ts"
        );
    }

    #[test]
    fn new_approvers_notify_once() {
        let state = NotifyState::default();
        let author = mr(7, UserRole::Author);
        let mut approved = mr(7, UserRole::Author);
        approved.approved_by = vec![approver(9), approver(11)];

        let events = state.check_new_approvals(std::slice::from_ref(&author), &[approved.clone()]);
        assert_eq!(events.len(), 2, "both new approvers notify");
        assert!(
            matches!(&events[0], RadarEvent::MrApproved { mr, approver } if mr.id == 7 && approver.id == 9)
        );

        let mut same = approved.clone();
        same.approved_by = vec![approver(11), approver(9)];
        assert!(
            state
                .check_new_approvals(&[approved.clone()], &[same])
                .is_empty(),
            "reordered same approvers are not new"
        );

        let mut more = approved.clone();
        more.approved_by = vec![approver(9), approver(11), approver(13)];
        let events = state.check_new_approvals(&[approved], &[more]);
        assert_eq!(events.len(), 1, "only approver 13 is new");
        assert!(matches!(&events[0], RadarEvent::MrApproved { approver, .. } if approver.id == 13));

        // Non-author roles never notify.
        let reviewer = mr(8, UserRole::Reviewer);
        let mut reviewed = mr(8, UserRole::Reviewer);
        reviewed.approved_by = vec![approver(9)];
        assert!(state
            .check_new_approvals(&[reviewer], &[reviewed])
            .is_empty());
    }
}
