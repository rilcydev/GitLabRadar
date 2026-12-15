# Rust/GPUI rewrite parity checklist — Electron → Rust acceptance

This is the acceptance document for the whole GitLabRadar rewrite (Tasks 1-24,
branch `rust`): the Electron/React app replaced by a Rust/GPUI app with native
tray, windows and notifications. Like the React migration's
`parity-checklist.md` before it, it exists so you can compare the new app
against your own memory of the old one, one surface at a time, without digging
through two dozen task reports.

## Ownership

**Every box in section 4 requires macOS and a running app — and the packaged
`dist/GitLabRadar.app` unless a box says otherwise.** No agent, including the
ones that wrote this document, can see the menu bar, the popup, or a
notification banner. **Only you can tick a box below.** No agent may check one
on your behalf, now or later. If an agent ever hands you this file with boxes
already checked, do not trust them — verify yourself.

---

## 1. What the build agent could and could not verify

Verified mechanically on the build machine (macOS 26, arm64), recorded here as
data — none of it is a substitute for section 4:

- `scripts/bundle-macos.sh` produces `dist/GitLabRadar.app` (ad-hoc signed,
  `Identifier=com.tourniercy.gitlabradar`, `Signature=adhoc`) and
  `dist/GitLabRadar-0.2.9.dmg` (12 MB / 13,034,867 bytes after the Task 24
  rebuild).
- Binary size (rebuilt in Task 24 after the dead-code sweep): **29,600,896
  bytes (~28.2 MiB)** — inside the 30 MB budget, with ~1.77 MiB headroom.
- Task 24 budget measurements on the packaged app (idle, no polling
  activity): RSS over 5 min peaked at 66.8 MiB and settled at ~61.4 MiB —
  inside the < 100 MB budget, CPU time < 1 s over the window. Cold start
  (binary exec → first status-bar window, 2 ms polling): 854 ms on the
  first-ever launch (signature + cache effects), then 217 ms / 213 ms —
  **misses the < 200 ms target by ~7% at steady state**; recorded as data,
  not silently accepted (analysis in the Task 24 report).
- Launching the bundle registers it with LaunchServices as
  `type="UIElement"` — same registration class as the Electron app. This
  required a code fix: `LSUIElement` in `Info.plist` alone is ignored because
  gpui requests windowing as a regular app, so `run()` pins
  `ActivationPolicy::Accessory` at boot (main.rs, commented).
- `--smoke-tray` from inside the bundle exits 0 (tray mounts, gray → green
  swap fires) — the flag was removed in Task 24 as planned (temporary
  gate); `--smoke` remains as the CI gate.
- `install.sh` end-to-end: dry-run modes, sandboxed install from a local DMG
  (custom `GITLABRADAR_INSTALL_DIR`), and the real API resolution path against
  the published `v0.2.9` release. Pinned/latest resolution both return the
  correct `GitLabRadar-0.2.9-arm64.dmg` asset.
- The four tray PNGs changed from Task 14's plain circles to the TS pipeline's
  MR-glyph geometry (same 16-unit design, same palette); filenames unchanged,
  so `tray.rs`'s `include_bytes!` paths still match.

**Not verified by any agent — and why this document exists:** whether any of
it *looks and behaves* right on your menu bar, and whether macOS 26 will
actually *display* a notification. See 2.2 and box group 4.10.

## 2. Known differences and open questions — read before reporting anything

### 2.1 Expected, not bugs

- **spctl rejects the bundle** ("rejected — ad-hoc signature"). Ad-hoc signing
  has no Apple trust anchor; Gatekeeper assessment cannot pass. This is why
  `install.sh` runs `xattr -cr`. Only a paid Developer ID + notarization would
  change it.
- **The DMG is a plain hdiutil UDZO image** (one app icon on a default
  desktop), not Electron Forge's styled create-dmg layout. `create-dmg` was
  not installed; the script prefers it automatically when you `brew install
  create-dmg`.
- **Icons are regenerated, not byte-identical to the TS ones.** The Rust
  pipeline re-draws the same MR-glyph geometry with its own rasterizer (the
  TS pipeline's `sharp` is not installed for the Rust build). Same shapes,
  same palette, same filenames; anti-aliasing differs by a pixel.
- **The migration marker already sits in your real data dir**
  (`~/Library/Application Support/gitlabradar/.rust-migrated`, dated
  2026-12-14 from Task 21 verification). A fresh first-launch migration will
  not run again unless you delete that marker; box 4.12 explains how to
  observe migration deliberately.
- **`LSMinimumSystemVersion` is 12.0**, chosen to match the GPUI-era macOS
  floor. It has not been tested on anything older than the build machine
  (macOS 26); lower it only if you have evidence the binary runs there.

### 2.2 The open question this checklist must answer: macOS 26 notifications

The TS `notifications.ts` header documented that Electron 42+ delivers macOS
notifications through UNNotification, which **requires a code-signed app**,
and that whether *ad-hoc* signing satisfies it could not be settled without a
Mac. The Rust app uses `mac-notification-sys` (same UNNotification framework)
and ships ad-hoc signed for exactly this reason.

**Box 4.10 (Send test → banner appears on the packaged app) is therefore the
single most consequential line in this document.** If the banner never
appears, the whole notification feature is dead-on-arrival on macOS 26 and
the fix is probably a real signing identity — everything else in the rewrite
can still be accepted, but that box stays unticked and decides Task 24's
ship/no-ship for notifications.

## 3. Before you start

1. Build the artifacts: `./scripts/bundle-macos.sh` (runs the icon pipeline,
   cargo release build, assembly, ad-hoc signing, DMG).
2. Install like a user would: `./install.sh` (or `--local
   dist/GitLabRadar-0.2.9.dmg` to skip the download). It stops a running copy,
   replaces `/Applications/GitLabRadar.app`, clears quarantine, relaunches.
3. Work top to bottom in one sitting if you can; quit and relaunch once
   partway through (warm-start catches state that only breaks on re-open).

## 4. The checklist

### 4.1 Tray: four colors + menu

- [ ] With no accounts / before first load settles, the tray glyph is **gray**.
- [ ] After a successful poll (or with data), the glyph turns **green**.
- [ ] Force a failure condition you know (bad token, offline) and the glyph
      turns **red**; a state that maps to **orange** (degraded) shows orange
      if your data produces one — otherwise note which states you saw.
- [ ] The glyph is crisp on a Retina display (the @2x bitmap feeds the tray —
      no fuzzy upscaling).
- [ ] Any click (left or right) opens the menu — menu-first by design: the
      Electron click-split is unreachable on macOS 26 (Task 14 fix-round
      ruling), and "Open GitLabRadar", the first menu item, opens the popup.
- [ ] Menu items in order: "Open GitLabRadar", separator, "Refresh",
      "Preferences…", separator, ["Update available: vX" only while an update
      is detected], "Check for updates…", separator, "Quit GitLabRadar".
- [ ] "Open GitLabRadar" shows the popup, "Refresh" triggers a poll,
      "Preferences…" opens the preferences window, "Quit GitLabRadar" exits.

### 4.2 Popup window: anchor, blur, resize, relaunch

- [ ] The popup opens anchored near the tray icon (top-right region), not
      screen-center.
- [ ] Clicking outside the popup closes (or hides) it.
- [ ] Esc closes it, with focus on the popup; focus elsewhere (e.g. another
      app frontmost) does not swallow keystrokes system-wide.
- [ ] The window is user-resizable and remembers its size across hide/show
      within a session (content reflows, no clipped panes).
- [ ] Quit and relaunch: the popup reopens hidden and shows correctly on the
      first tray click (no blank first paint).
- [ ] No Dock icon appears while the app runs (UIElement registration).

### 4.3 Merge Requests tab

- [ ] Sections appear only when non-empty, in order: "To review", "No
      reviewer", "Assigned", "Created by me".
- [ ] Each MR row shows: author avatar, author name, age-based colored
      badge/time, draft and conflict badges when applicable, source→target
      branch tags, assignee/reviewer mini-avatar stacks capped at 3 + "+N".
- [ ] Comment-count badge appears on MRs with notes (highlighted differently
      when you are mentioned) and opens a notes panel: up to 10 comments with
      author, time, body; backtick code spans and line breaks render, nothing
      else.
- [ ] "+ Assign" / "+ Reviewer" buttons only on unfilled roles; the member
      picker lists "Me" first; picking someone flashes a green "Done" on the
      button before the list refreshes.
- [ ] Clicking a row's card opens the MR in the browser.
- [ ] Dismiss (X) hides an MR; "N MRs hidden — Show all" appears; "Show all"
      restores everything.
- [ ] Empty states: no accounts → "No Merge Requests" + working
      "Configure GitLab"; accounts but nothing open → "No Merge Requests"
      with the no-open-MRs message.

### 4.4 Pipelines tab

- [ ] Each row: status icon + colored status tag, source tag
      (Push/Web/Schedule/API/Trigger/MR/Pipeline/Parent/External), branch/ref,
      "Triggered by" name + avatar only when the user has one.
- [ ] Jobs grouped under stage headers in first-seen order; each job a chip
      colored by its own status (the wider per-job set), manual jobs carry the
      play triangle; clicking a chip opens that job, clicking the row opens
      the pipeline.
- [ ] Dismiss + "Show all N pipelines hidden" behaves like the MRs tab.
- [ ] Failed pipelines older than the configured max-age are absent entirely.

### 4.5 Releases tab

- [ ] Releases grouped under project headers in received order (not sorted).
- [ ] Each release row: title (name, else tag), tag chip, one row per
      deployment (status text/icon + environment + who + when), or "Not
      deployed".
- [ ] Dismiss + "Show all N releases hidden" works; note the dismiss button
      here is hover-reveal (opposite of MRs/Pipelines) — parity behavior, not
      a bug.

### 4.6 Untag tab

- [ ] Loading state ("Scanning unreleased commits…") is its own spinner.
- [ ] Empty state "All Tagged" only with zero untagged projects AND zero
      exclusions.
- [ ] "N projects excluded (no tags) — Reset exclusions" banner whenever
      exclusions exist; clicking it clears them (updated via the next push).
- [ ] Rows: short project name, last tag, "+N commits ahead", age badge;
      "Show commits"/"Hide commits" only on projects with commits; expanded
      panel lists short SHA, title, author.
- [ ] Clicking a row (not that button) opens the project externally.
- [ ] Expanded rows collapse after any refresh, even with identical data
      (preserved quirk).

### 4.7 Product Owner mode

- [ ] Profile nav (Developer / Product Owner) switches panes; tab bar hides
      in PO mode; choice persists across relaunch.
- [ ] Project filter dropdown ("All projects" + one entry per project,
      alphabetical) narrows the list.
- [ ] Project sections: icon, path, release count; deployment rows show icon,
      environment, time — but no status word (deliberate difference from the
      Releases tab).
- [ ] A release description with a "Show more"/"Show less" toggle renders
      bold/italic/headers/inline code/lists/links. A link with an unusual
      scheme (`vscode://`, `slack://`) renders as plain text (sanctioned
      security change, ported from the React migration).
- [ ] "Load more releases" appends 5, shows "Loading…" in flight, disappears
      when exhausted.

### 4.8 Preferences (three pages, control by control)

**Accounts**
- [ ] Colored initial circles (no image avatars), name, instance URL; empty
      state when none.
- [ ] Add form: name / URL (defaults `https://gitlab.com`) / masked token;
      blank submit blocked with a message; "Validating…" in flight; success or
      error auto-clears after ~5s.
- [ ] After import from a legacy install, accounts that need token re-entry
      prompt for it (tokens never migrated from the Keychain).
- [ ] Delete removes the account immediately — no confirmation prompt (a
      window-modal confirm does not exist in GPUI; removal is immediate by
      design, see the prefs accounts module doc).

**Projects**
- [ ] Watched chips (count in section header), short names only; remove "x"
      works immediately.
- [ ] Search: <2 chars → "Type at least 2 characters…"; 2+ → immediate
      "Searching…", then results / "No projects found" / error; results show
      name AND full namespace/path; clicking toggles watched with a
      checkmark.

**General**
- [ ] "Launch at startup" toggle persists (and actually registers the login
      item — see 4.11).
- [ ] Interface mode select mirrors the menubar's Developer/PO toggle.
- [ ] Update interval select (30s/1m/2m/5m) persists.
- [ ] "Hide failed pipelines after" (1h-168h + "Never hide") persists.
- [ ] "MRs without reviewer" toggle persists.
- [ ] Theme control switches light/dark and the UI follows (also see 4.14).
- [ ] Update notice line shows "Up to date" or "Update available: vX"
      (see 4.13 to force the latter).

### 4.9 Esc / blur behaviors (popup-wide)

- [ ] Esc hides the popup from any pane (MRs, notes panel open, member picker
      open, PO mode).
- [ ] With a dropdown or notes panel open, clicking elsewhere closes that
      panel; a second click outside closes the popup.
- [ ] Cmd+R refreshes the popup data.

### 4.10 Notifications — the macOS 26 question (packaged app ONLY)

- [ ] Preferences → General → "Test notifications" (Send test) → **a banner
      actually appears** from GitLabRadar. If nothing appears, check Console
      for UNNotification/signature complaints and record them — this is the
      answer to the open question in 2.2.
- [ ] A real trigger (assigned MR / failed pipeline, with fresh token) also
      produces a banner exactly once per MR/pipeline (dedup cache).
- [ ] Clicking a banner focuses or opens the relevant surface (no crash, no
      dead click).
- [ ] Dev-binary runs do NOT count for this group: notifications depend on
      code signing, so only the ad-hoc-signed packaged app is a valid test.

### 4.11 Login item

- [ ] Toggling "Launch at startup" on and rebooting (or checking System
      Settings → General → Login Items) shows GitLabRadar registered.
- [ ] Toggling off removes it.

### 4.12 Migration from the legacy install

- [ ] The Rust app uses the same store dir
      (`~/Library/Application Support/gitlabradar`); after an upgrade your
      accounts/config survive (they are adopted in place; tokens stay in your
      Keychain and are never copied).
- [ ] To watch a migration happen: quit the Rust app, delete
      `.rust-migrated` from the store dir, relaunch — the legacy
      `config.json`/`accounts.json` are re-adopted idempotently; malformed
      files degrade to defaults without blocking startup.

### 4.13 Update flow (fake-version)

- [ ] `GITLABRADAR_VERSION_OVERRIDE=0.0.1 open -a GitLabRadar` (or launch the
      bundled binary with that env) makes the real latest release read as an
      update: the tray menu gains "Update available: vX", the preferences
      notice shows "Update available: vX", "Check for updates…" works, and a
      failed fetch silently collapses to "Up to date".

### 4.14 Theme switching

- [ ] Switching theme in preferences repaints both windows immediately.
- [ ] The choice survives quit + relaunch.

### 4.15 DMG install + Gatekeeper

- [ ] Fresh download path: download the release DMG in a browser, run
      `./install.sh` — it resolves the arm64 DMG from the latest release,
      replaces the app, relaunches, and no Gatekeeper dialog blocks it
      (quarantine cleared).
- [ ] Opening the installed app directly after a browser download (without
      install.sh) may hit Gatekeeper — expected for ad-hoc; right-click →
      Open is the manual bypass. Record which you saw.

### 4.16 Budgets (measure like the old checklist: `ps` + `time`)

- [ ] Binary < 30 MB: `stat -f %z /Applications/GitLabRadar.app/Contents/MacOS/gitlabradar`
      (build machine measured 29,633,968 — confirm it did not grow).
- [ ] RSS < 100 MB: with the popup open and data loaded,
      `ps -o rss= -p $(pgrep -x gitlabradar)` (kilobytes).
- [ ] Cold start < 200 ms to first tray paint: `time` a launch you can observe
      (e.g. quit, then `open -a GitLabRadar` and watch the tray appear; the
      stopwatch includes app + WindowServer check-in, so allow yourself an
      honest margin and note the number you measured).

### 4.17 Warm-start checks

- [ ] Quit and relaunch once partway through the list; repeat a few items
      (tray color, tab state persistence, theme, prefs values) to catch
      anything that only breaks on a warm start.

## 5. Sign-off

Once every box is checked (or reported as a real divergence), the rewrite is
accepted. Leave the boxes ticked as the record — do not delete this file.
