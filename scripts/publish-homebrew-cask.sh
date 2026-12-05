#!/bin/bash
# Writes the Homebrew cask from the release zip and pushes Casks/spatire.rb to
# Narcissus-tazetta/homebrew-tap.
#   scripts/publish-homebrew-cask.sh X.Y.Z
# Needs HOMEBREW_TAP_TOKEN (write access to the tap). The tap is shared with other apps, so its
# README is left alone.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="${1:?version required (X.Y.Z)}"
ZIP="dist/Spatire-macos-v${VERSION}.zip"
TAP_REPO="Narcissus-tazetta/homebrew-tap"
: "${HOMEBREW_TAP_TOKEN:?HOMEBREW_TAP_TOKEN is required}"
[[ -f "$ZIP" ]] || {
  echo "zip not found: $ZIP" >&2
  exit 1
}

SHA256="$(shasum -a 256 "$ZIP" | awk '{print $1}')"
# Only arm64 is distributed by default; keep it off Intel Macs.
ARCH_LINE='  depends_on arch: :arm64'
if [[ "${ARCH_MODE:-arm64}" == "universal" ]]; then ARCH_LINE=''; fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
git clone --depth 1 "https://x-access-token:${HOMEBREW_TAP_TOKEN}@github.com/${TAP_REPO}.git" "$WORK/tap"
mkdir -p "$WORK/tap/Casks"

cat > "$WORK/tap/Casks/spatire.rb" <<RUBY
cask "spatire" do
  version "${VERSION}"
  sha256 "${SHA256}"

  url "https://github.com/Narcissus-tazetta/Spatire/releases/download/v#{version}/Spatire-macos-v#{version}.zip"
  name "Spatire"
  desc "Save your desktops and windows, and restore them exactly"
  homepage "https://github.com/Narcissus-tazetta/Spatire"

  depends_on macos: ">= :tahoe"
${ARCH_LINE}

  app "Spatire.app"

  zap trash: [
    "~/Library/Application Support/Spatire",
    "~/Library/Preferences/io.github.narcissus-tazetta.spatire.plist",
  ]

  caveats <<~EOS
    Spatire is not notarized. If macOS blocks the first launch, open
    System Settings → Privacy & Security and choose "Open Anyway".
    Spatire needs Accessibility access to move windows.
  EOS
end
RUBY

cd "$WORK/tap"
git config user.name github-actions
git config user.email github-actions@github.com
git add Casks/spatire.rb
if git diff --cached --quiet; then
  echo "tap is up to date"
else
  git commit -m "chore(cask): spatire ${VERSION}"
  git push origin HEAD
fi
