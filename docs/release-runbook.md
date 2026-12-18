# Haste Release Runbook (`v0.1.0`+)

Fast, repeatable release process for Haste targeting both production machines:

- **therig** (Windows x64)
- **thedeck** (macOS Apple Silicon)

Goal: cut a verified GitHub Release in **2 to 5 minutes** using warm local `target/` caches instead of waiting 45 to 60 minutes on default GitHub hosted runners.

## Release Philosophy

- **Build locally, publish with `gh`:** `therig` (7800X3D) and `thedeck` (M5) keep warm Cargo and CMake caches (`rune`, `wgpu`, `transcribe-cpp`). No cold compiles, no GitHub secrets cert juggling.
- **No LTO:** Keep `[profile.release]` at `strip = "symbols"` only.
- **Lightweight zips only:** Ship zipped binaries and `Haste.app` plus `haste-tabs.zip`. Skip installers and DMGs for `v0.1.0`.
- **Never bundle Parakeet:** The ~650 to 731 MB speech model downloads at runtime via `haste model download`.
- **Two-tier macOS signing:** Ad-hoc sign (`CODESIGN_IDENTITY=-`, the default in `tools/package-macos.sh`) for fast internal/demo drops. Add Developer ID signing + notarization only for public releases.

## Release Artifacts (`v0.1.0`)

Every release publishes four assets:

| Asset | Built on | Contents |
| --- | --- | --- |
| `haste-v0.1.0-windows-x86_64.zip` | therig | `haste.exe` |
| `haste-v0.1.0-macos-arm64.zip` | thedeck | `Haste.app` |
| `haste-v0.1.0-tabs-extension.zip` | either | Packaged Haste Tabs extension (`target/haste-tabs.zip`) |
| `SHA256SUMS.txt` | final uploader | SHA-256 checksums for all three zips |

## 1. Pre-flight (once per release)

Run on whichever machine tags first:

```bash
git checkout main
git pull --ff-only origin main
git status --short
```

Verify:
- Working tree is clean on `main`.
- `Cargo.toml` `[workspace.package] version` matches the tag (`0.1.0` for `v0.1.0`).
- `gh auth status` succeeds against `cloudboy-jh/haste`.

Create the annotated tag and draft GitHub Release (publishing as draft lets both machines upload before going live):

```bash
git tag -a v0.1.0 -m "Haste v0.1.0"
git push origin v0.1.0
gh release create v0.1.0 --draft --title "Haste v0.1.0" --generate-notes
```

## 2. Build and upload Windows x64 (`therig`, PowerShell 7)

```powershell
git fetch origin --tags
git checkout v0.1.0

cargo build --release -p haste-cli --bin haste
python extension\package.py

New-Item -ItemType Directory -Force -Path dist\release | Out-Null
Compress-Archive -Force `
  -Path target\release\haste.exe `
  -DestinationPath dist\release\haste-v0.1.0-windows-x86_64.zip
Copy-Item -Force target\haste-tabs.zip dist\release\haste-v0.1.0-tabs-extension.zip

gh release upload v0.1.0 `
  dist\release\haste-v0.1.0-windows-x86_64.zip `
  dist\release\haste-v0.1.0-tabs-extension.zip `
  --clobber
```

Quick smoke check on `therig`:
- Run `.\target\release\haste.exe --version` and `.\target\release\haste.exe doctor`.
- Launch the app, test hold-to-talk (Left Alt), and verify Brave tab command completes without taking focus.

## 3. Build and upload macOS arm64 (`thedeck`, zsh)

```zsh
git fetch origin --tags
git checkout v0.1.0

# Internal/demo build (ad-hoc signed, fastest):
tools/package-macos.sh --release

# Zip preserving symlinks and extended attributes:
mkdir -p dist/release
ditto -c -k --sequesterRsrc --keepParent \
  target/Haste.app \
  dist/release/haste-v0.1.0-macos-arm64.zip

gh release upload v0.1.0 \
  dist/release/haste-v0.1.0-macos-arm64.zip \
  --clobber
```

Optional public-release signing + notarization on `thedeck` (when distributing outside your own machines):

```zsh
export CODESIGN_IDENTITY="Developer ID Application: <Your Name> (<TEAM_ID>)"
tools/package-macos.sh --release
ditto -c -k --sequesterRsrc --keepParent target/Haste.app dist/release/haste-v0.1.0-macos-arm64.zip
xcrun notarytool submit dist/release/haste-v0.1.0-macos-arm64.zip --keychain-profile "haste-notary" --wait
xcrun stapler staple target/Haste.app
ditto -c -k --sequesterRsrc --keepParent target/Haste.app dist/release/haste-v0.1.0-macos-arm64.zip
```

Quick smoke check on `thedeck`:
- Run `target/Haste.app/Contents/MacOS/haste --version` and `haste doctor`.
- Open `target/Haste.app`, verify menu-bar tray, Accessibility status, and Left Option hold-to-talk.

## 4. Checksums and publish

From either machine once all three zips are uploaded to the draft release:

```bash
mkdir -p dist/verify && cd dist/verify
gh release download v0.1.0 --pattern "*.zip" --clobber
shasum -a 256 haste-v0.1.0-*.zip > SHA256SUMS.txt
gh release upload v0.1.0 SHA256SUMS.txt --clobber
gh release edit v0.1.0 --draft=false
```

(On PowerShell, replace `shasum -a 256` with `Get-FileHash haste-v0.1.0-*.zip -Algorithm SHA256 | ForEach-Object { "$($_.Hash.ToLower())  $(Split-Path -Leaf $_.Path)" } | Set-Content SHA256SUMS.txt`.)

## 5. Verification checklist

- [ ] `v0.1.0` tag points to the intended `main` commit
- [ ] All 4 assets attached (`windows-x86_64.zip`, `macos-arm64.zip`, `tabs-extension.zip`, `SHA256SUMS.txt`)
- [ ] Unzipped `haste.exe` launches cleanly on `therig`
- [ ] Unzipped `Haste.app` launches cleanly on `thedeck`
- [ ] `haste-v0.1.0-tabs-extension.zip` loads unpacked in Brave and pairs in Settings -> Automation
- [ ] Release notes mention first-run `haste model download` (Parakeet is not bundled)

## Future CI Upgrade Path (when needed)

Do not add default 4-core `windows-latest` GitHub Actions release jobs. When you want tag-triggered CI (for outside contributors or fully hands-off releases):

1. Run the exact same build and zip steps on 8 to 16 core runners with persistent NVMe cache (for example Blacksmith or GitHub larger runners) in parallel (`windows` + `macos-14`).
2. Add `Swatinem/rust-cache` plus a nightly cache-warmer on `main` so tags never cold-build `rune`, `wgpu`, or `transcribe-cpp`.
3. Keep release jobs focused on build, sign, and upload; keep heavy test matrices on PR/nightly workflows.
