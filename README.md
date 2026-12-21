![Haste wordmark and holographic hare](assets/haste-readme-banner.jpeg)

# Haste

**Voice control for the work around your code.** Haste is a standalone desktop app for Windows and macOS. Dictate into a field, move a window to another display, or ask about a Compi session while you keep typing. Haste works in the background without taking your mouse, keyboard, or focus.

## Same words, different outcomes

By default, hold **Left Alt** (**Left Option** on macOS) for a command, even while typing in an editor. Hold **Right Ctrl** to dictate into a writable field. Release to send.

Prefer one shortcut for both? Choose **General → Activation behavior → Smart**. Haste checks where you’re typing when you press the primary shortcut. Try the same sentence in a writable field and on the desktop with Brave connected:

![Haste inserts “Open three new tabs in Brave” as text in a verified field. From the desktop, it opens three background tabs without switching away from the current tab.](assets/haste-smart-mode.svg)

Haste checks the field again before inserting text. For the browser command, it asks Brave to create each tab in the background and checks the new tab ID before requesting the next one. Neither path needs a remote model.

Other commands that run locally:

- **“Split Compi left”, “Put this window in the top right corner”, “Maximize this window”, “Center Compi”, “Restore Compi”.** Restore returns to the frame before Haste arranged the window this session. Name a display to change monitors.
- **“Pause Spotify”, “Resume Apple Music”, “Next track”, “Set volume to 40 percent”.** Keep the player open. Name a player if several are active. Volume and mute affect speaker output, not the microphone. macOS may require Automation permission.
- **“Open Haste Settings”, “Show Haste history”, “Open Haste microphone settings”.** These show a page in Haste itself, not a second app.

Haste won’t bring an app to the front. If an app cannot start safely in the background, open it yourself first. This includes Spotify and opening projects in VS Code.

## How Haste differs from OpenAI Skydive

[OpenAI describes Skydive](https://openai.com/index/meet-skydive/#how-we-built-this) as streaming voice audio and live desktop video to its model. Haste transcribes speech on your PC with Parakeet. It never streams your microphone or a live desktop feed to a model.

![Haste handles dictation and built-in commands locally. Agent tasks send text, window context and tool results to the chosen provider. Skydive streams voice and desktop video to OpenAI’s model.](assets/haste-model-boundary.svg)

For a request like **“What’s happening in my Compi session?”**, Haste can send the transcript, active-window context and tool results to a model through ChatGPT or OpenRouter. Haste checks proposed actions against your app permissions and approval settings before running them.

Haste talks to Brave and Chrome through Haste Tabs or an approved Chrome DevTools Protocol connection, and to Compi through its daemon. For desktop apps, it uses Windows UI Automation and Cua Driver’s background tools. **Ctrl+Alt+K** stops the task.

## Download

Prebuilt archives for Windows x64 (`haste.exe`), macOS arm64 (`Haste.app`), and the Haste Tabs extension are published on [GitHub Releases](https://github.com/cloudboy-jh/haste/releases). Unzip and open `haste.exe` on Windows or `Haste.app` on macOS, then download or locate the Parakeet speech model during first-run setup.

In an installed release, use **Settings → General → Updates → Check for updates**. Choose **Download & verify**, finish any active tasks, then **Install & restart**. Updates use the stable GitHub release and its SHA-256 checksums. macOS must approve the downloaded app; ad-hoc builds may require manual installation. Dev and preview builds never replace themselves.

## Quick start (macOS)

```sh
brew install cmake
cargo build -p haste-cli --bin haste
tools/package-macos.sh                 # builds and ad-hoc signs target/Haste.app
open target/Haste.app
```

Allow **Microphone** and **Accessibility** in onboarding or General. Click **Open Settings** and follow the guide beside System Settings. Drag **Haste** (or **Haste Dev** for `cargo dev`) into the list where supported, use **+** on protected lists, or switch on an existing entry. The guide closes when Haste detects access. If access is revoked, click the pill to fix it. Input Monitoring isn't required. **Screen Recording** is optional for window titles and agent screenshots.

Hold **Left Option** to talk and release to send (double-tap to lock; **Ctrl+Alt+K** cancels). Haste Tabs pairing writes Chrome/Brave native-messaging manifests and stores pairings in Haste's data folder; run `haste extension-install --id <id> --browser <browser>` after loading the unpacked extension. `haste doctor` reports microphone, model, permissions, Cua Driver, Compi, and hotkey status. Release builds with a Developer ID need `CODESIGN_IDENTITY=... tools/package-macos.sh --release` plus notarization.

## Quick start (Windows)

```sh
cargo run -p haste-cli -- model status    # check for an existing compatible model
cargo run -p haste-cli -- model download  # only if missing (731 MB)
cargo dev -- auth chatgpt                  # optional, sign in for development
cargo dev                                 # Isolated live companion with hot reload
```

`cargo dev` reuses your ChatGPT sign-in across restarts and linked worktrees of this repository. Signing out applies to all of them. Settings, history and OpenRouter stay per checkout. The installed app has a separate sign-in.

Hold **Left Alt** to talk and release to send (double-tap for hands-free; **Ctrl+Alt+K** cancels).

Try “Hi”, “Testing”, “What can you do?” or “What are you doing?” These work offline. General questions use your selected provider, without desktop context or tools. Ask a follow-up like “Why?” within three minutes. Haste keeps up to three exchanges in memory, not in task History. **Right Ctrl** still dictates the words literally.

**Haste Voice** runs NVIDIA Parakeet Unified English (0.6B Q8_0) on your PC. Haste checks your selected path, its own models, Hex’s models and Hugging Face caches. It verifies the weights and uses a match in place. In **Dictation**, choose **Locate model** to supply another file or **Manage model** to change the location. `haste model locate <path>` and `haste model automatic` also work.

First run starts with local voice setup. Connecting a provider is optional. After browser sign-in, return to Haste to check the connection. You can also connect later in **Intelligence**.

### Use the pill

Open Haste for **Home**: voice status, running tasks, recent activity, microphone and paired devices. Closing the window keeps shortcuts and tasks running. Click the hare in the menu bar or notification area for microphone selection, Voice Isolation, permission help and Settings. **Pause Haste** stops voice input until you resume or restart; running tasks continue. **Quit Haste** exits.

Haste hides when idle by default. Turn on **Always show pill** in Appearance or the tray to keep a small black capsule with a holographic hare on screen.

- **Hover** to see which way the menu will open. **Click** the capsule for Settings or Auto-hide. Click again, click outside or press Escape to close it.
- **Drag** to move the pill. Haste remembers the position. Reset it in Appearance to follow the pointer’s monitor again.
- **Talk** to start recording immediately. The hare slides left as the voice matrix lights up. Listening stays inside the pill. Choose **Appearance → While listening** to add live words or use text alone.
- **Read or act** in the attached panel. Answers, examples, tasks and error details open above or below the pill, wherever there’s more room. To answer a particular task, choose **Steer** and use the command shortcut shown in General.

**Test microphone** shows the real pill for up to 10 seconds without transcription. For a failed insertion, focus the right field and use **Ctrl+Alt+Shift+V** to paste the last dictation.

If the pill doesn’t respond, open **Dictation → Microphone** and select a wired or built-in mic. **Test microphone** checks whether the device actually sends audio; `haste doctor` only checks whether Haste can select it. If the device opens but sends no audio, check its privacy switch or choose another input. Haste won’t switch devices mid-recording.

### Pair a browser

1. Run `python extension/package.py` and unpack `target/haste-tabs.zip` to a permanent folder.
2. In the intended Chrome or Brave profile, open Extensions, enable Developer mode, choose **Load unpacked** and copy the Haste Tabs extension ID.
3. In **Automation**, choose that browser and enable existing profile access. Paste the ID and select **Pair extension**. Reload the extension and select **Refresh** in Haste.

Alternatively, enable remote debugging in your browser and choose **Connect**. Operations that require Haste Tabs will ask for the extension. Haste never silently moves a command to a different profile.

With usage statistics enabled, **Profile → My system → Show details** reports median and p95 latency for the current session. **Copy diagnostics** includes these timings without audio or transcripts.

### Try Haste for iPhone (development)

1. Run `cargo dev --settings` on your Mac. For window layout, grant **Haste Dev** Accessibility. For background Brave tabs, [pair Haste Tabs](#pair-a-browser) in one Brave profile and keep one normal window open.
2. In **Settings → Devices**, enable **Share this Mac** and choose **Pair iPhone**. Haste Dev remembers the pairing, but sharing stops on restart so rebuilds won't prompt for Keychain access. Turn sharing back on when you need it.
3. Open `ios/Haste.xcodeproj` in Xcode with the iOS 27.1 SDK or later. Run **Haste** on a standard iPhone or iPhone Duo Simulator. For a physical phone, choose a signing team and connect to the same Wi-Fi.
4. Tap **Pair a Mac**, allow Local Network access and choose **Haste Dev (Simulator)** in Simulator or the Mac’s name on a real phone. Confirm the matching codes on both devices. A physical phone needs incoming connections to Haste allowed by the Mac firewall.
5. Tap the Mercury pill to start and stop, or hold it and say **“What can you do?”** Release to send the final text. To check the words first, turn on **Review before sending** in the phone’s voice settings. Audio stays on the iPhone. If Simulator can’t load Apple’s speech model, [set up local Simulator voice](docs/haste-remote-ios.md#using-the-remote) or type instead.
6. Choose what the paired phone can do in **Settings → Devices** on the Mac. **Remote controls** shares apps, displays and task status, and allows background layout and playback. **Desktop intelligence** uses your Mac’s provider for questions and lets you request desktop tasks. Approve those tasks on the Mac before they start.

See [iPhone controls and privacy](docs/haste-remote-ios.md). Turn off sharing to disconnect, or choose **Forget iPhone** to revoke access.

## Development

| Command | Purpose |
| --- | --- |
| `cargo dev` | Live companion on your leftmost display, isolated dev data, auto-rebuild. |
| `cargo dev --settings` | Open Settings instead of Home. Use `--settings=false` to start in the tray after setup. |
| `cargo dev --preview` | UI-only preview (`home` Home, `t` tray, `x` close window, `p` pill, `c` cursor, `o` onboarding, `s` settings, `r` restart, `q` quit). |
| `cargo run -p haste-cli -- doctor` | Check mics, Parakeet model, Cua MCP, Compi, hotkeys, and auth. |
| `cargo run -p haste-cli -- replay "Slide that app over to the right" "Give me three fresh tabs in Brave"` | Preview what Haste understands and how long it takes, without speaking, looking up windows, or running actions. |
| `HASTE_DATA_DIR=target/haste-dev/data cargo run -p haste-cli -- --json replay --failed` | Recheck unsuccessful commands from dev History without changing it. Omit `HASTE_DATA_DIR` for installed History. |
| `cargo run -p haste-cli -- snap` | Render headless GPU PNGs of every UI state. |

## Next steps

- **Browser distribution:** Publish signed companion extension packages for Chrome and Brave.
- **Decision triage queue:** Source-agnostic **Needs you** / **In progress** / **Done** queue in the pill with keyboard approve/deny, Steer on the active item, and auto-advance (see [docs/decision-triage-queue.md](docs/decision-triage-queue.md)).
- **Workflow skills & learning:** Promote repeated local commands into one-phrase skills from Profile/Skills and surface strategy win-rates automatically.
- **Multi-step agent reliability:** Expand structured UIA + Cua recovery for complex cross-app tasks outside the direct fast path.
- **macOS validation & signing:** Verify real-hardware dictation, focus capture, tray, and browser extension flows across apps; add Developer ID signing, notarization, and `v*` release builds.
- **[Haste for iPhone](docs/haste-remote-ios.md):** Add Windows, multiple computers and actions for running tasks.

See [spec.md](spec.md), [docs/control-layer-plan.md](docs/control-layer-plan.md), [docs/decision-triage-queue.md](docs/decision-triage-queue.md), [docs/haste-remote-ios.md](docs/haste-remote-ios.md), [docs/release-runbook.md](docs/release-runbook.md), and [AGENTS.md](AGENTS.md).
