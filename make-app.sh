#!/bin/sh
# Builds Spatire.app from the release configuration and installs it in ~/Applications
# (a local build: updates are disabled). Honors SCRATCH_PATH and APP_PATH like build-app.sh.
set -e
cd "$(dirname "$0")"

SCRATCH="${SCRATCH_PATH:-.build}"
APP="${APP_PATH:-$SCRATCH/Spatire.app}"
scripts/build-app.sh
codesign --verify --deep --strict "$APP"

DEST="$HOME/Applications/Spatire.app"
mkdir -p "$HOME/Applications"
# Copied next to the destination first, so a failed copy leaves the installed app untouched.
STAGED="$HOME/Applications/.Spatire.app.installing"
rm -rf "$STAGED"
cp -R "$APP" "$STAGED"
pkill -x SpatireApp 2>/dev/null || true
if [ -e "$DEST" ]; then
  OLD="$HOME/Applications/.Spatire.app.old"
  rm -rf "$OLD"
  mv "$DEST" "$OLD"
  mv "$STAGED" "$DEST"
  rm -rf "$OLD"
else
  mv "$STAGED" "$DEST"
fi
echo "installed: $DEST"
