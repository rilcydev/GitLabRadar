#!/bin/bash
# Install or upgrade GitLabRadar (Rust/GPUI build) from a release DMG.
#
# Same UX as the Electron installer: resolve the latest release, stop a
# running copy, replace /Applications/GitLabRadar.app, clear the quarantine
# xattr, relaunch. Extras for CI and offline installs:
#
#   --dry-run        print every action instead of executing it
#   --no-launch      skip the final `open` (sandboxed installs)
#   --local <dmg>    install from a DMG on disk instead of downloading
#   1.2.3            install that version instead of the latest release
#
# Upgrades preserve everything: config and accounts live in
# ~/Library/Application Support/gitlabradar and tokens in the Keychain —
# replacing the bundle never touches them, so there is nothing to migrate.
set -euo pipefail

APP_NAME='GitLabRadar'
REPO='rilcydev/GitLabRadar'
INSTALL_DIR="${GITLABRADAR_INSTALL_DIR:-/Applications}"
APP_PATH="${INSTALL_DIR}/${APP_NAME}.app"
TMP_DMG="/tmp/${APP_NAME}.dmg"

DRY_RUN=0
NO_LAUNCH=0
LOCAL_DMG=''
PINNED_VERSION=''

while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) DRY_RUN=1 ;;
    --no-launch) NO_LAUNCH=1 ;;
    --local)
      [ -n "${2:-}" ] || { echo "Error: --local needs a DMG path" >&2; exit 1; }
      LOCAL_DMG="$2"; shift ;;
    -h|--help)
      grep '^#' "$0" | sed 's/^# \{0,1\}//; 1d'; exit 0 ;;
    *)
      PINNED_VERSION="$1" ;;
  esac
  shift
done

# Refuse the live path by accident: an unattended `./install.sh` must never
# stop, remove and replace an installed app on a maybe-typoed command.
if [ -z "$LOCAL_DMG" ] && [ "$DRY_RUN" -eq 0 ] && [ -z "$PINNED_VERSION" ]; then
  echo "Error: no mode given — pass a version (1.2.3), --local <dmg>, or --dry-run (see --help)." >&2
  exit 1
fi

if [ -n "$LOCAL_DMG" ]; then
  [ -f "$LOCAL_DMG" ] || { echo "Error: no such file: $LOCAL_DMG" >&2; exit 1; }
  SRC_DMG="$LOCAL_DMG"
  echo "==> Installing from local DMG: ${SRC_DMG}"
elif [ "$DRY_RUN" -eq 1 ]; then
  SRC_DMG="$TMP_DMG"
  SOURCE_DESC="the latest ${APP_NAME} release"
  if [ -n "$PINNED_VERSION" ]; then
    SOURCE_DESC="${APP_NAME} v${PINNED_VERSION}"
  fi
  echo "==> [dry-run] Would fetch ${SOURCE_DESC}..."
elif [ -n "$PINNED_VERSION" ]; then
  SRC_DMG="$TMP_DMG"
  echo "==> Fetching ${APP_NAME} v${PINNED_VERSION}..."
  # Resolve the real asset URL from the tag — asset names carry arch suffixes,
  # so constructing the path would guess.
  DOWNLOAD_URL=$(curl -sL "https://api.github.com/repos/${REPO}/releases/tags/v${PINNED_VERSION}" | grep -o 'https://[^"]*\.dmg' | head -1)
  [ -n "$DOWNLOAD_URL" ] || { echo "Error: no DMG asset found on release v${PINNED_VERSION} of ${REPO}." >&2; exit 1; }
  curl -#fL -o "$SRC_DMG" "$DOWNLOAD_URL"
else
  echo "==> Fetching latest release..."
  # Prefer the arm64 asset (mirrors the Electron installer's darwin-arm64
  # filter); fall back to the first DMG for repos that publish unqualified names.
  DOWNLOAD_URL=$(curl -sL "https://api.github.com/repos/${REPO}/releases/latest" | grep -o 'https://[^"]*\.dmg' | grep 'arm64' | head -1)
  [ -n "$DOWNLOAD_URL" ] || DOWNLOAD_URL=$(curl -sL "https://api.github.com/repos/${REPO}/releases/latest" | grep -o 'https://[^"]*\.dmg' | head -1)
  if [ -z "$DOWNLOAD_URL" ]; then
    echo "Error: could not find a DMG in the latest release of ${REPO}."
    exit 1
  fi
  SRC_DMG="$TMP_DMG"
  curl -#fL -o "$SRC_DMG" "$DOWNLOAD_URL"
fi

if [ "$DRY_RUN" -eq 1 ]; then
  echo "==> [dry-run] Would install to ${APP_PATH}:"
  echo "    [ -d '${APP_PATH}' ] && killall '${APP_NAME}' && rm -rf '${APP_PATH}'"
  echo "    hdiutil attach -nobrowse -readonly '${SRC_DMG}'"
  echo "    (umask 022; cp -R '<mount>/${APP_NAME}.app' '${INSTALL_DIR}/') && hdiutil detach <mount>"
  echo "    xattr -cr '${APP_PATH}'"
  [ "$NO_LAUNCH" -eq 0 ] && echo "    open '${APP_PATH}'"
  echo ""
  echo "${APP_NAME} dry-run complete — nothing was touched."
  exit 0
fi

mkdir -p "$INSTALL_DIR"

# Mount and validate the DMG BEFORE stopping or removing anything: a corrupt
# download must never leave the machine with no app installed. The cleanup
# trap detaches even on a mid-script failure.
echo "==> Mounting ${SRC_DMG}..."
MOUNT_DIR=$(mktemp -d)
cleanup() {
  hdiutil detach "$MOUNT_DIR" >/dev/null 2>&1 || true
  rmdir "$MOUNT_DIR" 2>/dev/null || true
}
trap cleanup EXIT
hdiutil attach -nobrowse -readonly -mountpoint "$MOUNT_DIR" "$SRC_DMG"
if [ ! -d "${MOUNT_DIR}/${APP_NAME}.app" ]; then
  echo "Error: ${SRC_DMG} does not contain ${APP_NAME}.app — nothing was changed." >&2
  exit 1
fi

if [ -d "$APP_PATH" ]; then
  echo "==> Stopping ${APP_NAME}..."
  # Both executables across history: the Electron app's process was
  # "GitLabRadar"; the Rust bundle's CFBundleExecutable makes it lowercase.
  killall "$APP_NAME" 2>/dev/null || true
  killall gitlabradar 2>/dev/null || true
  sleep 1
  echo "==> Removing previous version..."
  rm -rf "$APP_PATH"
fi

echo "==> Installing to ${INSTALL_DIR}..."
# Keep the signed app readable by system services even with a private umask.
(umask 022; cp -R "${MOUNT_DIR}/${APP_NAME}.app" "$INSTALL_DIR/")
cleanup
trap - EXIT
[ -n "$LOCAL_DMG" ] || rm -f "$SRC_DMG"

# Ad-hoc-signed build: clear the quarantine bit so Gatekeeper lets it run.
xattr -cr "$APP_PATH"

if [ "$NO_LAUNCH" -eq 0 ]; then
  echo "==> Launching ${APP_NAME}..."
  open "$APP_PATH"
else
  echo "==> Leaving ${APP_NAME} unlaunched (--no-launch)."
fi

echo ""
echo "Your settings survive upgrades untouched: config and accounts live in"
echo "  ~/Library/Application Support/gitlabradar"
echo "and tokens in the macOS Keychain. Replacing the bundle never touches"
echo "them — the app imports the legacy Electron files in place on first"
echo "launch, so there is nothing to migrate by hand."
echo ""
echo "${APP_NAME} is ready!"
