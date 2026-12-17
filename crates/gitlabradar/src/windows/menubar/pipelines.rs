//! Pipelines tab: the second content surface.
//!
//! Port of `src/renderer/features/pipelines/`: `PipelinesTab.tsx`
//! (visibility, dismiss/restore, loading/empty states) and `PipelineRow.tsx`
//! (row anatomy, status/source chips, trigger user, jobs grouped by stage
//! with per-job status chips).
//!
//! Data flow, mirroring `mrs.rs`: rows render from [`RadarModel`]'s
//! published snapshot filtered by the config `dismissedPipelines` list; the
//! interactions dispatch back through the model —
//! `dismiss_pipeline`/`restore_pipelines` update the config list and
//! recompute the tray status.
//!
//! Ported literally from the TSX: one flat list in snapshot order (the
//! polling layer already emits active pipelines before failed ones), no
//! expand/collapse for jobs (their stage groups render whenever jobs exist),
//! and the header age is `formatTime(pipeline.createdAt)` — `duration` is
//! never rendered.

use std::sync::Arc;

use crate::state::RadarModel;
use gitlabradar_core::models::{JobStatus, Pipeline, PipelineJob, PipelineStatus};
use gitlabradar_core::store::ConfigStore;
use gpui_kit::component::Theme;
use gpui_kit::{
    div, px, relative, white, AnyElement, App, Background, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use super::fmt;
use super::tabs;
use crate::windows::theme_exact as tx;

// Original SVGs from `PipelineRow.tsx` (16px icon paths inside a 16×16
// viewBox), passed to [`tx::icon`].
const RUNNING_ICON_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 0a8 8 0 1 0 0 16A8 8 0 0 0 8 0zm-.5 4.75a.75.75 0 0 1 1.5 0v3.5a.75.75 0 0 1-1.5 0v-3.5zM8 12a1 1 0 1 1 0-2 1 1 0 0 1 0 2z"/></svg>"#;
const DEFAULT_STATUS_ICON_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 0a8 8 0 1 0 0 16A8 8 0 0 0 8 0zm3.5 7.5a.5.5 0 0 1 0 1h-7a.5.5 0 0 1 0-1h7z"/></svg>"#;
const BRANCH_ICON_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M9.5 3.25a2.25 2.25 0 1 1 3 2.122V6A2.5 2.5 0 0 1 10 8.5H6a1 1 0 0 0-1 1v1.128a2.251 2.251 0 1 1-1.5 0V5.372a2.25 2.25 0 1 1 1.5 0v1.836A2.492 2.492 0 0 1 6 7h4a1 1 0 0 0 1-1v-.628A2.25 2.25 0 0 1 9.5 3.25zm-6 0a.75.75 0 1 0 1.5 0 .75.75 0 0 0-1.5 0zm8.25-.75a.75.75 0 1 0 0 1.5.75.75 0 0 0 0-1.5zM4.25 12a.75.75 0 1 0 0 1.5.75.75 0 0 0 0-1.5z"/></svg>"#;
const STAGE_ICON_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 4a4 4 0 1 1 0 8 4 4 0 0 1 0-8z"/></svg>"#;

/// `--shadow-sm` dark `rgba(0, 0, 0, 0.3)` / light `rgba(0, 0, 0, 0.08)`.
const HSLA_BLACK_30: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.0,
    a: 0.3,
};
const HSLA_BLACK_08: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.0,
    a: 0.08,
};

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
/// canceled and every other status fall back to the unstyled base
/// `.item-tag` (no `.item-tag.canceled` rule exists in the source).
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

/// Row icon background and glow per `.item-icon.pipeline<Status>`: only
/// running/failed/success override the blue base — anything else stays blue.
fn icon_style(status: PipelineStatus) -> (Background, Hsla) {
    match status {
        PipelineStatus::Failed => (tx::gradient_red(), tx::TOKEN_ACCENT_RED_GLOW),
        PipelineStatus::Success => (tx::gradient_green(), tx::TOKEN_ACCENT_GREEN_GLOW),
        _ => (tx::gradient_blue(), tx::TOKEN_ACCENT_BLUE_GLOW),
    }
}

/// Job chip colors per `.jobChip<Status>`; `None` border/text keeps the base
/// chip's glass border + secondary text.
struct JobChipColors {
    border: Option<Hsla>,
    text: Option<Hsla>,
    dot: Hsla,
    dot_glow: Option<Hsla>,
    hover_bg: Option<Hsla>,
}

fn job_chip_colors(status: JobStatus, theme: &Theme) -> JobChipColors {
    let pal = tx::palette(theme);
    match status {
        JobStatus::Running => JobChipColors {
            border: Some(tx::TOKEN_ACCENT_BLUE.opacity(0.4)),
            text: Some(tx::TOKEN_ACCENT_BLUE),
            dot: tx::TOKEN_ACCENT_BLUE,
            dot_glow: Some(tx::TOKEN_ACCENT_BLUE),
            hover_bg: Some(tx::TOKEN_ACCENT_BLUE.opacity(0.1)),
        },
        JobStatus::Success => JobChipColors {
            border: Some(tx::TOKEN_ACCENT_GREEN.opacity(0.3)),
            text: None,
            dot: tx::TOKEN_ACCENT_GREEN,
            dot_glow: None,
            hover_bg: Some(tx::TOKEN_ACCENT_GREEN.opacity(0.1)),
        },
        JobStatus::Failed => JobChipColors {
            border: Some(tx::TOKEN_ACCENT_RED.opacity(0.4)),
            text: Some(tx::TOKEN_ACCENT_RED),
            dot: tx::TOKEN_ACCENT_RED,
            dot_glow: Some(tx::TOKEN_ACCENT_RED),
            hover_bg: Some(tx::TOKEN_ACCENT_RED.opacity(0.1)),
        },
        JobStatus::Pending => JobChipColors {
            border: Some(tx::TOKEN_ACCENT_ORANGE.opacity(0.3)),
            text: None,
            dot: tx::TOKEN_ACCENT_ORANGE,
            dot_glow: None,
            hover_bg: None,
        },
        JobStatus::Manual => JobChipColors {
            border: Some(tx::TOKEN_ACCENT_ORANGE.opacity(0.4)),
            text: Some(tx::TOKEN_ACCENT_ORANGE),
            dot: tx::TOKEN_ACCENT_ORANGE,
            dot_glow: Some(tx::TOKEN_ACCENT_ORANGE_GLOW),
            hover_bg: Some(tx::TOKEN_ACCENT_ORANGE.opacity(0.1)),
        },
        // skipped/canceled/created share the muted dot and keep the base chip.
        JobStatus::Skipped | JobStatus::Canceled | JobStatus::Created => JobChipColors {
            border: None,
            text: None,
            dot: pal.muted,
            dot_glow: None,
            hover_bg: None,
        },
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

/// TSX `groupJobsByStage`: group by stage preserving first-seen order.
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
        return tabs::loading_state("pipelines-loading", "Loading pipelines...", theme);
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
        return tabs::empty_state(
            "pipelines-empty",
            "No Pipelines",
            "Active pipelines from your projects will appear here automatically",
            tabs::EmptyIcon::Pipelines,
            None,
            theme,
        );
    }

    let mut root = div()
        .id("pipelines-list")
        .test_support()
        .flex()
        .flex_col()
        .w_full();

    if dismissed_count > 0 {
        let restore_config = Arc::clone(&config);
        let restore_model = model.clone();
        root = root.child(tabs::dismissed_notice(
            "dismissed-pipelines-notice",
            "restore-pipelines-btn",
            format!(
                "{dismissed_count} pipeline{} hidden",
                if dismissed_count > 1 { "s" } else { "" }
            ),
            theme,
            move |cx| {
                restore_model.update(cx, |model, cx| model.restore_pipelines(&restore_config, cx));
            },
        ));
    }

    for pipeline in &visible {
        root = root.child(row(pipeline, &config, model, theme));
    }

    root.into_any_element()
}

/// One pipeline row — `PipelineRow.tsx` transcribed: status icon (40px SVG),
/// header (project title with the `projectPath || projectName || 'Pipeline'`
/// fallback chain, branch tag, age, dismiss), status + source chips, trigger
/// user, and — whenever the pipeline has jobs — the stages with their job
/// chips, always visible. Clicking anywhere except a job chip or the dismiss
/// button opens the pipeline's `webUrl`.
fn row(
    pipeline: &Pipeline,
    config: &Arc<ConfigStore>,
    model: &Entity<RadarModel>,
    theme: &Theme,
) -> AnyElement {
    let trigger = trigger_row(pipeline, theme);
    let jobs = jobs_block(pipeline, theme);
    let has_below_meta = trigger.is_some() || jobs.is_some();
    let mut content = div().flex().flex_col().flex_1().min_w_0().w_full();
    content = content.child(row_header(pipeline, config, model, theme));
    // The TSX's block-flow margins collapse between siblings (header 6/meta 8
    // → 8; meta 8/trigger 8 → 8; meta 8/jobs 12 → 12); GPUI flex columns do
    // not collapse, so apply the resulting gaps explicitly.
    let mut meta = div().mt(px(8.0)).child(meta_row(pipeline, theme));
    if !has_below_meta {
        meta = meta.mb(px(8.0));
    }
    content = content.child(meta);
    if let Some(trigger) = trigger {
        content = content.child(div().mt(px(8.0)).child(trigger));
    }
    if let Some(jobs) = jobs {
        content = content.child(div().mt(px(12.0)).child(jobs));
    }

    tabs::row_card(
        SharedString::from(format!("pipeline-row-{}", pipeline.id)),
        None,
        theme,
    )
    .cursor_pointer()
    .on_click({
        let url = pipeline.web_url.clone();
        move |_, _, cx| {
            cx.open_url(&url);
        }
    })
    .child(
        div()
            .flex()
            .items_start()
            .gap(px(14.0))
            .w_full()
            .child(icon_box(pipeline))
            .child(content),
    )
    .into_any_element()
}

/// TSX `.item-icon.pipeline` (40px rounded box, 20px white SVG): gradient
/// background plus its status-colored glow.
fn icon_box(pipeline: &Pipeline) -> AnyElement {
    let (bg, glow) = icon_style(pipeline.status);
    let icon_data = if pipeline.status == PipelineStatus::Running {
        RUNNING_ICON_SVG
    } else {
        DEFAULT_STATUS_ICON_SVG
    };
    div()
        .size(px(40.0))
        .rounded(px(tx::RADIUS_MD))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .bg(bg)
        .shadow(vec![tx::shadow(4.0, 12.0, glow)])
        .child(tx::icon(icon_data, 20.0, white()))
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
    let pal = tx::palette(theme);
    let id = pipeline.id;
    // index.html:3017 — the fallback chain, literally.
    let title = if !pipeline.project_path.is_empty() {
        pipeline.project_path.clone()
    } else if !pipeline.project_name.is_empty() {
        pipeline.project_name.clone()
    } else {
        "Pipeline".to_string()
    };

    let mut header = div().flex().items_center().gap_2p5();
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
                    .text_color(pal.primary)
                    .truncate()
                    .mb(px(4.0))
                    .child(title),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(px(11.0))
                    .text_color(pal.secondary)
                    .child(branch_tag(pipeline, theme)),
            ),
    );
    let mut right = div().flex().items_center().gap_2().flex_shrink_0();
    // TSX `formatTime(pipeline.createdAt)`: unparsable dates (never in real
    // data) skip the badge rather than port TS's "NaNd".
    if let Some(age) = created_at(pipeline).map(fmt::age) {
        right = right.child(
            div()
                .id(SharedString::from(format!("pipeline-time-{id}")))
                .test_support()
                .aria_label(age.clone())
                .flex_shrink_0()
                .self_start()
                .mt(px(2.0))
                .text_size(px(11.0))
                .text_color(pal.tertiary)
                .child(age),
        );
    }
    right = right.child(
        tabs::dismiss_button(
            format!("pipeline-dismiss-{id}").into(),
            "Hide this pipeline",
            theme,
            {
                let config = Arc::clone(config);
                let model = model.clone();
                move |cx| model.update(cx, |model, cx| model.dismiss_pipeline(id, &config, cx))
            },
        )
        .opacity(0.5),
    );
    header.child(right).into_any_element()
}

/// TSX `.pipelineBranch`: the ref in a purple-tinted mono tag with the git
/// branch SVG.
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
        .child(tx::icon(BRANCH_ICON_SVG, 12.0, tx::TOKEN_ACCENT_PURPLE))
        .child(div().min_w_0().truncate().child(pipeline.r#ref.clone()))
        .into_any_element()
}

/// TSX `.item-meta` (margin-bottom overridden to 8px inline): the status
/// chip (per-status colors, base-unstyled otherwise) and the inline-styled
/// source chip (bg-base-menubar / text-tertiary / glass-border).
fn meta_row(pipeline: &Pipeline, theme: &Theme) -> AnyElement {
    let pal = tx::palette(theme);
    let id = pipeline.id;
    let text = status_text(pipeline.status);
    let source = source_text(&pipeline.source);
    let mut meta = div().flex().items_center().gap_2();
    let chip = div()
        .id(SharedString::from(format!("pipeline-status-{id}")))
        .test_support()
        .aria_label(text)
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(20.0))
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .child(text.to_uppercase());
    meta = meta.child(match status_chip_colors(pipeline.status) {
        Some((bg, border, fg)) => chip.bg(bg).border_1().border_color(border).text_color(fg),
        None => chip.text_color(pal.primary),
    });
    meta.child(
        div()
            .id(SharedString::from(format!("pipeline-source-{id}")))
            .test_support()
            .aria_label(source.to_string())
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(20.0))
            .text_size(px(10.0))
            .font_weight(FontWeight::MEDIUM)
            .bg(pal.base)
            .border_1()
            .border_color(pal.border)
            .text_color(pal.tertiary)
            .child(source.to_uppercase()),
    )
    .into_any_element()
}

/// TSX `.pipelineTrigger`: only rendered with a triggering user; the 18px
/// avatar only when `avatar_url` is non-empty — NO placeholder fallback, just
/// like the TSX `<img>`.
fn trigger_row(pipeline: &Pipeline, theme: &Theme) -> Option<AnyElement> {
    let pal = tx::palette(theme);
    let user = pipeline.user.as_ref()?;
    let id = pipeline.id;
    let name = if user.name.is_empty() {
        user.username.clone()
    } else {
        user.name.clone()
    };
    let mut user_row = div().flex().items_center().gap(px(6.0));
    if !user.avatar_url.is_empty() {
        user_row = user_row.child(
            tx::avatar_image(&user.avatar_url)
                .size(px(18.0))
                .rounded_full()
                .id(SharedString::from(format!("pipeline-trigger-avatar-{id}")))
                .role(Role::Image)
                .aria_label(name.clone()),
        );
    }
    user_row = user_row.child(
        div()
            .id(SharedString::from(format!("pipeline-trigger-name-{id}")))
            .test_support()
            .aria_label(name.clone())
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.secondary)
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
            .pt(px(8.0))
            .border_t_1()
            .border_color(pal.border)
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(pal.tertiary)
                    .child("Triggered by"),
            )
            .child(user_row)
            .into_any_element(),
    )
}

/// TSX `.pipelineJobs`: only rendered when there are jobs — always, with no
/// expand/collapse state. One `.pipelineStage` block per first-seen stage:
/// stage header (icon + label) then the wrapped job chips.
fn jobs_block(pipeline: &Pipeline, theme: &Theme) -> Option<AnyElement> {
    let pal = tx::palette(theme);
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
        .pt(px(12.0))
        .border_t_1()
        .border_color(pal.border);
    for (index, (stage, stage_jobs)) in group_jobs_by_stage(jobs).into_iter().enumerate() {
        let mut chips = div()
            .flex()
            .flex_wrap()
            .gap(px(5.0))
            .flex_1()
            .min_w_0()
            .overflow_hidden();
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
                .bg(pal.base)
                .border_1()
                .border_color(pal.border)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .w(px(70.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .size(px(16.0))
                                .rounded(px(4.0))
                                .bg(pal.card)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(tx::icon(STAGE_ICON_SVG, 10.0, pal.tertiary)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.secondary)
                                .child(capitalize(stage)),
                        ),
                )
                .child(chips),
        );
    }
    Some(block.into_any_element())
}

/// TSX `.jobChip`: dot + (manual ▶) + name; clicking a chip opens ITS
/// `webUrl`, not the pipeline's (guarded on non-empty — `webUrl`'s
/// non-optionality is a compile-time claim, not a runtime guarantee).
fn job_chip(job: &PipelineJob, theme: &Theme) -> AnyElement {
    let pal = tx::palette(theme);
    let colors = job_chip_colors(job.status, theme);
    let mut dot = div()
        .size(px(6.0))
        .rounded_full()
        .flex_shrink_0()
        .bg(colors.dot);
    if let Some(glow) = colors.dot_glow {
        dot = dot.shadow(vec![tx::shadow(0.0, 6.0, glow)]);
    }
    let hover_bg = colors.hover_bg;
    let hover_shadow = if theme.is_dark() {
        HSLA_BLACK_30
    } else {
        HSLA_BLACK_08
    };
    let mut chip = div()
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
        .bg(pal.card)
        .border_1()
        .border_color(colors.border.unwrap_or(pal.border))
        .text_color(colors.text.unwrap_or(pal.secondary))
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .overflow_hidden()
        .hover(move |style| {
            let style = style.shadow(vec![tx::shadow(2.0, 8.0, hover_shadow)]);
            match hover_bg {
                Some(bg) => style.bg(bg),
                None => style,
            }
        })
        .on_click({
            let url = job.web_url.clone();
            move |_, _, cx| {
                cx.stop_propagation();
                if !url.is_empty() {
                    cx.open_url(&url);
                }
            }
        })
        .child(dot);
    if job.status == JobStatus::Manual {
        chip = chip.child(
            div()
                .text_size(px(8.0))
                .line_height(relative(1.0))
                .flex_shrink_0()
                .text_color(tx::TOKEN_ACCENT_ORANGE)
                .child("▶"),
        );
    }
    chip.child(div().min_w_0().truncate().child(job.name.clone()))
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
            // Branch tag with the git branch SVG.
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
