#!/bin/bash
# Assemble, sign and ship the macOS artifacts for the Rust/GPUI app:
#
#   dist/GitLabRadar.app            — release build, ad-hoc signed
#   dist/GitLabRadar-<ver>.dmg      — UDZO image (create-dmg if installed,
#                                     hdiutil otherwise)
#
# The ad-hoc signature (`codesign --force --deep -s -`) is REQUIRED, not
# cosmetic: modern macOS routes UNUserNotificationCenter deliveries through a
# code-signing check, and an unsigned app's notifications silently fail (the
# Electron build carried the same signature for the same reason — see
# src/main/services/notifications.ts in the TS tree).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

VERSION="$(grep -m1 '^version' crates/gitlabradar/Cargo.toml | sed 's/version = "\(.*\)"/\1/')"
if [ -z "$VERSION" ]; then
  echo "Error: could not read the version from crates/gitlabradar/Cargo.toml" >&2
  exit 1
fi

APP="dist/GitLabRadar.app"
DMG="dist/GitLabRadar-${VERSION}.dmg"

echo "==> Building gitlabradar ${VERSION} (release)..."
cargo build --release -p gitlabradar

echo "==> Assembling ${APP}..."
# System icon services must be able to traverse the bundle and read its icon.
umask 022
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/gitlabradar "$APP/Contents/MacOS/gitlabradar"
chmod 755 "$APP/Contents/MacOS/gitlabradar"
sed "s/@VERSION@/${VERSION}/g" packaging/Info.plist > "$APP/Contents/Info.plist"
cp assets/icons/icon.icns "$APP/Contents/Resources/app.icns"

echo "==> Ad-hoc code signing..."
codesign --force --deep -s - "$APP"

echo "==> Verifying signature..."
codesign -dv "$APP" 2>&1 | sed 's/^/    /'
# Gatekeeper assessment is EXPECTED to fail on an ad-hoc signature: there is
# no Apple trust anchor behind it. That is fine for direct downloads / the
# install.sh `xattr -cr` path; only notarized builds could pass spctl.
if spctl --assess --type execute "$APP" >/dev/null 2>&1; then
  echo "    spctl: accepted (unexpected for ad-hoc — investigate)"
else
  echo "    spctl: rejected — expected for an ad-hoc signature (no Apple trust"
  echo "    anchor). Gatekeeper users install via install.sh, which runs xattr -cr."
fi

echo "==> Building DMG..."
rm -f "$DMG"
if command -v create-dmg >/dev/null 2>&1 && create-dmg \
  --volname "GitLabRadar" \
  --volicon assets/icons/icon.icns \
  --window-pos 200 120 --window-size 660 400 \
  --icon-size 128 --icon "GitLabRadar.app" 160 200 \
  --app-drop-link 480 200 \
  "$DMG" "$APP"; then
  echo "    Created with create-dmg"
else
  echo "    Using hdiutil with Finder's default layout"
  work=$(mktemp -d)
  cleanup() {
    if [ -d "$work/volume" ]; then
      rmdir "$work/volume"
    fi
    rm -f "$work/writable.dmg"
    rmdir "$work"
  }
  trap cleanup EXIT
  # The custom icon flag must be set on the mounted volume, not the source folder.
  hdiutil create -volname GitLabRadar -srcfolder "$APP" -fs HFS+ -format UDRW "$work/writable.dmg"
  (
    hdiutil attach -nobrowse -mountpoint "$work/volume" "$work/writable.dmg"
    trap 'hdiutil detach "$work/volume"' EXIT
    cp assets/icons/icon.icns "$work/volume/.VolumeIcon.icns"
    ln -s /Applications "$work/volume/Applications"
    SetFile -a C "$work/volume"
  )
  hdiutil convert "$work/writable.dmg" -ov -format UDZO -o "$DMG"
fi

echo ""
echo "==> Artifacts:"
printf '    %-34s %s\n' "$APP" "$(du -sh "$APP" | cut -f1)"
printf '    %-34s %s (%s bytes)\n' "$DMG" "$(du -h "$DMG" | cut -f1)" "$(stat -f %z "$DMG")"
printf '    %-34s %s (%s bytes)\n' "binary: Contents/MacOS/gitlabradar" \
  "$(du -h "$APP/Contents/MacOS/gitlabradar" | cut -f1)" "$(stat -f %z "$APP/Contents/MacOS/gitlabradar")"
