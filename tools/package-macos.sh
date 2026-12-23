#!/bin/sh
# Build Haste.app. Signed ad hoc unless CODESIGN_IDENTITY is set.
# Usage: tools/package-macos.sh [--release]
# To notarize, also set NOTARY_PROFILE to a saved notarytool keychain profile.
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

SIGN=${CODESIGN_IDENTITY:--}
if [ "$SIGN" = "-" ]; then
  codesign --force --sign - "$APP"
else
  # Notarization requires the hardened runtime and a secure timestamp. The
  # entitlements keep the microphone and Apple events working under it.
  codesign --force --options runtime --timestamp \
    --entitlements "$ROOT/packaging/macos/Haste.entitlements" --sign "$SIGN" "$APP"
fi
codesign --verify --strict -R='identifier "dev.haste.app"' "$APP"

if [ -n "${NOTARY_PROFILE:-}" ]; then
  UPLOAD="$ROOT/target/Haste-notarize.zip"
  ditto -c -k --sequesterRsrc --keepParent "$APP" "$UPLOAD"
  # A rejected app has no ticket, so stapling fails even if submit exits 0.
  xcrun notarytool submit "$UPLOAD" --keychain-profile "$NOTARY_PROFILE" --wait
  rm "$UPLOAD"
  xcrun stapler staple "$APP"
  spctl --assess --type execute --verbose "$APP"
fi
echo "$APP"
