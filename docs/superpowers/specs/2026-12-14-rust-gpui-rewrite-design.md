# GitLabRadar — Rust/GPUI rewrite design

**Date**: 2026-12-14
**Status**: Approved design, pending implementation plan
**Target**: Full parity with v0.2.9, branch `rust`

---

## 1. Context

GitLabRadar is a macOS menu bar application that tracks GitLab merge
requests, pipelines, and releases. The current implementation is
Electron + React 19 + Vite (~14k lines of TypeScript, v0.2.9). This
design replaces the entire runtime with native Rust:

- **GPUI** (zed-industries/gpui) — GPU-accelerated UI framework,
  macOS-first.
- **GPUI Kit** (longbridge/gpui-kit) — 75+ component library on GPUI
  (virtual lists, native Markdown, forms, headless UI tests).
  Current release `1.0.0` pins `gpui =0.3.0` exactly.
- **tray-host-gpui** (kkkqkx123/gui-tray) — status-item/tray adapter
  carrying GPUI actions; prior art exists (agy-swap, starlink-tray).
  Not published on crates.io: consumed as a git dependency pinned to
  a commit.

Supporting cast: `reqwest` + `serde` for the GitLab REST API,
`security-framework` for real Keychain storage, `mac-notification-sys`
for native notifications, `arc-swap` for state publication.

Motivations: memory footprint (Electron ≈ 400 MB RSS → target
< 100 MB), instant cold start, single static binary, no Node runtime.

## 2. Locked decisions

| Decision | Choice |
|---|---|
| Stack | Native Rust — GPUI + GPUI Kit, no webview |
| Scope | Full feature parity with v0.2.9 |
| Repo | Same repository, dedicated branch `rust` |
| Legacy config | Migrated on first launch (accounts, watched projects, settings); tokens re-entered once |

Rationale for token re-entry: the current app encrypts tokens with
Electron `safeStorage` (Keychain secret owned by Electron itself). The
ciphertext is not portable outside Electron, so tokens are re-imported
into the real macOS Keychain on first account use.

## 3. Architecture

Cargo workspace, two crates — mirrors the current main/renderer split:

```text
crates/
  gitlabradar-core/      framework-free: no GPUI dependency
    src/
      gitlab/            REST client (reqwest + serde)
      models/            MR, Pipeline, Release, Deployment, Project, Account
      polling/           interval engine, per-account fetch, diff → events
      store/             config.json + accounts.json (serde), Keychain tokens
      migrate/           legacy electron-store import (first launch)
      update/            GitHub releases check
      events.rs          RadarEvent definitions, notification dedupe
  gitlabradar/           the application: GPUI UI, tray, notifications
    src/
      main.rs            single-instance guard, GPUI application startup
      tray.rs            status item: icon color, menu, popup anchoring
      state.rs           ArcSwap snapshot bridge core → UI
      notify.rs          mac-notification-sys dispatch, 6 toggles
      windows/menubar/   popup: tabs / PO mode
      windows/prefs/     preferences: General / Accounts / Projects
```

### Threading and state flow

- A dedicated polling thread owns a small tokio runtime. GPUI stays on
  the main thread; no locks cross the boundary.
- Each poll: fetch enabled accounts → merge into a `RadarSnapshot` →
  diff against previous snapshot → publish `Arc<RadarSnapshot>` via
  `arc-swap` → emit `RadarEvent`s on a channel.
- The UI reads the snapshot through the arc-swap handle on its own
  timer (1 s) or on wake; events fan out to notifications and the tray.

```mermaid
flowchart LR
  K[Keychain] <--> S[store]
  S --> P[polling thread + tokio]
  P -- "ArcSwap snapshot" --> UI[GPUI main thread]
  P -- events --> N[notifications]
  P -- events --> T[tray icon color]
  UI -- commands --> S
```

## 4. Data model

Rust structs mirror the TypeScript contracts 1:1 (serde, camelCase
attributes) so legacy files parse unchanged.

```rust
// shared/types/account.ts
struct GitLabAccount { id: Uuid, name: String, instance_url: String,
                       username: String, avatar_url: Option<String>,
                       is_active: bool }

// shared/types/config.ts
struct NotificationConfig { enabled, new_mr_assigned, mr_mentioned,
                            pipeline_started, pipeline_failed,
                            pipeline_success, mr_approved: bool }
struct WatchedProject { id: i64, name: String, path: String }
struct AppConfig {
    refresh_interval_ms: u64,          // default 60_000 (30s..10min)
    launch_at_startup: bool,
    notifications: NotificationConfig,
    watched_project_ids: Vec<i64>,
    watched_projects_data: Vec<WatchedProject>,
    theme: Theme,                      // system | light | dark
    failed_pipeline_max_age_h: u32,    // default 24, 0 = no limit
    show_unassigned_mrs: bool,
    show_commented_mrs: bool,
    dismissed_pipelines: Vec<i64>,
    dismissed_mrs: Vec<i64>,
    dismissed_releases: Vec<i64>,
    view_mode: ViewMode,               // developer | productOwner
    untag_excluded_project_ids: Vec<i64>,
}
```

Defaults are exactly `DEFAULT_CONFIG`. Store files keep the legacy
names (`config.json`, `accounts.json`, `tokens` handled by Keychain).
`TrayStatus = Green | Orange | Red | Gray`;
`RadarSnapshot { merge_requests, pipelines, releases, last_updated,
status, error }` mirrors `PollingData`.

## 5. GitLab client

Base `{instanceUrl}/api/v4`, `PRIVATE-TOKEN` header, per-account
client. Endpoints in use (verified against `src/main/api/`):

| Endpoint | Usage |
|---|---|
| `GET /user` | account validation on add |
| `GET /merge_requests` | scopes: assigned / review-requested / created-by-me; open only |
| `GET /projects/:id/merge_requests/:iid/approvals` | approval counts (badge) |
| `GET /merge_requests/:iid/notes` (opt-in) | commented-MR detection |
| `GET /projects` (membership, search) | watched-project picker |
| `GET /projects/:id/pipelines` + `/pipelines/:id` | pipeline list + detail with jobs/stages |
| `GET /projects/:id/releases` | release feed (PO mode paginates) |
| `GET /projects/:id/deployments` | deployment status per environment |

Exact query parameters and pagination are transcribed task by task
from `src/main/api/gitlab.ts` (758 lines) during planning — the file is
the source of truth, not this table.

## 6. Polling, events, notifications

- One global interval (`refresh_interval_ms`), restart on change.
  Single in-flight refresh guard (`is_refreshing`), same as today.
- **First-poll seeding**: the first successful poll establishes the
  baseline and emits no notifications (prevents the launch storm —
  regression from v0.2.6). Diffing starts on the second poll.
- Events: MR assigned to me, MR mention, MR approved, pipeline
  started / failed / succeeded. Each gated by its
  `NotificationConfig` flag + master switch. Dispatched through
  `mac-notification-sys`; dedupe key `(kind, project, id)`.
- **Tray status** precedence over **visible** items only (dismissed
  excluded): `Red` (any failed pipeline) > `Orange` (any
  running/pending) > `Green` (MRs or pipelines present) > `Gray`
  (no data / no active account). Dismiss/restore updates the icon
  immediately.

## 7. UI

### Popup window (menu bar)

- GPUI `WindowKind::PopUp`, borderless, rounded, anchored under the
  status item (frame read via `objc2` when the adapter does not
  expose it). Re-anchored when opened.
- Resizable; size persisted (`config`), restored on launch.
- Hidden on blur — the window survives, reopening is instant.
- Tabs (developer mode): **Merge Requests / Pipelines / Releases /
  Untag**. Product Owner mode replaces tabs with the single PO view.

| Tab | Content |
|---|---|
| Merge Requests | 4 sections: To review, Assigned, Created by me, No reviewer (opt-in); commented-on MRs (opt-in); rows: author avatar, project path, `!iid`, branches source→target, Draft / Conflicts / approvals badges, assignee+reviewer avatars, age |
| Pipelines | Running/pending with current stage, failed within `failed_pipeline_max_age_h`; row: project, branch, status, source, trigger avatar, jobs grouped by stage |
| Releases | Watched projects, tag, name, date, deployment status per environment |
| Untag | Per watched project (minus `untag_excluded_project_ids`): commits ahead of the latest tag — compare default branch vs last tag (`repository/compare`), top 20 commits with dates, "assign me" actions on unassigned/no-reviewer MRs where applicable |

- PO mode: releases grouped by project, project filter, full
  date/time, native GPUI Kit `Markdown` rendering, expandable
  descriptions, Load more pagination.
- Dismiss (×) per item with "N hidden / Show all" restore; dismissed
  ids live in config.
- Theme follows `theme` setting; `system` tracks macOS appearance.

### Preferences window

Separate `WindowKind::Normal` window, sidebar navigation, GPUI Kit
form controls:

- **General**: view mode, refresh interval, failed-pipeline age limit,
  launch at startup (`auto-launch` crate), theme, notification
  toggles (6 + master), app version.
- **Accounts**: list with enable/disable, add (name, instance URL,
  token → validated via `/user` then stored in Keychain), remove.
- **Projects**: watched-project picker per account (pipelines,
  releases, unassigned MRs), untag exclusions.

## 8. Storage, migration, Keychain

- Files in `~/Library/Application Support/gitlabradar/`, identical
  layout — a Rust binary reading them is the migration tool.
- First launch: if legacy `config.json`/`accounts.json` exist, import
  accounts (token-less), settings, dismissals, window size; mark
  migrated (sentinel key) so re-import never runs twice. Accounts show
  "token required" in preferences; entering a token writes it to the
  real Keychain (`security-framework`, service
  `com.tourniercy.gitlabradar`, account = account id) — strictly
  better than the legacy obfuscated fallback.
- Single instance: file-lock guard; second launch focuses the popup.

## 9. Update check

GitHub Releases API on popup open + every 6 h (same trigger points as
v0.2.8). Comparison by semver on tag; result surfaces as a tray-menu
entry and a notice in preferences. Download/replace stays manual (as
today) — `install.sh` handles upgrades.

## 10. Packaging & distribution

- `cargo build --release`; a bundle script assembles
  `GitLabRadar.app` (Info.plist: `LSUIElement=true`, bundle id
  `com.tourniercy.gitlabradar` preserved so notifications and
  permissions carry over), then `create-dmg` for the DMG.
- Unsigned, as today — install.sh keeps the `xattr -cr` bypass.
- Icons: existing `scripts/generate-icons` pipeline extended to emit
  the four tray PNGs (red/orange/green/gray) at 1x/2x plus the .icns.
- Budgets: binary < 30 MB, RSS < 100 MB idle, cold start < 200 ms.

## 11. Testing & acceptance

- **core** (headless, no GPUI): endpoint mapping against fixture JSON
  captured from the real API; diff engine (no re-notification, seeding
  rule, dismissal filtering); migration parser against a copy of real
  legacy files; config defaults.
- **UI**: GPUI Kit headless integration tests — tabs render from a
  canned snapshot, dismiss/restore flow, PO mode markdown + load more,
  preference toggles persist.
- **Parity**: this repo's
  `docs/superpowers/plans/parity-checklist.md` pattern is reused as
  the human acceptance document — every line requires the packaged app
  running on macOS; only Cyril ticks boxes. The automated suite never
  claims visual parity.

## 12. Risks & mitigations

| Risk | Mitigation |
|---|---|
| `gui-tray` (tray-core/tray-host-gpui) unpublished, young | Git dependency pinned to commit, vendored into review scope; fallback to `tray-icon` 0.20 + objc2 bridge (~200 LOC) if it stalls |
| GPUI API churn | gpui-kit pins its matching GPUI release (1.0.0 → `gpui =0.3.0`); we follow that pin, never gpui main |
| Status-item anchoring | Known pattern (agy-swap, starlink-tray); objc2 frame read as fallback |
| Unsigned app + notifications | Bundle id unchanged; same Gatekeeper path as today |
| Scope volume (~10–15k LOC Rust) | Implementation plan slices deliverable-by-deliverable, core first, UI parity per tab |

## 13. Out of scope

- Windows/Linux builds (GPUI and the tray crate support them; the
  packaging work stays macOS-only, as the current app).
- `gpui-shell` JavaScript extension runtime.
- Code signing / notarization.
- Any feature not present in v0.2.9.
