### Task 23: Icon pipeline + app bundle + DMG + install.sh

**Files:**
- Create: `scripts/bundle-macos.sh`, `scripts/generate-icons-rs.mjs` (port of `scripts/generate-icons.mjs` output needs: tray 4 colors × 1x/2x + `app.icns`), `Info.plist` template, `docs/superpowers/plans/parity-checklist-rust.md`
- Modify: `install.sh`, `assets/icons/` (replace Task 14 placeholders with pipeline output)

**Reference:** `scripts/generate-icons.mjs`, `forge.config.ts` (packagerConfig icons, dmg settings), `install.sh` (detect/stop/replace/relaunch + `xattr -cr`), `docs/superpowers/plans/parity-checklist.md` (acceptance-doc pattern — adapt sections to the Rust app: tray colors, each tab, PO mode, prefs pages, notifications, migration, update).

**Interfaces:**
- Produces: `scripts/bundle-macos.sh` — `cargo build --release`, assemble `GitLabRadar.app` (`Contents/MacOS/gitlabradar`, `Info.plist` with `CFBundleIdentifier=com.tourniercy.gitlabradar`, `LSUIElement`, `CFBundleIconFile=app.icns`, `NSAppleEventsUsageDescription` not needed), code-sign ad-hoc (`codesign --force --deep -s -`) since macOS notification delivery expects signing (the TS file `notifications.ts:1-24` documents the Electron 43 UNNotification signing requirement — same applies here; the parity checklist includes a notification-delivery check), `create-dmg` (or `hdiutil` fallback) → `dist/GitLabRadar-<ver>.dmg`. `install.sh` updated: same UX, new artifact name/URL, `xattr -cr` retained. Parity checklist written with unticked boxes; agents never tick them (carry over the ownership warning from the old checklist verbatim in spirit).

- [ ] **Step 1: Port icon generation** (node script reading the same source SVG/emoji as `generate-icons.mjs`; diff the four tray PNGs against Task 14 placeholders — replace).
- [ ] **Step 2: Bundle script**; verify `.app` launches from `dist/`, tray appears, no Dock icon.
- [ ] **Step 3: DMG + install.sh dry-run** (`install.sh` against a local file URL). Record outputs.
- [ ] **Step 4: Write parity checklist** (every line needs macOS + packaged app; ownership note).
- [ ] **Step 5: Commit** — `feat(build): macOS bundle, DMG, install.sh, icon pipeline, parity checklist`

---

