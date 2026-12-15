# Task 17 Report: Merge Requests tab

**Status: DONE** · Commits `edac80f11f` + `0b26daaabc` (both `feat(app): merge requests tab with sections, badges, dismiss`; two commits because the shared-worktree commit tool split the run — `edac80f` is menubar.rs wiring, `0b26daa` is mrs.rs + state.rs; squash on merge if you want one) · branch `rust`, parent `fb8a939`.

## What landed

- `src/windows/menubar/mrs.rs` (new, ~1290 l. incl. tests): full port of the MR tab.
- `src/windows/menubar.rs`: `mod mrs;` + `render_body` swaps `TabKind::MergeRequests` to the real tab (Pipelines/Releases/Untag keep the placeholder). The shell test that pinned the `tab-body-mrs` placeholder now asserts the real body.
- `src/windows/menubar/tabs.rs`: `Section` gained the TSX `SectionHeader` anatomy (18px colored icon box with white circle glyph, uppercase 11px title, right-aligned count — replaces the placeholder pill); `row_card` is `relative` + `overflow_hidden` + query-registered; `#[allow(dead_code)]` dropped (child/row_card now used).
- `src/state.rs` (`RadarModel`, additive): `dismiss_mr(id, config, cx)`, `restore_mrs(config, cx)`, `assign_me(mr, accounts, cx)`, `add_me_reviewer(mr, accounts, cx)` + three spy counters (`status_recalculations`, `assign_me_requests`, `add_reviewer_requests`) mirroring the T16 `refresh_requests` pattern. `RadarModel` constructor unchanged; commands take the stores as parameters (the shell/test pass the same `Arc`s the engine shares).

## TSX → Rust mapping

| TSX | Rust | Notes |
|---|---|---|
| `MergeRequestsTab` `SECTIONS` (order + `iconBackground`) | `mrs::SECTIONS` | Binding TSX order: To review (reviewer) → **No reviewer (unassigned)** → Assigned (assignee) → Created by me (author) → Commented (commented). ⚠️ Brief text had Assigned before No reviewer — the TSX + `MergeRequestsTab.test.tsx` (order assertions :205-212) say otherwise; TSX is binding, followed it. |
| Flag gating of unassigned/commented sections | none at render | TSX does not gate sections on `showUnassignedMRs`/`showCommentedMRs` — those gate *fetching* (core `polling.rs:439,450` already does). Sections appear iff such MRs exist in the snapshot; flags were set on in the test fixture per the brief. |
| `.filter(items.length > 0)` collapse | section skipped when empty | `tabs::Section::render` also returns `None` when count 0 (kept for other tabs). |
| `dismissedNotice` + `restoreMRsBtn` | `dismissed_notice` (ids `dismissed-notice`, `restore-mrs-btn`) | "N MRs hidden" + "Show all" → `restore_mrs`. |
| Empty state (`mrs-empty`) | `empty_state` | hasAccounts branch kept; "Configure GitLab" button unreachable in the shell (it gates no-accounts before any tab body) — not ported. |
| `getMRNotes`/NotesPanel, MemberDropdown/`getProjectMembers` | **not ported** | Portal popovers out of the brief's scope; notes badge renders read-only; the two action buttons attach *me* directly. |
| `MergeRequestRow` row anatomy | `row()` + `row_header`/`title_row`/`subtitle_row`/`branch_row`/`people_row`/`action_row` | order: age bar → avatar 28px + name/@username → notes badge → time badge → dismiss × (stop_propagation) → draft badge + title → project `!iid` chip → conflicts → approvals → source → target → people stacks (≤3 + "+N", −6px overlap) → actions. Row click → `cx.open_url(web_url)`. |
| `doneKinds` "Done" flash | not ported | Tied to the member-picker flow + 1s-delayed refresh; our refresh repopulates lists and the button disappears (TS end state). Cosmetic-only. |
| `ApprovalBadge` | `approval_badge` | "N / M" or bare N; hidden when no approvers; ≤3 mini avatars + overflow chip. |
| `GITLAB_DISMISS_MR`/`RESTORE` (handlers.ts:239-256) | `dismiss_mr`/`restore_mrs` | idempotent push / clear on `config.dismissed_mrs`, then `polling.recalculate_status()`. **Addition beyond the thin version:** the recomputed status is also applied synchronously to the model's own snapshot (`recalculate_and_apply_status`) — the tray observes the *entity* (main.rs:236), and the engine-side recalc lands asynchronously on the polling thread, so without the mirror the tray/UI lag one engine event behind the click (TS `recalculateStatus` mutates the shared state synchronously). Engine dispatch still sent; `status_recalculations` observes it. |
| `GITLAB_ASSIGN_MR`/`ADD_REVIEWER` (handlers.ts:205-238) | `assign_me`/`add_me_reviewer` | TS data path: renderer sends `[0]` ("me" sentinel) → handler loops all active accounts → `resolveUserIds` resolves 0 via `client.getCurrentUser()` → write → `pollingService.refresh()`. Rust: MR carries `account_id`, so the account loop collapses to one exact lookup (`get_by_id` + `token`); "me" resolved via `GitLabClient::validate_token()` (the core's getCurrentUser equivalent — caches the id); write on the background executor; `refresh_now()` on success. Two deliberate divergences (documented): (1) exact account instead of the trial loop; (2) TS proceeds with an *empty* id list when `getCurrentUser` fails and would wipe the assignee/reviewer set — the port bails out instead. |
| "Assign me" / "+ Reviewer" gates | `show_assign_me = role == Unassigned && assignees.is_empty()`; `show_reviewer_me = reviewers.is_empty()` | Brief gates Assign me on Unassigned-role rows; intersected with the TSX button's own "assignees empty" gate. Add-reviewer keeps the pure TSX gate (empty reviewers, any role). |

## Color mapping (CSS intent → gpui-kit tokens; approximations noted)

No orange/purple base tokens exist in gpui-kit's palette (`red green blue yellow magenta cyan` + light variants), and text tokens collapse to two levels (`foreground`, `muted_foreground`) — TS had 4 text tiers:

| TS token / CSS | gpui-kit token | Approximation |
|---|---|---|
| `--gradient-orange` (To review icon, accent-orange text) | `colors.yellow` | hue shift orange→amber |
| `--gradient-red` | `colors.red` | exact hue |
| `--gradient-blue` | `colors.blue` | exact hue |
| `--gradient-green` | `colors.green` | exact hue |
| `--gradient-purple` (Commented, notes badge, hover accents) | `colors.magenta` | hue shift purple→magenta |
| Draft badge (amber rgba .15/.3) | `yellow.opacity(0.15/0.3)` | orange→yellow |
| Conflicts badge (red .15/.3) | `red.opacity(0.15/0.3)` | — |
| Approvals badge | `green` on `background` bg | TSX colors it green **unconditionally** (ApprovalBadge.module.css has no pending/amber variant) — brief said "amber when pending"; binding CSS wins, noted |
| Age bar fresh/warning/alert/danger/critical | green / yellow / yellow / red / red | gradients → solid; orange alert→yellow; critical keeps `red_light` text in the time badge (`#f87171`) |
| Time badge tints (.15/.2) | token `.opacity()` tints | — |
| Branch tags source blue / target green (.1/.3) | `blue`/`green` tints, mono font = `theme.mono_font_family` | — |
| `text-primary/secondary/tertiary/muted` | `foreground` / `muted_foreground` | 4 tiers → 2 |
| `--bg-card-menubar`, `--glass-border`, radius | `colors.background`, `colors.border`, `theme.radius` | card≈window bg |
| SVG icons (check, ×, chat, section circle, glyphs) | text glyphs "✓ ✕ 💬 ⧉" + white circle div | per shell convention; real icons = Task 23 |
| `text-transform: uppercase` (Draft/Conflicts/section titles/people labels) | literal uppercase strings (titles, people labels); Draft/Conflicts keep "Draft"/"Conflicts" text (aria labels stable) | presentation detail |
| hover styles (dismiss red tint, action purple, notice button) | `.hover(...)` on tokens | — |

## TDD evidence

1. **Red**: wrote the 7 headless UI tests first against a `render_tab` stub ("MR tab lands in Task 17") → run FAILED at runtime: 5 failed / 2 passed (sections missing, anatomy missing, dismiss click no-op, restore no-op, assign counter 0; empty-state + notice passed trivially).
2. **Green**: implemented `mrs.rs` + `state.rs` commands → 7/7 pass.
3. Mid-run fixes discovered by the tests: ids must be registered via `.test_support()` to be findable (rows/section headers initially weren't); the assign spy counter moved to command dispatch (keychain tokens don't exist in tests, and observing the *dispatch* is the contract under test).
4. **Final**: `cargo test --workspace` → **147 passed, 0 failed**; `cargo fmt --all -- --check` clean; `cargo clippy --workspace --all-targets` 0 warnings.

## Concerns / notes for review

- Section order + always-green approvals deliberately follow the TSX over the brief's prose (details above) — flag if the controller intended otherwise.
- `use gpui_kit::base::test_support::Observed` in tabs.rs: `row_card` returns `Observed<Stateful<Div>>` (test-support wraps the element for queries; identical type without the feature).
- Two commits with the same subject (tool split); safe to squash.
- Not ported (out of brief scope): notes panel, member-picker dropdown, "Done" button flash, loading state (snapshot has no `isLoading`).

---

# Fix Report — Task 17 review round (findings 1-4 + minors)

**Commits:** `b293063` feat(core): mr notes endpoint and radar loading flag · `fcf0c3a` feat(app): notes panel, member picker, done flash, loading state · `73c6582` test(core): mr_notes wiremock coverage. (The commit tool's edit-replay split one edit run across the first two — the core commit also carries the first slices of state.rs/mrs.rs/menubar.rs/tabs.rs/Cargo.toml; squash the three on merge.)

## Finding 1 — Notes panel (Critical)
- **Core** (`b293063`): `MrNote {id, body, author, created_at}` model — single snake_case struct (GitLab wire == domain here; no camelCase rename needed, documented on the struct). `GitLabNoteResponse` widened additively (id/author/created_at, serde `default` — the mention check still reads only system/body). **`GitLabClient::mr_notes(p, i)`** — GET `/projects/{p}/merge_requests/{i}/notes?per_page=20&sort=desc&order_by=created_at` (same endpoint+query as `is_user_mentioned`), system notes dropped, author mapped with the TS panel's `'Unknown'`/`''` fallbacks. **Divergence (documented in code):** errors are surfaced (`CoreResult`) instead of the TS IPC handler's catch→`[]`, so the panel's error state is reachable.
- **App** (`fcf0c3a`): the notes badge is now clickable (`toggle_notes`) — toggle open/closed, closes an open member picker (TS parity). Panel renders inline under the owning row (GPUI has no `document.body` to portal to — positioning adaptation, interaction details unchanged). States: loading / empty ("No comments") / error ("Error loading comments") / loaded — header "N comment(s)" + close ✕, top-10 notes, author mini-avatar + name + `fmt::age` time, body with backtick-spans→code chips and newlines→lines. Model caches `NotesPanel` per (project, iid); every reopen refetches (TS parity).
- **Tests:** `notes_badge_shows_error_when_the_fetch_cannot_start` (offline → error state; toggle closes), `notes_badge_renders_comments_with_system_notes_filtered` (wiremock: 2 human + 1 system → header "2 comments", 2 note items, "Unknown" fallback, close via panel button); core: `mr_notes_filters_system_notes_and_falls_back_author_name` (exact query params, filter, fallback) + `mr_notes_surfaces_fetch_errors`.

## Finding 2 — Member picker (Critical)
- Row buttons are now the TS "+ Assign" / "+ Reviewer" (aria labels) and open the **member picker** rendered inline under the action row. All 6 TS states: `Loading members...`, `No members found` (+2s auto-close), `Error loading members` (+2s auto-close), loaded, `Updating...`, `Error` (itemError after a failed write). Search field: auto-focused (FocusHandle created + focused at open), keystrokes edit the model query (backspace/Escape handled; Escape closes the picker instead of hiding the popup), client-side name/username contains-filter, "Me — Assign to myself" first and hidden while searching, "No members match" when the filter empties the list. Members from core `project_members` (`/members/all`, T9 — unchanged). Pick → `select_member(Some(id))`; Me → `select_member(None)` → resolved via `validate_token` (TS `resolveUserIds`' getCurrentUser). Write via the existing `assign_merge_request`/`add_reviewer_to_merge_request` PUTs; success closes the picker + refreshes, failure shows `Error` for 2s. The direct `assign_me`/`add_me_reviewer` commands were **removed** (clean cutover — the picker is the only path now).
- **Runtime note:** the one-off GitLab calls (notes/members/writes) run on a dedicated `LazyLock<tokio::Runtime>` — reqwest needs a tokio reactor and GPUI's executor is not one (the polling engine owns a runtime thread for the same reason); results cross back to the model over `async_channel`.
- **Tests:** `assign_button_opens_picker_shows_error_offline` (gates + fetch-error state), `assign_me_flow_picks_me_flashes_done_and_refreshes`, `add_reviewer_flow_picks_a_member_symmetrically` (minor (a): the AddReviewer arm, picking a real member not Me), `failed_member_write_shows_the_picker_error_state` (members load, PUT 404 → "Error" in the open dropdown, no refresh dispatched), `search_filters_members_and_escape_closes` (auto-focus + typing "bo" hides Me and Alice, Escape closes). Happy paths drive a local wiremock GitLab (per-test keychain token + account id so parallel tests never collide).

## Finding 3 — Done flash + failure feedback (Important)
- `done_actions: HashSet<(mr_id, MemberAction)>` on the model: successful write → button flashes green "✓ Done" (TS `DONE_STYLE`/`DoneContent`), cleared after ~1s (spawned timer), on any new snapshot (TSX `data.mergeRequests` effect — `apply_snapshots` clears), and on dismiss/restore (TS handler parity). Failure → picker `itemError` "Error" state + 2s auto-close — no more dead clicks; no refresh is dispatched on failure (asserted).
- **Test:** the Done flash is asserted in both flow tests, the flash-clears-on-snapshot in `assign_me_flow…` + `done_marker_is_absent_before_any_write`.

## Finding 4 — Row loading state (Important)
- **Core (additive):** `RadarSnapshot.loading: bool` — `true` in `empty()` (the initial/pre-first-poll state), cleared on **every** publish (Data/Failed/NoAccounts — TS `isLoading` flips false once the first loadData settles, success OR failure, never back). `recalculate_status` carries it untouched. Engine publish paths in `polling.rs`; no serde impact (snapshot is not serialized).
- **App:** the tab gates on `snapshot.loading` before everything — "mrs-loading" ("Loading merge requests..." + static ring standing in for the CSS-animated spinner; noted approximation). Fixtures updated (`loading=false` = post-publish state); the shell's canned snapshot too.
- **Tests:** `loading_snapshot_renders_the_loading_state` (loading wins over list AND empty state) + core `snapshot_starts_loading_until_the_first_poll_publishes`.

## Minors
- (a) symmetric AddReviewer UI test — `add_reviewer_flow_picks_a_member_symmetrically`.
- (b) everything else untouched.

## Verification (on HEAD `73c6582`)
- `cargo test --workspace` → **158 passed, 0 failed** (was 147; +11: 2 core mr_notes, 1 core loading, 8 new/rewritten UI tests net).
- `cargo fmt --all -- --check` clean; `cargo clippy --workspace --all-targets` 0 warnings.

## New approximations / notes
- Panel + picker render inline under the owning row instead of TS's `document.body` portal (no DOM portal in GPUI); all interaction states/behaviors are TS-faithful.
- Spinner is a static ring (gpui has no CSS animations); icons stay glyph stand-ins until Task 23.
- Notes body: backtick-spans → code chips, newlines → lines (the TSX's own narrow transform — no full markdown).
- Escape closes an open picker (consumed so the popup's HideMenubar binding does not fire); TS had no dropdown-Esc behavior to mirror.

## P2 fix — picker fetch-error state never auto-closed

- **Defect:** `schedule_member_picker_close`'s guard matched only `Empty | ItemError`, so the 2s close scheduled for the picker's `Error` state ("Error loading members") was dead — an unreachable-account picker stayed open indefinitely, contradicting the code comment and the TS's empty+error 2s auto-close.
- **Fix:** `PickerStatus::Error` added to the guard match (state.rs, one line). Commit `b482e19` fix(app): auto-close the picker's fetch-error state.
- **Covering test:** `assign_button_opens_picker_shows_error_offline` extended — after asserting the error state, it advances the test executor's virtual clock by 2s (`cx.executor().advance_clock`) and asserts the picker is gone from both the model and the rendered frame. (Test-executor timers are virtual: real sleeps never fire them, which is why the first attempt with `wait_until` timed out — replaced with clock advance.)
- **Verification (on HEAD `b482e19`):** `cargo test --workspace` → 158 passed / 0 failed · `cargo fmt --all -- --check` → clean · `cargo clippy --workspace --all-targets` → 0 warnings.
