#!/bin/bash
# Signs the release zip with EdDSA and updates docs/appcast.xml (Sparkle's generate_appcast).
#   scripts/update-appcast.sh X.Y.Z
# The private key comes from SPARKLE_PRIVATE_ED_KEY (CI) or else the keychain account "spatire".
# release-notes/vX.Y.Z.md is embedded in the update dialog.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="${1:?version required (X.Y.Z)}"
SCRATCH="${SCRATCH_PATH:-.build}"
TOOL="$SCRATCH/artifacts/sparkle/Sparkle/bin/generate_appcast"
ZIP="dist/Spatire-macos-v${VERSION}.zip"
NOTES="release-notes/v${VERSION}.md"
APPCAST="${APPCAST_PATH:-docs/appcast.xml}"
REPO_URL="https://github.com/Narcissus-tazetta/Spatire"
# Lets a local check serve the archive from somewhere other than GitHub.
DOWNLOAD_URL_PREFIX="${DOWNLOAD_URL_PREFIX:-$REPO_URL/releases/download/v${VERSION}/}"

for f in "$TOOL" "$ZIP" "$NOTES"; do
  [[ -e "$f" ]] || {
    echo "not found: $f" >&2
    exit 1
  }
done

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
cp "$ZIP" "$STAGE/"
# generate_appcast uses a file with the archive's name and another extension as its release notes.
cp "$NOTES" "$STAGE/Spatire-macos-v${VERSION}.md"
# An existing appcast is extended rather than replaced.
[[ -f "$APPCAST" ]] && cp "$APPCAST" "$STAGE/appcast.xml"

ARGS=(
  --download-url-prefix "$DOWNLOAD_URL_PREFIX"
  --embed-release-notes
  --link "$REPO_URL"
  -o "$STAGE/appcast.xml"
)
SIGN="$(dirname "$TOOL")/sign_update"
if [[ -n "${SPARKLE_PRIVATE_ED_KEY:-}" ]]; then
  KEY_ARGS=(--ed-key-file -)
else
  KEY_ARGS=(--account spatire)
fi
printf '%s' "${SPARKLE_PRIVATE_ED_KEY:-}" | "$TOOL" "${KEY_ARGS[@]}" "${ARGS[@]}" "$STAGE"

# generate_appcast only warns when the key does not match the app's SUPublicEDKey and then
# writes the item unsigned, which every installed copy would refuse.
ARCHIVE="Spatire-macos-v${VERSION}.zip"
SIGNATURE="$(xmllint --xpath "string(//item/enclosure[contains(@url, '/$ARCHIVE')]/@*[local-name()='edSignature'])" "$STAGE/appcast.xml")"
if [[ -z "$SIGNATURE" ]]; then
  echo "the appcast item for $ARCHIVE has no EdDSA signature (wrong signing key?)" >&2
  exit 1
fi
printf '%s' "${SPARKLE_PRIVATE_ED_KEY:-}" | "$SIGN" "${KEY_ARGS[@]}" --verify "$ZIP" "$SIGNATURE" || {
  echo "the EdDSA signature in the appcast does not verify against $ZIP" >&2
  exit 1
}

mkdir -p "$(dirname "$APPCAST")"
cp "$STAGE/appcast.xml" "$APPCAST"
echo "updated: $APPCAST"
