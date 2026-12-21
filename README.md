![Haste wordmark and holographic hare](assets/haste-readme-banner.jpeg)

# Haste

Haste lets you dictate text and control apps by voice on Windows and macOS. Open a background tab, arrange windows or pause music without leaving your editor.

## Get started

Download the Windows x64 or Apple silicon Mac archive from [GitHub Releases](https://github.com/cloudboy-jh/haste/releases). Unzip it and open `haste.exe` or `Haste.app`. Allow microphone access and, on macOS, Accessibility. Download or locate the Parakeet speech model during setup.

- **Command:** Hold **Left Alt** (**Left Option** on Mac), say “What can you do?” and release. **Ctrl+Alt+K** cancels.
- **Dictation:** Click in a writable field, hold **Right Ctrl** and speak. Release to insert your words as text.
- **One shortcut for both:** In **Settings → General → Activation behavior**, choose **Smart**. The command shortcut now dictates when a writable field is focused and runs commands elsewhere.

Speech stays on your device. Dictation and built-in commands work without signing in. Connect ChatGPT or OpenRouter in **Intelligence** for questions and agent tasks. General questions send text without desktop context or tools. Agent tasks can also send window context and tool results to your provider.

## Pair a browser

1. Download the **Haste Tabs** extension ZIP from [GitHub Releases](https://github.com/cloudboy-jh/haste/releases) and unzip it somewhere you’ll keep it.
2. In the profile you want to control, open `brave://extensions` or `chrome://extensions`. Turn on **Developer mode**, choose **Load unpacked**, select the extracted folder and copy the Haste Tabs ID.
3. In Haste, open **Settings → Automation**, select Brave or Chrome and turn on **Allow existing profile access**. Paste the ID and click **Pair extension**.
4. Reload Haste Tabs on the browser’s Extensions page, then click **Refresh** in Haste. With a normal browser window open, try “Open one new tab in Brave” or name Chrome instead. Your current tab should stay selected.

## Try Haste for iPhone (development)

For iPhone or iPhone Duo, use **Haste Dev** and the iOS project from the same checkout, not the released desktop app. The phone sends commands to one Mac. It can’t dictate into a Mac text field; use **Right Ctrl** on the Mac for that.

1. Run `cargo dev --settings` on the Mac. In **Devices**, turn on **Share this Mac** and choose **Pair iPhone**. Haste Dev remembers the pairing but turns sharing off after each restart.
2. Open `ios/Haste.xcodeproj` in Xcode with the iOS 27.1 SDK or later and the Metal Toolchain. Run the **Haste** scheme for your device:
   - **Simulator on this Mac:** Choose iPhone or iPhone Duo. Tap **Pair a Mac → Haste Dev (Simulator)**. This local connection doesn’t need Wi-Fi or a firewall change.
   - **Physical iPhone:** Choose a signing team and enable Developer Mode on the phone. Use the same Wi-Fi as the Mac, allow incoming connections to Haste Dev through the Mac firewall and grant Local Network access on iPhone. Tap **Pair a Mac** and select the Mac by name.
3. Confirm the matching codes on both devices. Hold the phone’s pill, ask “What can you do?” and release to send. Tap a suggestion to review it, then tap **Send**. To edit spoken commands first too, turn on **Review before sending** in voice settings.

Pairing lets you open one blank background tab in Brave if you’ve [paired Haste Tabs](#pair-a-browser) in one Brave profile in Haste Dev. For more, enable either permission for this phone in **Settings → Devices** on the Mac:

- **Remote controls** shows apps, displays and task status. Control playback and speakers or move a background window. Window layout requires Accessibility for Haste Dev.
- **Desktop intelligence** uses the Mac’s provider for questions. Desktop tasks requested this way need approval **on the Mac** before they start. Sending a suggestion isn’t approval. The phone can’t approve actions or steer running tasks.

See [iPhone controls, privacy and Simulator voice setup](docs/haste-remote-ios.md#using-the-remote).

## Development

From a checkout with Rust and CMake installed:

```sh
cargo dev              # Run Haste Dev with hot reload
cargo dev --settings   # Start with Settings open
cargo dev --stop       # Stop this checkout’s dev instance
```

Haste Dev keeps settings and history separate from the installed app. Linked worktrees share a development ChatGPT sign-in, not OpenRouter credentials.

## Next steps

- **Decision triage queue:** Source-agnostic **Needs you** / **In progress** / **Done** queue in the pill with keyboard approve/deny, Steer on the active item, and auto-advance (see [docs/decision-triage-queue.md](docs/decision-triage-queue.md)).

[Product spec](spec.md) · [Background controls](docs/control-layer-plan.md) · [Decision triage queue](docs/decision-triage-queue.md) · [iPhone remote](docs/haste-remote-ios.md) · [Release instructions](docs/release-runbook.md) · [Agent notes](AGENTS.md)
