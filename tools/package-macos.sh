#!/bin/sh
# Build a local, ad-hoc signed Haste.app bundle.
# Usage: tools/package-macos.sh [--release]
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
PROFILE=debug
CARGO_FLAGS=""
if [ "${1:-}" = "--release" ]; then
  PROFILE=release
  CARGO_FLAGS="--release"
fi

cd "$ROOT"
cargo build $CARGO_FLAGS -p haste-cli --bin haste

APP="$ROOT/target/Haste.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$ROOT/target/$PROFILE/haste" "$APP/Contents/MacOS/haste"
cp "$ROOT/assets/app-icon/icon.icns" "$APP/Contents/Resources/AppIcon.icns"
cp "$ROOT/packaging/macos/Info.plist" "$APP/Contents/Info.plist"
VERSION=$("$APP/Contents/MacOS/haste" --version)
VERSION=${VERSION##* }
for key in CFBundleShortVersionString CFBundleVersion; do
  /usr/bin/plutil -replace "$key" -string "$VERSION" "$APP/Contents/Info.plist"
done

# Local development sign; set CODESIGN_IDENTITY to a Developer ID for release.
SIGN=${CODESIGN_IDENTITY:--}
codesign --force --deep --sign "$SIGN" "$APP" >/dev/null
echo "$APP"
