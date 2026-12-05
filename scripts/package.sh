#!/bin/bash
# Builds the release archives dist/Spatire-macos-vX.Y.Z.zip (Sparkle and Homebrew) and .dmg
# (manual download).
#   scripts/package.sh X.Y.Z
# ARCH_MODE (default arm64) and SCRATCH_PATH as in build-app.sh. Intel is untested, so universal
# is opt-in.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="${1:?version required (X.Y.Z)}"
export ARCH_MODE="${ARCH_MODE:-arm64}"
DIST=dist
APP="$DIST/Spatire.app"
ZIP="$DIST/Spatire-macos-v${VERSION}.zip"
DMG="$DIST/Spatire-macos-v${VERSION}.dmg"

rm -rf "$DIST"
mkdir -p "$DIST"
APP_PATH="$APP" scripts/build-app.sh "$VERSION"

# Sparkle unpacks the archive and reads Info.plist, so the zip keeps the .app as its top folder.
ditto -c -k --sequesterRsrc --keepParent "$APP" "$ZIP"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
cp -R "$APP" "$STAGE/"

if command -v create-dmg >/dev/null 2>&1; then
  # create-dmg lays out the window by scripting Finder, which can fail on a headless machine.
  create-dmg \
    --volname Spatire \
    --window-size 600 400 \
    --icon-size 100 \
    --icon Spatire.app 150 200 \
    --app-drop-link 450 200 \
    --format UDZO \
    "$DMG" "$STAGE"
else
  echo "create-dmg is missing; building a plain DMG with hdiutil (brew install create-dmg)" >&2
  ln -s /Applications "$STAGE/Applications"
  hdiutil create -volname Spatire -srcfolder "$STAGE" -ov -format UDZO "$DMG" >/dev/null
fi

ls -lh "$ZIP" "$DMG"
