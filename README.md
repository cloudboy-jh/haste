![Haste wordmark and holographic hare](assets/haste-readme-banner.jpeg)

# Haste

**Control your computer with your voice.** Speak at your desk or from your iPhone. Haste transcribes speech on the device you’re speaking into.

- **Haste for Windows and macOS** lets you dictate into a text field, run commands and ask an agent to work in the background while you keep typing.
- **[Haste Remote for iPhone and iPhone Duo](#try-haste-for-iphone-development)** lets you control your Mac by voice or touch. Check what’s playing, pause music or say “Split Calendar left” without leaving your editor.

![Haste Remote on an unfolded iPhone Duo hears “Split Calendar left.” On the paired Mac, Calendar moves to the left half of the screen while the editor keeps focus.](assets/haste-remote.svg)

## Same words, different results

On desktop, hold **Left Alt** (**Left Option** on Mac) for a command or **Right Ctrl** for dictation. Release to send. **Ctrl+Alt+K** cancels.

![Say “Open one new tab in Brave.” Dictation types the sentence into the focused field. A command opens a background tab in the paired browser and leaves the current tab selected.](assets/haste-smart-mode.svg)

Prefer one shortcut? Choose **Settings → General → Activation behavior → Smart**. The command shortcut now dictates in a writable field and runs commands elsewhere. Haste Remote sends commands, not dictation into Mac text fields.

## What stays private

Dictation and built-in commands work without an AI account. For questions and agent tasks, connect ChatGPT or OpenRouter in **Intelligence**.

![Haste Remote keeps audio on iPhone and sends submitted text to your Mac. With App control on, opening Safari runs locally. Quitting Safari needs Mac approval. General questions go to your provider without desktop context.](assets/haste-model-boundary.svg)

Agent tasks can share the transcript, window context and tool results with your provider. For tasks requested through **Desktop intelligence** on iPhone, Haste asks on the Mac before reading desktop context or starting work.

## Get started

Download the Windows x64 or Apple silicon Mac archive from [GitHub Releases](https://github.com/cloudboy-jh/haste/releases). Unzip it and open `haste.exe` or `Haste.app`. Allow microphone access and, on macOS, Accessibility. Download or locate the Parakeet speech model during setup.

Try “What can you do?” for examples. To control Brave or Chrome, pair the browser first.

## Pair a browser

1. Download the **Haste Tabs** extension ZIP from [GitHub Releases](https://github.com/cloudboy-jh/haste/releases) and unzip it somewhere you’ll keep it.
2. In the profile you want to control, open `brave://extensions` or `chrome://extensions`. Turn on **Developer mode**, choose **Load unpacked**, select the extracted folder and copy the Haste Tabs ID.
3. In Haste, open **Settings → Automation**, select Brave or Chrome and turn on **Allow existing profile access**. Paste the ID and click **Pair extension**.
4. Reload Haste Tabs on the browser’s Extensions page, then click **Refresh** in Haste. With a normal browser window open, try “Open one new tab in Brave” or name Chrome instead. Your current tab should stay selected.

## Try Haste for iPhone (development)

To pair Haste Remote with one Mac, use **Haste Dev** and the iOS project from the same checkout, not the released desktop app.

1. Run `cargo dev --settings` on the Mac. In **Devices**, turn on **Share this Mac** and choose **Pair iPhone**. Haste Dev remembers the pairing but turns sharing off after each restart.
2. Open `ios/Haste.xcodeproj` in Xcode with the iOS 27.1 SDK or later and the Metal Toolchain. Run the **Haste** scheme for your device:
   - **Simulator on this Mac:** Choose iPhone or iPhone Duo. Tap **Pair a Mac → Haste Dev (Simulator)**. This local connection doesn’t need Wi-Fi or a firewall change.
   - **Physical iPhone:** Choose a signing team and enable Developer Mode on the phone. Use the same Wi-Fi as the Mac, allow incoming connections to Haste Dev through the Mac firewall and grant Local Network access on iPhone. Tap **Pair a Mac** and select the Mac by name.
3. Confirm the matching codes on both devices. Hold the phone’s pill, ask “What can you do?” and release to send. Tap a suggestion to review it, then tap **Send**. To check spoken commands before sending, turn on **Voice & Access → Review before sending**.

Pairing lets you open one blank background tab in Brave if you’ve [paired Haste Tabs](#pair-a-browser) in one Brave profile in Haste Dev. For more, enable either permission for this phone in **Settings → Devices** on the Mac:

- **Remote controls** shows apps, displays and task status. Control playback and speakers or move a background window. Window layout requires Accessibility for Haste Dev.
- **Desktop intelligence** lets you ask questions through the Mac’s provider and request desktop tasks. **Send** submits a request, not an approval. Only the Mac can approve actions or steer running tasks.

See [iPhone controls, privacy and Simulator voice setup](docs/haste-remote-ios.md#using-the-remote).

## Development

From a checkout with Rust and CMake installed:

```sh
cargo dev              # Run Haste Dev with hot reload
cargo dev --settings   # Start with Settings open
cargo dev --stop       # Stop this checkout’s dev instance
```

Haste Dev keeps settings and history separate from the installed app. Linked worktrees share a development ChatGPT sign-in, not OpenRouter credentials.

[Product spec](spec.md) · [Background controls](docs/control-layer-plan.md) · [Release instructions](docs/release-runbook.md)
