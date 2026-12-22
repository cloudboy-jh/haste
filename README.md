![Haste wordmark and holographic hare](assets/haste-readme-banner.jpeg)

# Haste

**Control your computer with your voice.** Speak at your desk or from your iPhone. Haste transcribes speech on the device you’re speaking into.

- **Haste for Windows and macOS** lets you dictate into a text field, run commands and ask an agent to work in the background while you keep typing.
- **[Haste Remote for iPhone and iPhone Duo](#try-haste-for-iphone-development)** lets you control your Mac by voice or touch. Check what’s playing, pause music or say “Haste, split Calendar left” without leaving your editor.

![Haste Remote on an unfolded iPhone Duo hears “Haste, split Calendar left.” On the paired Mac, Calendar moves to the left half of the screen while the editor keeps focus.](assets/haste-remote.svg)

## Same words, different results

Hold **Left Alt** (**Left Option** on Mac) and speak. Release to finish. **Ctrl+Alt+K** cancels on desktop. You can also click the pill to start or stop listening. Click the chevron or right-click for its menu.

- **In a text field**, just speak. “Open Spotify” and “What time is it?” appear as text, even in a Grok or Compi draft. Haste never submits the draft or sends your dictation to the agent.
- **Outside a text field**, give a command or ask a question normally. “Open Spotify” launches it or brings its window forward, even if minimized.
- **Anywhere**, say **“Haste, open Spotify”** to run the command. To type those words, say “Dictate Haste, open Spotify”. Otherwise, “Dictate” is optional.

If Brave or Chrome on Mac reports only the page or window, Haste waits briefly for the text box. If it still can't tell where you're typing, it stops instead of sending your words to the agent.

![Say “Open one new tab in Brave” in a field to type it. Start with “Haste” to open a background tab with the Haste Tabs extension.](assets/haste-smart-mode.svg)

“Haste, pause Spotify” controls playback without switching apps. On Mac, start Spotify and choose **Settings → Media → Spotify → Request access** the first time.

## What stays private

Dictation and built-in commands work without an AI account. For questions and agent tasks, connect ChatGPT or OpenRouter in **Intelligence**.

![Haste Remote keeps audio on iPhone and sends submitted text to your Mac. With App control on, opening Safari runs locally. Quitting Safari needs Mac approval. General questions go to your provider without desktop context.](assets/haste-model-boundary.svg)

Agent tasks can share the transcript, window context and tool results with your provider. For tasks requested through **Desktop intelligence** on iPhone, Haste asks on the Mac before reading desktop context or starting work.

## Get started

Download the Windows x64 or Apple silicon Mac archive from [GitHub Releases](https://github.com/cloudboy-jh/haste/releases). Unzip it and open `haste.exe` or `Haste.app`. Allow microphone access and, on macOS, Accessibility. Download or locate the Parakeet speech model during setup.

Try “Haste, what can you do?” for examples. **Dictating into a website needs no browser connection.** Click in the message box and speak your message. For Mac editors that need Paste, choose **Settings → Voice → Text insertion → Allow clipboard access** and select **Always Allow**. Haste temporarily puts the words on the Mac clipboard and restores the previous contents unless you’ve copied something else. Dictation never clicks Send.

## Pair a browser

**On Mac**, open Brave or Chrome. In Haste’s sidebar, choose **Browser**, select the browser and click **Connect**. Allow macOS Automation when asked. Try “Haste, list my tabs in Brave”. Listing, switching, reloading and going back or forward need no extension. This applies to normal windows across profiles, not private windows.

**On Windows**, open **Settings → Connections** and choose **Connect** under Brave & Chrome. Choose your browser and turn on **Allow tab control**.

**Grok and ChatGPT on Mac:** For chat commands only, turn on **View → Developer → Allow JavaScript from Apple Events** in the browser. This also lets other apps with Automation access run scripts on your pages. Leave it off if you only dictate.

- Open a normal `grok.com` or `chatgpt.com` tab. Try “Haste, ask Grok about the latest Rust release” or “Haste, ask ChatGPT how a mutex works.” Haste uses the open website, not your Haste provider. Select the conversation if multiple tabs match.
- With the chat in front, try “Haste, send that” or “Haste, clear the message”. Review the draft on your Mac before either action. Haste won’t replace an existing draft with a new question.
- “Haste, show me the response” displays the latest finished reply. “Haste, read me the response” also reads it aloud. Name the site for a background tab, for example “Haste, read me the response from Grok”.

**Background tab creation and closing:** On Mac, open **Browser → Advanced → Background tabs → Show** for the optional Haste Tabs extension. On Windows, follow the browser setup guide. Download and unzip **Haste Tabs** from [GitHub Releases](https://github.com/cloudboy-jh/haste/releases). In `brave://extensions` or `chrome://extensions`, enable **Developer mode**, choose **Load unpacked** and select that folder. Choose **Continue** in Haste, paste the extension ID and click **Pair extension**. Reload Haste Tabs, then click **Refresh** in Haste. Try “Haste, open one new tab in Brave”. Your current tab should stay selected.

## Try Haste for iPhone (development)

To pair Haste Remote with one Mac, use **Haste Dev** and the iOS project from the same checkout, not the released desktop app.

1. Run `cargo dev --settings` on the Mac. Choose **iPhone** in the sidebar, turn on **Share this Mac** and choose **Pair iPhone**. If a simulator is paired, forget it before switching to a real phone. For an existing pairing, just turn on sharing.
2. Open `ios/Haste.xcodeproj` in Xcode with the iOS 27.1 SDK or later and the Metal Toolchain. Run the **Haste** scheme for your device:
   - **Simulator on this Mac:** Choose iPhone or iPhone Duo. Tap **Pair a Mac → Haste Dev (Simulator)**. This local connection doesn’t need Wi-Fi or a firewall change.
   - **Physical iPhone:** Choose a signing team and enable Developer Mode on the phone. Use the same Wi-Fi as the Mac, allow incoming connections to Haste Dev through the Mac firewall and grant Local Network access on iPhone. Tap **Pair a Mac** and select the Mac by name.
3. Confirm the matching codes on both devices. Hold the phone’s pill, ask “Haste, what can you do?” and release to send. Tap a suggestion to run it. To check speech first, tap the **Settings** gear on iPhone and turn on **Review before sending**. Typed drafts still need **Send**.

The Brave tab shortcut appears when [Haste Tabs](#pair-a-browser) is ready in one Brave profile and the Mac allows the action. Check its status in the iPhone’s **Settings**. Choose what else to allow under **iPhone → Allowed on this iPhone** on the Mac:

- **App control** lets you open, show and minimize apps.
- **Dictation** makes speech work just like on desktop. Click in a Mac field before recording and speak to type, or start with “Haste” for a command. Haste checks the field and selection again before inserting. It never submits the text. Typed requests stay commands unless you start with “Dictate”.
- **Remote controls** shows apps, displays and task status. Control playback and speakers or arrange a window, including the active one. Window layout and dictation require Accessibility for Haste Dev.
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

On Mac, `cargo dev` signs each build with your Apple Development certificate from Xcode. Turn on **Share this Mac** and choose **Always Allow** when Keychain asks. After that, your iPhone reconnects across rebuilds without another prompt. If you have several certificates, set `HASTE_DEV_SIGN_IDENTITY` to the one to use. Without a certificate, sharing stays off after a rebuild until you turn it back on under **iPhone**. You don’t need to pair again.

## Next steps

- **Decision triage queue:** Source-agnostic **Needs you** / **In progress** / **Done** queue in the pill with keyboard approve/deny, Steer on the active item, and auto-advance (see [docs/decision-triage-queue.md](docs/decision-triage-queue.md)).

[Product spec](spec.md) · [Background controls](docs/control-layer-plan.md) · [Decision triage queue](docs/decision-triage-queue.md) · [iPhone remote](docs/haste-remote-ios.md) · [Release instructions](docs/release-runbook.md) · [Agent notes](AGENTS.md)
