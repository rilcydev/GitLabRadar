# Task 20 — Product Owner mode

Status: **DONE**. Commit `feat(app): product owner mode with markdown, filter, pagination` on `rust`.

## Scope

`view_mode == ProductOwner` now mounts the real PO view (replacing the Task 16 placeholder):
releases grouped by project (sorted), project filter dropdown ("All projects" + paths), full
date/time via `fmt::full_datetime`, markdown descriptions with per-release "Show more/Less",
deployment badge grid per POReleaseRow, "Load more releases" per project appending page+1 via
a one-off GitLab call, PoCache in RadarModel. Tab strip stays hidden for the mode (Task 16 rule).

Files: `crates/gitlabradar/src/windows/menubar/po.rs` (new, ~1830 l. incl. tests),
`crates/gitlabradar/src/windows/menubar.rs` (`mod po;`, render_body cutover, 2 tests updated),
`crates/gitlabradar/src/windows/menubar/tabs.rs` (`po_placeholder` deleted — clean cutover),
`crates/gitlabradar/src/state.rs` (PoCache + PO_RELEASES_PER_PAGE + model API + reset rule).

## TSX → Rust mapping

| TSX (binding) | Rust | Notes |
|---|---|---|
| `useHasWatchedProjects` | `!config.watched_project_ids.is_empty()` read at render | config store is sync; no mount/refetch dance needed |
| loading state (`po-loading`) | `po::loading_state` | spinner stand-in (magenta tint; purple≈magenta T17 rule) |
| EmptyState ×2 (watched/not) | `po::empty_state` | "No releases yet"/"Manage projects" vs "No projects configured"/"Configure projects"; button takes the interim preferences path (window = Task 21), same as T19 |
| grouping `projectPath \|\| projectName \|\| 'Unknown'`, SORTED (index.html:3376) | `po::group_by_project` + `sort_by_key` | developer tab is first-seen/UNsorted (T19); PO is sorted |
| `filterProject`/`<select>` | model `po_filter: Option<String>` + `po_filter_open`, hand-rolled dropdown (`po-project-filter`, `po-filter-option-*`) | gpui has no native select; repo hand-rolls all controls |
| `extraReleases`/`pages`/`exhausted`/`loadingProjects` | `state::PoCache { extra, page, exhausted, loading }` | reset rule: `apply_snapshots` clears `extra`+`exhausted` (TSX effect on `data.releases`); `page` deliberately survives — the preserved vanilla quirk (POView.test.tsx pinning test); `loading` only touched by the fetch |
| `handleLoadMore` + `GITLAB_GET_PO_RELEASES` (handlers.ts:275-293) | `RadarModel::po_load_more(project_id, accounts, cx)` | page = cache.page+1 (or 2), per_page 5 (`PO_RELEASES_PER_PAGE`, index.html:3474); loops active accounts until non-empty (the TS handler's loop); result appends to `extra`; `< 5` → `exhausted` (button unmounted, TSX display:none); page advances on landed result only (TS `catch` keeps it) |
| `POReleaseRow` | `po::release_row` | click opens `release.webUrl` (guarded, like T19 rows); tag chip = `releaseTag` (mono/magenta); title `name \|\| tagName` truncated; time = FULL `fmt::full_datetime` (NOT an age — that's the developer tab) |
| `poEnvGrid` + badges (icon+env+time INSIDE badge, NO status word) | `po::deployment_badges` | `renderPORelease` never reads its `deploymentStatusTexts` param — verified; canceled = unstyled base badge (no CSS rule); created→yellow (orange≈yellow T17 rule); "Not deployed" uses the BARE-circle icon (◯), distinct from ReleasesTab's ⊕ |
| `simpleMarkdown` + expand/collapse | `po::parse_markdown`/`markdown_line_element`/`description_block` | see below |
| `-webkit-line-clamp: 3` | first 3 source lines + "…" when collapsed | gpui has no line clamp; noted approximation |

## Markdown API discovery + decision

The brief (and fmt.rs's doc comment from T11) named gpui-kit's `Markdown` component. **The pinned
gpui-kit 1.0.0 ships none**: `gpui_kit::component` re-exports `gpui-component 1.0.0` (crates.io),
whose public modules contain no markdown renderer — only a tree-sitter markdown *highlighter* for
input fields (`highlighter/languages/markdown`). Verified by exhaustive module listing + grep of the
vendored crate source.

Decision: port `format.ts`'s `simpleMarkdown` subset itself — exactly what the TSX renders, so
nothing is lost and no superset is added (per Main's scope guard):
- headers `###/##/#` → whole-line bold at 12/13/14px (TSX `<strong style="font-size:…">`, ###→##→# first-match-wins order preserved),
- `**bold**` (bold + text-primary), `*italic*`, `` `code` `` (mono font override + muted bg chip, T17 idiom),
- `[label](url)` links with the scheme allow-list port (`http/https/mailto`, plus scheme-less relative URLs; C0/tab/CR/LF URL cleaning replicated),
- `- `/`* ` bullets → "• " prefix,
- one source line per output line (the TS `\n` → `<br>`).
Implementation: `parse_inline` scans the subset grammar per line into `MdSeg`s (bold before italic,
sequential-replacement semantics); the renderer emits one `StyledText` per line with
`HighlightStyle` runs + mono font overrides, or an `InteractiveText` when the line has links.
Hostile descriptions stay inert by construction (GPUI text is never interpreted), the TS
escape-for-HTML step has no sink here; disallowed-scheme links render the label and drop the URL
(`x)` artifact of the TS `[^)]+` capture preserved and pinned by test).
Known harmless divergences (documented): `***text***` nesting and `* em * x` bullet-vs-italic edge
cases take the simpler branch; code chips inherit the 12px line size (HighlightStyle has no
per-run font size).

## Refresh behavior

Entering PO mode triggers NO fetch: the view reads the published snapshot, and the engine itself
fetches 5 releases/project in PO mode (Task 10, polling.rs:529-535). Matches the TSX, which only
reads `data.releases`.

## TDD evidence

- Step 1/2 (RED): 11 tests written first (4 pure parser + 7 UI); red run: `9 failed; 2 passed`
  (stub `render_view` rendered a bare root; parser stubs returned empty).
- Step 3/4 (GREEN): implementation; all 11 pass. Full workspace: 0 failures across all crates.
- Flake hardening: the quirk test flaked ~1/6-2/6 (gpui test scheduler's
  `assert_correct_thread` flagged the documented tokio-runtime wake carrying the fetch result back
  to the GPUI continuation — captured via RUST_BACKTRACE: `async_channel::Sender::try_send` →
  `event_listener` notify → `schedule_local` from `tokio-rt-worker`). Fix: the two real-I/O
  (wiremock + keychain token) tests call `cx.executor().allow_parking()` — the scheduler's
  documented escape hatch for mixing real I/O into the test scheduler. Stress: PO suite 30/30
  clean, mrs wiremock tests untouched (25/25, 12/12 re-verified stable).
- The suite also caught a real parser bug: my first header-marker loop iterated `#` before `###`,
  inverting the TSX replacement order — `### h3` returned 13px. Fixed to TSX order
  (### → ## → #, first match wins); the test now pins it.

Test inventory (po.rs): parser ×4 (bold/italic/code order, header sizes + bullets, link
allow-list + hostile scheme + relative, line-splitting), groups/rows ×1 (sorted sections, counts,
tag/title/time anatomy, badge grid without status words, "Not deployed"), filter ×1 (narrow +
restore, model state), descriptions ×1 (toggle per release, no description → no toggle), loading ×1,
empty ×1 (both watched variants), load-more ×1 (wiremock: appends page 2, count updates, hides when
exhausted), quirk ×1 (wiremock: refresh drops extras, counter survives, next click fetches page 3 —
exactly once, via hit counter). Shell tests updated: PO mode hides tabs + mounts `po-list` with the
canned project's section; no-accounts asserts `po-list` absent. `po_placeholder` deleted; T16
assertions migrated.

Deviations from the brief: no gpui-kit Markdown component exists (above) — subset port instead,
which the assignment explicitly permits as the contract. The TSX "re-enables the button after a
failed fetch" pinning case collapses into the exhausted path here: `releases_with_deployments`
degrades errors to empty pages inside the client (Task 9 semantics), so an empty result marks the
project exhausted rather than rejecting — TS's dominant path (per-account catch → next account →
possibly empty list → exhausted) is the one ported.

## Checks run

- `cargo test --workspace` — all green (run twice end-to-end + 30× PO-suite stress).
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo fmt --all --check` — clean.
