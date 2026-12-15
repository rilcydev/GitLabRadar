//! Native macOS notifications: the display half of the port of
//! `src/main/services/notifications.ts` (the diffing half lives in
//! `gitlabradar_core::notifications` as typed [`RadarEvent`]s, already
//! deduped by the engine).
//!
//! Split, exactly like the TS original, in two steps:
//! - [`gate`] — pure: event + [`NotificationConfig`] → notification copy
//!   (titles/bodies verbatim from notifications.ts) or `None` when the
//!   master switch or the per-kind toggle is off.
//! - [`dispatch`] — OS: `mac_notification_sys` delivery on a background
//!   thread (`send_notification` blocks up to ~2 s for delivery
//!   confirmation, and `wait_for_click` blocks until the notification is
//!   clicked or auto-dismissed — never on the GPUI main thread).
//!
//! Click-to-open IS supported by the crate: `wait_for_click(true)` +
//! `NotificationResponse::Click` fires when the user clicks the notification
//! contents, and we open the event's web URL there (`open <url>`, the
//! `shell.openExternal` equivalent). If the click never arrives (auto-dismiss
//! or a macOS build where the activation is swallowed), nothing happens —
//! no send-time fake open, per the controller ruling.
//!
//! The [`NotificationSink`] trait exists so the GPUI state bridge
//! ([`crate::state::RadarModel`]) is testable headlessly: production uses
//! [`OsSink`], tests inject a recording stub.

use gitlabradar_core::models::NotificationConfig;
use gitlabradar_core::notifications::RadarEvent;

/// A gated notification ready for delivery: exact TS copy plus the web URL
/// to open on click (mirrors `notification.on('click', () =>
/// shell.openExternal(...))` in notifications.ts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub url: Option<String>,
}

impl Notice {
    /// The "Send a test notification" button's one-off (TS
    /// `sendTestNotification`): `GitLabRadar` / `This is a test
    /// notification.`, deliberately not gated by any config toggle.
    pub fn test() -> Self {
        Self {
            title: "GitLabRadar".into(),
            body: "This is a test notification.".into(),
            url: None,
        }
    }
}

/// Pure gating step (TS `notify*` config checks): maps an event to its
/// notification copy, or `None` when the master switch or the kind's toggle
/// is off. Dedupe is NOT this function's job — the engine's `NotifyState`
/// already dropped repeats before events reach the UI.
///
/// TS-parity quirk: `mrMentioned` has no [`RadarEvent`] variant — the
/// original `notifyMRMentioned` was dead code (the transform never produces
/// the `mentioned` role during polling), so the flag exists but no event can
/// carry it (see `gitlabradar_core::notifications::NotifyState`).
pub fn gate(event: &RadarEvent, cfg: &NotificationConfig) -> Option<(&'static str, String)> {
    if !cfg.enabled {
        return None;
    }
    match event {
        RadarEvent::MrAssigned(mr) if cfg.new_mr_assigned => {
            // TS: `${mr.title}\nBy ${mr.author.name}`
            Some((
                "New MR assigned",
                format!("{}\nBy {}", mr.title, mr.author.name),
            ))
        }
        RadarEvent::MrApproved { mr, approver } if cfg.mr_approved => {
            // TS: `${approver.name} approved: ${mr.title}`
            Some((
                "MR approved",
                format!("{} approved: {}", approver.name, mr.title),
            ))
        }
        RadarEvent::PipelineStarted(p) if cfg.pipeline_started => {
            Some(("Pipeline started", pipeline_body(p)))
        }
        RadarEvent::PipelineFailed(p) if cfg.pipeline_failed => {
            Some(("Pipeline failed", pipeline_body(p)))
        }
        RadarEvent::PipelineSuccess(p) if cfg.pipeline_success => {
            Some(("Pipeline succeeded", pipeline_body(p)))
        }
        _ => None,
    }
}

/// TS pipeline body: `${pipeline.projectName}\nBranch: ${pipeline.ref}`.
fn pipeline_body(pipeline: &gitlabradar_core::models::Pipeline) -> String {
    format!("{}\nBranch: {}", pipeline.project_name, pipeline.r#ref)
}

/// The web URL a click should open (`shell.openExternal` in the TS click
/// handlers): the MR/pipeline page. Approval events open the MR too.
pub fn event_url(event: &RadarEvent) -> Option<&str> {
    match event {
        RadarEvent::MrAssigned(mr) | RadarEvent::MrApproved { mr, .. } => Some(&mr.web_url),
        RadarEvent::PipelineStarted(p)
        | RadarEvent::PipelineFailed(p)
        | RadarEvent::PipelineSuccess(p) => Some(&p.web_url),
    }
}

/// Where gated notifications go. Production: [`OsSink`]. Tests: a recording
/// stub, so the pump wiring is observable without macOS delivery.
pub trait NotificationSink: Send + Sync {
    fn dispatch(&self, notice: &Notice);
}

/// Inert sink for test seeding ([`crate::state::RadarModel::seeded`]):
/// headless tests default to no OS side effects.
pub(crate) struct NullSink;

impl NotificationSink for NullSink {
    fn dispatch(&self, _notice: &Notice) {}
}

/// Production sink: real macOS delivery (log-only off macOS — the port
/// targets macOS; the log keeps the limitation observable, it never fakes a
/// send).
pub struct OsSink;

impl NotificationSink for OsSink {
    fn dispatch(&self, notice: &Notice) {
        #[cfg(target_os = "macos")]
        {
            // Owned copies: the `Notification` builder borrows its strings,
            // and the delivery thread must own everything it touches.
            let title = notice.title.clone();
            let body = notice.body.clone();
            let url = notice.url.clone();
            let _ = std::thread::Builder::new()
                .name("gitlabradar-notify".into())
                .spawn(move || {
                    init_application();
                    let mut notification = mac_notification_sys::Notification::new();
                    notification
                        .title(&title)
                        .message(&body)
                        // TS `silent: false` — the default sound plays.
                        .sound(mac_notification_sys::Sound::Default);
                    if url.is_some() {
                        // Click-to-open: this send blocks until the user
                        // clicks (→ open the URL) or the notification
                        // auto-dismisses (→ nothing; never a send-time open).
                        notification.wait_for_click(true);
                    }
                    match notification.send() {
                        Ok(mac_notification_sys::NotificationResponse::Click) => {
                            if let Some(url) = url {
                                open_url(&url);
                            }
                        }
                        Ok(_) => {}
                        Err(err) => {
                            // TS `showNotification`'s `failed` handler: make
                            // a silent macOS refusal observable.
                            eprintln!("gitlabradar: notification failed to display: {err}");
                        }
                    }
                });
        }
        #[cfg(not(target_os = "macos"))]
        {
            eprintln!(
                "gitlabradar: notifications unsupported on this platform: {} / {}",
                notice.title, notice.body
            );
        }
    }
}

/// `set_application` must run once before the first delivery; the crate
/// would otherwise default to the running context's bundle id. Preferring
/// `GitLabRadar`'s installed bundle id (when the packaged app exists)
/// delivers under the app's own identity; without one the crate falls back
/// to its default, same as the TS dev build.
#[cfg(target_os = "macos")]
fn init_application() {
    use std::sync::Once;
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let bundle = mac_notification_sys::get_bundle_identifier_or_default("GitLabRadar");
        // The crate's send cannot observe a macOS refusal (a denied legacy
        // connection still returns `Ok(None)`), so the delivering identity
        // is logged once — the Task 22 on-macOS pass showed macOS 26
        // denying the NSUserNotification "legacy client" connection for
        // every bundle identity (banner never shows; see the task report).
        eprintln!("gitlabradar: notifications delivered as bundle '{bundle}'");
        let _ = mac_notification_sys::set_application(&bundle);
    });
}

/// `shell.openExternal`: hand the URL to the OS.
pub fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    let opener = "open";
    #[cfg(not(target_os = "macos"))]
    let opener = "xdg-open";
    match std::process::Command::new(opener).arg(url).spawn() {
        Ok(_) => {}
        Err(err) => eprintln!("gitlabradar: opening {url} failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitlabradar_core::models::{MergeRequest, MergeRequestAuthor, Pipeline, PipelineStatus};

    fn mr(role: gitlabradar_core::models::UserRole) -> MergeRequest {
        MergeRequest {
            id: 7,
            iid: 3,
            title: "Fix the flux capacitor".into(),
            description: String::new(),
            web_url: "https://gitlab.example/mr/7".into(),
            project_id: 11,
            project_name: "ACME / Widget".into(),
            project_path: "acme/widget".into(),
            author: MergeRequestAuthor {
                id: 1,
                name: "Ada Lovelace".into(),
                username: "ada".into(),
                avatar_url: String::new(),
            },
            user_role: role,
            account_id: "acc".into(),
            state: gitlabradar_core::models::MergeRequestState::Opened,
            draft: false,
            created_at: String::new(),
            updated_at: String::new(),
            source_branch: "feature".into(),
            target_branch: "main".into(),
            merge_status: "can_be_merged".into(),
            has_conflicts: false,
            reviewers: Vec::new(),
            assignees: Vec::new(),
            user_notes_count: 0,
            user_mentioned_in_notes: false,
            approved_by: Vec::new(),
            approvals_required: 0,
        }
    }

    fn approver() -> MergeRequestAuthor {
        MergeRequestAuthor {
            id: 9,
            name: "Grace Hopper".into(),
            username: "grace".into(),
            avatar_url: String::new(),
        }
    }

    fn pipeline(status: PipelineStatus) -> Pipeline {
        Pipeline {
            id: 42,
            status,
            r#ref: "main".into(),
            web_url: "https://gitlab.example/pipeline/42".into(),
            project_name: "ACME / Widget".into(),
            ..Default::default()
        }
    }

    fn event(kind: Kind) -> RadarEvent {
        match kind {
            Kind::Assigned => {
                RadarEvent::MrAssigned(mr(gitlabradar_core::models::UserRole::Assignee))
            }
            Kind::Approved => RadarEvent::MrApproved {
                mr: mr(gitlabradar_core::models::UserRole::Author),
                approver: approver(),
            },
            Kind::Started => RadarEvent::PipelineStarted(pipeline(PipelineStatus::Running)),
            Kind::Failed => RadarEvent::PipelineFailed(pipeline(PipelineStatus::Failed)),
            Kind::Success => RadarEvent::PipelineSuccess(pipeline(PipelineStatus::Success)),
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum Kind {
        Assigned,
        Approved,
        Started,
        Failed,
        Success,
    }

    const KINDS: [Kind; 5] = [
        Kind::Assigned,
        Kind::Approved,
        Kind::Started,
        Kind::Failed,
        Kind::Success,
    ];

    /// Each event's flag on: exact TS copy (titles and body templates).
    #[test]
    fn gate_passes_exact_ts_copy_for_every_event() {
        let mut cfg = NotificationConfig {
            enabled: true,
            new_mr_assigned: true,
            mr_mentioned: true,
            pipeline_started: true,
            pipeline_failed: true,
            pipeline_success: true,
            mr_approved: true,
        };
        let (title, body) = gate(&event(Kind::Assigned), &cfg).expect("assigned gates in");
        assert_eq!(title, "New MR assigned");
        assert_eq!(body, "Fix the flux capacitor\nBy Ada Lovelace");

        let (title, body) = gate(&event(Kind::Approved), &cfg).expect("approved gates in");
        assert_eq!(title, "MR approved");
        assert_eq!(body, "Grace Hopper approved: Fix the flux capacitor");

        let (title, body) = gate(&event(Kind::Started), &cfg).expect("started gates in");
        assert_eq!(title, "Pipeline started");
        assert_eq!(body, "ACME / Widget\nBranch: main");

        let (title, body) = gate(&event(Kind::Failed), &cfg).expect("failed gates in");
        assert_eq!(title, "Pipeline failed");
        assert_eq!(body, "ACME / Widget\nBranch: main");

        let (title, body) = gate(&event(Kind::Success), &cfg).expect("success gates in");
        assert_eq!(title, "Pipeline succeeded");
        assert_eq!(body, "ACME / Widget\nBranch: main");

        // Exhaustive combo: every subset of the five per-kind flags gates in
        // exactly its own events (master on). 2^5 = 32 combinations.
        let flags: [fn(&mut NotificationConfig, bool); 5] = [
            |c, v| c.new_mr_assigned = v,
            |c, v| c.mr_approved = v,
            |c, v| c.pipeline_started = v,
            |c, v| c.pipeline_failed = v,
            |c, v| c.pipeline_success = v,
        ];
        for mask in 0..32u32 {
            for (bit, setter) in flags.iter().enumerate() {
                setter(&mut cfg, mask & (1 << bit) != 0);
            }
            for (i, kind) in KINDS.iter().enumerate() {
                let expected = mask & (1 << i) != 0;
                assert_eq!(
                    gate(&event(*kind), &cfg).is_some(),
                    expected,
                    "mask {mask} kind {i:?}"
                );
            }
        }
    }

    /// Master off: nothing gates in, whatever the toggles.
    #[test]
    fn gate_master_off_blocks_everything() {
        let cfg = NotificationConfig {
            enabled: false,
            ..NotificationConfig::default()
        };
        for kind in KINDS {
            assert!(gate(&event(kind), &cfg).is_none(), "{kind:?}");
        }
    }

    /// Master off AND all toggles on, explicitly (the all-on/off corners of
    /// the matrix).
    #[test]
    fn gate_master_off_with_all_toggles_on_still_blocks() {
        let cfg = NotificationConfig {
            enabled: false,
            new_mr_assigned: true,
            mr_mentioned: true,
            pipeline_started: true,
            pipeline_failed: true,
            pipeline_success: true,
            mr_approved: true,
        };
        for kind in KINDS {
            assert!(gate(&event(kind), &cfg).is_none());
        }
    }

    /// Click URLs: MR pages for MR events (approvals included), pipeline
    /// pages for pipelines — the TS `shell.openExternal` targets.
    #[test]
    fn event_url_maps_to_web_pages() {
        assert_eq!(
            event_url(&event(Kind::Assigned)),
            Some("https://gitlab.example/mr/7")
        );
        assert_eq!(
            event_url(&event(Kind::Approved)),
            Some("https://gitlab.example/mr/7")
        );
        for kind in [Kind::Started, Kind::Failed, Kind::Success] {
            assert_eq!(
                event_url(&event(kind)),
                Some("https://gitlab.example/pipeline/42")
            );
        }
    }

    /// The test notification's fixed copy (TS `sendTestNotification`).
    #[test]
    fn test_notice_carries_ts_copy() {
        let notice = Notice::test();
        assert_eq!(notice.title, "GitLabRadar");
        assert_eq!(notice.body, "This is a test notification.");
        assert_eq!(notice.url, None);
    }
}
