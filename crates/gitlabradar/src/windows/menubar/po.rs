//! Product Owner mode: the window's fourth and last content surface, shown
//! whenever `view_mode == ProductOwner` (the tab strip is hidden for the
//! mode — the shell's TSX `tabsDisplay` rule, Task 16).
//!
//! Port of `src/renderer/features/releases/POView.tsx` + `POReleaseRow.tsx`
//! (+ `POView.module.css`). Data flow: the view reads the published
//! snapshot's `releases` DIRECTLY — no dismissal filtering (the vanilla
//! `renderPOView` never touches `dismissedReleaseIds`, unlike
//! `ReleasesTab`) — grouped by project, sorted alphabetically (unlike the
//! developer tab's first-seen order). In PO mode the engine itself fetches
//! 5 releases per watched project (Task 10); entering the mode triggers no
//! fetch of its own, exactly like the TSX which only reads `data.releases`.
//!
//! Interactions dispatch through [`RadarModel`]: the project filter, the
//! per-release description expansion and the "Load more releases"
//! pagination ([`crate::state::PoCache`], TS `GITLAB_GET_PO_RELEASES`,
//! handlers.ts:275-293) all live there so the shell's model observer
//! re-renders and the tray follows.
//!
//! Deliberate TSX-over-brief decisions (documented in task-20-report.md):
//! - **No `Markdown` component.** The brief named gpui-kit's `Markdown`;
//!   the pinned gpui-kit 1.0.0 ships none (verified against the vendored
//!   crate: no `markdown` module in `gpui-component` 1.0.0 — only a
//!   tree-sitter highlighter for input fields). The description renderer
//!   below instead ports `format.ts`'s `simpleMarkdown` subset (headers,
//!   bold, italic, inline code, links, bullets) to styled GPUI text runs —
//!   exactly the subset the TSX renders, so nothing is lost.
//! - **Deployment rows are POReleaseRow's, not ReleasesTab's**: the badge
//!   shows icon + environment + optional time INSIDE the badge — no
//!   status word, no per-deployment row, no "by {user}" (the TSX
//!   `renderPORelease` never reads its `deploymentStatusTexts` parameter).
//! - **"Not deployed" icon** is POReleaseRow's bare circle (ReleasesTab's
//!   has a plus sign — a different icon set, kept distinct).

use std::ops::Range;
use std::sync::Arc;

use gitlabradar_core::models::{DeploymentStatus, Release};
use gitlabradar_core::store::{AccountsStore, ConfigStore};
use gpui_kit::component::Theme;
use gpui_kit::{
    div, px, white, AnyElement, App, Entity, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, InteractiveText, IntoElement, MouseButton, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, TestSupportExt as _,
};

use super::{fmt, tabs};
use crate::state::RadarModel;
use crate::windows::theme_exact as tx;

// ---- markdown subset (format.ts simpleMarkdown) --------------------------

/// One inline segment of a markdown line — the `simpleMarkdown` transforms
/// (bold / italic / inline code / links), in `simpleMarkdown`'s own
/// precedence: bold before italic, code and links scanned alongside.
#[derive(Debug, Clone, PartialEq, Eq)]
enum MdSeg {
    Text(String),
    Bold(String),
    Italic(String),
    Code(String),
    /// `[label](url)` — always scheme-checked: a URL whose scheme is not
    /// http/https/mailto renders as the plain label instead (the url is
    /// dropped), like the TS link rule. Scheme-less URLs are links.
    Link(String, String),
}

/// One rendered line: header size (12/13/14 for ###/##/#, 0 = normal),
/// the `- `/`* ` bullet flag, and the parsed inline segments.
#[derive(Debug, Clone, PartialEq)]
struct MdLine {
    header_size: f32,
    bullet: bool,
    segs: Vec<MdSeg>,
}

/// Schemes `simpleMarkdown`'s link rule renders as clickable links
/// (format.ts `ALLOWED_LINK_SCHEMES`).
fn link_allowed(url: &str) -> bool {
    // format.ts extractUrlScheme: strip C0-control-or-space at both ends,
    // remove tab/CR/LF anywhere, then read the scheme.
    let cleaned: String = url
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    let Some(colon) = cleaned.find(':') else {
        return true; // no scheme at all: relative/protocol-relative — allowed
    };
    let scheme = &cleaned[..colon];
    if scheme.is_empty()
        || !scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    {
        return true; // the `^scheme:` regex does not match: no scheme — allowed
    }
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "mailto"
    )
}

/// Parses one line's inline markers into segments.
fn parse_inline(text: &str) -> Vec<MdSeg> {
    let bytes = text.as_bytes();
    let mut segs = Vec::new();
    let mut plain = String::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let rest = &text[pos..];
        match bytes[pos] {
            b'`' => {
                if let Some(end) = rest[1..].find('`') {
                    let content = &rest[1..1 + end];
                    if !content.is_empty() {
                        if !plain.is_empty() {
                            segs.push(MdSeg::Text(std::mem::take(&mut plain)));
                        }
                        segs.push(MdSeg::Code(content.to_string()));
                        pos += 1 + end + 1;
                        continue;
                    }
                }
                plain.push('`');
                pos += 1;
            }
            b'*' if rest.starts_with("**") => {
                if let Some(end) = rest[2..].find("**") {
                    let content = &rest[2..2 + end];
                    if !content.is_empty() {
                        if !plain.is_empty() {
                            segs.push(MdSeg::Text(std::mem::take(&mut plain)));
                        }
                        segs.push(MdSeg::Bold(content.to_string()));
                        pos += 2 + end + 2;
                        continue;
                    }
                }
                plain.push_str("**");
                pos += 2;
            }
            b'*' => {
                if let Some(end) = rest[1..].find('*') {
                    let content = &rest[1..1 + end];
                    if !content.is_empty() {
                        if !plain.is_empty() {
                            segs.push(MdSeg::Text(std::mem::take(&mut plain)));
                        }
                        segs.push(MdSeg::Italic(content.to_string()));
                        pos += 1 + end + 1;
                        continue;
                    }
                }
                plain.push('*');
                pos += 1;
            }
            b'[' => {
                if let Some(label_end) = rest[1..].find(']') {
                    let after_label = &rest[1 + label_end + 1..];
                    if let Some(url) = after_label.strip_prefix('(') {
                        if let Some(url_end) = url.find(')') {
                            let label = &rest[1..1 + label_end];
                            let href = &url[..url_end];
                            if !label.is_empty() && !href.is_empty() {
                                if !plain.is_empty() {
                                    segs.push(MdSeg::Text(std::mem::take(&mut plain)));
                                }
                                if link_allowed(href) {
                                    segs.push(MdSeg::Link(label.to_string(), href.to_string()));
                                } else {
                                    // Disallowed scheme: the label renders as
                                    // plain text and the URL is dropped (the
                                    // TS link rule returns the label alone).
                                    segs.push(MdSeg::Text(label.to_string()));
                                }
                                pos += 1 + label_end + 1 + 1 + url_end + 1;
                                continue;
                            }
                        }
                    }
                }
                plain.push('[');
                pos += 1;
            }
            _ => {
                let ch = rest.chars().next().expect("non-empty rest");
                plain.push(ch);
                pos += ch.len_utf8();
            }
        }
    }
    if !plain.is_empty() {
        segs.push(MdSeg::Text(plain));
    }
    segs
}

/// Parses a description into rendered lines (the `simpleMarkdown` pipeline:
/// headers `### `/`## `/`# `, bullets `- `/`* `, inline markers, one source
/// line per output line — the TS `\n` → `<br>`).
fn parse_markdown(text: &str) -> Vec<MdLine> {
    text.lines()
        .map(|line| {
            let mut header_size = 0.0;
            let mut body = line;
            // The TS regexes run ### → ## → #, each anchoring the line start
            // and consuming the whole line — so the FIRST matching marker
            // wins and iteration stops there.
            for (marker, size) in [("### ", 12.0), ("## ", 13.0), ("# ", 14.0)] {
                if let Some(rest) = body.strip_prefix(marker) {
                    if !rest.is_empty() {
                        header_size = size;
                        body = rest;
                        break;
                    }
                }
            }
            let mut bullet = false;
            for marker in ["- ", "* "] {
                if let Some(rest) = body.strip_prefix(marker) {
                    if !rest.is_empty() {
                        bullet = true;
                        body = rest;
                    }
                }
            }
            MdLine {
                header_size,
                bullet,
                segs: parse_inline(body),
            }
        })
        .collect()
}

// ---- view ----------------------------------------------------------------

/// Original SVGs (POReleaseRow.tsx / POView.module.css), passed to
/// [`tx::icon`].
const DEPLOYMENT_SUCCESS_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M13.78 4.22a.75.75 0 0 1 0 1.06l-7.25 7.25a.75.75 0 0 1-1.06 0L2.22 9.28a.75.75 0 1 1 1.06-1.06L6 10.94l6.72-6.72a.75.75 0 0 1 1.06 0z"/></svg>"#;
const DEPLOYMENT_RUNNING_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" fill="none" stroke="#000" stroke-width="2" stroke-dasharray="20" stroke-dashoffset="10"/></svg>"##;
const DEPLOYMENT_FAILED_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.72 3.72a.75.75 0 0 1 1.06 0L8 6.94l3.22-3.22a.75.75 0 1 1 1.06 1.06L9.06 8l3.22 3.22a.75.75 0 1 1-1.06 1.06L8 9.06l-3.22 3.22a.75.75 0 0 1-1.06-1.06L6.94 8 3.72 4.78a.75.75 0 0 1 0-1.06z"/></svg>"#;
const DEPLOYMENT_CREATED_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="3"/></svg>"#;
const DEPLOYMENT_CANCELED_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 0a8 8 0 1 0 0 16A8 8 0 0 0 8 0zM5.5 5.5h5v5h-5v-5z"/></svg>"#;
/// POReleaseRow's "not deployed" icon: a BARE circle outline (ReleasesTab's
/// has an extra plus-sign path).
const NOT_DEPLOYED_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1zM0 8a8 8 0 1 1 16 0A8 8 0 0 1 0 8z"/></svg>"#;
/// `.poFilter select` background-image chevron.
const CHEVRON_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12"><path fill="#888" d="M6 8L1 3h10z"/></svg>"##;

/// Deployment badge colors — POView.module.css's own copy: tinted
/// success/running/failed/created, `canceled` falls back to the unstyled
/// base badge.
fn badge_colors(status: DeploymentStatus) -> Option<(Hsla, Hsla, Hsla)> {
    match status {
        DeploymentStatus::Success => Some((
            tx::TOKEN_ACCENT_GREEN.opacity(0.15),
            tx::TOKEN_ACCENT_GREEN.opacity(0.3),
            tx::TOKEN_ACCENT_GREEN,
        )),
        DeploymentStatus::Running => Some((
            tx::TOKEN_ACCENT_BLUE.opacity(0.15),
            tx::TOKEN_ACCENT_BLUE.opacity(0.3),
            tx::TOKEN_ACCENT_BLUE,
        )),
        DeploymentStatus::Failed => Some((
            tx::TOKEN_ACCENT_RED.opacity(0.15),
            tx::TOKEN_ACCENT_RED.opacity(0.3),
            tx::TOKEN_ACCENT_RED,
        )),
        DeploymentStatus::Created => Some((
            tx::TOKEN_ACCENT_ORANGE.opacity(0.15),
            tx::TOKEN_ACCENT_ORANGE.opacity(0.3),
            tx::TOKEN_ACCENT_ORANGE,
        )),
        DeploymentStatus::Canceled => None,
    }
}

/// The status badge's original 16px glyph.
fn deployment_icon(status: DeploymentStatus) -> &'static [u8] {
    match status {
        DeploymentStatus::Success => DEPLOYMENT_SUCCESS_SVG,
        DeploymentStatus::Running => DEPLOYMENT_RUNNING_SVG,
        DeploymentStatus::Failed => DEPLOYMENT_FAILED_SVG,
        DeploymentStatus::Created => DEPLOYMENT_CREATED_SVG,
        DeploymentStatus::Canceled => DEPLOYMENT_CANCELED_SVG,
    }
}

/// TSX `release.releasedAt || release.createdAt`, parsed (real GitLab data
/// always parses; same reasoning as the developer tab).
fn released_at(release: &Release) -> Option<jiff::Timestamp> {
    let raw = if release.released_at.is_empty() {
        &release.created_at
    } else {
        &release.released_at
    };
    raw.parse().ok()
}

/// TSX grouping (index.html:3362-3373): key = `projectPath || projectName
/// || 'Unknown'`, first-seen grouping, then the keys SORTED (index.html:3376
/// — unlike the developer tab's unsorted grouping). The project id rides
/// along (`if (release.projectId)` — 0 is falsy in the TS, so a 0 id keeps
/// the previous value and disables "Load more").
fn group_by_project(releases: &[Release]) -> Vec<(&str, i64, Vec<&Release>)> {
    let mut groups: Vec<(&str, i64, Vec<&Release>)> = Vec::new();
    for release in releases {
        let key = if !release.project_path.is_empty() {
            release.project_path.as_str()
        } else if !release.project_name.is_empty() {
            release.project_name.as_str()
        } else {
            "Unknown"
        };
        match groups.iter_mut().find(|(group, _, _)| *group == key) {
            Some((_, project_id, group)) => {
                if release.project_id != 0 {
                    *project_id = release.project_id;
                }
                group.push(release);
            }
            None => groups.push((key, release.project_id, vec![release])),
        }
    }
    groups.sort_by_key(|(key, _, _)| *key);
    groups
}

/// TSX `poFilter` (`po-filter`): the native `<select>` becomes a button
/// showing the current selection; its option list is rendered as an
/// absolute overlay at the end of the PO root (so it paints above the
/// sections, never expanding the layout inline). State lives on the model
/// (TSX `filterProject` + the browser-managed popup).
fn filter_bar(
    filter: Option<&str>,
    open: bool,
    model: &Entity<RadarModel>,
    theme: &Theme,
) -> AnyElement {
    let p = tx::palette(theme);
    let label = filter.unwrap_or("All projects");
    let mut trigger = div()
        .id("po-project-filter")
        .test_support()
        .role(Role::ComboBox)
        .aria_label(label.to_owned())
        .focusable()
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .w_full()
        .px(px(14.0))
        .py(px(10.0))
        .pr(px(12.0))
        .rounded(px(tx::RADIUS_MD))
        .bg(p.card)
        .border_1()
        .border_color(p.border)
        .text_size(px(12.0))
        .line_height(px(14.0))
        .font_family("Arial")
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.primary)
        .hover(|style| style.border_color(tx::TOKEN_ACCENT_PURPLE.opacity(0.3)))
        .child(div().flex_1().min_w_0().truncate().child(label.to_string()))
        .child(
            div()
                .flex_shrink_0()
                .ml(px(8.0))
                .child(tx::icon(CHEVRON_SVG, 12.0, p.secondary)),
        )
        // Commit on the same event as the panel's outside-press handling.
        .on_mouse_down(MouseButton::Left, {
            let model = model.clone();
            move |_, _, cx| model.update(cx, |model, cx| model.set_po_filter_open(!open, cx))
        })
        .on_click({
            let model = model.clone();
            move |event, _, cx| {
                if event.is_keyboard() {
                    model.update(cx, |model, cx| model.set_po_filter_open(!open, cx));
                }
            }
        });
    if open {
        trigger = trigger
            .border_color(tx::TOKEN_ACCENT_PURPLE)
            .shadow(vec![
                tx::shadow(0.0, 0.0, tx::TOKEN_ACCENT_PURPLE_GLOW).spread_radius(px(3.0))
            ]);
    }
    div()
        .id("po-filter")
        .flex()
        .flex_col()
        .mb(px(16.0))
        .child(trigger)
        .into_any_element()
}

/// The filtered `<select>` option list: an absolute overlay under the
/// trigger, rendered after the sections so it paints on top of them.
fn filter_dropdown<'a>(
    selected: Option<&str>,
    paths: impl Iterator<Item = &'a str>,
    model: &Entity<RadarModel>,
    theme: &Theme,
) -> AnyElement {
    let p = tx::palette(theme);
    let options = std::iter::once(None).chain(paths.map(Some));
    div()
        .id("po-filter-options")
        .test_support()
        .role(Role::ListBox)
        .occlude()
        .absolute()
        .top(px(36.0))
        .left_0()
        .w_full()
        .max_h(px(150.0))
        .overflow_y_scroll()
        .rounded(px(tx::RADIUS_MD))
        .bg(p.base.blend(p.prefs_elevated))
        .border_1()
        .border_color(p.border)
        .shadow(vec![tx::shadow(8.0, 24.0, p.shadow_lg)])
        .on_mouse_down_out({
            let model = model.clone();
            move |_, _, cx| model.update(cx, |model, cx| model.set_po_filter_open(false, cx))
        })
        .children(options.map(|path| {
            let label = SharedString::from(path.unwrap_or("All projects").to_owned());
            let model = model.clone();
            let value = path.map(str::to_owned);
            div()
                .id(SharedString::from(format!(
                    "po-filter-option-{}",
                    path.unwrap_or("all")
                )))
                .test_support()
                .role(Role::ListBoxOption)
                .focusable()
                .aria_label(label.clone())
                .aria_selected(selected == path)
                .cursor_pointer()
                .px(px(14.0))
                .py(px(8.0))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .truncate()
                .text_color(if selected == path {
                    tx::TOKEN_ACCENT_PURPLE
                } else {
                    p.primary
                })
                .hover(move |style| style.bg(p.card_hover))
                .child(label)
                .on_click(move |_, _, cx| {
                    model.update(cx, |model, cx| model.set_po_filter(value.clone(), cx))
                })
        }))
        .into_any_element()
}

/// TSX `poProjectHeader` (index.html:3415-3421): green icon box + project
/// path + right-aligned release count.
fn project_header(path: &str, count: usize, theme: &Theme) -> AnyElement {
    let p = tx::palette(theme);
    let count_label = format!("{count} release{}", if count > 1 { "s" } else { "" });
    div()
        .id(SharedString::from(format!("po-project-header-{path}")))
        .test_support()
        .aria_label(path)
        .flex()
        .items_center()
        .gap(px(8.0))
        .mb(px(12.0))
        .pl(px(4.0))
        .child(
            // `.poProjectIcon`: 22px green gradient box, 12px download-tray
            // SVG, green glow.
            div()
                .size(px(22.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .justify_center()
                .bg(tx::gradient_green())
                .shadow(vec![tx::shadow(2.0, 8.0, tx::TOKEN_ACCENT_GREEN_GLOW)])
                .child(tx::icon(tx::DOWNLOAD, 12.0, white())),
        )
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.primary)
                .child(path.to_string()),
        )
        .child(
            div()
                .id(SharedString::from(format!("po-project-count-{path}")))
                .test_support()
                .aria_label(count_label.clone())
                .ml_auto()
                .text_size(px(10.0))
                .text_color(p.muted)
                .child(count_label),
        )
        .into_any_element()
}

/// TSX `poEnvGrid` + the deployment badges (`renderPORelease`'s only real
/// use of its arguments — the status TEXTS are never read, so a PO badge
/// shows icon + environment + optional time, no status word). Empty
/// deployments render the single "Not deployed" badge with POReleaseRow's
/// BARE-circle icon (no plus sign — ReleasesTab's variant is a different
/// icon set, kept distinct).
fn deployment_badges(release: &Release, theme: &Theme) -> AnyElement {
    let p = tx::palette(theme);
    let id = release.id;
    let mut grid = div()
        .id(SharedString::from(format!("po-env-grid-{id}")))
        .test_support()
        .flex()
        .flex_wrap()
        .gap(px(6.0))
        .mb(px(6.0));
    let deployments = release.deployments.as_deref().unwrap_or(&[]);
    if deployments.is_empty() {
        grid = grid.child(
            div()
                .id(SharedString::from(format!("po-not-deployed-{id}")))
                .test_support()
                .aria_label("Not deployed")
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(8.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .bg(p.card)
                .border_1()
                .border_color(p.border)
                .text_color(p.tertiary)
                .child(tx::icon(NOT_DEPLOYED_SVG, 12.0, p.tertiary))
                .child("Not deployed"),
        );
        return grid.into_any_element();
    }
    for dep in deployments {
        let colors = badge_colors(dep.status);
        let (bg, border, fg) = colors.unwrap_or((p.card, p.border, p.primary));
        let mut badge = div()
            .id(SharedString::from(format!("po-dep-{id}-{}", dep.id)))
            .test_support()
            .aria_label(dep.environment.clone())
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(8.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .child(tx::icon(deployment_icon(dep.status), 12.0, fg))
            .child(dep.environment.clone())
            .text_color(fg);
        // Canceled: the unstyled base badge — no bg/border colors.
        if colors.is_some() {
            badge = badge.bg(bg).border_1().border_color(border);
        }
        // The optional per-badge time (index.html:3568): full datetime,
        // 9px, 75% opacity.
        let badge = match dep.deployed_at.as_deref().and_then(|raw| raw.parse().ok()) {
            Some(at) => badge.child(
                div()
                    .text_size(px(9.0))
                    .opacity(0.75)
                    .ml(px(2.0))
                    .child(fmt::full_datetime(at)),
            ),
            None => badge,
        };
        grid = grid.child(badge);
    }
    grid.into_any_element()
}

/// One inline segment rendered into the line's plain text + style runs.
struct LineRun {
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    fonts: Vec<(Range<usize>, SharedString)>,
    /// Clickable link ranges with their URLs.
    links: Vec<(Range<usize>, String)>,
}

impl LineRun {
    fn new() -> Self {
        Self {
            text: String::new(),
            highlights: Vec::new(),
            fonts: Vec::new(),
            links: Vec::new(),
        }
    }

    fn push(&mut self, text: &str, style: impl FnOnce() -> HighlightStyle) {
        let start = self.text.len();
        self.text.push_str(text);
        self.highlights.push((start..self.text.len(), style()));
    }

    fn push_plain(&mut self, text: &str) {
        self.text.push_str(text);
    }
}

/// Consecutive lines of the same size share one shaped text element.
fn markdown_text_element(
    release_id: i64,
    group: usize,
    lines: &[MdLine],
    theme: &Theme,
) -> AnyElement {
    let p = tx::palette(theme);
    let mut run = LineRun::new();
    for (line_ix, line) in lines.iter().enumerate() {
        if line_ix > 0 {
            // TSX `\n` → `<br>`.
            run.push_plain("\n");
        }
        if line.bullet {
            // index.html: list items become `&bull; ` prefixed lines.
            run.push_plain("• ");
        }
        for seg in &line.segs {
            match seg {
                MdSeg::Text(text) => run.push_plain(text),
                MdSeg::Bold(text) => run.push(text, || HighlightStyle {
                    font_weight: Some(FontWeight::BOLD),
                    // A translucent highlight keeps the underlying text's
                    // alpha. Replace the color first, then apply its opacity.
                    color: Some(p.primary.alpha(1.0)),
                    fade_out: Some(1.0 - p.primary.a),
                    ..HighlightStyle::default()
                }),
                MdSeg::Italic(text) => run.push(text, || HighlightStyle {
                    font_style: Some(gpui_kit::FontStyle::Italic),
                    ..HighlightStyle::default()
                }),
                MdSeg::Code(text) => {
                    let start = run.text.len();
                    run.text.push_str(text);
                    run.highlights.push((
                        start..run.text.len(),
                        HighlightStyle {
                            background_color: Some(p.base),
                            ..HighlightStyle::default()
                        },
                    ));
                    run.fonts
                        .push((start..run.text.len(), theme.mono_font_family.clone()));
                }
                MdSeg::Link(label, url) => {
                    let start = run.text.len();
                    run.text.push_str(label);
                    run.highlights.push((
                        start..run.text.len(),
                        HighlightStyle {
                            // `var(--accent-purple)`.
                            color: Some(tx::TOKEN_ACCENT_PURPLE),
                            ..HighlightStyle::default()
                        },
                    ));
                    run.links.push((start..run.text.len(), url.clone()));
                }
            }
        }
    }
    let styled = StyledText::new(run.text)
        .with_highlights(run.highlights)
        .with_font_family_overrides(run.fonts);
    if run.links.is_empty() {
        styled.into_any_element()
    } else {
        let (ranges, urls): (Vec<_>, Vec<_>) = run.links.into_iter().unzip();
        InteractiveText::new(
            SharedString::from(format!("po-desc-{release_id}-text-{group}")),
            styled,
        )
        .on_click(ranges, move |ix, _, cx| {
            // TSX anchor onclick: stopPropagation + openExternal.
            cx.stop_propagation();
            if let Some(url) = urls.get(ix) {
                cx.open_url(url);
            }
        })
        .into_any_element()
    }
}

/// TSX `.poReleaseDescription` (index.html:3552): 12px secondary text,
/// 1.5 line-height, collapsed to three lines via `-webkit-line-clamp: 3`
/// until expanded.
fn description_block(release: &Release, expanded: bool, theme: &Theme) -> AnyElement {
    let p = tx::palette(theme);
    let id = release.id;
    const LINE_HEIGHT: f32 = 18.;
    const PREVIEW_LINES: usize = 3;
    let mut source = release.description.as_str();
    if !expanded {
        if let Some((end, _)) = source.match_indices('\n').nth(PREVIEW_LINES - 1) {
            source = &source[..=end];
        }
    }
    let lines = parse_markdown(source);
    let mut block = div()
        .id(SharedString::from(format!("po-desc-{id}")))
        .test_support()
        .aria_label(release.description.clone())
        .flex()
        .flex_col()
        .w_full()
        .mt(px(8.0))
        .text_size(px(12.0))
        .line_height(px(LINE_HEIGHT))
        .text_color(p.secondary);
    if !expanded {
        // Limit visual rows across blocks, including wrapped headings.
        block = block
            .max_h(px(PREVIEW_LINES as f32 * LINE_HEIGHT))
            .overflow_hidden();
    }
    for (index, group) in lines
        .chunk_by(|a, b| a.header_size == b.header_size)
        .enumerate()
    {
        let mut part = div().flex_shrink_0().min_h(px(LINE_HEIGHT));
        let size = group[0].header_size;
        if size > 0.0 {
            part = part
                .text_size(px(size))
                .font_weight(FontWeight::BOLD)
                .text_color(p.primary);
        }
        if !expanded {
            part = part.line_clamp(PREVIEW_LINES);
        }
        block = block.child(part.child(markdown_text_element(id, index, group, theme)));
    }
    block.into_any_element()
}

/// The `.poToggleDesc` "Show more"/"Show less" control, a sibling below
/// the description (index.html:3452-3457).
fn description_toggle(release_id: i64, expanded: bool, model: &Entity<RadarModel>) -> AnyElement {
    div()
        .id(SharedString::from(format!("po-toggle-desc-{release_id}")))
        .test_support()
        .aria_label(if expanded { "Show less" } else { "Show more" })
        .cursor_pointer()
        .mt(px(4.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tx::TOKEN_ACCENT_PURPLE)
        .hover(|style| style.text_color(tx::TOKEN_ACCENT_BLUE))
        .child(if expanded { "Show less" } else { "Show more" })
        .on_click({
            let model = model.clone();
            move |_, _, cx| {
                // TSX e.stopPropagation(): the row must not open.
                cx.stop_propagation();
                model.update(cx, |model, cx| model.toggle_po_description(release_id, cx));
            }
        })
        .into_any_element()
}

/// TSX `poReleaseItem` (POReleaseRow): the whole card opens
/// `release.webUrl`; inside: header (tag chip / title / full datetime),
/// the deployment badge grid, and the optional description + toggle. The
/// hover state (bg + green border + the 3px left accent bar) rides the
/// row's hover group.
fn release_row(
    release: &Release,
    expanded: bool,
    model: &Entity<RadarModel>,
    theme: &Theme,
) -> AnyElement {
    let p = tx::palette(theme);
    let id = release.id;
    // index.html:3562 — `release.name || release.tagName`.
    let title = if release.name.is_empty() {
        release.tag_name.clone()
    } else {
        release.name.clone()
    };
    let mut row = div()
        .id(SharedString::from(format!("po-release-{id}")))
        .test_support()
        .aria_label(title.clone())
        .group("po-release")
        .relative()
        .overflow_hidden()
        .cursor_pointer()
        .px(px(16.0))
        .py(px(14.0))
        .mb(px(8.0))
        .rounded(px(tx::RADIUS_LG))
        .bg(p.card)
        .border_1()
        .border_color(p.border)
        .hover(|style| {
            style
                .bg(p.card_hover)
                .border_color(tx::TOKEN_ACCENT_GREEN.opacity(0.2))
        })
        .on_click({
            let url = release.web_url.clone();
            move |_, _, cx| {
                if !url.is_empty() {
                    cx.open_url(&url);
                }
            }
        })
        .child(
            tabs::card_accent(tx::gradient_green())
                .opacity(0.0)
                .group_hover("po-release", |style| style.opacity(1.0)),
        );
    // The card uses block flow: adjacent vertical margins collapse.
    let mut header = div().flex().items_center().gap(px(10.0)).mb(px(8.0));
    header = header.child(
        div()
            .id(SharedString::from(format!("po-release-tag-{id}")))
            .test_support()
            .aria_label(release.tag_name.clone())
            .font_family(theme.mono_font_family.clone())
            .text_size(px(11.0))
            .px(px(8.0))
            .py(px(3.0))
            .rounded(px(6.0))
            .bg(tx::TOKEN_ACCENT_PURPLE.opacity(0.15))
            .border_1()
            .border_color(tx::TOKEN_ACCENT_PURPLE.opacity(0.3))
            .text_color(tx::TOKEN_ACCENT_PURPLE)
            .child(release.tag_name.clone()),
    );
    header = header.child(
        div()
            .id(SharedString::from(format!("po-release-title-{id}")))
            .test_support()
            .aria_label(title.clone())
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.primary)
            .child(title),
    );
    if let Some(at) = released_at(release).map(fmt::full_datetime) {
        header = header.child(
            div()
                .id(SharedString::from(format!("po-release-time-{id}")))
                .test_support()
                .aria_label(at.clone())
                .flex_shrink_0()
                .text_size(px(11.0))
                .text_color(p.tertiary)
                .child(at),
        );
    }
    row = row.child(header);
    row = row.child(deployment_badges(release, theme));
    if !release.description.trim().is_empty() {
        row = row.child(description_block(release, expanded, theme));
        row = row.child(description_toggle(id, expanded, model));
    }
    row.into_any_element()
}

/// TSX "Load more releases" (index.html:3425,3465-3471): rendered whenever
/// the project id is truthy and the project is not exhausted; while a page
/// is in flight it reads "Loading..." with no click handler (the TS
/// `disabled` attribute).
fn load_more_button(
    project_id: i64,
    loading: bool,
    model: &Entity<RadarModel>,
    accounts: &Arc<AccountsStore>,
    theme: &Theme,
) -> AnyElement {
    let p = tx::palette(theme);
    let label = if loading {
        "Loading..."
    } else {
        "Load more releases"
    };
    let mut button = div()
        .id(SharedString::from(format!("po-load-more-{project_id}")))
        .test_support()
        .aria_label(label)
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .px(px(16.0))
        .py(px(10.0))
        .mb(px(20.0))
        .rounded(px(tx::RADIUS_MD))
        .bg(p.card)
        .border_1()
        .border_dashed()
        .border_color(p.border)
        .text_size(px(12.0))
        .line_height(px(14.0))
        .font_family("Arial")
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.secondary)
        .child(label);
    if loading {
        // TS `.poLoadMore:disabled` — half opacity, unclickable.
        button = button.opacity(0.5);
    } else {
        button = button
            .cursor_pointer()
            .hover(|style| {
                style
                    .bg(p.card_hover)
                    .border_color(tx::TOKEN_ACCENT_PURPLE)
                    .text_color(tx::TOKEN_ACCENT_PURPLE)
            })
            .on_click({
                let model = model.clone();
                let accounts = Arc::clone(accounts);
                move |_, _, cx| {
                    model.update(cx, |model, cx| {
                        model.po_load_more(project_id, &accounts, cx)
                    });
                }
            });
    }
    button.into_any_element()
}

/// The Product Owner body (`POView.tsx`): loading → empty → filter +
/// grouped sections. Reads the snapshot directly (no dismissal filtering —
/// the vanilla `renderPOView` never references `dismissedReleaseIds`).
pub fn render_view(
    model: &Entity<RadarModel>,
    config: Arc<ConfigStore>,
    accounts: Arc<AccountsStore>,
    cx: &App,
) -> AnyElement {
    let theme = Theme::global(cx);
    let snapshot = model.read(cx).snapshot();
    // index.html:3330-3336 (`data.isLoading`).
    if snapshot.loading {
        return tabs::loading_state("po-loading", "Loading releases...", theme);
    }
    // index.html:3340-3357 — the empty state wins over everything.
    if snapshot.releases.is_empty() {
        let watched = !config.get().watched_project_ids.is_empty();
        let (title, message, action) = if watched {
            (
                "No releases yet",
                "Your followed projects don't have any releases yet, or none have been fetched.",
                "Manage projects",
            )
        } else {
            (
                "No projects configured",
                "Add projects in Preferences → Projects to see their releases here.",
                "Configure projects",
            )
        };
        return tabs::empty_state(
            "po-empty",
            title,
            message,
            tabs::EmptyIcon::Releases,
            Some(("po-empty-btn", action)),
            theme,
        );
    }
    let state = model.read(cx);
    let cache = state.po_cache();
    let filter = state.po_filter();
    let filter_open = state.po_filter_open();
    let groups = group_by_project(&snapshot.releases);
    let dropdown =
        filter_open.then(|| filter_dropdown(filter, groups.iter().map(|g| g.0), model, theme));
    let filtered = groups
        .into_iter()
        .filter(|(path, _, _)| filter.is_none_or(|selected| *path == selected));

    let mut root = div()
        .id("po-list")
        .test_support()
        .relative()
        .flex()
        .flex_col()
        .w_full();
    root = root.child(filter_bar(filter, filter_open, model, theme));
    for (path, project_id, releases) in filtered {
        let mut count = releases.len();
        let mut all: Vec<&Release> = releases;
        // index.html:3493-3496 — the "Load more" pages append to the base
        // list (and update the section count).
        if let Some(extra) = cache.extra.get(&project_id) {
            all.extend(extra.iter());
            count += extra.len();
        }
        let section = div()
            .id(SharedString::from(format!("po-section-{path}")))
            .flex()
            .flex_col()
            .mb(px(20.0))
            .child(project_header(path, count, theme))
            .children(all.into_iter().map(|release| {
                release_row(release, state.po_release_expanded(release.id), model, theme)
            }));
        let section = if project_id != 0 && !cache.exhausted.contains(&project_id) {
            section.child(load_more_button(
                project_id,
                cache.loading.contains(&project_id),
                model,
                &accounts,
                theme,
            ))
        } else {
            section
        };
        root = root.child(section);
    }
    root.children(dropdown).into_any_element()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gitlabradar_core::models::{AppConfig, Deployment, MergeRequestAuthor};
    use gitlabradar_core::polling::{RadarSnapshot, UntagSnapshot};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext as _, Context, ElementId, Render, TestAppContext, Window};

    use super::*;

    // ---- fixtures -------------------------------------------------------

    fn data_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("gitlabradar-po-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test data dir");
        dir
    }

    fn config_with(name: &str, configure: impl FnOnce(&mut AppConfig)) -> Arc<ConfigStore> {
        let store = ConfigStore::load(&data_dir(name)).expect("config store loads");
        store.update(configure);
        Arc::new(store)
    }

    fn author() -> MergeRequestAuthor {
        MergeRequestAuthor::default()
    }

    fn release(id: i64, project_id: i64, project_path: &str) -> Release {
        Release {
            id,
            tag_name: format!("v1.{id}.0"),
            name: format!("Release {id}"),
            description: String::new(),
            released_at: "2026-12-10T10:00:00Z".into(),
            created_at: "2026-12-10T09:00:00Z".into(),
            web_url: format!("https://gitlab.example/{project_path}/-/releases/v1.{id}.0"),
            project_id,
            project_name: "proj".into(),
            project_path: project_path.into(),
            author: author(),
            deployments: None,
            account_id: "a1".into(),
        }
    }

    fn deployment(id: i64, status: DeploymentStatus, environment: &str) -> Deployment {
        Deployment {
            id,
            status,
            environment: environment.into(),
            deployed_at: Some("2026-12-11T08:30:00Z".into()),
            web_url: String::new(),
            triggered_by: None,
        }
    }

    /// 3 releases over 2 projects (paths sort b before c), with deployments
    /// on release 1 and none on release 2 (the "Not deployed" badge).
    fn canned_snapshot() -> Arc<RadarSnapshot> {
        let mut first = release(1, 10, "group/b");
        first.deployments = Some(vec![
            deployment(11, DeploymentStatus::Success, "production"),
            deployment(12, DeploymentStatus::Running, "staging"),
        ]);
        let mut second = release(2, 20, "group/c");
        second.description = "plain notes".into();
        let snapshot = RadarSnapshot {
            loading: false,
            releases: vec![first, second, release(3, 10, "group/b")],
            ..RadarSnapshot::empty()
        };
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

    /// A minimal window host rendering exactly the PO view, re-rendering on
    /// every model notify — the same observer wiring MenubarView uses.
    struct PoHost {
        model: Entity<RadarModel>,
        config: Arc<ConfigStore>,
        accounts: Arc<gitlabradar_core::store::AccountsStore>,
    }

    impl Render for PoHost {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(render_view(
                &self.model,
                Arc::clone(&self.config),
                Arc::clone(&self.accounts),
                cx,
            ))
        }
    }

    /// Account JSON at `instance_url` in a fresh data dir.
    fn accounts_at(name: &str, instance_url: &str) -> Arc<gitlabradar_core::store::AccountsStore> {
        let dir = data_dir(&format!("{name}-accounts"));
        std::fs::write(
            dir.join("accounts.json"),
            format!(
                r#"{{"accounts":[{{"id":"a1","name":"Test","instanceUrl":"{instance_url}","username":"user","avatarUrl":null,"isActive":true}}]}}"#
            ),
        )
        .expect("accounts fixture");
        Arc::new(
            gitlabradar_core::store::AccountsStore::with_keychain(&dir)
                .expect("accounts store loads"),
        )
    }

    fn host_window(
        cx: &mut TestAppContext,
        name: &str,
        configure: impl FnOnce(&mut AppConfig),
    ) -> (
        gpui_kit::WindowHandle<PoHost>,
        Entity<RadarModel>,
        Arc<ConfigStore>,
    ) {
        host_window_with(cx, name, accounts_at(name, "http://127.0.0.1:1"), configure)
    }

    /// Host window over a caller-supplied accounts store (the wiremock tests
    /// pass one pointing at the mock server so the model's client lookup
    /// succeeds).
    fn host_window_with(
        cx: &mut TestAppContext,
        name: &str,
        accounts: Arc<gitlabradar_core::store::AccountsStore>,
        configure: impl FnOnce(&mut AppConfig),
    ) -> (
        gpui_kit::WindowHandle<PoHost>,
        Entity<RadarModel>,
        Arc<ConfigStore>,
    ) {
        cx.update(gpui_kit::init);
        let config = config_with(name, configure);
        let handle = gitlabradar_core::polling::spawn(data_dir(&format!("{name}-engine")));
        let model = cx.new(|_| RadarModel::seeded(handle));
        model.update(cx, |model, cx| {
            let snapshot = canned_snapshot();
            model.apply_snapshots(Arc::clone(&snapshot), canned_untag(&snapshot), cx);
        });
        let host_config = Arc::clone(&config);
        let host_model = model.clone();
        let window = cx.open_window(
            gpui_kit::size(gpui_kit::px(420.0), gpui_kit::px(900.0)),
            move |_, cx| {
                let host = PoHost {
                    model: host_model,
                    config: host_config,
                    accounts,
                };
                cx.observe(&host.model, |_, _, cx| cx.notify()).detach();
                host
            },
        );
        (window, model, config)
    }

    /// Waits (bounded) for a model condition. The GitLab fetches run on the
    /// dedicated tokio runtime, NOT the GPUI executor, so
    /// `cx.run_until_parked()` cannot wait for them — poll the model until
    /// the response landed, then flush the executor.
    fn wait_until(
        cx: &mut TestAppContext,
        model: &Entity<RadarModel>,
        check: impl Fn(&RadarModel) -> bool,
    ) {
        for _ in 0..500 {
            cx.run_until_parked();
            if model.update(cx, |model, _| check(model)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("condition not reached within 5s");
    }

    fn element_id(id: impl Into<SharedString>) -> ElementId {
        ElementId::Name(id.into())
    }

    // ---- markdown subset (pure parser) ---------------------------------

    #[test]
    fn markdown_parses_bold_italic_code_in_inline_order() {
        let lines = parse_markdown("**bold** and *it* plus `code`");
        assert_eq!(lines.len(), 1);
        assert_eq!(
            lines[0].segs,
            vec![
                MdSeg::Bold("bold".into()),
                MdSeg::Text(" and ".into()),
                MdSeg::Italic("it".into()),
                MdSeg::Text(" plus ".into()),
                MdSeg::Code("code".into()),
            ]
        );
    }

    #[test]
    fn markdown_headers_carry_the_tsx_sizes_and_bullets_flag() {
        assert!((parse_markdown("# h1")[0].header_size - 14.0).abs() < f32::EPSILON);
        assert!((parse_markdown("## h2")[0].header_size - 13.0).abs() < f32::EPSILON);
        assert!((parse_markdown("### h3")[0].header_size - 12.0).abs() < f32::EPSILON);
        assert!(parse_markdown("plain")[0].header_size.abs() < f32::EPSILON);
        let bullet = &parse_markdown("- item")[0];
        assert!(bullet.bullet);
        assert_eq!(bullet.segs, vec![MdSeg::Text("item".into())]);
        let star = &parse_markdown("* second")[0];
        assert!(star.bullet);
    }

    #[test]
    fn markdown_links_allow_http_https_mailto_and_schemeless_only() {
        assert_eq!(
            parse_markdown("[a](https://x.y/p)")[0].segs,
            vec![MdSeg::Link("a".into(), "https://x.y/p".into())]
        );
        assert_eq!(
            parse_markdown("[m](mailto:a@b.c)")[0].segs,
            vec![MdSeg::Link("m".into(), "mailto:a@b.c".into())]
        );
        // Scheme-less (relative) links stay links, like the TS rule.
        assert_eq!(
            parse_markdown("[r](/rel/path)")[0].segs,
            vec![MdSeg::Link("r".into(), "/rel/path".into())]
        );
        // Hostile schemes render the label as inert text; the URL is dropped.
        // The `[^)]+` URL capture stops at the first paren, so the label AND
        // the leftover ")" survive as literal text — the TS sequential
        // replacement produces exactly "x)" there too.
        assert_eq!(
            parse_markdown("[x](javascript:alert(1))")[0].segs,
            vec![MdSeg::Text("x".into()), MdSeg::Text(")".into())]
        );
        assert_eq!(
            parse_markdown("[x](data:text/html,hi)")[0].segs,
            vec![MdSeg::Text("x".into())]
        );
    }

    #[test]
    fn markdown_splits_lines_and_never_matches_markers_across_them() {
        let lines = parse_markdown("**open\nline** and `open`code");
        assert_eq!(lines.len(), 2);
        // The unclosed ** cannot reach across the line break (the TS regexes
        // cannot match \n), but the CLOSED backtick pair on line 2 is a
        // regular code span, exactly like the TS transform.
        assert_eq!(lines[0].segs, vec![MdSeg::Text("**open".into())]);
        assert_eq!(
            lines[1].segs,
            vec![
                MdSeg::Text("line** and ".into()),
                MdSeg::Code("open".into()),
                MdSeg::Text("code".into())
            ]
        );
    }

    // ---- groups / rows / filter ----------------------------------------

    #[gpui_kit::test]
    fn po_view_groups_sorted_sections_with_row_anatomy(cx: &mut TestAppContext) {
        let (handle, _model, _config) = host_window(cx, "groups", |_| {});
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // Sorted sections (unlike the developer tab's first-seen order).
            let y = |path: &str| {
                window
                    .find(element_id(format!("po-project-header-{path}")))
                    .bounds()
                    .origin
                    .y
            };
            assert!(y("group/b") < y("group/c"));
            // Section header counts base releases ("2 releases" for group/b).
            assert_eq!(
                window.find(element_id("po-project-count-group/b")).label(),
                Some("2 releases")
            );
            assert_eq!(
                window.find(element_id("po-project-count-group/c")).label(),
                Some("1 release")
            );
            // Row anatomy: tag chip, title, full-datetime time, per-release.
            assert_eq!(
                window.find(element_id("po-release-tag-1")).label(),
                Some("v1.1.0")
            );
            assert_eq!(
                window.find(element_id("po-release-title-1")).label(),
                Some("Release 1")
            );
            assert!(window.try_find(element_id("po-release-time-1")).is_some());
            // Deployment grid INSIDE the badge (icon + env + time, no status
            // word — POReleaseRow's vocabulary, not ReleasesTab's).
            assert_eq!(
                window.find(element_id("po-dep-1-11")).label(),
                Some("production")
            );
            assert!(window.try_find(element_id("po-dep-1-12")).is_some());
            // Release 2 has no deployments: the bare-circle "Not deployed".
            assert_eq!(
                window.find(element_id("po-not-deployed-2")).label(),
                Some("Not deployed")
            );
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn po_filter_narrows_to_one_project_and_back(cx: &mut TestAppContext) {
        let (handle, model, _config) = host_window(cx, "filter", |_| {});
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // The dropdown lists All projects + every project path.
            window.click("po-project-filter", cx);
            window.render_frame(cx);
            assert!(window.try_find("po-filter-option-all").is_some());
            assert!(window.try_find("po-filter-option-group/b").is_some());
            assert!(window.try_find("po-filter-option-group/c").is_some());
            // Picking one path narrows the sections to exactly that project.
            window.click("po-filter-option-group/c", cx);
            window.render_frame(cx);
            assert!(window.try_find("po-project-header-group/c").is_some());
            assert!(window.try_find("po-project-header-group/b").is_none());
        })
        .expect("window alive");
        model.update(cx, |model, _| {
            assert_eq!(model.po_filter(), Some("group/c"));
        });
        cx.update_window(handle.into(), |_, window, cx| {
            // Back to "All projects": both sections again.
            window.click("po-project-filter", cx);
            window.render_frame(cx);
            window.click("po-filter-option-all", cx);
            window.render_frame(cx);
            assert!(window.try_find("po-project-header-group/b").is_some());
            assert!(window.try_find("po-project-header-group/c").is_some());
        })
        .expect("window alive");
        model.update(cx, |model, _| assert_eq!(model.po_filter(), None));
    }

    // ---- descriptions ----------------------------------------------------

    #[gpui_kit::test]
    fn description_toggle_expands_and_collapses_per_release(cx: &mut TestAppContext) {
        let (handle, model, _config) = host_window(cx, "toggle", |_| {});
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // Release 2 carries "plain notes": the toggle starts collapsed.
            assert_eq!(
                window.find(element_id("po-desc-2")).label(),
                Some("plain notes")
            );
            assert_eq!(
                window.find(element_id("po-toggle-desc-2")).label(),
                Some("Show more")
            );
            window.click("po-toggle-desc-2", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("po-toggle-desc-2")).label(),
                Some("Show less")
            );
            // The other release has no description: no toggle at all.
            assert!(window.try_find("po-toggle-desc-1").is_none());
        })
        .expect("window alive");
        model.update(cx, |model, _| {
            assert!(model.po_release_expanded(2));
            assert!(!model.po_release_expanded(1));
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.click("po-toggle-desc-2", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find(element_id("po-toggle-desc-2")).label(),
                Some("Show more")
            );
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn collapsed_notes_limit_wrapped_text_and_headings_to_three_rows(cx: &mut TestAppContext) {
        let (handle, model, _config) = host_window(cx, "clamp", |_| {});
        let mut snapshot = RadarSnapshot::empty();
        snapshot.loading = false;
        let mut entry = release(4, 10, "group/b");
        entry.description = format!(
            "## [Highlights](https://example.test)\n{}\n# [Details](https://example.test/details)\nMore",
            "A wrapped paragraph. ".repeat(20)
        );
        snapshot.releases.push(entry);
        model.update(cx, |model, cx| {
            model.apply_snapshots(
                Arc::new(snapshot),
                canned_untag(&RadarSnapshot::empty()),
                cx,
            );
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let preview = window.find("po-desc-4").bounds().size.height;
            assert!(
                preview >= px(54.) && preview <= px(57.),
                "preview: {preview:?}"
            );
            window.click("po-toggle-desc-4", cx);
            window.render_frame(cx);
            assert!(window.find("po-desc-4").bounds().size.height > preview);
            window.click("po-toggle-desc-4", cx);
            window.render_frame(cx);
            assert_eq!(window.find("po-desc-4").bounds().size.height, preview);
        })
        .expect("window alive");
    }

    // ---- loading / empty states -----------------------------------------

    #[gpui_kit::test]
    fn loading_snapshot_renders_the_po_loading_state(cx: &mut TestAppContext) {
        let (handle, model, _config) = host_window(cx, "loading", |_| {});
        model.update(cx, |model, cx| {
            let snapshot = RadarSnapshot::empty();
            assert!(snapshot.loading, "empty snapshot starts loading");
            model.apply_snapshots(
                Arc::new(snapshot),
                canned_untag(&RadarSnapshot::empty()),
                cx,
            );
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("po-loading").label(),
                Some("Loading releases...")
            );
            assert!(window.try_find("po-list").is_none());
        })
        .expect("window alive");
    }

    #[gpui_kit::test]
    fn empty_snapshot_varies_copy_by_watched_projects(cx: &mut TestAppContext) {
        // No watched projects: "No projects configured" / "Configure projects".
        let (handle, model, _config) = host_window(cx, "empty-unwatched", |_| {});
        model.update(cx, |model, cx| {
            let mut snapshot = RadarSnapshot::empty();
            snapshot.loading = false;
            model.apply_snapshots(
                Arc::new(snapshot),
                canned_untag(&RadarSnapshot::empty()),
                cx,
            );
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("po-empty").label(),
                Some("No projects configured")
            );
            assert_eq!(
                window.find("po-empty-btn").label(),
                Some("Configure projects")
            );
        })
        .expect("window alive");

        // Watched projects but no releases: "No releases yet" / "Manage projects".
        let (handle, model, _config) = host_window(cx, "empty-watched", |config| {
            config.watched_project_ids = vec![10]
        });
        model.update(cx, |model, cx| {
            let mut snapshot = RadarSnapshot::empty();
            snapshot.loading = false;
            model.apply_snapshots(
                Arc::new(snapshot),
                canned_untag(&RadarSnapshot::empty()),
                cx,
            );
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("po-empty").label(), Some("No releases yet"));
            assert_eq!(window.find("po-empty-btn").label(), Some("Manage projects"));
        })
        .expect("window alive");
    }

    // ---- pagination ------------------------------------------------------

    /// Removes the test's keychain token on drop.
    struct KeychainTokenGuard(String);

    impl Drop for KeychainTokenGuard {
        fn drop(&mut self) {
            let _ = gitlabradar_core::store::keychain::delete_token(&self.0);
        }
    }

    /// Account pointing at a local wiremock GitLab, holding a keychain token
    /// so the model's client lookup succeeds. Unique per test so parallel
    /// tests never share a keychain key; the token is removed on drop.
    fn wiremock_accounts(
        name: &str,
        server: &wiremock::MockServer,
    ) -> (
        Arc<gitlabradar_core::store::AccountsStore>,
        KeychainTokenGuard,
    ) {
        let id = format!("wiremock-po-{name}");
        let dir = data_dir(&format!("{name}-accounts"));
        std::fs::write(
            dir.join("accounts.json"),
            format!(
                r#"{{"accounts":[{{"id":"{id}","name":"Test","instanceUrl":"{}","username":"user","avatarUrl":null,"isActive":true}}]}}"#,
                server.uri()
            ),
        )
        .expect("accounts fixture");
        gitlabradar_core::store::keychain::save_token(&id, "test-token").expect("token saved");
        let accounts = Arc::new(
            gitlabradar_core::store::AccountsStore::with_keychain(&dir)
                .expect("accounts store loads"),
        );
        (accounts, KeychainTokenGuard(id))
    }

    /// The stable release id the core computes for a fetched release
    /// (the djb2-style hash over `{project_id}-{tag}`).
    fn fetched_id(project_id: i64, tag: &str) -> i64 {
        gitlabradar_core::gitlab::releases::release_id(project_id, tag)
    }

    fn release_json(tag: &str) -> serde_json::Value {
        serde_json::json!({
            "id": 501,
            "tag_name": tag,
            "name": format!("Release {tag}"),
            "description": "notes",
            "released_at": "2026-01-02T10:00:00Z",
            "created_at": "2026-01-01T09:00:00Z",
            "author": { "id": 3, "username": "ada", "name": "Ada", "avatar_url": "" },
            "_links": { "self": format!("https://gitlab.example/acme/proj/-/releases/{tag}") }
        })
    }

    /// Mounts the project/deployments mocks every page fetch needs and the
    /// given releases page. Returns the page fetch's hit counter (the quirk
    /// test asserts the second click requested the NEXT page).
    async fn mock_releases_page(
        server: &wiremock::MockServer,
        project_id: i64,
        page: u32,
        tags: &[&str],
    ) -> Arc<std::sync::atomic::AtomicUsize> {
        use std::sync::atomic::AtomicUsize;
        use wiremock::matchers::{method, path, query_param};
        use wiremock::Mock;
        let hits = Arc::new(AtomicUsize::new(0));
        Mock::given(method("GET"))
            .and(path(format!("/api/v4/projects/{project_id}/releases")))
            .and(query_param("per_page", "5"))
            .and(query_param("page", page.to_string()))
            .respond_with(
                CountingJson::new(Arc::clone(&hits)).with_body(serde_json::Value::Array(
                    tags.iter().map(|tag| release_json(tag)).collect(),
                )),
            )
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/api/v4/projects/{project_id}")))
            .respond_with(
                wiremock::ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "id": project_id,
                    "name": "proj",
                    "path_with_namespace": "acme/proj",
                })),
            )
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/api/v4/projects/{project_id}/deployments")))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(serde_json::json!([])))
            .mount(server)
            .await;
        hits
    }

    /// A JSON-answering responder that counts hits (the quirk test asserts
    /// which page the second "Load more" click requested).
    struct CountingJson {
        hits: Arc<std::sync::atomic::AtomicUsize>,
        body: serde_json::Value,
    }

    impl CountingJson {
        fn new(hits: Arc<std::sync::atomic::AtomicUsize>) -> Self {
            Self {
                hits,
                body: serde_json::json!([]),
            }
        }

        fn with_body(mut self, body: serde_json::Value) -> Self {
            self.body = body;
            self
        }
    }

    impl wiremock::Respond for CountingJson {
        fn respond(&self, _request: &wiremock::Request) -> wiremock::ResponseTemplate {
            use std::sync::atomic::Ordering;
            self.hits.fetch_add(1, Ordering::Relaxed);
            wiremock::ResponseTemplate::new(200).set_body_json(self.body.clone())
        }
    }

    #[gpui_kit::test]
    fn load_more_appends_second_page_and_hides_when_exhausted(cx: &mut TestAppContext) {
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        let server = rt.block_on(async {
            let server = wiremock::MockServer::start().await;
            // Page 2 returns only 2 releases (< 5): appended, then exhausted.
            mock_releases_page(&server, 10, 2, &["v2.1.0", "v2.2.0"]).await;
            server
        });
        let (accounts, _token) = wiremock_accounts("load-more", &server);
        let (handle, model, _config) = host_window_with(cx, "load-more", accounts, |_| {});
        // The fetch results cross back from the dedicated tokio runtime (real
        // I/O) — allow parking so the test scheduler tolerates the
        // foreign-thread wake instead of flagging it as non-determinism.
        cx.executor().allow_parking();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // group/b is project 10: its Load more button targets page 2.
            assert!(window.try_find("po-load-more-10").is_some());
            window.click("po-load-more-10", cx);
            window.render_frame(cx);
            // In flight: "Loading..." and disabled (not clickable again).
            assert_eq!(window.find("po-load-more-10").label(), Some("Loading..."));
        })
        .expect("window alive");

        wait_until(cx, &model, |model| model.po_cache().page.contains_key(&10));
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // The 2 appended releases render under their project section…
            let first_appended = element_id(format!("po-release-tag-{}", fetched_id(10, "v2.1.0")));
            assert!(window.try_find(first_appended).is_some());
            // …and the project is exhausted: the button is GONE (TSX hides
            // it once fewer than per_page results come back).
            assert!(window.try_find("po-load-more-10").is_none());
        })
        .expect("window alive");
        model.update(cx, |model, _| {
            assert_eq!(model.po_cache().page.get(&10), Some(&2));
            assert!(model.po_cache().exhausted.contains(&10));
            assert_eq!(model.po_cache().extra.get(&10).map(Vec::len), Some(2));
        });
    }

    #[gpui_kit::test]
    fn data_refresh_drops_extra_pages_but_keeps_the_page_counter(cx: &mut TestAppContext) {
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        let (server, page3_hits) = rt.block_on(async {
            let server = wiremock::MockServer::start().await;
            // Page 2 full (5 releases: NOT exhausted), page 3 empty.
            mock_releases_page(
                &server,
                10,
                2,
                &["v2.1.0", "v2.2.0", "v2.3.0", "v2.4.0", "v2.5.0"],
            )
            .await;
            let page3_hits = mock_releases_page(&server, 10, 3, &[]).await;
            (server, page3_hits)
        });
        let (accounts, _token) = wiremock_accounts("refresh-quirk", &server);
        let (handle, model, _config) = host_window_with(cx, "refresh-quirk", accounts, |_| {});
        // Same real-I/O tolerance as the load-more test above.
        cx.executor().allow_parking();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("po-load-more-10", cx);
        })
        .expect("window alive");
        wait_until(cx, &model, |model| model.po_cache().page.contains_key(&10));
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // Page 2 landed (5 appended, button still there).
            assert!(window
                .try_find(element_id(format!(
                    "po-release-tag-{}",
                    fetched_id(10, "v2.3.0")
                )))
                .is_some());
            assert!(window.try_find("po-load-more-10").is_some());
        })
        .expect("window alive");

        // Untag polling must not discard an already loaded release page.
        model.update(cx, |model, cx| {
            let snapshot = model.snapshot();
            let untag = canned_untag(&snapshot);
            model.apply_snapshots(snapshot, untag, cx);
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window
                .try_find(element_id(format!(
                    "po-release-tag-{}",
                    fetched_id(10, "v2.3.0")
                )))
                .is_some());
        })
        .unwrap();

        // A new release snapshot wipes the extra pages back out…
        model.update(cx, |model, cx| {
            let snapshot = canned_snapshot();
            model.apply_snapshots(Arc::clone(&snapshot), canned_untag(&snapshot), cx);
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window
                .try_find(element_id(format!(
                    "po-release-tag-{}",
                    fetched_id(10, "v2.3.0")
                )))
                .is_none());
            assert!(window.try_find("po-load-more-10").is_some());
        })
        .expect("window alive");

        // …but the counter survived: the next click fetches page 3, NOT the
        // freshly-discarded page 2 (the preserved vanilla quirk).
        cx.update_window(handle.into(), |_, window, cx| {
            window.click("po-load-more-10", cx);
        })
        .expect("window alive");
        wait_until(cx, &model, |model| {
            model.po_cache().page.get(&10) == Some(&3)
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // Page 3 returned 0 releases: exhausted, button gone.
            assert!(window.try_find("po-load-more-10").is_none());
        })
        .expect("window alive");
        // Exactly ONE page-3 fetch — the counter advanced past page 2 and
        // the click did not repeat the discarded page.
        assert_eq!(
            page3_hits.load(std::sync::atomic::Ordering::Relaxed),
            1,
            "the post-refresh click must fetch page 3 exactly once"
        );
    }
}
