#!/bin/bash
# Checks that the app in a release zip is signed by the same certificate as every earlier release.
#   scripts/check-release-signature.sh dist/Spatire-macos-vX.Y.Z.zip
# macOS keeps the Accessibility permission only while the designated requirement stays the same,
# and that requirement names the certificate by its SHA-1 (Support/release-certificate-sha1.txt).
# A certificate made again under the same name passes codesign but would drop every user's
# permission, so it is refused here. Change the file only when replacing the certificate on purpose.
set -euo pipefail
cd "$(dirname "$0")/.."

ZIP="${1:?zip required}"
EXPECTED="$(tr -d '[:space:]' < Support/release-certificate-sha1.txt | tr '[:upper:]' '[:lower:]')"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
ditto -x -k "$ZIP" "$WORK"
APP="$WORK/Spatire.app"
[[ -d "$APP" ]] || {
  echo "no Spatire.app at the top of $ZIP" >&2
  exit 1
}
codesign --verify --deep --strict "$APP"
REQUIREMENT="$(codesign -d -r- "$APP" 2>&1 | sed -n 's/^designated => //p')"
LEAF="$(printf '%s' "$REQUIREMENT" | sed -n 's/.*certificate leaf = H"\([0-9a-fA-F]*\)".*/\1/p' | tr '[:upper:]' '[:lower:]')"
if [[ "$LEAF" != "$EXPECTED" ]]; then
  echo "the app is signed by certificate ${LEAF:-(none)}, not the release certificate $EXPECTED" >&2
  echo "designated requirement: $REQUIREMENT" >&2
  exit 1
fi
echo "signed by the release certificate $EXPECTED"
