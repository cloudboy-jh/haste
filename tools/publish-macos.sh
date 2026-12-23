#!/bin/sh
# Add the notarized Mac app to the draft release, then publish it.
# Run after the Release workflow finishes and target/Haste.app has been tested.
# Usage: tools/publish-macos.sh v0.2.1
set -eu

TAG=${1:?usage: tools/publish-macos.sh vX.Y.Z}
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
APP="$ROOT/target/Haste.app"
cd "$ROOT"

fail() {
  echo "error: $1" >&2
  exit 1
}

[ "v$(plutil -extract CFBundleShortVersionString raw -o - "$APP/Contents/Info.plist")" = "$TAG" ] ||
  fail "target/Haste.app is not $TAG"
xcrun stapler validate "$APP" || fail "target/Haste.app is not notarized"
[ "$(gh release view "$TAG" --json isDraft --jq .isDraft)" = true ] || fail "$TAG is not a draft"

DIR=$(mktemp -d)
trap 'rm -rf "$DIR"' EXIT
gh release download "$TAG" --dir "$DIR" --pattern "haste-$TAG-windows-x86_64.zip" \
  --pattern "haste-$TAG-tabs-extension.zip"
ditto -c -k --sequesterRsrc --keepParent "$APP" "$DIR/haste-$TAG-macos-arm64.zip"

# Check the bytes users will download, marked as coming from the internet.
mkdir "$DIR/check"
ditto -x -k "$DIR/haste-$TAG-macos-arm64.zip" "$DIR/check"
xattr -w com.apple.quarantine "0083;$(printf %x "$(date +%s)");Haste;" "$DIR/check/Haste.app"
spctl --assess --type execute --verbose "$DIR/check/Haste.app"

cd "$DIR"
for asset in windows-x86_64 tabs-extension; do
  [ -f "haste-$TAG-$asset.zip" ] || fail "the draft is missing $asset"
done
shasum -a 256 haste-"$TAG"-*.zip > SHA256SUMS.txt
cat SHA256SUMS.txt
gh release upload "$TAG" "haste-$TAG-macos-arm64.zip" SHA256SUMS.txt --clobber \
  --repo cloudboy-jh/haste
gh release edit "$TAG" --draft=false --latest --repo cloudboy-jh/haste
