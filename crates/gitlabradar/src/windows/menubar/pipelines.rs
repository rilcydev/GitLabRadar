//! Pipelines tab: the second content surface.
//!
//! Port of `src/renderer/features/pipelines/`: `PipelinesTab.tsx`
//! (visibility, dismiss/restore, loading/empty states) and `PipelineRow.tsx`
//! (row anatomy, status/source chips, trigger user, jobs grouped by stage
//! with per-job status chips). Mount point: `MenubarView::render_body`
//! swaps this in for `TabKind::Pipelines` (Task 18); Releases/Untag stay on
//! the shell placeholder until Task 19.
//!
//! Data flow, mirroring `mrs.rs`: rows render from [`RadarModel`]'s
//! published snapshot filtered by the config `dismissedPipelines` list; the
//! interactions dispatch back through the model —
//! `dismiss_pipeline`/`restore_pipelines` update the config list and
//! recompute the tray status (TS `GITLAB_DISMISS_PIPELINE`/
//! `GITLAB_RESTORE_PIPELINES`, handlers.ts:143-161).
//!
//! Deliberate TSX-over-brief decisions (documented in task-18-report.md):
//! - **No sections.** The brief describes "two sections — Running/Pending
//!   and Failed", but the binding `PipelinesTab.tsx` renders ONE flat list
//!   (`visiblePipelines.map`) in snapshot order. The running-before-failed
//!   grouping the brief saw comes from the polling layer (active pipelines
//!   are fetched first, failed appended — core `polling.rs` ports that
//!   order), not from any renderer sort or section headers. Ported
//!   literally: flat list, snapshot order preserved.
//! - **No expand/collapse.** The brief's "expandable jobs … default
//!   expanded for failed" has no counterpart in the TSX: a row's
//!   jobs-by-stage render whenever the pipeline has jobs, always visible,
//!   no per-pipeline state.
//! - **No duration display.** The TSX shows `formatTime(pipeline.createdAt)`
//!   (an age badge, top right); `pipeline.duration` is never rendered.

use std::sync::Arc;

use crate::state::RadarModel;
use gitlabradar_core::models::{JobStatus, Pipeline, PipelineJob, PipelineStatus};
use gitlabradar_core::store::ConfigStore;
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::{Sizable as _, Size as ComponentSize, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, white, AnyElement, App, Background, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use super::fmt;
use super::tabs;
use crate::windows::theme_exact as tx;

// index.html:2940-2946 / PipelineRow.tsx `STATUS_TEXT`: the known statuses'
// display names; every other status falls back to its raw wire string.
fn status_text(status: PipelineStatus) -> &'static str {
    match status {
        PipelineStatus::Running => "Running",
        PipelineStatus::Failed => "Failed",
        PipelineStatus::Success => "Success",
        PipelineStatus::Pending => "Pending",
        PipelineStatus::Canceled => "Canceled",
        PipelineStatus::Created => "created",
        PipelineStatus::WaitingForResource => "waiting_for_resource",
        PipelineStatus::Preparing => "preparing",
        PipelineStatus::Skipped => "skipped",
        PipelineStatus::Manual => "manual",
        PipelineStatus::Scheduled => "scheduled",
    }
}

// index.html:2997-3007 / PipelineRow.tsx `SOURCE_TEXT`; unknown sources
// fall back to the raw string (`SOURCE_TEXT[source] || source`).
fn source_text(source: &str) -> &str {
    match source {
        "push" => "Push",
        "web" => "Web",
        "schedule" => "Schedule",
        "api" => "API",
        "trigger" => "Trigger",
        "merge_request_event" => "MR",
        "pipeline" => "Pipeline",
        "parent_pipeline" => "Parent",
        "external" => "External",
        other => other,
    }
}

/// Status chip (background, border, text) per PipelineRow.module.css
/// `.itemTag<Status>`: running/failed/success/pending have tinted rules;
/// canceled and every other status deliberately fall back to the unstyled
/// base `.itemTag` (no `.item-tag.canceled` rule exists in the source) —
/// `None` here means "no chip colors".
fn status_chip_colors(status: PipelineStatus) -> Option<(Hsla, Hsla, Hsla)> {
    match status {
        PipelineStatus::Running => Some((
            tx::TOKEN_ACCENT_BLUE.opacity(0.15),
            tx::TOKEN_ACCENT_BLUE.opacity(0.3),
            tx::TOKEN_ACCENT_BLUE,
        )),
        PipelineStatus::Failed => Some((
            tx::TOKEN_ACCENT_RED.opacity(0.15),
            tx::TOKEN_ACCENT_RED.opacity(0.3),
            tx::TOKEN_ACCENT_RED,
        )),
        PipelineStatus::Success => Some((
            tx::TOKEN_ACCENT_GREEN.opacity(0.15),
            tx::TOKEN_ACCENT_GREEN.opacity(0.3),
            tx::TOKEN_ACCENT_GREEN,
        )),
        PipelineStatus::Pending => Some((
            tx::TOKEN_ACCENT_ORANGE.opacity(0.15),
            tx::TOKEN_ACCENT_ORANGE.opacity(0.3),
            tx::TOKEN_ACCENT_ORANGE,
        )),
        _ => None,
    }
}

/// Row icon background per `.item-icon.pipeline<Status>`: only running/
/// failed/success override the blue base — anything else stays blue. The
/// pulse animation (running) and glow shadows are CSS-only.
fn icon_background(status: PipelineStatus) -> Background {
    match status {
        PipelineStatus::Failed => tx::gradient_red(),
        PipelineStatus::Success => tx::gradient_green(),
        // Running and the default (pending/canceled/...) share the blue base.
        _ => tx::gradient_blue(),
    }
}

/// The icon's inner glyph: pause bars while running, a minus for every
/// other status (PipelineRow.tsx `RUNNING_ICON_PATH` vs the single default
/// path — there is no third variant). SVG → glyph stand-in, shell
/// convention until Task 23.
fn icon_glyph(status: PipelineStatus) -> &'static str {
    if status == PipelineStatus::Running {
        "‖"
    } else {
        "−"
    }
}

/// Job chip (border, text, dot, hover-bg) per `.jobChip<Status>`; `None`
/// border/text keeps the base chip's glass border + secondary text. Dot
/// colors from the `.jobStatusDot` rules (glow shadows and pulse animations
/// are CSS-only).
fn job_chip_colors(status: JobStatus) -> (Option<Hsla>, Option<Hsla>, Hsla, Option<Hsla>) {
    match status {
        JobStatus::Running => (
            Some(tx::TOKEN_ACCENT_BLUE.opacity(0.4)),
            Some(tx::TOKEN_ACCENT_BLUE),
            tx::TOKEN_ACCENT_BLUE,
            Some(tx::TOKEN_ACCENT_BLUE.opacity(0.1)),
        ),
        JobStatus::Success => (
            Some(tx::TOKEN_ACCENT_GREEN.opacity(0.3)),
            None,
            tx::TOKEN_ACCENT_GREEN,
            Some(tx::TOKEN_ACCENT_GREEN.opacity(0.1)),
        ),
        JobStatus::Failed => (
            Some(tx::TOKEN_ACCENT_RED.opacity(0.4)),
            Some(tx::TOKEN_ACCENT_RED),
            tx::TOKEN_ACCENT_RED,
            Some(tx::TOKEN_ACCENT_RED.opacity(0.1)),
        ),
        JobStatus::Pending => (
            Some(tx::TOKEN_ACCENT_ORANGE.opacity(0.3)),
            None,
            tx::TOKEN_ACCENT_ORANGE,
            None,
        ),
        JobStatus::Manual => (
            Some(tx::TOKEN_ACCENT_ORANGE.opacity(0.4)),
            Some(tx::TOKEN_ACCENT_ORANGE),
            tx::TOKEN_ACCENT_ORANGE,
            Some(tx::TOKEN_ACCENT_ORANGE.opacity(0.1)),
        ),
        // skipped/canceled/created share the muted dot and keep the base chip.
        JobStatus::Skipped | JobStatus::Canceled | JobStatus::Created => {
            (None, None, tx::TOKEN_TEXT_MUTED, None)
        }
    }
}

/// CSS `text-transform: capitalize`, word-wise (stage labels).
fn capitalize(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// TSX `groupJobsByStage` (index.html:2948-2957): group by stage preserving
/// first-seen order (the TS object literal iterates in insertion order).
fn group_jobs_by_stage(jobs: &[PipelineJob]) -> Vec<(&str, Vec<&PipelineJob>)> {
    let mut stages: Vec<(&str, Vec<&PipelineJob>)> = Vec::new();
    for job in jobs {
        match stages.iter_mut().find(|(stage, _)| *stage == job.stage) {
            Some((_, group)) => group.push(job),
            None => stages.push((&job.stage, vec![job])),
        }
    }
    stages
}

/// The pipeline's creation instant, or `None` when the stored string does
/// not parse (real GitLab data always parses; the TS `formatTime` would
/// render "NaNd" — not ported).
fn created_at(pipeline: &Pipeline) -> Option<jiff::Timestamp> {
    pipeline.created_at.parse().ok()
}

/// TSX loading state (`pipelines-loading`): centered "Loading pipelines…"
/// with the spinner ring standing in for the CSS-animated one (mrs.rs
/// shape).
fn loading_state(_theme: &Theme) -> AnyElement {
    // CSS-only: 0.8s linear loading-spin animation.
    div()
        .id("pipelines-loading")
        .test_support()
        .aria_label("Loading pipelines...")
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .py(px(48.0))
        .px(px(24.0))
        .child(
            div()
                .relative()
                .size(px(40.0))
                .mb(px(16.0))
                .child(
                    div()
                        .size(px(40.0))
                        .rounded_full()
                        .border_3()
                        .border_color(tx::TOKEN_GLASS_BORDER),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .left(px(10.0))
                        .w(px(20.0))
                        .h(px(3.0))
                        .bg(tx::TOKEN_ACCENT_PURPLE),
                ),
        )
        .child(
            div()
                .text_size(px(14.0))
                .text_color(tx::TOKEN_TEXT_SECONDARY)
                .child("Loading pipelines..."),
        )
        .into_any_element()
}

/// TSX `EmptyState` for a fully empty tab (`pipelines-empty`): the TSX
/// check-circle icon becomes a glyph stand-in (icons are wired in Task 23).
/// The shell gates no-accounts out before any tab body renders, so the TSX
/// empty state's "Configure GitLab" action is unreachable here and not
/// ported (same as mrs.rs).
fn empty_state(_theme: &Theme) -> AnyElement {
    div()
        .id("pipelines-empty")
        .test_support()
        .aria_label("No Pipelines")
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .py(px(48.0))
        .px(px(24.0))
        .child(
            div()
                .size(px(80.0))
                .mb(px(20.0))
                .rounded_full()
                .bg(tx::TOKEN_BG_CARD)
                .border_1()
                .border_color(tx::TOKEN_GLASS_BORDER)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(32.0))
                .text_color(tx::TOKEN_TEXT_TERTIARY)
                .child("✓"),
        )
        .child(
            div()
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tx::TOKEN_TEXT_PRIMARY)
                .mb(px(8.0))
                .child("No Pipelines"),
        )
        .child(
            div()
                .text_size(px(13.0))
                .text_color(tx::TOKEN_TEXT_SECONDARY)
                .mb(px(24.0))
                .max_w(px(260.0))
                .line_height(relative(1.5))
                .child("Active pipelines from your projects will appear here automatically"),
        )
        .into_any_element()
}

/// The pipelines tab body: dismissed notice, then the flat row list (TSX
/// `visiblePipelines.map` — snapshot order, no sort). All interactions
/// dispatch through the model so the shell (which observes the model)
/// re-renders and the tray follows.
pub fn render_tab(model: &Entity<RadarModel>, config: Arc<ConfigStore>, cx: &App) -> AnyElement {
    let theme = Theme::global(cx);
    let snapshot = model.read(cx).snapshot();
    // TSX: the whole tab shows the loading state until the first poll
    // settles (TS `data.isLoading` → `RadarSnapshot.loading`).
    if snapshot.loading {
        return loading_state(theme);
    }
    // TSX `visiblePipelines = data.pipelines.filter(p => !dismissedPipelineIds.includes(p.id))`.
    let dismissed: Vec<i64> = config.get().dismissed_pipelines.clone();
    let visible: Vec<&Pipeline> = snapshot
        .pipelines
        .iter()
        .filter(|pipeline| !dismissed.contains(&pipeline.id))
        .collect();
    let dismissed_count = snapshot.pipelines.len() - visible.len();

    // TSX: the empty state wins over everything (including the notice).
    if visible.is_empty() && dismissed_count == 0 {
        return empty_state(theme);
    }

    let mut root = div()
        .id("pipelines-list")
        .test_support()
        .flex()
        .flex_col()
        .w_full();

    if dismissed_count > 0 {
        root = root.child(dismissed_notice(dismissed_count, &config, model, theme));
    }

    for pipeline in &visible {
        root = root.child(row(pipeline, &config, model, theme));
    }

    root.into_any_element()
}

/// "N hidden — Show all" notice above the rows (TSX `dismissedNotice`, with
/// its `pipeline${count > 1 ? 's' : ''}` pluralization).
fn dismissed_notice(
    count: usize,
    config: &Arc<ConfigStore>,
    model: &Entity<RadarModel>,
    _theme: &Theme,
) -> AnyElement {
    div()
        .id("dismissed-pipelines-notice")
        .test_support()
        .aria_label(format!(
            "{count} pipeline{} hidden",
            if count > 1 { "s" } else { "" }
        ))
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .px(px(16.0))
        .py(px(10.0))
        .mb(px(12.0))
        .rounded(px(tx::RADIUS_MD))
        .bg(tx::TOKEN_BG_CARD)
        .border_1()
        .border_color(tx::TOKEN_GLASS_BORDER)
        .text_size(px(12.0))
        .text_color(tx::TOKEN_TEXT_SECONDARY)
        .child(format!(
            "{count} pipeline{} hidden",
            if count > 1 { "s" } else { "" }
        ))
        .child(
            div()
                .id("restore-pipelines-btn")
                .test_support()
                .aria_label("Show all")
                .cursor_pointer()
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(tx::TOKEN_GLASS_BORDER)
                .text_size(px(11.0))
                .text_color(tx::TOKEN_TEXT_PRIMARY)
                .hover(move |style| {
                    style
                        .bg(tx::TOKEN_BG_CARD_HOVER)
                        .border_color(tx::TOKEN_ACCENT_PURPLE)
                })
                .child("Show all")
                .on_click({
                    let config = Arc::clone(config);
                    let model = model.clone();
                    move |_, _, cx| {
                        model.update(cx, |model, cx| model.restore_pipelines(&config, cx));
                    }
                }),
        )
        .into_any_element()
}

/// One pipeline row — `PipelineRow.tsx` transcribed: status icon (40px,
/// pause/minus glyph), header (project title with the
/// `projectPath || projectName || 'Pipeline'` fallback chain, branch tag,
/// age, dismiss), status + source chips, trigger user, and — whenever the
/// pipeline has jobs — the stages with their job chips, always visible (the
/// TSX has no expand/collapse). Clicking anywhere except a job chip or the
/// dismiss button opens the pipeline's `webUrl` (TSX `onOpen`).
fn row(
    pipeline: &Pipeline,
    config: &Arc<ConfigStore>,
    model: &Entity<RadarModel>,
    theme: &Theme,
) -> AnyElement {
    let content = {
        let mut content = div().flex().flex_col().flex_1().min_w_0().w_full();
        content = content.child(row_header(pipeline, config, model, theme));
        content = content.child(meta_row(pipeline, theme));
        if let Some(trigger) = trigger_row(pipeline, theme) {
            content = content.child(trigger);
        }
        if let Some(jobs) = jobs_block(pipeline, theme) {
            content = content.child(jobs);
        }
        content
    };

    tabs::row_card(
        SharedString::from(format!("pipeline-row-{}", pipeline.id)),
        theme,
    )
    .on_click({
        let url = pipeline.web_url.clone();
        move |_, _, cx| {
            cx.open_url(&url);
        }
    })
    .relative()
    .child(
        div()
            .flex()
            .items_start()
            .gap(px(14.0))
            .child(icon_box(pipeline, theme))
            .child(content),
    )
    .into_any_element()
}

/// TSX `.item-icon.pipeline` (40px rounded box, white glyph): gradient
/// backgrounds from `tokens.css`.
fn icon_box(pipeline: &Pipeline, _theme: &Theme) -> AnyElement {
    // `.item-icon` 40px, `--radius-md` 12px, gradient background, white
    // svg (glyph stand-in). CSS-only: glow box-shadow and running pulse.
    div()
        .size(px(40.0))
        .rounded(px(tx::RADIUS_MD))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .bg(icon_background(pipeline.status))
        .text_color(white())
        .text_size(px(14.0))
        .child(icon_glyph(pipeline.status))
        .into_any_element()
}

/// TSX `.item-header` (margin-bottom overridden to 6px inline): title
/// column (project title + branch tag) and the right-aligned age + dismiss.
fn row_header(
    pipeline: &Pipeline,
    config: &Arc<ConfigStore>,
    model: &Entity<RadarModel>,
    theme: &Theme,
) -> AnyElement {
    let id = pipeline.id;
    // index.html:3017 — the fallback chain, literally.
    let title = if !pipeline.project_path.is_empty() {
        pipeline.project_path.clone()
    } else if !pipeline.project_name.is_empty() {
        pipeline.project_name.clone()
    } else {
        "Pipeline".to_string()
    };

    let mut header = div().flex().items_start().gap_2p5().mb(px(6.0));
    header = header.child(
        div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .id(SharedString::from(format!("pipeline-title-{id}")))
                    .test_support()
                    .aria_label(title.clone())
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tx::TOKEN_TEXT_PRIMARY)
                    .truncate()
                    .mb(px(4.0))
                    .child(title),
            )
            .child(branch_tag(pipeline, theme)),
    );
    let mut right = div().ml_auto().flex().items_center().gap_2();
    // TSX `formatTime(pipeline.createdAt)`: unparsable dates (never in real
    // data) skip the badge rather than port TS's "NaNd".
    if let Some(age) = created_at(pipeline).map(fmt::age) {
        right = right.child(
            div()
                .id(SharedString::from(format!("pipeline-time-{id}")))
                .test_support()
                .aria_label(age.clone())
                .flex_shrink_0()
                .mt(px(2.0))
                .text_size(px(11.0))
                .text_color(tx::TOKEN_TEXT_TERTIARY)
                .child(age),
        );
    }
    right = right.child(dismiss_button(pipeline, config, model, theme));
    header.child(right).into_any_element()
}

/// TSX `.pipelineBranch`: the ref in a purple-tinted mono tag with the git
/// branch glyph (the TSX inline SVG → glyph stand-in, shell convention).
fn branch_tag(pipeline: &Pipeline, theme: &Theme) -> AnyElement {
    div()
        .id(SharedString::from(format!(
            "pipeline-branch-{}",
            pipeline.id
        )))
        .test_support()
        .aria_label(pipeline.r#ref.clone())
        .flex()
        .items_center()
        .gap(px(4.0))
        .min_w_0()
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .bg(tx::TOKEN_ACCENT_PURPLE.opacity(0.15))
        .border_1()
        .border_color(tx::TOKEN_ACCENT_PURPLE.opacity(0.3))
        .font_family(theme.mono_font_family.clone())
        .text_size(px(11.0))
        .text_color(tx::TOKEN_ACCENT_PURPLE)
        .child("⎇")
        .child(div().truncate().child(pipeline.r#ref.clone()))
        .into_any_element()
}

/// TSX `.itemDismiss` with the inline `opacity: 0.5` (which wins over any
/// hover rule in the source — reproduced literally).
fn dismiss_button(
    pipeline: &Pipeline,
    config: &Arc<ConfigStore>,
    model: &Entity<RadarModel>,
    _theme: &Theme,
) -> AnyElement {
    let id = pipeline.id;
    div()
        .id(SharedString::from(format!("pipeline-dismiss-{id}")))
        .test_support()
        .aria_label("Hide this pipeline")
        .size(px(24.0))
        .ml(px(8.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .cursor_pointer()
        .text_size(px(11.0))
        .text_color(tx::TOKEN_TEXT_TERTIARY)
        .opacity(0.5)
        .hover(move |style| {
            style
                .bg(tx::TOKEN_ACCENT_RED.opacity(0.15))
                .text_color(tx::TOKEN_ACCENT_RED)
                .opacity(1.0)
        })
        // Glyph stands in for the TSX × SVG; icons/assets are wired in
        // Task 23.
        .child("✕")
        .on_click({
            let config = Arc::clone(config);
            let model = model.clone();
            move |_, _, cx| {
                // TSX: stopPropagation so the row's open-url handler does
                // not fire.
                cx.stop_propagation();
                model.update(cx, |model, cx| model.dismiss_pipeline(id, &config, cx));
            }
        })
        .into_any_element()
}

/// TSX `.item-meta` (margin-bottom overridden to 8px inline): the status
/// chip (per-status colors, base-unstyled otherwise) and the inline-styled
/// source chip (bg-base-menubar / text-tertiary / glass-border).
fn meta_row(pipeline: &Pipeline, _theme: &Theme) -> AnyElement {
    let id = pipeline.id;
    let text = status_text(pipeline.status);
    let source = source_text(&pipeline.source);
    let mut meta = div().flex().items_center().gap_2().mt(px(8.0)).mb(px(8.0));
    let chip = div()
        .id(SharedString::from(format!("pipeline-status-{id}")))
        .test_support()
        .aria_label(text)
        .px(px(10.0))
        .py(px(4.0))
        .rounded_full()
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        // The CSS uppercases; the ported strings are already display-cased
        // (T17 keeps literal text, aria labels stable).
        .child(text.to_uppercase());
    meta = meta.child(match status_chip_colors(pipeline.status) {
        Some((bg, border, fg)) => chip.bg(bg).border_1().border_color(border).text_color(fg),
        None => chip.text_color(tx::TOKEN_TEXT_PRIMARY),
    });
    meta.child(
        div()
            .id(SharedString::from(format!("pipeline-source-{id}")))
            .test_support()
            .aria_label(source.to_string())
            .px(px(10.0))
            .py(px(4.0))
            .rounded_full()
            .text_size(px(10.0))
            .font_weight(FontWeight::MEDIUM)
            .bg(tx::TOKEN_BG_BASE)
            .border_1()
            .border_color(tx::TOKEN_GLASS_BORDER)
            .text_color(tx::TOKEN_TEXT_TERTIARY)
            .child(source.to_uppercase()),
    )
    .into_any_element()
}

/// TSX `.pipelineTrigger` (index.html:2984-2994): only rendered with a
/// triggering user; the 18px avatar only when `avatar_url` is non-empty —
/// NO placeholder fallback either way (the source renders nothing at all
/// without one, so `Avatar`'s initials would be an invention).
fn trigger_row(pipeline: &Pipeline, _theme: &Theme) -> Option<AnyElement> {
    let user = pipeline.user.as_ref()?;
    let id = pipeline.id;
    let name = if user.name.is_empty() {
        user.username.clone()
    } else {
        user.name.clone()
    };
    let mut user_row = div().flex().items_center().gap_1p5();
    if !user.avatar_url.is_empty() {
        user_row = user_row.child(
            Avatar::new()
                .with_size(ComponentSize::Size(px(18.0)))
                .name(name.clone())
                .src(user.avatar_url.clone()),
        );
    }
    user_row = user_row.child(
        div()
            .id(SharedString::from(format!("pipeline-trigger-name-{id}")))
            .test_support()
            .aria_label(name.clone())
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(tx::TOKEN_TEXT_SECONDARY)
            .child(name.clone()),
    );
    Some(
        div()
            .id(SharedString::from(format!("pipeline-trigger-{id}")))
            .test_support()
            .aria_label(name)
            .flex()
            .items_center()
            .gap_2()
            .mt(px(8.0))
            .pt(px(8.0))
            .border_t_1()
            .border_color(tx::TOKEN_GLASS_BORDER)
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(tx::TOKEN_TEXT_TERTIARY)
                    .child("Triggered by"),
            )
            .child(user_row)
            .into_any_element(),
    )
}

/// TSX `.pipelineJobs` (index.html:2959-2981): only rendered when there are
/// jobs — always, with no expand/collapse state (see the module doc). One
/// `.pipelineStage` block per first-seen stage: stage header (icon + label)
/// then the wrapped job chips.
fn jobs_block(pipeline: &Pipeline, theme: &Theme) -> Option<AnyElement> {
    let jobs = pipeline.jobs.as_ref()?;
    if jobs.is_empty() {
        return None;
    }
    let id = pipeline.id;
    let mut block = div()
        .id(SharedString::from(format!("pipeline-jobs-{id}")))
        .test_support()
        .flex()
        .flex_col()
        .gap_2()
        .mt(px(12.0))
        .pt(px(12.0))
        .border_t_1()
        .border_color(tx::TOKEN_GLASS_BORDER);
    for (index, (stage, stage_jobs)) in group_jobs_by_stage(jobs).into_iter().enumerate() {
        let mut chips = div().flex().flex_wrap().gap(px(5.0)).flex_1().min_w_0();
        for job in stage_jobs {
            chips = chips.child(job_chip(job, theme));
        }
        block = block.child(
            div()
                .id(SharedString::from(format!("pipeline-stage-{id}-{index}")))
                .test_support()
                .aria_label(stage)
                .flex()
                .items_center()
                .gap_2()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(tx::RADIUS_SM))
                .bg(tx::TOKEN_BG_BASE)
                .border_1()
                .border_color(tx::TOKEN_GLASS_BORDER)
                .child(
                    // `.stageHeader`: fixed 70px icon + label column.
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .w(px(70.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .size(px(16.0))
                                .rounded(px(4.0))
                                .bg(tx::TOKEN_BG_CARD)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(8.0))
                                .text_color(tx::TOKEN_TEXT_TERTIARY)
                                // Glyph stands in for the TSX circle SVG.
                                .child("◯"),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tx::TOKEN_TEXT_SECONDARY)
                                .truncate()
                                .child(capitalize(stage)),
                        ),
                )
                .child(chips),
        );
    }
    Some(block.into_any_element())
}

/// TSX `.jobChip` (index.html:3058-3066): dot + (manual ▶) + name; clicking
/// a chip opens ITS `webUrl`, not the pipeline's (guarded on non-empty —
/// `PipelineJob.webUrl`'s non-optionality is a compile-time claim, not a
/// runtime guarantee, exactly as the TSX comments).
fn job_chip(job: &PipelineJob, _theme: &Theme) -> AnyElement {
    let (border, text, dot, hover_bg) = job_chip_colors(job.status);
    div()
        .id(SharedString::from(format!("pipeline-job-{}", job.id)))
        .test_support()
        .aria_label(job.name.clone())
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(12.0))
        .max_w(px(110.0))
        .bg(tx::TOKEN_BG_CARD)
        .border_1()
        .border_color(border.unwrap_or(tx::TOKEN_GLASS_BORDER))
        .text_color(text.unwrap_or(tx::TOKEN_TEXT_SECONDARY))
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .overflow_hidden()
        .when_some(hover_bg, |el, bg| el.hover(move |style| style.bg(bg)))
        .on_click({
            let url = job.web_url.clone();
            move |_, _, cx| {
                cx.stop_propagation();
                if !url.is_empty() {
                    cx.open_url(&url);
                }
            }
        })
        .child(div().size(px(6.0)).rounded_full().flex_shrink_0().bg(dot))
        .children((job.status == JobStatus::Manual).then(|| {
            div()
                .text_size(px(8.0))
                .text_color(tx::TOKEN_ACCENT_ORANGE)
                .child("▶")
        }))
        .child(div().text_size(px(10.0)).truncate().child(job.name.clone()))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gitlabradar_core::models::{AppConfig, JobStatus, PipelineUser};
    use gitlabradar_core::polling::{RadarSnapshot, UntagSnapshot};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext as _, Context, ElementId, Render, TestAppContext, Window};

    use super::*;

    // ---- fixtures -------------------------------------------------------

    /// Hermetic data dir (process id keeps parallel tests apart).
    fn data_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gitlabradar-pipelines-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test data dir");
        dir
    }

    fn config_with(name: &str, configure: impl FnOnce(&mut AppConfig)) -> Arc<ConfigStore> {
        let store = ConfigStore::load(&data_dir(name)).expect("config store loads");
        store.update(configure);
        Arc::new(store)
    }

    fn pipe(id: i64, status: PipelineStatus) -> Pipeline {
        Pipeline {
            id,
            status,
            r#ref: "main".into(),
            web_url: format!("https://gitlab.example/group/proj/-/pipelines/{id}"),
            project_id: 1,
            project_name: format!("proj-{id}"),
            project_path: "group/proj".into(),
            account_id: "a1".into(),
            // Fixed past instant — the age badge asserts presence, not text.
            created_at: "2026-12-10T10:00:00Z".into(),
            source: "push".into(),
            ..Default::default()
        }
    }

    fn job(id: i64, stage: &str, name: &str, status: JobStatus) -> PipelineJob {
        PipelineJob {
            id,
            name: name.into(),
            stage: stage.into(),
            status,
            web_url: format!("https://gitlab.example/group/proj/-/jobs/{id}"),
            ..Default::default()
        }
    }

    /// The brief's canned snapshot: 1 running pipeline with 3 jobs over 2
    /// stages, 1 failed (with a job — jobs render unconditionally, see the
    /// module doc), 1 pipeline whose id sits in the config dismissed list.
    /// Order = the polling layer's display order: active first, failed after.
    fn canned_snapshot() -> Arc<RadarSnapshot> {
        let mut snapshot = RadarSnapshot::empty();
        snapshot.loading = false;

        let mut running = pipe(1, PipelineStatus::Running);
        running.jobs = Some(vec![
            job(1, "build", "compile", JobStatus::Running),
            job(2, "test", "unit", JobStatus::Running),
            job(3, "build", "lint", JobStatus::Success),
        ]);
        running.user = Some(PipelineUser {
            id: 7,
            username: "alice".into(),
            name: "Alice Trigger".into(),
            avatar_url: String::new(),
        });

        let mut failed = pipe(2, PipelineStatus::Failed);
        failed.source = "web".into();
        failed.jobs = Some(vec![job(4, "deploy", "upload", JobStatus::Failed)]);

        snapshot.pipelines = vec![running, failed, pipe(3, PipelineStatus::Running)];
        Arc::new(snapshot)
    }

    fn canned_untag(snapshot: &RadarSnapshot) -> Arc<UntagSnapshot> {
        Arc::new(UntagSnapshot {
            untag_projects: Vec::new(),
            excluded_count: 0,
            last_updated: snapshot.last_updated,
            loading: false,
        })
    }

    /// A minimal window host rendering exactly the pipelines tab,
    /// re-rendering on every model notify — the same observer wiring
    /// MenubarView uses.
    struct PipelinesHost {
        model: Entity<RadarModel>,
        config: Arc<ConfigStore>,
    }

    impl Render for PipelinesHost {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(render_tab(&self.model, Arc::clone(&self.config), cx))
        }
    }

    /// Boots the host over the canned snapshot with pipeline 3 dismissed,
    /// per the brief's fixture.
    fn host_window(
        cx: &mut TestAppContext,
        name: &str,
    ) -> (
        gpui_kit::WindowHandle<PipelinesHost>,
        Entity<RadarModel>,
        Arc<ConfigStore>,
    ) {
        cx.update(gpui_kit::init);
        let config = config_with(name, |config| config.dismissed_pipelines.push(3));
        let handle = gitlabradar_core::polling::spawn(data_dir(&format!("{name}-engine")));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let snapshot = canned_snapshot();
            model.apply_snapshots(Arc::clone(&snapshot), canned_untag(&snapshot), cx);
        });
        let window = open_stateless_window(cx, &model, &config);
        (window, model, config)
    }

    fn open_stateless_window(
        cx: &mut TestAppContext,
        model: &Entity<RadarModel>,
        config: &Arc<ConfigStore>,
    ) -> gpui_kit::WindowHandle<PipelinesHost> {
        let config = Arc::clone(config);
        let model = model.clone();
        // Tall enough that every row is on screen — clicks require
        // visibility (find works for offscreen elements, not clicks).
        cx.open_window(
            gpui_kit::size(gpui_kit::px(420.0), gpui_kit::px(900.0)),
            move |_, cx| {
                let host = PipelinesHost { model, config };
                cx.observe(&host.model, |_, _, cx| cx.notify()).detach();
                host
            },
        )
    }

    fn element_id(id: impl Into<SharedString>) -> ElementId {
        ElementId::Name(id.into())
    }

    // ---- rows / order / dismissed (the brief's Step 1 list) --------------

    #[gpui_kit::test]
    fn rows_render_in_snapshot_order_with_dismissed_absent(cx: &mut TestAppContext) {
        let (handle, _model, _config) = host_window(cx, "order");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("pipeline-row-1")).is_some());
            assert!(window.try_find(element_id("pipeline-row-2")).is_some());
            assert!(
                window.try_find(element_id("pipeline-row-3")).is_none(),
                "the dismissed id must not render"
            );
            // Flat list in snapshot order: running (1) above failed (2).
            let y = |id: i64| {
                window
                    .find(element_id(format!("pipeline-row-{id}")))
                    .bounds()
                    .origin
                    .y
            };
            assert!(y(1) < y(2));
            // The dismissed footer, with the TSX pluralization.
            assert_eq!(
                window
                    .find(element_id("dismissed-pipelines-notice"))
                    .label(),
                Some("1 pipeline hidden")
            );
            assert!(window
                .try_find(element_id("restore-pipelines-btn"))
                .is_some());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn status_and_source_chips_render_per_the_tsx_maps(cx: &mut TestAppContext) {
        let (handle, _model, _config) = host_window(cx, "chips");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("pipeline-status-1")).label(),
                Some("Running")
            );
            assert_eq!(
                window.find(element_id("pipeline-status-2")).label(),
                Some("Failed")
            );
            assert_eq!(
                window.find(element_id("pipeline-source-1")).label(),
                Some("Push")
            );
            assert_eq!(
                window.find(element_id("pipeline-source-2")).label(),
                Some("Web")
            );
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn unknown_statuses_and_sources_fall_back_to_the_raw_string() {
        // TS `STATUS_TEXT[status] || status` / `SOURCE_TEXT[source] || source`.
        assert_eq!(status_text(PipelineStatus::Created), "created");
        assert_eq!(
            status_text(PipelineStatus::WaitingForResource),
            "waiting_for_resource"
        );
        assert_eq!(status_text(PipelineStatus::Preparing), "preparing");
        assert_eq!(status_text(PipelineStatus::Scheduled), "scheduled");
        assert_eq!(source_text("merge_request_event"), "MR");
        assert_eq!(source_text("parent_pipeline"), "Parent");
        assert_eq!(source_text("mystery"), "mystery");
    }

    #[gpui_kit::test]
    fn jobs_group_by_stage_in_first_seen_order_always_visible(cx: &mut TestAppContext) {
        let (handle, _model, _config) = host_window(cx, "stages");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // First-seen stage order: "build" (jobs 1, 3) before "test"
            // (job 2) — TSX `groupJobsByStage` insertion order.
            assert_eq!(
                window.find(element_id("pipeline-stage-1-0")).label(),
                Some("build")
            );
            assert_eq!(
                window.find(element_id("pipeline-stage-1-1")).label(),
                Some("test")
            );
            let y = |i: usize| {
                window
                    .find(element_id(format!("pipeline-stage-1-{i}")))
                    .bounds()
                    .origin
                    .y
            };
            assert!(y(0) < y(1));
            // Every job chip renders, including the repeated stage's second
            // job (grouped under the same stage block, not a new one).
            for id in [1, 2, 3, 4] {
                assert!(window
                    .try_find(element_id(format!("pipeline-job-{id}")))
                    .is_some());
            }
            assert!(
                window.try_find(element_id("pipeline-stage-1-2")).is_none(),
                "three stage blocks would mean grouping broke"
            );
            // TSX has no expand/collapse: the failed row's jobs render
            // without any interaction.
            assert!(window.try_find(element_id("pipeline-jobs-2")).is_some());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn row_anatomy_renders_title_fallback_trigger_user_and_age(cx: &mut TestAppContext) {
        let (handle, _model, _config) = host_window(cx, "anatomy");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // TSX fallback chain: projectPath || projectName || 'Pipeline'.
            assert_eq!(
                window.find(element_id("pipeline-title-1")).label(),
                Some("group/proj")
            );
            assert_eq!(
                window.find(element_id("pipeline-title-2")).label(),
                Some("group/proj")
            );
            // Branch tag with the git glyph.
            assert!(window.try_find(element_id("pipeline-branch-1")).is_some());
            // Trigger user: label + name (avatar_url is empty in the
            // fixture → no avatar element, TSX renders nothing there).
            assert!(window.try_find(element_id("pipeline-trigger-1")).is_some());
            assert_eq!(
                window.find(element_id("pipeline-trigger-name-1")).label(),
                Some("Alice Trigger")
            );
            assert!(window.try_find(element_id("pipeline-trigger-2")).is_none());
            // Age badge (TSX formatTime) and the jobs container ids.
            assert!(window.try_find(element_id("pipeline-time-1")).is_some());
            assert!(window.try_find(element_id("pipeline-jobs-1")).is_some());
            assert!(window.try_find(element_id("pipeline-jobs-2")).is_some());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn dismiss_click_moves_id_to_config_and_recomputes_tray_status(cx: &mut TestAppContext) {
        let (handle, model, config) = host_window(cx, "dismiss-click");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("pipeline-row-1")).is_some());
            window.click(element_id("pipeline-dismiss-1"), cx);
            window.render_frame(cx);
            assert!(window.try_find(element_id("pipeline-row-1")).is_none());
            // Fixture already dismisses id 3 — the notice pluralizes to 2.
            assert_eq!(
                window
                    .find(element_id("dismissed-pipelines-notice"))
                    .label(),
                Some("2 pipelines hidden")
            );
        })
        .expect("window alive");
        assert_eq!(config.get().dismissed_pipelines, vec![3, 1]);
        assert_eq!(
            model.update(cx, |model, _| model.status_recalculations()),
            1
        );
    }

    #[gpui_kit::test]
    fn restore_click_clears_the_dismissed_list_and_brings_rows_back(cx: &mut TestAppContext) {
        let (handle, _model, config) = host_window(cx, "restore");
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(element_id("pipeline-row-3")).is_none());
            window.click(element_id("restore-pipelines-btn"), cx);
            window.render_frame(cx);
            assert!(window.try_find(element_id("pipeline-row-3")).is_some());
            assert!(window
                .try_find(element_id("dismissed-pipelines-notice"))
                .is_none());
        })
        .expect("window alive");
        assert!(config.get().dismissed_pipelines.is_empty());
    }

    #[gpui_kit::test]
    fn loading_snapshot_renders_the_loading_state(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        // The pre-first-poll state: `RadarSnapshot::empty()` starts loading.
        let config = config_with("loading", |_| {});
        let handle = gitlabradar_core::polling::spawn(data_dir("loading-engine"));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let snapshot = RadarSnapshot::empty();
            assert!(snapshot.loading, "empty snapshot starts loading");
            model.apply_snapshots(
                Arc::new(snapshot),
                canned_untag(&RadarSnapshot::empty()),
                cx,
            );
        });
        let window = open_stateless_window(cx, &model, &config);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("pipelines-loading")).label(),
                Some("Loading pipelines...")
            );
            // Loading wins over the row list and the empty state.
            assert!(window.try_find(element_id("pipelines-list")).is_none());
            assert!(window.try_find(element_id("pipelines-empty")).is_none());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn empty_snapshot_renders_the_empty_state(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let config = config_with("empty", |_| {});
        let handle = gitlabradar_core::polling::spawn(data_dir("empty-engine"));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let mut snapshot = RadarSnapshot::empty();
            snapshot.loading = false;
            model.apply_snapshots(
                Arc::new(snapshot),
                canned_untag(&RadarSnapshot::empty()),
                cx,
            );
        });
        let window = open_stateless_window(cx, &model, &config);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("pipelines-empty")).label(),
                Some("No Pipelines")
            );
        })
        .expect("window alive");
    }
}
