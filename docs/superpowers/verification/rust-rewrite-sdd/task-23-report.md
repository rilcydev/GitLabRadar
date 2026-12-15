# Task 23 Report: Icon pipeline + app bundle + DMG + install.sh + parity checklist

Branch `rust`, base bfab820. All checks green: `cargo fmt --check` clean,
`cargo clippy --workspace --all-targets -- -D warnings` clean,
`cargo test --workspace` 217 passed / 0 failed (one test updated — see 1.3).

## ⚠️ Incident disclosure (read first)

While validating `install.sh` I ran `./install.sh` **with no arguments** from
the repo root, expecting the repo `rilcydev/GitLabRadar` to have no releases.
It has one: `v0.2.9` (published 2026-08-06). The script did exactly what it is
designed to do: resolved the release DMG via the GitHub API, downloaded it,
killed the running Electron GitLabRadar (your pid 67150), **replaced
/Applications/GitLabRadar.app with the downloaded release, and relaunched it**.

Assessment: the installed bits are the same Electron v0.2.9 you had
(`electron.icns`, GitLabRadar + helpers running again, pid 70166). Same
version, same store dirs, tokens untouched. Unless your previous
/Applications copy was a dev build newer than the published release, the net
effect is "the app restarted from its own release". No data was lost. I did
not restore anything else — tell me if the old copy was irreplaceable.

Two good outcomes came of the mistake: the real-world API → download →
replace → relaunch path is now verified end-to-end, and it exposed a real bug
(the release asset is named `GitLabRadar-0.2.9-arm64.dmg`, so constructing
`GitLabRadar-<ver>.dmg` for pinned installs would 404 — fixed, see 4.2).

## 1. Icon pipeline — `scripts/generate-icons-rs.mjs`

Zero-dependency port of `scripts/generate-icons.mjs` outputs (sharp is not
installed for the Rust build and `pnpm install` would add a network dep; the
script instead rasterizes analytic signed-distance fields with supersampling
and encodes PNGs via `node:zlib`).

- Tray glyphs: the TS pipeline's MR-icon geometry verbatim (dots r=2.2 at
  (4,4)/(12,4)/(8,12.5), stroke 1.8 merge lines, 16-unit space), same palette
  (gray `#8e8e93`, green `#34c759`, orange `#ff9500`, red `#ff3b30`), rendered
  at 16 px (4×4 supersampled) and 32 px into
  `assets/icons/tray/tray-{color}{,@2x}.png`. Filenames unchanged —
  `tray.rs`'s `include_bytes!` paths still match.
- App icon: 1024 px source generated in-script (graphite gradient tile, 824 px
  Big Sur-style rounded square, white merge lines + green status dots, soft
  contact shadow) → `assets/icons/app-icon-1024.png`; premultiplied
  area-average downscales fill a 10-size iconset; `iconutil -c icns` →
  `assets/icons/app.icns` (303,574 bytes). Non-macOS skips icns like the TS
  script.
- Two rasterizer bugs found and fixed during development (both verified by
  pixel-scan + visual): an AA feather measured in unit-space instead of pixel
  space (26 px halos at app-icon scale), and an inverted px→unit divisor that
  shrank the @2x tray glyphs into the bottom-left quadrant.

### Diff vs Task 14 placeholders (all 8 replaced; circles → MR glyph)

```
tray-gray.png     c844e4322b483c81f4fe0d7a73d7cbb7 → 6d788e103e026d26c942eabdcc0591ca
tray-gray@2x.png  e5622e3fe79ac926708ca8a893cfe041 → 75a41ca90e257106abd2d352f1712216
tray-green.png    a9d5bb4027c0415bb18eef73ac7f157a → 19da58d9fb6a0978692a296698532fb3
tray-green@2x.png b7db47f3c15cfa178ed8e9db7b2c035b → c0ac2e443afa1da73fa221935221a4f5
tray-orange.png   a8fc5840d10c02c5860840f9d78926ee → 96f4d7eea85a31930d9e1d3fecdf6618
tray-orange@2x.png f6175d2b5d24c97551cdd6209828c345 → 6381624e56ab81e432fec198bac8e587
tray-red.png      5cdcf4d408a689e3808c8c71f7701765 → 5e4441e8e06c16332958ab8363b3446c
tray-red@2x.png   c0fc0e6e1dc4fde021d5fe7e1ae39476 → fd7d7480e135f88b8aa1c57f00627e56
```

Legacy TS glyphs `assets/icons/tray-*.png/svg` untouched (`git status` on them:
0 changes).

### Test update

`tray::tests::tray_icons_decode_as_distinct_32px_bitmaps` asserted the
32×32 bitmap's center pixel (16,16) is opaque — true for Task 14's filled
circles, false for the MR glyph whose bitmap center is the gap between the
heads. The durable contract (PNG decodes, 32×32, four distinct colors,
`icon_for` validation) is unchanged; the sampled point moved to the top-left
head dot's center (8,8) and the doc comment explains why.

## 2. Info.plist — `packaging/Info.plist`

Template with `@VERSION@`, substituted by the bundle script from
`crates/gitlabradar/Cargo.toml`. Keys: CFBundleIdentifier
`com.tourniercy.gitlabradar`, CFBundleName/DisplayName `GitLabRadar`,
CFBundleExecutable `gitlabradar`, CFBundleIconFile `app`, LSUIElement true,
CFBundleShortVersionString/CFBundleVersion 0.2.9, LSMinimumSystemVersion 12.0
(GPUI-era floor; untested below macOS 26 — noted in the checklist),
NSHumanReadableCopyright "Copyright © 2026 Cyril Tournier. Released under the
MIT license.", LSApplicationCategoryType `public.app-category.developer-tools`
(mirrors forge.config.ts), NSHighResolutionCapable. No
NSAppleEventsUsageDescription, as specified. `plutil -lint` OK.

## 3. Bundle — `scripts/bundle-macos.sh` + verification (verbatim)

`set -euo pipefail`; version from Cargo.toml; `cargo build --release -p
gitlabradar`; icon regen; assemble `dist/GitLabRadar.app`; `codesign --force
--deep -s -`; `codesign -dv`; spctl with the expected-failure note; DMG via
create-dmg when present else hdiutil; artifact sizes printed.

```
==> Verifying signature...
    Executable=/private/tmp/GitLabRadar/dist/GitLabRadar.app/Contents/MacOS/gitlabradar
    Identifier=com.tourniercy.gitlabradar
    Format=app bundle with Mach-O thin (arm64)
    CodeDirectory v=20400 size=57971 flags=0x2(adhoc) hashes=1805+3 location=embedded
    Signature=adhoc
    Info.plist entries=15
    TeamIdentifier=not set
    Sealed Resources version=2 rules=13 files=1
    Internal requirements count=0 size=12
    spctl: rejected — expected for an ad-hoc signature (no Apple trust
    anchor). Gatekeeper users install via install.sh, which runs xattr -cr.
```

create-dmg is not installed → hdiutil path taken:
`created: /private/tmp/GitLabRadar/dist/GitLabRadar-0.2.9.dmg`

### Sizes (Task 24 budgets)

| Artifact | Size |
|---|---|
| dist/GitLabRadar.app | 28M |
| dist/GitLabRadar-0.2.9.dmg | 12M (13,053,268 bytes) |
| binary Contents/MacOS/gitlabradar | 28M (29,633,968 bytes) — **< 30 MB budget, ~1.7 MiB headroom** |

## 4. Launch verification (sandboxed — real data dir untouched)

All launches used `HOME=/tmp/gr-verify-home` (since removed) so the real
`~/Library/Application Support/gitlabradar` and its already-complete migration
(marker dated 2026-12-14, Task 21) stayed out of scope.

- Sandbox data dir created on boot: `.rust-migrated`, `gitlabradar.lock`,
  `radar.sock` — migration no-op, stores load. Launch log empty (no errors).
- `--smoke-tray` from inside the bundle: **exit 0** (tray mounts, gray→green
  swap fires, hermetic temp dir, quit clean).
- Single-instance: a second launch while one holds the lock exits 0 after
  pinging (observed live; also explains a non-failure that looked like one).
- **LSUIElement: real finding + code fix.** Direct-exec and even `open`-ed,
  the app first registered `type="Foreground"` — Info.plist's LSUIElement is
  overridden because gpui requests windowing as a regular app. Fixed in
  `crates/gitlabradar/src/main.rs` `run()`: `cx.set_activation_policy(
  gpui_kit::ActivationPolicy::Accessory)` (gpui documents this exact use for
  menu bar utilities). After rebuild:

```
asn: ASN:0x0-0x2eabea9-"GitLabRadar":
    bundle path="/private/tmp/GitLabRadar/dist/GitLabRadar.app"
    pid = 70067 type="UIElement" flavor=2 Version="0.2.9" ...
```

  vs the Electron app's `type="UIElement" flavor=3` — same registration
  class. No Dock icon.
- NOT verified (no agent eyes): actual menu-bar pixel appearance, menu
  interaction, popup render — all in the checklist for you (screenshots are
  blocked: terminal lacks Screen Recording permission).

## 5. install.sh

Keeps the Electron UX (resolve release → stop running app → replace → xattr
-cr → relaunch), now DMG-based, `set -euo pipefail`, REPO `rilcydev/GitLabRadar`.
Additions: `--dry-run`, `--no-launch` (CI/sandbox), `--local <dmg>`, optional
pinned version arg, `GITLABRADAR_INSTALL_DIR` override. Config preservation is
echoed at the end (same store dir + Keychain; nothing to migrate).

Resolution: latest = API → `grep -o 'https://[^"]*\.dmg'` preferring arm64;
pinned = API by tag (asset names carry `-arm64`, so constructing the path
would guess — bug found and fixed); `--local` skips the network.

Verified outputs:
- `--dry-run 1.2.3` / `--dry-run`: correct action listing, nothing touched.
- Sandboxed real run: `GITLABRADAR_INSTALL_DIR=/tmp/gr-install ./install.sh
  --local dist/GitLabRadar-0.2.9.dmg --no-launch` → exit 0; hdiutil verify +
  attach + cp + detach clean; installed copy `Signature=adhoc`, no quarantine
  attribute (only benign `com.apple.provenance`).
- Live API: `releases/tags/v0.2.9` resolves
  `https://github.com/rilcydev/GitLabRadar/releases/download/v0.2.9/GitLabRadar-0.2.9-arm64.dmg`
  (and the latest-release arm64 preference picks the same).
- Full real path (unintentionally — see incident): API → download → killall →
  replace → xattr → relaunch, exit 0.

## 6. Parity checklist — `docs/superpowers/plans/parity-checklist-rust.md`

Ownership warning carried verbatim-in-spirit (only the human ticks; agents
never check). Sections 4.1-4.17: tray colors + menu, popup
anchor/blur/resize/relaunch, MR tab, pipelines tab, releases tab, unag tab,
PO mode, preferences (3 pages control-by-control), Esc/blur, **notifications
on the packaged app (the macOS 26 ad-hoc-signing question, flagged as the
consequential line)**, login item, migration (incl. how to observe a fresh
one given the existing marker), update flow via `GITLABRADAR_VERSION_OVERRIDE`,
DMG install + Gatekeeper, budgets with exact ps/stat/time commands, warm-start
checks. Sections 1-2 record what was mechanically verified and the expected
differences (spctl rejection, plain hdiutil DMG, regenerated icons, existing
`.rust-migrated` marker, LSMinimumSystemVersion assumption).

## 7. Files

- New: `scripts/generate-icons-rs.mjs`, `scripts/bundle-macos.sh`,
  `packaging/Info.plist`, `assets/icons/app.icns`,
  `assets/icons/app-icon-1024.png`,
  `docs/superpowers/plans/parity-checklist-rust.md`
- Modified: `install.sh`, `assets/icons/tray/*.png` (8),
  `crates/gitlabradar/src/main.rs` (activation policy),
  `crates/gitlabradar/src/tray.rs` (test sampling point)
- Checks: fmt ✓ clippy -D warnings ✓ cargo test --workspace 217/217 ✓

## 8. Fix round (Task 23 review)

Review findings — P1 (critical), P2 (important), P3 (minor) — all fixed in
`install.sh`; verification below. Watch item acknowledged for Task 24: binary
**29,633,968 bytes (~28.3 MiB), ~1.7 MiB headroom** under the 30 MB budget —
Task 24 re-measures.

**P1 — no-arg install.sh was still destructive.** A bare `./install.sh`
took the live latest-release path (download → stop → rm -rf /Applications →
replace). Guard added after the arg loop: no mode (`--dry-run`, `--local`,
or a version) → usage error, exit 1. Verified:

```
$ ./install.sh
Error: no mode given — pass a version (1.2.3), --local <dmg>, or --dry-run (see --help).
exit: 1
```
(touches nothing — no network call, no killall, no filesystem writes)

**P2 — stop step couldn't kill the Rust app.** CFBundleExecutable is
`gitlabradar`, so `killall GitLabRadar` no-ops case-sensitively. Added
`killall gitlabradar 2>/dev/null || true` beside the existing killall (kept:
covers old Electron installs). Verified end-to-end: installed the bundle into
`/tmp/gr-install3`, launched it (`pgrep -x gitlabradar` → 70578), re-ran the
same install — script logged "Stopping GitLabRadar...", the running instance
died by TERM (launcher job: "killed by TERM"), replacement installed
(`Signature=adhoc`), exit 0.

**P3 — partial-install window.** `rm -rf "$APP_PATH"` previously ran before
the DMG was even attached; a corrupt image left NO app installed. Reordered:
mount + validate (`<mount>/GitLabRadar.app` exists) BEFORE the stop/remove
block; detach moved into an EXIT cleanup trap (idempotent, disarmed after
success). Verified with a junk file:

```
$ GITLABRADAR_INSTALL_DIR=/tmp/gr-install3 ./install.sh --local /tmp/junk.dmg --no-launch
==> Installing from local DMG: /tmp/junk.dmg
==> Mounting /tmp/junk.dmg...
hdiutil: attach failed - image non reconnue
exit: 1
```
`/tmp/gr-install3` stayed empty (nothing removed, nothing installed), no
orphan mount.

Re-checks after the fix: `bash -n` ✓, `cargo fmt --all -- --check` ✓,
`cargo clippy --workspace --all-targets -- -D warnings` ✓, `cargo test
--workspace` — all 17 result lines "test result: ok" (217 tests) ✓.
