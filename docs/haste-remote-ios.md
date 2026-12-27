# Haste for iPhone

[Set up Haste on iPhone](#try-haste-for-iphone-development) as a microphone and remote for a Mac on the same network. Open it to speak or check the computer, not to choose an agent or start a chat. No provider account, Compi installation or desktop microphone required.

**0.3.0 candidate:** Use the matching Mac and iPhone apps, including the Live Activity extension (iPhone build 19). Install the phone app from Xcode. Updating the Mac does not update the phone. Existing pairings keep their permissions.

[Product spec](../spec.md) · [Getting started](getting-started.md) · [Desktop control rules](control-layer-plan.md) · [Roadmap](next-steps.md#iphone-remote)

## Try Haste for iPhone (development)

The iPhone app is a separate Xcode install, not part of the desktop download. Use the [v0.2.1 source](https://github.com/cloudboy-jh/haste/tree/v0.2.1) with Haste 0.2.1 on your Mac. Pair one iPhone with one Mac on the same network.

1. In Haste on Mac, choose **iPhone → Share this Mac → Pair iPhone**. If you’re already paired, leave sharing on. Haste and Haste Dev have separate pairings.
2. Open `ios/Haste.xcodeproj` in Xcode with the iOS 27.1 SDK or later and the Metal Toolchain. Run the **Haste** scheme:
   - **Physical iPhone:** Choose a signing team and enable Developer Mode on the phone. Use the same Wi-Fi as the Mac, allow incoming connections to Haste through the Mac firewall and grant Local Network access on iPhone. Tap **Pair a Mac** and select the Mac by name.
   - **Simulator:** Run `cargo dev --settings` and enable pairing in Haste Dev instead. Choose **Pair a Mac → Haste Dev (Simulator)**. For sample data without a Mac connection, run the **Haste Preview** scheme.
3. Confirm the matching codes on both devices. Hold the phone’s pill, slide right for Command if Dictation is enabled, ask “What can you do?” and release to send. Tap a suggestion to run it. To check speech first, open **More → Settings** and turn on **Review before sending**. Typed drafts still need **Send**.

Tap the pill to start a recording that can continue outside Haste. Long-press the Dynamic Island or use the Lock Screen to stop or cancel. You’ll see microphone levels and status there, not your words or the reply.

The Brave tab shortcut appears when [Haste Tabs](browser-setup.md#pair-a-browser) is ready in one Brave profile and the Mac allows the action. Check its status in the iPhone’s **Settings**. Choose what else to allow under **iPhone → Allowed on this iPhone** on the Mac:

- **View Activity** shares session labels, projects, models, workers, milestones, reported test counts, optional pull request links and Haste request status while connected. It doesn't share dictation, chat history or the Mac process list.
- **Direct work** adds follow-ups, answers to specific preference questions and Stop where the session allows it. It requires View Activity. It doesn't approve tools, commands or releases.
- **App control** lets you open, show and minimize apps.
- **Profile** shares your Mac’s activity totals, most-used apps and personal vocabulary when you open **More → Profile**. It’s off by default.
- **Dictation** makes the pill type into the Mac field selected before recording. Slide right on the pill for a command or question. Haste checks the field and selection again before inserting. It never submits the text. Typed requests stay commands unless you start with “Dictate”.
- **Remote controls** shows apps, displays and task status in Machines. Tap **Machines** in the dock to adjust Mac volume with the slider, ±10 points or mute. You can also control playback or arrange a window. Window layout and dictation require Accessibility for the Mac app you paired.
- **Desktop intelligence** lets you ask questions through the Mac’s provider and request desktop tasks. **Send** submits a request, not an approval. Only the Mac can approve actions or steer running tasks.

![Haste Remote on an unfolded iPhone Duo hears “Haste, split Calendar left.” On the paired Mac, Calendar moves to the left half of the screen while the editor keeps focus.](../assets/haste-remote.svg)

## Using the remote

Before pairing, tap the Mercury pill to test the microphone. Tap again to stop and see if Haste heard sound. This check runs for up to 30 seconds without transcribing or sending anything.

After pairing, tap to start and tap again to send, or hold the pill while speaking and release to send. Slide up and release to cancel. The hare slides left as the pill opens to reveal the 27 × 7 voice matrix. Open **More → Settings** and turn on **Review before sending** to edit speech first. Settings also shows what the Mac allows and lets you forget it. Typed drafts require **Send**. Shortcuts and examples run on tap. Silence, cancellation and unfinished recognition never send a request automatically.

Slide right on the pill to switch to **Command**, even mid-sentence. The whole recording goes with you. The hare and dots turn purple and silver, including on the Island and Lock Screen. Commands don’t show live words. During dictation, the latest words appear beside the pearl hare and dots once the Mac confirms a writable field. Turn off **Settings → Show live words** to hide them. If the Mac can’t confirm the field, **Not inserted on Mac** shows your words and the reason. Click in a writable Mac field, tap **Check Mac field**, then **Insert on Mac**. Checking alone never sends anything. Tap **Edit** only if you want to change the words.

Tap to start if you want to switch apps while speaking. Long-press the Dynamic Island or use the Lock Screen to **Stop** or **Cancel**. Unlock the phone if prompted. Stop follows **Review before sending**; return to Haste to edit a draft. Cancel discards the recording. A hold interrupted by switching apps cancels instead. The Island shows the Mac name, microphone levels and status, never your words or the reply. Approvals still happen on the Mac. Reopen Haste to check a long-running request.

Use the same pill for commands, questions and dictation. In **iPhone → Allowed on this iPhone** on the Mac, turn on the permissions you want:

- **Dictation** works without an AI provider or browser setup. Allow Accessibility for Haste on the Mac, click in an editable field and speak. Even “Haste, open Spotify” inserts those words. Without a field, your words stay on the phone. Slide right for commands. When Dictation is off, the pill says **Command** and no swipe is needed. Shortcuts and examples remain commands. Start a typed request with “Dictate” to force insertion.
  If the browser reports only a page or window, Haste waits briefly for the field. If it still can't identify the control, it stops rather than sending the speech as a command.
  Haste checks the original field, text and available selection before inserting one line. Some web editors need **Settings → Voice → Text insertion → Allow clipboard access** on Mac. Haste sends Paste only to the verified app and restores the previous clipboard unless another copy intervenes. It never presses Return or edits a protected field. If the field changes, the connection drops or three minutes pass, start again.
- **App control** lets you say “Open Spotify”, “Show Spotify” or “Minimize Spotify”. Open and Show ask macOS to bring the app forward, restoring its window if needed. Haste confirms the app is running even if you immediately switch away. Enable **Remote controls** as well to use the Apps list.
- **Profile** lets this iPhone read your Mac’s retained word count, estimated time saved, successful tasks, top apps by task count and personal vocabulary. Turn it on separately, then tap **More → Profile**. Device status is available without sharing statistics. Edit vocabulary on the Mac. No task or dictation history is sent, and the phone clears the profile when you leave it or disconnect.

In Simulator, choose **Device → Sound → Sound Input → System** to use the Mac’s microphone. Click the pill and allow microphone access when prompted. Some runtimes report that English speech is installed but cannot load it. In that case the matrix still responds to sound, and you can type commands.

For offline voice commands on Apple silicon, download Haste Voice in Haste Dev and run `tools/ios-simulator-voice.sh` from the repo root (requires CMake and jq). Then clean the Xcode build folder and run the Debug app again. The script prepares Parakeet under `target/ios-voice` for this checkout. Simulator transcribes up to 30 seconds locally. Neither the model nor the library ships in the iPhone app.

Try “Hello”, “Can you hear me?” or “Who are you?” without signing in. Ask **“What can you do?”** for examples based on your Mac’s permissions. Replies appear under the pill. Dismiss with × or use **Edit** to revise a blocked command before sending again.

The **Brave tab** shortcut and Discover example appear only when the Mac allows the action and Haste Tabs is connected in one Brave profile. Check the status in iPhone **Settings**. For **“Open one new tab in Brave”**, set up **Browser → Advanced → Background tabs** on the Mac. Haste verifies the new inactive tab without switching tabs or bringing Brave forward. Dictation and website chat don’t need Haste Tabs.

**Remote controls** grants access to:

- **Apps and displays.** Ask “What’s running?” for app icons and window counts. Tap a group to see windows and available actions. Copies with the same name share one tile. “How many displays?” shows the arrangement, resolutions and the display with the front app’s top visible window. No screenshots or window titles.
- **Window layout.** Select an app or say “Center Calendar” or “Split Calendar left”. Use the name shown in Apps. Active and minimized windows work too. If the app has several windows, select one on the Mac and say “Split this window left”. Window placement requires Accessibility on the Mac.
- **Playback and speakers.** Ask “What’s playing?” or expand Spotify or Music in Apps. An open player can share the current track and cover while its card is visible if Haste already has Mac Automation access. Apple Music artwork comes from the Mac; Spotify covers load from Spotify’s image service on iPhone. Try “Pause Spotify” or “Resume Apple Music”.
- **Mac volume.** Tap **Machines** in the dock. Drag the slider, tap the left speaker to mute or unmute, or tap the right speaker for 10-point steps. Tap outside to close. “Volume down” and “Volume up” also work by voice. Only the Mac’s output changes.
- **Tasks.** See whether a Haste task is running, paused or waiting for approval. Task text and approval details stay on the computer. Respond on the Mac.

**Desktop intelligence** is independent of the other permissions. It adds:

- **Questions.** Ask “What is a mutex?” then speak a follow-up or tap **Tell me more**. Expand, collapse or copy the answer under the pill. Haste uses the provider signed in on the Mac. No phone login, desktop context, tools or History entry. Follow-ups use only this phone’s last three exchanges for up to three minutes. A command clears that context.
- **Website chat.** After [Mac browser setup](browser-setup.md#pair-a-browser), try “Ask Grok about Rust”, “Send that in ChatGPT”, or “Clear the message in Grok”. Approve the exact text on Mac. “Show me the response from Grok” asks the Mac to share the latest finished answer with the phone. “Read me the response from Grok” also reads it aloud on an active iPhone. These commands don’t need a Haste AI account. Website replies aren’t saved to Haste History or used for follow-up questions.
- **Desktop tasks.** Closing a named window, quitting an app or closing tabs asks for that action on the Mac. Broader tasks ask before checking desktop context or using a model. The Mac’s task limits, exclusions and action approvals still apply. The phone shows when approval is needed and receives a completion notice, not private task details. It cannot approve or steer another task.

A blocked or failed control never retries through an agent. A lost reply is not proof of failure. Check the result before trying again.

## iPhone Duo and standard iPhone

Keep the SwiftUI and Metal project in `ios/` in this repository. Build with the **iOS 27.1 SDK or later** and install Xcode’s Metal Toolchain. Mercury follows the phone’s appearance: Pearl in light mode, Obsidian in dark mode. Command stays purple and silver. Desktop UI continues to use Inter.

| Layout | Experience |
| --- | --- |
| Standard iPhone | Swipe through shared work inside Mercury, below the hare. Tap a task to open it in Activity. |
| Duo closed · 466 × 678 pt | See one task at a time. Drafts, Send and Cancel stay reachable with the keyboard visible. |
| Duo open · 951 × 669 pt | Home shows other work beside Mercury. In Activity, scroll the list beside the selected task. Machines puts controls beside sessions and displays. |

**Automatic** places navigation below the clock on closed Duo and at the bottom on open Duo and standard iPhone. Choose **More → Settings → Navigation** to keep it on the **Side** or **Bottom** instead. Tap **Machines** for playback, volume, running apps, Brave controls and **Type**. Tap outside to close. Swipe up on **Machines** or tap **Machines ↗** in the remote for the full view.

Home shows up to two workers on a running task. For a two-choice question, select an option and tap **Send answer**. Folding Duo never sends your selection. Tap the task title for the full review. After dictation, **Copy** is available on the result when **Show live words** is on.

**More** also contains History, Discover and Profile. History shows recent shared work, not the Mac’s private dictation log. Progress appears only when the source reports multiple steps. Expand Workers to see who is involved.

Both Duo displays are required. These [full-screen sizes](https://randyventures.com/blog/iphone-duo-screen-sizes-and-layout-notes-for-developers/) are references, not fixed frames. Adapt to window size, safe areas, keyboard, rotation and Dynamic Type. [Folding or unfolding](https://developer.apple.com/iphone-duo/prepare/) must preserve connection, selection, draft and in-flight request. Never repeat an action on resize.

On both Duo displays, the vertical Dynamic Island uses a steady three-droplet symbol while a request runs. Standard iPhones can show the moving symbol. The animation inside Haste is the same on both.

## Connection and privacy

- Sharing is off by default. Discovery via Bonjour does not grant access. Use TLS from the first exchange and confirm the same code on both devices. Store credentials in the platform keychains.
- **iPhone** in the Mac sidebar shows name, model, connection and last seen. Existing pairings gain no new permissions automatically. Changing a permission stops outstanding work, clears phone follow-ups and reconnects with the new access. Either side can forget the pairing.
- The iPhone looks for the paired Mac again when you reopen Haste or the connection drops. If Haste Dev was updated, turn on **Share this Mac** once under **iPhone**. Future restarts restore sharing when Keychain allows it without a prompt.
- If the Mac appears but won’t connect, check **System Settings → Network → Firewall → Options**. Allow incoming connections for the copy of Haste you’re running. Keep the firewall enabled. Check Local Network access on iPhone and use the same non-guest Wi-Fi.
- Audio and partial transcripts stay on iPhone. Only submitted speech or typed requests go to the Mac. Never forward provider credentials or log private text or tokens. Refresh desktop information only while the remote is active. Clear it on disconnect.
- Reconnecting checks the original request instead of sending it again. After a Mac restart, recent commands can return a status without the original answer. Dictation has no saved result. If Haste reports an unknown outcome, check the Mac before trying again.
- On the Mac, `haste activity` shows local request status without spoken words or replies. Clear task History to remove finished Activity entries. Clearing History doesn't let an old request run again.

### Away from Wi-Fi

Pair locally first. If both devices already use Tailscale, save your Mac’s Tailscale IP on the paired iPhone. Haste tries Bonjour first, then that address using the same Mac identity. Use port 48978 for Haste or 48979 for Haste Dev, for example `100.64.0.1:48979`. If the port was busy, check the actual listener with `lsof -nP -iTCP -sTCP:LISTEN -c haste -a`. No public port forwarding is needed. Receiving a push does not by itself make your Mac reachable.

### Private alerts for personal development builds

1. Enable **Push Notifications** for the explicit App ID `dev.haste.iphone`. Create a [sandbox APNs key](https://developer.apple.com/account/resources/keys/list) restricted to that topic. Keep its `.p8` file outside the repository and never include it in either app.
2. Run `haste push configure --key /path/to/AuthKey.p8 --key-id KEY_ID --team-id TEAM_ID` using the same Mac build and instance as your pairing. Restart that copy of Haste after changing or clearing the key. Use `haste push status` to check setup and `haste push clear` to remove it from Keychain.
3. Set `HASTE_PUSH=YES` on the Haste app target for a development-signed phone build. Default builds don’t need a push entitlement. Enable **View Activity** on Mac, then opt in to push alerts on iPhone and allow notifications.
4. Leave Haste running on an awake, unlocked Mac. Its window can be closed. Lock your iPhone and wait for an observed job to finish, fail or need input. You can also ask to be notified when a working group of identified workers finishes. A watch expires after 24 hours. A missing worker doesn’t count as finished.
5. Alerts group by task. They tell you what changed without including titles, questions, answers, models or machine names. Long-press and unlock to **Review**. **Follow up** opens an unsent draft only when the same session still accepts a reply. Try an old notification, revoke View Activity and disable notifications separately. Reopen the phone app to sync changes.
6. Track a working or waiting task from Activity to see status and counts on the Lock Screen and Dynamic Island. Tap to review after unlocking. If the status goes stale, reopen Haste to check the latest update. Stopping tracking does not stop the work.

## Testing

Follow the [desktop and iPhone development flow](../AGENTS.md#desktop-and-iphone-development-flow). For layout and interaction work, run the **Haste Preview** scheme in Device Hub. It uses sample computer data and simulated results without a desktop server. A successful preview action does not mean the Mac did anything.

Choose **Preview → Start walkthrough** to follow **Restore split panes**. Use **Preview → Next** to move through Plan, Build, Test, Blocked, Review and Finished at your own pace. Tap the card to inspect the workers, answer choices and follow-up. **Task steps** jumps to any stage without leaving the current Home or Activity view. **Activity** restores the full sample list. In Simulator, a preview Live Activity follows the steps while enabled.

Tap **Preview** in the header and choose **Listening** to see sample dictation without using the microphone. Slide right on the pill mid-sentence to check the switch, or choose **Preview → Command** to start there. Go to the iPhone Home Screen to see the system Island. Choose **Task card** or **Answer** to expand the pill, or **Idle** to reset. The regular pill uses the microphone when idle.

Choose **Work finished** or **Work blocked** to try an in-app alert. In Simulator, choose **Toggle work Live Activity** and go to the Home Screen to see sample progress in the Dynamic Island. Choose it again to stop. This preview uses no push credentials and won’t open a real task.

Use Haste Dev and Xcode Simulator for daily checks. Pair a standard iPhone and the [Duo simulator in Device Hub](https://developer.apple.com/documentation/xcode/interacting-with-your-app-in-device-hub) in turn. Choose **Haste Dev (Simulator)** for the same-Mac connection.

1. Test with Remote controls off, then on. Compare Apps, Displays and Tasks with the real Mac. Exclude an app, lock the Mac and revoke access. Check that no stale desktop information remains.
2. Open a draft, fold and unfold with the keyboard up, send once and fold again. Check the result, including after reconnecting. Repeat with large text and Reduce Motion.
3. Leave an editor in front. Check a background layout, media playback and a new Brave tab against the actual window, player and tab. The editor must keep focus. Try an ambiguous window and a missing player; neither may launch or focus an app.
4. Compare greetings, Discover, a general question and a follow-up with desktop Haste. Toggle Desktop intelligence independently of Remote controls. Decline a task on the Mac and revoke access during another approval. Neither request should execute.
5. On a physical iPhone, choose a signing team in Xcode, enable [Developer Mode](https://developer.apple.com/documentation/xcode/enabling-developer-mode-on-a-device), install and unplug. Test local network discovery and revocation over Wi-Fi, microphone and speech denial, silence, cancellation, live frequency response and recognition with the desktop microphone off.
6. With Dictation enabled, click in a disposable Mac draft. Tap the pill, say “Haste, open Spotify” and tap the pill to stop. Check exactly one literal insertion and no launch or submission. Repeat outside a field: the words should stay on the phone. Switch fields during review, cancel, disconnect and revoke access in separate runs. None should insert text or run a command. With App control enabled and Spotify minimized, slide right on the pill and say “Open Spotify”: its window should come forward. Repeat by tapping the pill and sliding right halfway through the phrase. Check that words disappear and nothing is typed.
7. Tap the speaker on Home. Compare the percentage with Mac output, drag and release, tap − and +, then mute and unmute. Check that the drawer stays open, tap outside and reopen it. No task should appear in History.
8. Start a tap recording and switch apps. Test Stop and Cancel separately from the Island and Lock Screen. Repeat with review enabled and with the Mac disconnected. Never send a cancelled draft or repeat a request.

## Test Activity and Machines (0.3.0)

1. Start work in Compi on the Mac. Open Home and select its card. Check that Activity shows the same project and agent. A terminal alone isn't a task. Look under Machines for idle sessions.
2. Enable **View Activity** for your paired phone. Open Haste on iPhone. Compare the same work on both devices. Without **Direct work**, you can see status but can't reply.
3. Enable **Direct work**. Select a ready session, record a follow-up and check the destination and text before sending. Fold Duo and reconnect. Check that the original session received one message. If the result is unknown, check the source before sending anything else. Compi questions and approvals stay in Compi.
4. To connect a standalone Mac terminal, start OMP with `omp -e /absolute/path/to/haste/tools/haste-omp.mjs`. Only use this on a trusted account: the extension accepts local requests from the same Mac user. Ask OMP to “Use haste_choice to ask whether I prefer Split or Inline.” Answer from one device and confirm the other can't answer again. Quit that OMP session to disconnect. Normal OMP permission prompts still require the terminal.
5. Open a task and expand its workers. The silver thread shows observed steps, not a percentage or a predicted plan. A violet ring means the task needs you, amber means it failed and a check means the turn finished. A check doesn't mean tests passed or anything shipped.
6. In a connected OMP terminal, ask OMP to run tests and use `haste_report` with the passed and failed counts. Only the current turn’s reported results appear. To also share GitHub pull request links, start that session with `HASTE_SHARE_PR=1` and ask OMP to include the PR link. Opening it leaves Haste.
7. To allow stopping just that terminal’s active turn, start OMP with `HASTE_ALLOW_STOP=1` before the `omp` command. Tap **Stop**, then **Stop turn**. Acknowledging the request isn't confirmation that work stopped. Check for cancellation in Activity. The phone also needs Direct work.
8. Check that revoking access removes private detail and a pending reply can't become dictation or a new command. Test alerts with Haste open.

Existing pairings gain no access automatically. See the [roadmap](next-steps.md#iphone-remote) for recording shortcuts, StandBy and physical device checks.
