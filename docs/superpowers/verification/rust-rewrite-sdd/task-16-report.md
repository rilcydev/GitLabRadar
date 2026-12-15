# Task 16 Report: Data shell — tabs, refresh, mode switch

Commit: `fb8a93941a` on `rust` (parent `3e626b6f` = task-15 HEAD), subject
`feat(app): menubar tab shell with counts, refresh, formatters`.

Files: created `crates/gitlabradar/src/windows/menubar/{fmt,tabs}.rs`;
modified `menubar.rs`, `state.rs`, `main.rs`, `crates/gitlabradar/Cargo.toml`
(+ jiff dep), `Cargo.lock`.

## 1. format.ts porting table

Binding reference: `src/renderer/utils/format.ts` + `format.test.ts`
(NOW frozen at `2026-08-04T12:00:00Z` in both).

| TS function | Rust function | TS test case → Rust test | Expected string |
|---|---|---|---|
| `formatTime` | `fmt::age` / `age_at(now, ts)` | "returns "now" for less than a minute ago" | `now` |
| | | "returns "now" at 0ms diff" (`NOW`) | `now` |
| | | "minutes just above the 1-minute boundary" (exactly 60000 ms) | `1m` |
| | | "minutes just below the hour boundary" | `59m` |
| | | "rolls over to hours exactly at the 60-minute mark" | `1h` |
| | | "hours just below the 24h boundary" | `23h` |
| | | "rolls over to days exactly at the 24-hour mark" | `1d` |
| | | "days for multi-day differences" | `7d` |
| `formatDateTime` | `fmt::full_datetime` / `full_datetime_in(ts, tz)` | "formats an ISO date as fr-FR dd/mm/yyyy HH:MM" (TZ=UTC) | `04/08/2026 09:05` |
| | | "zero-pads single-digit day/month/hour/minute" | `02/01/2026 03:04` |
| | | (extra) zone localization, `UTC-5` fixed zone | `04/08/2026 04:05` |
| `getAgeInfo` | `fmt::age_class` / `age_class_at` | "fresh for a recent item" | `mr-age-fresh`/`fresh` |
| | | "still fresh just under the 24h boundary" (12:00:01) | `fresh` |
| | | "rolls over to warning exactly at the 24h boundary" | `warning` |
| | | "warning between 24h and 48h" | `warning` |
| | | "rolls over to alert exactly at the 48h boundary" | `alert` |
| | | "alert for an older item (days < 7)" | `alert` |
| | | "still alert 1ms short of the 7-day boundary" (12:00:00.001) | `alert` |
| | | "rolls over to danger exactly at the 7-day boundary" | `danger` |
| | | "danger between 7 and 30 days" | `danger` |
| | | "rolls over to critical exactly at the 30-day boundary" | `critical` |
| | | "critical for a much older item" | `critical` |
| `getUntagAgeInfo` | `fmt::untag_age_class` / `untag_age_class_at` | "fresh for less than 1 day" | `fresh` |
| | | "rolls over to warning exactly at the 1-day boundary" | `warning` |
| | | "warning between 1 and 3 days" | `warning` |
| | | "rolls over to alert exactly at the 3-day boundary" | `alert` |
| | | "alert between 3 and 7 days" | `alert` |
| | | "rolls over to danger exactly at the 7-day boundary" | `danger` |
| | | "danger between 7 and 30 days" | `danger` |
| | | "rolls over to critical exactly at the 30-day boundary" | `critical` |
| | | "critical for a much older tag" | `critical` |

Semantics preserved exactly: all three age functions compute
`minutes/hours/days = Math.floor(diff/unitMs)` from the raw ms delta (Rust:
`div_euclid` on i128 millis = floor for both signs; negative/future deltas
land in `minutes < 1` → `now`, matching TS); the classifiers keep TS's f64
`hours = diffMs/3600000; days = hours/24` with `<` thresholds, so boundary
values roll over exactly as the TS tests pin them. `formatTime`'s empty-input
guard (`''` → `''`) and the classifiers' `{ '', '' }` pair vanish with typed
`Timestamp` input; the empty pair stays available as `fmt::EMPTY_AGE`.

**Not ported (deliberate):** `simpleMarkdown` + private
`escapeForMarkdown`/`extractUrlScheme` and their 23 test cases (incl. the
33 parameterized C0-control cases). They emit sanitized *HTML* for
Electron's `dangerouslySetInnerHTML`; GPUI never interprets markup, so there
is no HTML sink to sanitize. Task 20 renders descriptions through gpui-kit's
`Markdown` component (plan §Task 20), which supersedes this sanitizer.
Nothing in the Rust codebase consumes HTML strings.

`cargo test -p gitlabradar fmt` → **32 passed** (all ported cases + zone +
EMPTY_AGE pair), identical expected strings.

## 2. TSX counting rules → Rust (MenubarApp.tsx + DataProvider.tsx read)

| Tab | TS badge (MenubarApp.tsx, incl. its Task 15/16/17 fixes) | Rust `tabs::tab_counts` |
|---|---|---|
| `mrs` → label `MRs` | `mergeRequests.filter(mr => !dismissedMRIds.includes(mr.id)).length` | `snapshot.merge_requests` filtered by `config.dismissed_mrs` |
| `pipelines` → `Pipelines` | `pipelines` filtered by `dismissedPipelineIds` | filtered by `config.dismissed_pipelines` |
| `releases` → `Releases` | `releases` filtered by `dismissedReleaseIds` | filtered by `config.dismissed_releases` |
| `untag` → `Untag` | `untagProjects.length` (raw) | `untag.untag_projects.len()` (raw) |

Dismissed lists live in `AppConfig` (`dismissed_mrs/pipelines/releases`),
not in the snapshot — matches the engine (`polling.rs` reads the same lists
for `calculate_status`). Verified against `MenubarApp.tsx:157-175` (the three
"Fix (Task N)" comments). Tab strip visibility mirrors TSX `tabsDisplay`:
hidden in ProductOwner mode and when `hasAccounts()` is false.

## 3. API discoveries

- **gpui-kit 1.0.0 is a facade** (`pub use ::gpui::*` + layers). Components
  live in `gpui-component-1.0.0` (registry source — the plan's
  "vendored crates/component/..." maps to
  `gpui-component-1.0.0/src/tab/{tab,tab_bar}.rs`). Import path:
  `gpui_kit::component::tab::{Tab, TabBar}`.
- **TabBar**: `TabBar::new(id).underline().children(iter_of_Tabs)
  .selected_index(usize).on_click(|&usize, &mut Window, &mut App|)`; a bar
  callback overrides per-tab callbacks. **Tab**:
  `Tab::new().label(..).suffix(impl IntoElement).aria_label(..)`; `Tab`
  implements `Selectable` (selection set by the bar from `selected_index`).
  Children get **integer element ids = strip index**, so tests click with
  `window.click(1usize, cx)`. `Section::render` uses no bar id collisions.
- **Headless assertion idiom** (from gpui-kit `tests/ui.rs`):
  `div().id("x").test_support().aria_label(label).child(...)` →
  `window.find("x").label() == Some(label)` via
  `gpui_kit::test::{TestWindowExt, TestQueryExt}`; `render_frame` completes a
  frame; `.test_support()` is a no-op passthrough without the
  `test-support` feature (dev-dep only).
- **Theme** (`gpui_kit::component::Theme::global(cx)`, set by
  `gpui_kit::init` — tests must call init before any render):
  `colors.red`, `colors.green`, `colors.muted`, `colors.muted_foreground`,
  `colors.secondary`, `colors.border`, `colors.background`,
  `theme.radius`. There is **no `colors.destructive`** on `ThemeColor` in
  1.0.0 (the `danger` naming lives on the schema layer); the error banner
  uses `colors.red` + `white()`.
- **gpui_kit::component::Badge exists** but renders an absolutely-positioned
  overlay dot (icon badge), not the TSX inline count pill → hand-rolled
  `count_badge` div instead (note for Tasks 17-19).
- **jiff 1.1.1**: `Timestamp - Timestamp = SignedDuration`
  (`.as_millis() -> i128`); `ZonedDateTime::new(ts, tz).strftime("%d/%m/%Y
  %H:%M")`; `TimeZone::fixed(Offset::constant(h))`;
  `TimeZone::system()` re-reads TZ env per call — tests pass zones
  explicitly (`full_datetime_in`) instead of mutating process env.
- **AccountsStore.path() is the accounts.json file path**, not the dir;
  the store never re-reads the file after `load`, so test fixtures must
  write `accounts.json` **before** `load` (writing via `add()` was avoided —
  it writes to the real login Keychain).

## 4. TDD evidence

- `fmt.rs` was written test-first as a translation of `format.test.ts`
  (the TS suite *is* the spec); first run 32/32 green.
- Shell UI tests were written against the required behavior before the
  wiring was finished. Recorded failing run (5 FAILED):
  - `clicking_a_tab…`/`tab_strip…`/`error_banner…`/`po_mode…`: ENOENT +
    missing elements — fixture wrote `accounts.json` to
    `path().join("accounts.json")` (store path *is* the file), and
    separately after `load` (in-memory store never re-reads) so the shell
    correctly rendered the no-accounts branch;
  - `cmd_r…`: `refresh_requests` stayed 0 — `RefreshRadar` is bound in
    `MenubarWindow::mount`, which tests bypass (test now binds the identical
    keymap, documented inline, mirroring the escape test's pattern).
- Final run: `windows::menubar::tests` **11 passed** (4 tab-strip/clicks,
  error banner, cmd-r + button refresh, PO mode, no-accounts, plus the 4
  pre-existing state-machine tests); `cargo test --workspace` →
  **140 passed, 0 failed** (47 lib incl. 32 fmt; all core suites);
  `cargo clippy --workspace --all-targets -- -D warnings` clean;
  `cargo fmt --all --check` clean.

## 5. Deviations / notes for the controller

- **Footer label**: assignment asked for `"Updated X ago"` via `fmt::age`;
  the TSX shows `Updated at HH:MM` (`formatUpdatedAt`). Assignment wins;
  byte-parity note recorded here. Status dot maps
  `error → red / TrayStatus::Gray → gray / else green` (TSX
  offline/connected/error triad).
- **Refresh button glyph** is the text `↻`, not an SVG — `main.rs` never
  wires an asset source, so gpui icons can't render; Task 23 (icons) should
  swap it.
- **Header subtitle + profileNav (Developer/PO buttons) not ported** — not
  in Task 16's Produces list; Task 21 owns the view-mode switch UI. The
  shell already branches on `config.view_mode` (read per render).
- **Error banner placement**: top of content, between tab strip and body,
  `Role::Status`, red bg + white text, shows `snapshot.error` verbatim;
  naturally dismissed by the next error-free publish. The TSX MenubarApp
  itself only flips the footer dot red for errors — the banner is the
  assignment's requirement (vanilla-app parity).
- **fmt.rs carries `#![allow(dead_code)]`** and tabs.rs two targeted allows
  (`Section::child`, `row_card`): these are Task 16's Produces surface that
  Tasks 17-19 consume; drop the allows when they land.
- **RadarModel::refresh_requests** (`Cell<u64>` + getter) is the testable
  refresh spy: `refresh_now` behavior is unchanged (still a straight
  delegation to `PollingHandle`), the counter only observes dispatches
  (documented on the field).
- Placeholder bodies: `tab_placeholder` renders the stub header + the real
  `Section` scaffold fed with the live count (collapses when 0, per TSX
  MergeRequestsTab rule applied to sections generally); PO placeholder is
  `po-placeholder` with a Task 20 pointer.
