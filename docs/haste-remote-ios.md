# Haste for iPhone

[Set up Haste on iPhone](#try-haste-for-iphone-development) as a microphone and remote for a Mac on the same network. Open it to speak or check the computer, not to choose an agent or start a chat. No provider account, Compi installation or desktop microphone required.

**0.2.1:** Use the signed Mac app with the matching iPhone app and Live Activity extension (build 10). Install the phone app from Xcode. Updating the Mac does not update the phone. Existing pairings keep their permissions.

[Product spec](../spec.md) · [Getting started](getting-started.md) · [Desktop control rules](control-layer-plan.md) · [Roadmap](next-steps.md#iphone-remote)

## Try Haste for iPhone (development)

The iPhone app is a separate Xcode install, not part of the desktop download. Use the [v0.2.1 source](https://github.com/cloudboy-jh/haste/tree/v0.2.1) with Haste 0.2.1 on your Mac. Pair one iPhone with one Mac on the same network.

1. In Haste on Mac, choose **iPhone → Share this Mac → Pair iPhone**. If you’re already paired, leave sharing on. Haste and Haste Dev have separate pairings.
2. Open `ios/Haste.xcodeproj` in Xcode with the iOS 27.1 SDK or later and the Metal Toolchain. Run the **Haste** scheme:
   - **Physical iPhone:** Choose a signing team and enable Developer Mode on the phone. Use the same Wi-Fi as the Mac, allow incoming connections to Haste through the Mac firewall and grant Local Network access on iPhone. Tap **Pair a Mac** and select the Mac by name.
   - **Simulator:** Run `cargo dev --settings` and enable pairing in Haste Dev instead. Choose **Pair a Mac → Haste Dev (Simulator)**. For sample data without a Mac connection, run the **Haste Preview** scheme.
3. Confirm the matching codes on both devices. Hold the phone’s pill, ask “Haste, what can you do?” and release to send. Tap a suggestion to run it. To check speech first, tap the **Settings** gear on iPhone and turn on **Review before sending**. Typed drafts still need **Send**.

Tap the pill to start a recording that can continue outside Haste. Long-press the Dynamic Island or use the Lock Screen to stop or cancel. You’ll see microphone levels and status there, not your words or the reply.

The Brave tab shortcut appears when [Haste Tabs](browser-setup.md#pair-a-browser) is ready in one Brave profile and the Mac allows the action. Check its status in the iPhone’s **Settings**. Choose what else to allow under **iPhone → Allowed on this iPhone** on the Mac:

- **App control** lets you open, show and minimize apps.
- **Profile** shares your Mac’s activity totals, most-used apps and personal vocabulary when you open **Settings → Profile** on iPhone or **Profile** in the unfolded Duo sidebar. It’s off by default.
- **Dictation** uses the Mac field selected before recording. On iPhone, start with “Haste” for a command regardless of the desktop wake word setting. Haste checks the field and selection again before inserting. It never submits the text. Typed requests stay commands unless you start with “Dictate”.
- **Remote controls** shows apps, displays and task status. Tap the speaker on Remote to adjust Mac volume with the slider, ±10 points or mute. You can also control playback or arrange a window. Window layout and dictation require Accessibility for the Mac app you paired.
- **Desktop intelligence** lets you ask questions through the Mac’s provider and request desktop tasks. **Send** submits a request, not an approval. Only the Mac can approve actions or steer running tasks.

![Haste Remote on an unfolded iPhone Duo hears “Haste, split Calendar left.” On the paired Mac, Calendar moves to the left half of the screen while the editor keeps focus.](../assets/haste-remote.svg)

## Using the remote

Before pairing, tap the Mercury pill to test the microphone. Tap again to stop and see if Haste heard sound. This check runs for up to 30 seconds without transcribing or sending anything.

After pairing, tap to start and tap again to send, or hold the pill while speaking and release to send. Slide up and release to cancel. The hare slides left as the pill opens to reveal the 27 × 7 voice matrix. Tap the **Settings** gear at the top right on iPhone and turn on **Review before sending** to edit speech first. Settings also shows what the Mac allows and lets you forget it. Typed drafts require **Send**. Shortcuts and examples run on tap. Silence, cancellation and unfinished recognition never send a request automatically.

Tap to start if you want to switch apps while speaking. Long-press the Dynamic Island or use the Lock Screen to **Stop** or **Cancel**. Unlock the phone if prompted. Stop follows **Review before sending**; return to Haste to edit a draft. Cancel discards the recording. A hold interrupted by switching apps cancels instead. The Island shows the Mac name, microphone levels and status, never your words or the reply. Approvals still happen on the Mac. Reopen Haste to check a long-running request.

Use the same pill for commands, questions and dictation. In **iPhone → Allowed on this iPhone** on the Mac, turn on the permissions you want:

- **Dictation** works without an AI provider or browser setup. Allow Accessibility for Haste on the Mac, click in an editable field and speak. “Open Spotify” inserts those words instead of launching Spotify. For any command or question below, start with “Haste” while editing, as in “Haste, open Spotify”. Outside a field, speak built-in commands and questions normally. Start broader tasks with “Haste” so a missed text box won’t turn a draft into an approval request. Typed requests and tapped shortcuts or examples remain commands. Start a typed or spoken request with “Dictate” to force insertion, for example “Dictate Haste, open Spotify”.
  If the browser reports only a page or window, Haste waits briefly for the field. If it still can't identify the control, it stops rather than sending the speech as a command.
  Haste checks the original field, text and available selection before inserting one line. Some web editors need **Settings → Voice → Text insertion → Allow clipboard access** on Mac. Haste sends Paste only to the verified app and restores the previous clipboard unless another copy intervenes. It never presses Return or edits a protected field. If the field changes, the connection drops or three minutes pass, start again.
- **App control** lets you say “Open Spotify”, “Show Spotify” or “Minimize Spotify”. Open and Show bring the app forward, restoring its window if needed. Enable **Remote controls** as well to use the Apps list.
- **Profile** lets this iPhone read your Mac’s retained word count, estimated time saved, successful tasks, top apps by task count and personal vocabulary. Turn it on separately, then tap **Settings → Profile** on iPhone or **Profile** at the bottom of the unfolded Duo sidebar. Device status is available without sharing statistics. Edit vocabulary on the Mac. No task or dictation history is sent, and the phone clears the profile when you leave it or disconnect.

In Simulator, choose **Device → Sound → Sound Input → System** to use the Mac’s microphone. Click the pill and allow microphone access when prompted. Some runtimes report that English speech is installed but cannot load it. In that case the matrix still responds to sound, and you can type commands.

For offline voice commands on Apple silicon, download Haste Voice in Haste Dev and run `tools/ios-simulator-voice.sh` from the repo root (requires CMake and jq). Then clean the Xcode build folder and run the Debug app again. The script prepares Parakeet under `target/ios-voice` for this checkout. Simulator transcribes up to 30 seconds locally when you stop. Neither the model nor the library ships in the iPhone app.

Try “Hello”, “Can you hear me?” or “Who are you?” without signing in. Ask **“What can you do?”** for examples based on your Mac’s permissions. Replies appear under the pill. Dismiss with × or use **Edit** to revise a blocked command before sending again.

The **Brave tab** shortcut and Discover example appear only when the Mac allows the action and Haste Tabs is connected in one Brave profile. Check the status in iPhone **Settings**. For **“Open one new tab in Brave”**, set up **Browser → Advanced → Background tabs** on the Mac. Haste verifies the new inactive tab without switching tabs or bringing Brave forward. Dictation and website chat don’t need Haste Tabs.

**Remote controls** grants access to:

- **Apps and displays.** Ask “What’s running?” for app icons and window counts. Tap a group to see windows and available actions. Copies with the same name share one tile. “How many displays?” shows the arrangement, resolutions and the display with the front app’s top visible window. No screenshots or window titles.
- **Window layout.** Select an app or say “Center Calendar” or “Split Calendar left”. Use the name shown in Apps. Active and minimized windows work too. If the app has several windows, select one on the Mac and say “Split this window left”. Window placement requires Accessibility on the Mac.
- **Playback and speakers.** Ask “What’s playing?” or expand Spotify or Music in Apps. An open player can share the current track and cover while its card is visible if Haste already has Mac Automation access. Apple Music artwork comes from the Mac; Spotify covers load from Spotify’s image service on iPhone. Try “Pause Spotify” or “Resume Apple Music”.
- **Mac volume.** Tap the speaker on Remote to open the controls under the hare. Drag the slider and release to set the volume, tap **−** or **+** for 10-point steps, or tap the speaker to mute or unmute. Tap outside to close. “Volume down” and “Volume up” also work by voice. Only the Mac’s output changes.
- **Tasks.** See whether a Haste task is running, paused or waiting for approval. Task text and approval details stay on the computer. Respond on the Mac.

**Desktop intelligence** is independent of the other permissions. It adds:

- **Questions.** Ask “What is a mutex?” then speak a follow-up or tap **Tell me more**. Expand, collapse or copy the answer under the pill. Haste uses the provider signed in on the Mac. No phone login, desktop context, tools or History entry. Follow-ups use only this phone’s last three exchanges for up to three minutes. A command clears that context.
- **Website chat.** After [Mac browser setup](browser-setup.md#pair-a-browser), try “Ask Grok about Rust”, “Send that in ChatGPT”, or “Clear the message in Grok”. Approve the exact text on Mac. “Show me the response from Grok” asks the Mac to share the latest finished answer with the phone. “Read me the response from Grok” also reads it aloud on an active iPhone. These commands don’t need a Haste AI account. Website replies aren’t saved to Haste History or used for follow-up questions.
- **Desktop tasks.** Closing a named window, quitting an app or closing tabs asks for that action on the Mac. Broader tasks ask before checking desktop context or using a model. The Mac’s task limits, exclusions and action approvals still apply. The phone shows when approval is needed and receives a completion notice, not private task details. It cannot approve or steer another task.

A blocked or failed control never retries through an agent. A lost reply is not proof of failure. Check the result before trying again.

## iPhone Duo and standard iPhone

Keep the SwiftUI and Metal project in `ios/` in this repository. Build with the **iOS 27.1 SDK or later** and install Xcode’s Metal Toolchain. Use native type and Liquid Glass controls with Haste’s dark materials and iridescent colors. Desktop UI continues to use Inter.

| Layout | Experience |
| --- | --- |
| Standard iPhone | Computer and connection, voice control, latest result and quick access to the computer. No permanent text field. |
| Duo closed · 466 × 678 pt | Microphone first. Keep the draft, Send and Cancel reachable with the keyboard visible. |
| Duo open · 951 × 669 pt | Persistent left sidebar for Remote, Apps, Displays, Tasks and Profile. Discover shows examples side by side at standard text sizes. |

Both Duo displays are required. These [full-screen sizes](https://randyventures.com/blog/iphone-duo-screen-sizes-and-layout-notes-for-developers/) are references, not fixed frames. Adapt to window size, safe areas, keyboard, rotation and Dynamic Type. [Folding or unfolding](https://developer.apple.com/iphone-duo/prepare/) must preserve connection, selection, draft and in-flight request. Never repeat an action on resize.

On both Duo displays, the vertical Dynamic Island uses a steady three-droplet symbol while a request runs. Standard iPhones can show the moving symbol. The animation inside Haste is the same on both.

## Connection and privacy

- Sharing is off by default. Discovery via Bonjour does not grant access. Use TLS from the first exchange and confirm the same code on both devices. Store credentials in the platform keychains.
- **iPhone** in the Mac sidebar shows name, model, connection and last seen. Existing pairings gain no new permissions automatically. Changing a permission stops outstanding work, clears phone follow-ups and reconnects with the new access. Either side can forget the pairing.
- The iPhone looks for the paired Mac again when you reopen Haste or the connection drops. If Haste Dev was updated, turn on **Share this Mac** once under **iPhone**. Future restarts restore sharing when Keychain allows it without a prompt.
- If the Mac appears but won’t connect, check **System Settings → Network → Firewall → Options**. Allow incoming connections for the copy of Haste you’re running. Keep the firewall enabled. Check Local Network access on iPhone and use the same non-guest Wi-Fi.
- Audio and partial transcripts stay on iPhone. Only submitted speech or typed requests go to the Mac. Never forward provider credentials or log private text or tokens. Refresh desktop information only while the remote is active. Clear it on disconnect.
- Each request has a unique ID. On reconnect ask for that result, not another execution. Report unknown if the outcome cannot be recovered.

## Testing

Follow the [desktop and iPhone development flow](../AGENTS.md#desktop-and-iphone-development-flow). For layout and interaction work, run the **Haste Preview** scheme in Device Hub. It uses sample computer data and simulated results without a desktop server. A successful preview action does not mean the Mac did anything.

Tap **Preview** beside the gear and choose **Listening** to try the matrix without using the microphone. Go Home to see the system Island. Choose **Task card** or **Answer** to expand the pill, or **Idle** to reset. The regular pill still uses the microphone.

Use Haste Dev and Xcode Simulator for daily checks. Pair a standard iPhone and the [Duo simulator in Device Hub](https://developer.apple.com/documentation/xcode/interacting-with-your-app-in-device-hub) in turn. Choose **Haste Dev (Simulator)** for the same-Mac connection.

1. Test with Remote controls off, then on. Compare Apps, Displays and Tasks with the real Mac. Exclude an app, lock the Mac and revoke access. Check that no stale desktop information remains.
2. Open a draft, fold and unfold with the keyboard up, send once and fold again. Check the result, including after reconnecting. Repeat with large text and Reduce Motion.
3. Leave an editor in front. Check a background layout, media playback and a new Brave tab against the actual window, player and tab. The editor must keep focus. Try an ambiguous window and a missing player; neither may launch or focus an app.
4. Compare greetings, Discover, a general question and a follow-up with desktop Haste. Toggle Desktop intelligence independently of Remote controls. Decline a task on the Mac and revoke access during another approval. Neither request should execute.
5. On a physical iPhone, choose a signing team in Xcode, enable [Developer Mode](https://developer.apple.com/documentation/xcode/enabling-developer-mode-on-a-device), install and unplug. Test local network discovery and revocation over Wi-Fi, microphone and speech denial, silence, cancellation, live frequency response and recognition with the desktop microphone off.
6. With Dictation enabled, say “Open Spotify” into a disposable Mac draft. Check exactly one insertion and no launch or submission. Switch fields during review, cancel, disconnect and revoke access in separate runs. None should insert text or run a command. With App control enabled and Spotify minimized, say “Haste, open Spotify”: its window should come forward.
7. Tap the speaker on Remote. Compare the percentage with Mac output, drag and release, tap − and +, then mute and unmute. Check that the drawer stays open, tap outside and reopen it. No task should appear in History.
8. Start a tap recording and switch apps. Test Stop and Cancel separately from the Island and Lock Screen. Repeat with review enabled and with the Mac disconnected. Never send a cancelled draft or repeat a request.

## Planned

[Haste Anywhere](next-steps.md#iphone-remote) targets Mac and Windows access away from home, task continuation and optional phone approvals. Recording shortcuts, StandBy and task alerts are later work. None of these plans changes existing pairing permissions.
