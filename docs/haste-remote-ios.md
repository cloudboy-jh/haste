# Haste for iPhone

[Set up Haste on iPhone](../README.md#try-haste-for-iphone-development) as a microphone and remote for a Mac on the same network. Open it to speak or check the computer, not to choose an agent or start a chat. No provider account, Compi installation or desktop microphone required.

[Product spec](../spec.md) · [Desktop control rules](control-layer-plan.md) · [Implementation checklist](next-steps.md#iphone-remote)

## Using the remote

Before pairing, tap the Mercury pill to test the microphone. Tap again to stop and see if Haste heard sound. This check runs for up to 30 seconds without transcribing or sending anything.

After pairing, tap to start and tap again to send, or hold the pill while speaking and release to send. Slide up and release to cancel. The hare slides left as the pill opens to reveal the 27 × 7 voice matrix. Turn on **Review before sending** in voice settings to edit every transcript first. Typed drafts and shortcuts always require **Send**. Silence, cancellation and unfinished recognition never send a request automatically.

In Simulator, choose **Device → Sound → Sound Input → System** to use the Mac’s microphone. Click the pill and allow microphone access when prompted. Some runtimes report that English speech is installed but cannot load it. In that case the matrix still responds to sound, and you can type commands.

For offline voice commands on Apple silicon, download Haste Voice in Haste Dev and run `tools/ios-simulator-voice.sh` from the repo root (requires CMake and jq). Then clean the Xcode build folder and run the Debug app again. The script prepares Parakeet under `target/ios-voice` for this checkout. Simulator transcribes up to 30 seconds locally when you stop. Neither the model nor the library ships in the iPhone app.

Try “Hello”, “Can you hear me?” or “Who are you?” without signing in. Ask **“What can you do?”** for examples based on your Mac’s permissions. Tap an example to review it. Replies appear under the pill. Dismiss with × or use **Edit** to revise a blocked command before sending again.

Pairing alone lets you request **“Open one new tab in Brave”**. This requires browser access and Haste Tabs in one authorized profile. Haste verifies the new inactive tab without switching tabs or bringing Brave forward.

For more, turn on **Settings → Devices → Remote controls** for this iPhone on your Mac. This grants access to:

- **Apps and displays.** Ask “What’s running?” for app icons and window counts. Tap a group to see windows and available actions. Copies with the same name share one tile. “How many displays?” shows the arrangement, resolutions and the display with the front app’s top visible window. No screenshots or window titles.
- **Window layout.** Select an app or say “Center Calendar” or “Split Calendar left”. Use the name shown in Apps. The window must be unambiguous, visible and in the background. Window placement requires Accessibility on the Mac.
- **Playback and speakers.** Ask “What’s playing?” or expand Spotify or Music in Apps. An open player can share the current track and cover while its card is visible if Haste already has Mac Automation access. Apple Music artwork comes from the Mac; Spotify covers load from Spotify’s image service on iPhone. Try “Pause Spotify”, “Resume Apple Music” or “Mute speakers”. Speaker commands change system output, not the microphone.
- **Tasks.** See whether a Haste task is running, paused or waiting for approval. Task text and approval details stay on the computer. Respond on the Mac.

**Settings → Devices → Desktop intelligence** is independent of Remote controls and starts off. It adds:

- **Questions.** Ask “What is a mutex?” then speak a follow-up or tap **Tell me more** to review it. Expand, collapse or copy the answer under the pill. Haste uses the provider signed in on the Mac. No phone login, desktop context, tools or History entry. Follow-ups use only this phone’s last three exchanges for up to three minutes. A command clears that context.
- **Desktop tasks.** Request an app, browser or agent task. The Mac shows the request for approval before checking desktop context or starting work. Its usual task limits, app exclusions and action approvals still apply. The phone shows when approval is needed and receives a completion notice, not private task details. It cannot approve, dictate into a Mac field or steer another task.

A blocked or failed control never retries through an agent. A lost reply is not proof of failure. Check the result before trying again.

## iPhone Duo and standard iPhone

Keep the SwiftUI and Metal project in `ios/` in this repository. Build with the **iOS 27.1 SDK or later** and install Xcode’s Metal Toolchain. Use native type and Liquid Glass controls with Haste’s dark materials and iridescent colors. Desktop UI continues to use Inter.

| Layout | Experience |
| --- | --- |
| Standard iPhone | Computer and connection, voice control, latest result and quick access to the computer. No permanent text field. |
| Duo closed · 466 × 678 pt | Microphone first. Keep the draft, Send and Cancel reachable with the keyboard visible. |
| Duo open · 951 × 669 pt | Persistent left sidebar for Remote, Apps, Displays and Tasks. Use the rest of the screen for voice, results or the selected controls. |

Both Duo displays are required. These [full-screen sizes](https://randyventures.com/blog/iphone-duo-screen-sizes-and-layout-notes-for-developers/) are references, not fixed frames. Adapt to window size, safe areas, keyboard, rotation and Dynamic Type. [Folding or unfolding](https://developer.apple.com/iphone-duo/prepare/) must preserve connection, selection, draft and in-flight request. Never repeat an action on resize.

## Connection and privacy

- Sharing is off by default. Discovery via Bonjour does not grant access. Use TLS from the first exchange and confirm the same code on both devices. Store credentials in the platform keychains.
- **Settings → Devices** shows name, model, connection and last seen. Existing pairings gain neither permission automatically. Changing either permission stops outstanding work, clears phone follow-ups and reconnects the phone with its new access. Either side can forget the pairing.
- Audio and partial transcripts stay on iPhone. Only submitted commands cross the network. Never forward provider credentials or log private text or tokens. Refresh desktop information only while the remote is active. Clear it on disconnect.
- Each request has a unique ID. On reconnect ask for that result, not another execution. Report unknown if the outcome cannot be recovered.

## Testing

Use Haste Dev and Xcode Simulator for daily checks. Pair a standard iPhone and the [Duo simulator in Device Hub](https://developer.apple.com/documentation/xcode/interacting-with-your-app-in-device-hub) in turn. Choose **Haste Dev (Simulator)** for the same-Mac connection.

1. Test with Remote controls off, then on. Compare Apps, Displays and Tasks with the real Mac. Exclude an app, lock the Mac and revoke access. Check that no stale desktop information remains.
2. Open a draft, fold and unfold with the keyboard up, send once and fold again. Check the result, including after reconnecting. Repeat with large text and Reduce Motion.
3. Leave an editor in front. Check a background layout, media playback and a new Brave tab against the actual window, player and tab. The editor must keep focus. Try an ambiguous window and a missing player; neither may launch or focus an app.
4. Compare greetings, Discover, a general question and a follow-up with desktop Haste. Toggle Desktop intelligence independently of Remote controls. Decline a task on the Mac and revoke access during another approval. Neither request should execute.
5. On a physical iPhone, choose a signing team in Xcode, enable [Developer Mode](https://developer.apple.com/documentation/xcode/enabling-developer-mode-on-a-device), install and unplug. Test local network discovery and revocation over Wi-Fi, microphone and speech denial, silence, cancellation, live frequency response and recognition with the desktop microphone off.

Windows, multiple computers and controls for existing tasks are future work. Compi is one possible integration, not the organizing principle. Distribute the iPhone app separately from desktop releases.
