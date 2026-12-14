//! Wire/domain model contract tests (Task 2).
//! Fixtures mirror the real GitLab payloads consumed by `src/main/api/gitlab.ts`.

#[test]
fn mr_wire_ignores_unknown_fields() {
    let raw = r#"{"id":1,"iid":2,"title":"t","description":"","web_url":"u","project_id":3,
        "author":{"id":1,"username":"a","name":"A","avatar_url":""},"state":"opened","draft":false,
        "created_at":"2026-12-14T10:00:00Z","updated_at":"2026-12-14T10:00:00Z",
        "source_branch":"f","target_branch":"m","merge_status":"can_be_merged","has_conflicts":false,
        "reviewers":[],"assignees":[],"user_notes_count":0,"extra_field":42}"#;
    let mr: gitlabradar_core::models::wire::GitLabMergeRequestResponse =
        serde_json::from_str(raw).unwrap();
    assert_eq!(mr.id, 1);
}

#[test]
fn domain_mr_serializes_camel_case() {
    use gitlabradar_core::models::*;
    let mr: MergeRequest = serde_json::from_str(
        r#"{"id":1,"iid":2,"title":"t","description":"",
        "webUrl":"u","projectId":3,"projectName":"p","projectPath":"p/t",
        "author":{"id":1,"username":"a","name":"A","avatar_url":""},"userRole":"assignee",
        "accountId":"acc","state":"opened","draft":false,
        "createdAt":"2026-12-14T10:00:00Z","updatedAt":"2026-12-14T10:00:00Z",
        "sourceBranch":"f","targetBranch":"m","mergeStatus":"can_be_merged","hasConflicts":false,
        "reviewers":[],"assignees":[],"userNotesCount":0,"userMentionedInNotes":false,
        "approvedBy":[],"approvalsRequired":0}"#,
    )
    .unwrap();
    let s = serde_json::to_value(&mr).unwrap();
    assert!(s.get("userRole").is_some() && s.get("webUrl").is_some());
}
