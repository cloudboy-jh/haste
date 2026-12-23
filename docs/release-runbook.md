# Haste release runbook

[Control behavior](control-layer-plan.md) · [Outstanding release work](next-steps.md) · [GitHub Releases](https://github.com/cloudboy-jh/haste/releases)

**Pushing a `v*` tag creates a draft, not a public release.** The [release workflow](../.github/workflows/release.yml) builds Windows and Haste Tabs. The Mac app is signed and notarized on your Mac, so the signing key never leaves it. [`tools/publish-macos.sh`](../tools/publish-macos.sh) adds the Mac app and checksums, then publishes. Test the candidate **before** pushing.

**Mac upgrades:** do not advertise in-app Mac upgrades until one works from a published release. The updater requires the same signing team and a notarized app.

**iPhone:** A desktop tag does not distribute the [iPhone app](haste-remote-ios.md#testing). Build the **Haste** scheme in Release, not Haste Preview. Match the app and Live Activity marketing versions to desktop and give both the same iOS build number. For 0.2.1 this is **0.2.1 (10)**. After installing on the Duo, check `xcrun devicectl device info apps --device <UDID> --bundle-id dev.haste.iphone` and confirm a real request on the paired Mac.

## 1. Prepare the candidate

Use a clean checkout of the intended `main` commit on Apple Silicon and Windows x64. Match the commit on both machines. Use stable Rust, CMake, native build tools, Python, Node.js and an authenticated GitHub CLI. Run commands from the repository root.

```sh
git status --short
git rev-parse HEAD
gh auth status
cargo test --workspace --locked
cargo run --locked -p haste-cli -- snap --out target/haste-snaps
```

- Set `[workspace.package].version` in [Cargo.toml](../Cargo.toml) and commit the matching lockfile before building. Use a new stable version greater than the previous one. For example, `0.1.1` maps to `v0.1.1`. Do not reuse an existing tag.
- Compare `onboarding.png`, `onboarding-local.png` and `settings-general.png`. Check the shortcuts and model actions. Preview builds should explain why updates are disabled.
- Review [Compi dictation](next-steps.md#1-check-compi-chat-dictation) and the [device checks](next-steps.md#2-replay-the-mac-commands) before release. A cross-compile does not test a desktop session.

## 2. Rehearse packaging locally

Local builds use warm caches. They are for inspection, not a second publishing path. The speech model is a separate first-run download; never include it, settings or credentials in the archives.

### Windows x64 (`therig`, PowerShell 7)

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
cargo build --locked --release -p haste-cli --bin haste
python extension/package.py
python -m unittest discover -s extension -p 'test_*.py'
node --test extension/tabs.test.mjs
$version = (cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json).packages.Where({ $_.name -eq 'haste-cli' }).version
$tag = "v$version"
New-Item -ItemType Directory -Force dist/release | Out-Null
Compress-Archive -Force -Path target/release/haste.exe -DestinationPath "dist/release/haste-$tag-windows-x86_64.zip"
Copy-Item -Force target/haste-tabs.zip "dist/release/haste-$tag-tabs-extension.zip"
.\target\release\haste.exe --version
.\target\release\haste.exe doctor
```

The Windows ZIP must contain only `haste.exe` at its root. Extract to a disposable writable folder outside `target`. Check the tray, Left Alt Talk shortcut and [browser pairing](browser-setup.md#pair-a-browser). Verify that three new tabs leave the current tab and foreground app unchanged.

### macOS arm64 (`thedeck`, zsh)

```sh
set -e
version=$(cargo metadata --locked --no-deps --format-version 1 | jq -er '.packages[] | select(.name == "haste-cli") | .version')
CODESIGN_IDENTITY="Developer ID Application" NOTARY_PROFILE=haste-notary tools/package-macos.sh --release
app=target/Haste.app
"$app/Contents/MacOS/haste" --version
"$app/Contents/MacOS/haste" doctor
test "$(plutil -extract CFBundleShortVersionString raw -o - "$app/Contents/Info.plist")" = "$version"
codesign --verify --deep --strict -R='identifier "dev.haste.app"' "$app"
```

The [packaging script](../tools/package-macos.sh) stamps the bundle version from the binary before signing. Preserve the `Haste.app` root and signing resources. The [installer](../crates/haste-ui/src/settings/updates/install.rs) checks the archive layout; test any new bundled resource against it before shipping. Extract the ZIP and check the menu bar, Accessibility status, Left Option Talk shortcut and microphone access.

This needs a **Developer ID Application** certificate in your login Keychain and a notary login saved with `xcrun notarytool store-credentials haste-notary`. The script signs with the hardened runtime and [entitlements](../packaging/macos/Haste.entitlements), waits for Apple, staples the ticket and checks the app with Gatekeeper. Keep `target/Haste.app` for publishing. Test the microphone, Spotify and browser control in that build, since the hardened runtime blocks undeclared access. Never remove quarantine as a release test.

## 3. Publish once

Only proceed when the automated build is suitable for the intended audience. From the tested commit, with `jq` available:

```sh
set -e
version=$(cargo metadata --locked --no-deps --format-version 1 | jq -er '.packages[] | select(.name == "haste-cli") | .version')
tag="v$version"
git tag -a "$tag" -m "Haste $tag"
git push origin "refs/tags/$tag"
```

Watch **Actions → Release** until the draft is ready. Then add the notarized `target/Haste.app` you tested and publish:

```sh
tools/publish-macos.sh "$tag"
```

For a Windows rehearsal, run the workflow manually on the candidate branch with the matching version tag and **Rehearse Windows packaging** checked. Download `release-windows` from the run. No tag or release is created. Unchecking that option creates or updates a draft from an existing tag. It refuses to change a published release. Never rebuild a published version to deliver a fix; use a new version. A release with a missing asset or wrong checksum is not ready for the updater.

## 4. Verify what users download

The [updater](../crates/haste-ui/src/settings/updates/release.rs) reads the latest stable GitHub release for `cloudboy-jh/haste`. It requires a newer `vMAJOR.MINOR.PATCH` tag without prerelease or build metadata. It checks the selected asset ID, size and SHA-256, including GitHub's digest when supplied. The checksums cover the final ZIP bytes, not the uncompressed binaries.

From the release shell, with `tag` still set, download to an empty directory. These are the four expected assets:

```sh
set -e
verify=$(mktemp -d)
gh release view "$tag" --json tagName,isDraft,isPrerelease,assets --jq '{tagName,isDraft,isPrerelease,files:[.assets[].name]}'
gh release download "$tag" --dir "$verify"
(
  cd "$verify"
  shasum -a 256 \
    "haste-$tag-macos-arm64.zip" \
    "haste-$tag-windows-x86_64.zip" \
    "haste-$tag-tabs-extension.zip" > expected.txt
  LC_ALL=C sort SHA256SUMS.txt > published.txt
  LC_ALL=C sort expected.txt | diff -u published.txt -
)
```

Check the downloaded apps on their own OS, not just the local candidates. Confirm the displayed version matches the tag. Confirm release notes explain how to locate or download Parakeet and how to load the extension separately.

On Mac, verify the downloaded app with quarantine intact and compare it with the installed copy. A matching version alone does not distinguish two builds made before publication.

```sh
ditto -x -k "$verify/haste-$tag-macos-arm64.zip" "$verify"
download="$verify/Haste.app"
xattr -w com.apple.quarantine "0083;$(printf %x "$(date +%s)");Haste;" "$download"
codesign --verify --deep --strict "$download"
xcrun stapler validate "$download"
spctl --assess --type execute --verbose "$download"
cmp "$download/Contents/MacOS/haste" /Applications/Haste.app/Contents/MacOS/haste
```

## 5. Test an installed upgrade

Use a disposable account with the previous updater-enabled release. Do not test against a working installation. A build without the updater needs a manual install first. Use a normal writable install folder, not `target`, a disk image, a translocated app, `cargo dev` or a custom `HASTE_DATA_DIR`.

1. Open **Settings → General → Updates → Check for updates**. Confirm the offered version. **Download & verify** should not replace or restart Haste.
2. Finish active tasks, then choose **Install & restart**. On macOS, verify the bundle identity, version, signing team continuity and system approval. On Windows, check PowerShell availability, a writable folder supporting Internet-zone metadata and publisher continuity for signed installs.
3. Confirm one running instance, working hotkeys, preserved settings, history and speech model. Check again: the same version must not be offered.
4. If installation fails, record the message and check which version actually runs before retrying. A rejected package must not replace the current app. If recovery is needed, use the previous verified release and preserve the data directory. Do not bypass OS trust checks.
