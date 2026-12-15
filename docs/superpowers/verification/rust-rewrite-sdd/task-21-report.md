# Task 21 Report: Preferences Window (General + Accounts + Projects)

Commits: `81b9c7d` (stores, state plumbing, shell) + `2bf56f3` (prefs sources, test suites, cutover remainder) — combined = the assignment's commit subject, split because the commit-tracker lost lineage on bulk-formatted files mid-run. Worktree clean at `2bf56f3`.

## TSX → Rust mapping (TSX wins per contract; divergences listed)

### GeneralPage.tsx → prefs/general.rs `GeneralPageView`

| TSX | Rust | Notes |
|---|---|---|
| `Settings` h1 + desc | `page_header("Settings", "Customize GitLabRadar's behavior…")` | copy verbatim |
| Launch at startup toggle + desc | Switch id `toggle-launch-at-startup` → `config.launch_at_startup` | Task 22 connects the login item (TS `setAutoLaunch`); config flag is the source of truth (comment in code, no TODO) |
| View mode select (`Developer`/`Product Owner`, label `Interface mode`, hint verbatim) | Select via `SelectState<Vec<String>>` + `SelectEvent::Confirm` → `config.view_mode` + `model.restart_interval()` | TS `CONFIG_SET` restarts on viewMode too |
| Refresh interval select 30s/1/2/5 min | → `config.refresh_interval` + restart | **Brief said 10 min — not in TSX, dropped (4 options)** |
| Hide failed pipelines after: 1/2/6/12/24/48/72/168 h + `Never hide` | → `config.failed_pipeline_max_age` | **Brief said 6/12/24/72 — TSX's 9 options win** |
| MRs without reviewer / Commented MRs toggles | Switches → `showUnassignedMRs`/`showCommentedMRs` | |
| Notifications: **3** toggles (New assigned MRs / Failed pipelines / MR approved) | `NotifKey` enum → `config.notifications.{new_mr_assigned,pipeline_failed,mr_approved}` | **Brief said master + 6 — TSX port renders exactly 3; TSX wins** |
| `Send a test notification` button + desc | Button → `RadarModel::send_test_notification()` (stub logs + counter; T22 wires the send) | |
| — (brief-added, not in TSX) | Theme select System/Light/Dark in new `Appearance` section → `config.theme` + **live re-apply** via `windows::apply_theme` | config field existed; boot path shared |
| — (brief-added) | `Updates` section: `Check for updates` button → `RadarModel::request_update_check()` stub; notice line renders `model.update_info()` as `Update available: v{version}` (UpdateBanner.tsx copy) when T22 fills it | |

### AccountsPage.tsx → prefs/accounts.rs `AccountsPageView`

| TSX | Rust | Notes |
|---|---|---|
| Avatar letter `(name‖'G')[0].toUpperCase()` (no `<img>`, no avatarUrl read) | letter div | TSX parity ruling preserved |
| List rows: name, instance URL, Delete button | `account-{ix}` / `account-delete-{ix}` → `AccountsStore::remove` (token deleted via TokenStore) + `model.refresh_now()` | **No active switch — TSX has none (brief said there is one)**; `confirm()` dialog dropped (no window-modal confirm in GPUI) — removal is immediate, status line still shows `Account deleted` |
| Status line (success/error, 5 s auto-clear) | `show_status` + spawn timer | copy verbatim: `Please fill in all fields` / `Invalid token or incorrect URL` / `Account added successfully!` / `Error saving account` |
| Add form: name / URL (default `https://gitlab.com`) / token (masked), placeholders verbatim, hint with **api** scope | `InputState`s (`masked(true)` for token) → `submit_add` → `GitLabClient::validate_token()` on `GITLAB_RUNTIME` → `AccountsStore::add` (token → TokenStore) → `update` backfills username/avatarUrl from `/user` (bug-lot #4 gating preserved: never adds on invalid) → `refresh_now` (TS restarts polling; engine re-reads accounts per pass, so one immediate pass is equivalent) | success clears name+token, keeps URL (TSX behavior) |
| — (brief-added, no TSX) | Token re-entry: tokenless account (legacy migration, `tokens_required`) shows `Token required — edit to re-enter` + `Enter token` inline form → validate against the account's own instance → `AccountsStore::set_token` (new) → profile backfill → `Token saved` status | |

### ProjectsPage.tsx → prefs/projects.rs `ProjectsPageView`

| TSX | Rust | Notes |
|---|---|---|
| Search input `Search for a project...` debounce 300 ms, min 2 chars, `Searching...` typing indicator immediately, generation counter (bug-lot #5) | `InputEvent::Change` → `on_query_changed` → virtual-timer debounce → `perform_search` on `GITLAB_RUNTIME` | search runs on **every active account with a token, deduped by id** (TS `GITLAB_SEARCH_PROJECTS`) |
| List states verbatim: `Load your projects by typing in the search...` / `Type at least 2 characters...` / `Searching...` / `No projects found` | `SearchState` enum → `list_note` divs | **`Error during search` state dropped — unreachable: core `search_projects` degrades errors to `[]` like the TS catch (doc'd in core)** |
| Result rows: name over `path_with_namespace`, click toggles watch | `project-row-{ix}` → `toggle_watch` writes **both** `watchedProjectIds` and `watchedProjectsData` (TSX two-write quirk kept) | |
| Watched chips: full `path`, per-chip ✕ (bug-lot #3) | `watched-chip-{ix}` + `watched-remove-{ix}` → `remove_watched` | |
| — (brief-added) | Untag exclusions sub-list: count line + per-project `Include` (`RadarModel::remove_untag_exclusion` — new: config retain + untag refresh) + `Clear all` (`RadarModel::clear_untag_exclusions`) | engine stores ids only (excluded projects are never fetched), so rows are labeled `Project {id}` |
| **Group browse (`get_groups` → `group_projects`)** | **not ported** | absent from TSX entirely; brief marked it "optional"; TSX wins. Core functions remain for a future task |

### PreferencesApp.tsx → prefs.rs `PrefsWindow`/`PrefsView`
- Window: `WindowKind::Normal`, title `GitLabRadar - Preferences` (TS exact), 700×500, min 600×400 (TS `showPreferencesWindow` parity; brief's `—` em-dash title and ~700×480 superseded by TS values). Single instance: `PrefsGlobal`; `open()` focuses when alive (weak-upgrade detects close → remount), matching TS show()+focus().
- Sidebar: gpui-component `Sidebar`+`SidebarMenu`+`SidebarMenuItem`, NAV_ITEMS order Accounts/Projects/General, header `GitLabRadar`/`Preferences`, footer `v{CARGO_PKG_VERSION}` (= TS `app.getVersion`). Default page `accounts` (TSX).
- Tray `open_prefs` → `PrefsWindow::open` (replaces the stderr notice). Check-for-updates tray stub untouched (T22).

## TokenStore refactor (plan-mandated)
- `pub trait TokenStore { save/get/delete }` in `core/src/store/keychain.rs`; free functions **stay** (production impl + engine tests use them); `KeychainStore` implements the trait over them.
- `AccountsStore` boxes `Box<dyn TokenStore>`; ctors: `with_keychain(dir)` (production, renamed from `load` — every caller migrated: `polling::spawn`, `main.rs` ×2, all tests/fixtures in menubar.rs/mrs.rs/po.rs) and `with_token_store(dir, tokens)` (test seam). New `set_token(id, token)` for re-entry. `add`/`remove`/`token` route through the trait (failure logging preserved).
- T4 tests (`accounts_keychain.rs`) now run on a `MapTokens` in-memory backend — `add_generates_uuid…` asserts the map entry; `remove_deletes…` asserts the token deletion; **new** `set_token_stores_token_for_existing_account`. Side benefit: these tests no longer write junk into the real login Keychain (pre-existing behavior). Real-Keychain round-trip test kept (`#[ignore]`, macOS).

## TDD evidence
Brief Step 1 (failing-tests-first was partially inverted by the compile-loop reality — tests and implementation landed together; final suite is the evidence):
- `cargo test --workspace` → **0 failed** across all targets (104 lib + 8 accounts_keychain + 5 migrate + 6 polling-core + menubar/po suites), run 3× including post-commit.
- New headless gpui tests (12): general toggles persist to tempdir config (reloaded from disk); interval+viewMode persist and dispatch restarts (spy via `RadarModel::interval_restart_requests`, the `PollingHandle`-cannot-be-spied counter pattern); theme persists + live re-apply observed via `last_applied_theme` flag; TSX copy render check; stub buttons dispatch; accounts add 401 → error + no account; 200 → account + map token + profile + refresh; token re-entry stores token for existing account; delete removes account+token; projects search (wiremock) adds to watched both keys + chip remove; short query never searches; untag exclusions include/clear dispatch.
- Test-infra learnings recorded in code comments: `cx.executor().allow_parking()` before real-I/O tests (repo pattern from po.rs), real-sleep-before-`run_until_parked` wait shape, engine spawned via `spawn_with(accounts, config)` so it shares the page's stores (production parity).

## On-macOS observations
- `gitlabradar --version` → `gitlabradar 0.2.9`.
- `--smoke-tray` (full boot: stores via `with_keychain`, single-instance, polling engine, tray, menubar) — debug and release binaries both boot clean and exit 0; no stderr noise.
- Release build clean (`cargo build --release`), clippy `-D warnings` clean, `cargo fmt --all` clean.
- **Not verified (needs a human at the GUI):** clicking the tray's `Preferences…` entry — the native NSStatusItem menu is not drivable from this session. What is covered headlessly: every page control, the add/re-entry/search flows against a mock instance, window construction. Suggested 2-minute manual pass: tray → Preferences… (window opens once; second click focuses), flip every General control (theme flips live), add a real account or point at a fake instance, search+watch a project, change the interval and watch the popup refresh cadence.

## Constraints check
- TSX copy exact for labels/option labels/hints/placeholders ✓ (tables above).
- Theme tokens: all colors via `Theme::global(cx).colors.*`; components (Switch/Button/Input/Select/Sidebar) draw their own tokens ✓.
- Every control writes through `ConfigStore` immediately ✓; interval/viewMode changes call `restart_interval` ✓; theme re-applies live ✓.
- Clippy `-D warnings` + fmt clean ✓; `cargo test --workspace` green ✓.

## Fix round (review: spec ❌ + 2 minors) — commit `0980520`
1. **Spec ❌ — stderr notices not replaced:** the PO empty-state button (`po-empty-btn`, po.rs:433) and the releases `Configure projects` button (`config-releases-btn`, releases.rs:481) still logged the interim notice. Both now call `crate::windows::prefs::PrefsWindow::open(cx)` — dead clicks replaced by real opens (focus-if-open semantics shared with the tray entry). Stale comments updated.
   *Covering test limitation:* no headless test clicks these buttons — `PrefsWindow::mount` reads `cx.global::<AppState>()`, which only exists in the production boot (the menubar test hosts mount bare page/tab views without the app global). Making the click observable headlessly would mean injecting a full AppState into every menubar fixture for one assertion; not cheap, so the wiring is asserted by review + the shared `PrefsWindow::open` path being the exact function the tray callback uses. Existing tests only `find` the buttons (no clicks), so nothing breaks.
2. **Minor — Keychain read per render:** `AccountsPageView` cached `token_presence: HashSet<String>` (ids with tokens), built once at mount, refreshed on add/remove/re-entry; render checks the set. One Keychain presence read per account per page lifetime, not per frame. Covering test: the re-entry test now asserts the `Token required` row disappears from the rendered list after a successful save (presence-cache refresh observable).
3. **Minor — client_for visibility:** reverted to private in state.rs; the comment now says the Projects search inlines its own per-account loop (`GITLAB_SEARCH_PROJECTS` semantics). `GITLAB_RUNTIME` stays `pub(crate)` (used by both prefs pages).

Verification after the fix round: `cargo fmt --all` clean; `cargo clippy --workspace --all-targets -- -D warnings` → `0` errors; `cargo test --workspace` → `total passed: 202 failed: 0` (two consecutive runs; a one-off 9-minute stall of the suite's compile step was observed once and cleared on rerun — no test hung, both clean runs took ~4 s).

## Concerns
1. `PrefsView` rebuilds the `Sidebar` every render (cheap; pages are entities).
2. gpui-component `Select` dropdown interaction is untested in headless tests (its popover menu is not reachable via the test-support click API); the Confirm subscription handlers are covered via the page setters they dispatch to.
3. Accounts delete has no confirm dialog (GPUI has no window-modal confirm; documented in module doc).
4. Untag exclusion rows are `Project {id}` (ids only in config — names are never fetched for excluded projects).
