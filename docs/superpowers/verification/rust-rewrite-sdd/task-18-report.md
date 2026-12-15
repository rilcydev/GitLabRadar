# Task 18 Report: Pipelines tab

**Status: DONE** · Commit `ba85267969` `feat(app): pipelines tab with stages/jobs, status chips, dismiss` · branch `rust`, parent `b482e19` (single commit, 3 paths: `pipelines.rs` new, `state.rs` +28, `menubar.rs` +8−5).

## What landed

- `crates/gitlabradar/src/windows/menubar/pipelines.rs` (new, ~1200 l. incl. tests): port of `PipelinesTab.tsx` + `PipelineRow.tsx`.
- `crates/gitlabradar/src/state.rs` (additive): `dismiss_pipeline(id, config, cx)` / `restore_pipelines(config, cx)` — idempotent push / clear on `config.dismissed_pipelines`, then `recalculate_and_apply_status` (the T17 synchronous-tray-mirror pattern; `status_recalculations` observes the dispatch). **No `doneActions` clear** — the TS pipeline dismissal (`createDismissalContext`) never touches the MR tab's done-flash map, unlike the MR handlers.
- `crates/gitlabradar/src/windows/menubar.rs`: `mod pipelines;` + `render_body` swaps `TabKind::Pipelines` to the real tab (Releases/Untag keep the placeholder). The shell test that pinned the `tab-body-pipelines` placeholder now asserts `pipeline-row-10` (the canned pipeline renders; its empty project fields exercise the title fallback chain's `'Pipeline'` step).

## Brief-vs-TSX conflicts — TSX is binding, followed it

| Brief said | TSX does (binding) | Port |
|---|---|---|
| "two sections — Running/Pending and Failed" | **No sections.** `PipelinesTab.tsx` renders ONE flat list (`visiblePipelines.map`), no sort, no headers. The running-before-failed grouping comes from the polling layer (active fetched first, failed appended — core `polling.rs` already ports that order) | Flat list in snapshot order; no `Section` use |
| "expandable jobs … default expanded for failed, per-pipeline state" | **No expand/collapse.** Jobs-by-stage render whenever `pipeline.jobs` is non-empty, always visible | Always-visible jobs; test asserts failed row's jobs render without interaction |
| "duration display" | **No duration.** Row shows `formatTime(pipeline.createdAt)` (age badge, top right); `pipeline.duration` never rendered | `fmt::age` badge; no duration |
| (assignment: "sort order of the two sections' pipelines — newest first per section") | No renderer sort anywhere; order = GitLab API response order preserved through polling | Snapshot order preserved verbatim |

## TSX → Rust mapping

| TSX | Rust | Notes |
|---|---|---|
| `data.isLoading` gate (`pipelines-loading`) | `loading_state` on `snapshot.loading` | "Loading pipelines..." + static ring (spinner-animation approximation, T17 convention); wins over list AND empty state |
| Empty state (`pipelines-empty`) | `empty_state` | Title "No Pipelines", message verbatim; check-circle SVG → "✓" glyph; no-accounts "Configure GitLab" branch unreachable (shell gates it) — not ported |
| `dismissedNotice` + `restorePipelinesBtn` | `dismissed_notice` (ids `dismissed-pipelines-notice`, `restore-pipelines-btn`) | "N pipeline{s} hidden" (TSX pluralization) + "Show all" → `restore_pipelines` |
| `visiblePipelines` filter | same filter over `snapshot.pipelines` × `config.dismissed_pipelines` | Order-preserving |
| `PipelineRow` row anatomy | `row()` + `icon_box`/`row_header`/`meta_row`/`trigger_row`/`jobs_block`/`job_chip` | order: 40px status icon (blue/red/green, "‖" running / "−" others — TS has exactly 2 glyph variants) → title `projectPath \|\| projectName \|\| 'Pipeline'` → branch tag → age → dismiss ✕ (opacity 0.5 literal, stop_propagation) → status chip + source chip → trigger user → jobs. Row click → `cx.open_url(web_url)` |
| `STATUS_TEXT` / `SOURCE_TEXT` maps | `status_text()` / `source_text()` | Raw-string fallback (`[x] \|\| x`) transcribed exactly; unit-tested for created/waiting_for_resource/preparing/scheduled, merge_request_event→MR, parent_pipeline→Parent, unknown→raw |
| `.itemTag<status>` chip colors | `status_chip_colors()` | running→blue, failed→red, success→green, pending→orange (→`yellow` approx), others (canceled etc.) → **base unstyled** (no `.item-tag.canceled` rule exists in source — `None` = no bg/border/fg) |
| `.jobChip<status>` + `.jobStatusDot` | `job_chip_colors()` | border/text per status; dots: running blue, success green, failed red, pending orange→yellow, skipped/canceled/created muted, manual yellow + "▶" prefix; glow shadows + pulse animations skipped (no gpui counterpart) |
| `.pipelineTrigger` (index.html:2984-2994) | `trigger_row` | Only with a user; 18px avatar ONLY when `avatar_url` non-empty — no placeholder (TS renders nothing at all otherwise, so `Avatar` initials would be an invention); name `\|\|` username |
| `groupJobsByStage` (index.html:2948-2957) | `group_jobs_by_stage()` | First-seen stage order (TS object-literal insertion order); repeated stage reuses its block; jobs wrap, chip max-w 110px, `title=`→aria; chip click opens **job** `webUrl` (guarded on empty — same literal guard as TS), stop_propagation |
| `GITLAB_DISMISS_PIPELINE`/`RESTORE` (handlers.ts:143-161) | `dismiss_pipeline`/`restore_pipelines` | handlers parity incl. the no-`doneActions` difference noted above |
| Job/pipeline `onOpen` | `cx.open_url` | Row click opens pipeline; chip click opens job |

## Color mapping (per PipelineRow.module.css → gpui-kit tokens)

Same approximations as T17 (documented there): gradients → solid fills (`.itemIconPipeline/Running` blue, `Failed` red, `Success` green); orange → `yellow` everywhere (pending chip, pending/manual job dots+borders); `--bg-card-menubar`/`--bg-base-menubar` → `colors.background`; `--glass-border` → `colors.border`; text tiers collapse 4→2 (`text-primary`→foreground, secondary/tertiary→muted_foreground); purple (`--accent-purple`) → `magenta` (branch tag). Uppercase chip CSS kept as display-cased strings (T17 convention); stage labels get `text-transform: capitalize` replicated word-wise.

## TDD evidence

1. **Red**: wrote the 9 headless tests first against a `render_tab` stub — run failed at compile (the surface under test didn't exist: `status_text`/`source_text`/UI ids), the honest red for a new module.
2. **Green**: implemented UI + state commands → 9/9 pass. One test bug found by the suite itself: the dismiss-click test expected "1 pipeline hidden" but the fixture already dismisses id 3 → correct notice is "2 pipelines hidden"; fixed the expectation (code was right).
3. **Final** (on the committed tree): `cargo test --workspace` → **167 passed, 0 failed** (158 at T17 HEAD, +9) · `cargo fmt --all -- --check` clean · `cargo clippy --workspace --all-targets` 0 warnings.

## Concerns / notes for review

- The three brief conflicts above are deliberate (TSX binding per assignment); the section split, expand/collapse and duration simply do not exist in the current TSX. Flag if the controller intended a redesign rather than a port.
- Parsed-date edge: TS `formatTime` renders "NaNd" for unparsable non-empty dates; the port skips the badge instead (mrs.rs convention — real GitLab data always parses).
- Decorative hover states on job chips (`.jobChip:hover` shadows/bg tints) not ported; dismiss/notice hovers are (interactive affordances, T17 parity).
