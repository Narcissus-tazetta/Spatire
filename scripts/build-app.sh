#!/bin/bash
# Assembles and signs Spatire.app (does not install it).
#   scripts/build-app.sh          local build: version from Support/Info.plist, updates disabled
#   scripts/build-app.sh X.Y.Z    release build: stamps the version, adds Sparkle's feed and key
# Environment:
#   ARCH_MODE          native (default) | arm64 | universal
#   SCRATCH_PATH       SwiftPM build directory (default .build)
#   APP_PATH           output .app (default $SCRATCH_PATH/Spatire.app)
#   SPARKLE_FEED_URL   feed of release builds (default docs/appcast.xml on main)
#   CODESIGN_IDENTITY  signing identity (default "Spatire Release", ad-hoc when it is missing)
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="${1:-}"
export ARCH_MODE="${ARCH_MODE:-native}"
SCRATCH="${SCRATCH_PATH:-.build}"
APP="${APP_PATH:-$SCRATCH/Spatire.app}"
FEED_URL="${SPARKLE_FEED_URL:-https://raw.githubusercontent.com/Narcissus-tazetta/Spatire/main/docs/appcast.xml}"

case "$ARCH_MODE" in
native) ARCH_FLAGS=() EXPECTED_ARCHS="$(uname -m)" ;;
arm64) ARCH_FLAGS=(--arch arm64) EXPECTED_ARCHS="arm64" ;;
universal) ARCH_FLAGS=(--arch arm64 --arch x86_64) EXPECTED_ARCHS="x86_64 arm64" ;;
*)
  echo "ARCH_MODE must be native, arm64 or universal: $ARCH_MODE" >&2
  exit 1
  ;;
esac

# Accessibility permission is tied to the signature's designated requirement. An ad-hoc
# signature changes with every build, so each update would silently lose the permission; a
# stable certificate keeps it.
RELEASE_IDENTITY="Spatire Release"
if [[ -z "${CODESIGN_IDENTITY:-}" ]]; then
  if security find-identity -p codesigning | grep -q "\"$RELEASE_IDENTITY\""; then
    CODESIGN_IDENTITY="$RELEASE_IDENTITY"
  else
    CODESIGN_IDENTITY="-"
    echo "warning: '$RELEASE_IDENTITY' is not in the keychain; signing ad-hoc (Accessibility must be granted again after every update)" >&2
  fi
fi

# Validate the version before the long build rather than after it.
if [[ -n "$VERSION" ]]; then
  BUILD_NUMBER="$(bash scripts/derive_build_number.sh "$VERSION")"
fi

scripts/build-core.sh

build() {
  swift build -c release --scratch-path "$SCRATCH" ${ARCH_FLAGS[@]+"${ARCH_FLAGS[@]}"} "$@"
}
build --product SpatireApp
BIN="$(build --show-bin-path)"

ACTUAL_ARCHS="$(lipo -archs "$BIN/SpatireApp")"
if [[ "$ACTUAL_ARCHS" != "$EXPECTED_ARCHS" ]]; then
  echo "SpatireApp is built for '$ACTUAL_ARCHS', expected '$EXPECTED_ARCHS'" >&2
  exit 1
fi

SPARKLE_FRAMEWORK="$SCRATCH/artifacts/sparkle/Sparkle/Sparkle.xcframework/macos-arm64_x86_64/Sparkle.framework"
if [[ ! -d "$SPARKLE_FRAMEWORK" ]]; then
  echo "Sparkle.framework not found: $SPARKLE_FRAMEWORK" >&2
  exit 1
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Frameworks" "$APP/Contents/Resources"
cp "$BIN/SpatireApp" "$APP/Contents/MacOS/SpatireApp"
cp -R "$SPARKLE_FRAMEWORK" "$APP/Contents/Frameworks/"
cp Support/Info.plist "$APP/Contents/Info.plist"
# Localizations live in the app bundle itself (Bundle.main), not in a SwiftPM resource bundle,
# whose accessor looks for the build machine's paths.
cp -R Support/Localization/*.lproj "$APP/Contents/Resources/"
printf 'APPL????' > "$APP/Contents/PkgInfo"

# Icon Composer's .icon compiles only through actool: Assets.car holds the Liquid Glass icon,
# AppIcon.icns the flat fallback Finder and the DMG use.
ICON_TMP="$(mktemp -d)"
trap 'rm -rf "$ICON_TMP"' EXIT
xcrun actool Support/AppIcon.icon --compile "$ICON_TMP" --platform macosx --minimum-deployment-target 26.0 \
  --app-icon AppIcon --output-partial-info-plist "$ICON_TMP/partial.plist" > /dev/null
cp "$ICON_TMP/AppIcon.icns" "$ICON_TMP/Assets.car" "$APP/Contents/Resources/"
rm -rf "$ICON_TMP"

# SwiftPM's rpath points next to the executable; Sparkle lives in Frameworks/. Must precede signing.
if ! otool -l "$APP/Contents/MacOS/SpatireApp" | grep -q "@executable_path/../Frameworks"; then
  install_name_tool -add_rpath "@executable_path/../Frameworks" "$APP/Contents/MacOS/SpatireApp"
fi

if [[ -n "$VERSION" ]]; then
  PLIST="$APP/Contents/Info.plist"
  PB=/usr/libexec/PlistBuddy
  "$PB" -c "Set :CFBundleShortVersionString $VERSION" "$PLIST"
  "$PB" -c "Set :CFBundleVersion $BUILD_NUMBER" "$PLIST"
  "$PB" -c "Add :SUFeedURL string $FEED_URL" "$PLIST"
  "$PB" -c "Add :SUPublicEDKey string $(tr -d '[:space:]' < Support/sparkle-public-key.txt)" "$PLIST"
fi

# Sign inside out. Sparkle nests XPC services and Updater.app, so only the framework gets --deep.
codesign --force --deep --sign "$CODESIGN_IDENTITY" "$APP/Contents/Frameworks/Sparkle.framework"
codesign --force --sign "$CODESIGN_IDENTITY" "$APP"
codesign --verify --deep --strict "$APP"

echo "built: $APP (${VERSION:-local build}, $ACTUAL_ARCHS, signed by ${CODESIGN_IDENTITY/#-/ad-hoc})"
codesign -d -r- "$APP" 2>&1 | grep designated || true
