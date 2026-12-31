# Haste for iPhone

[Set up Haste on iPhone](#try-haste-for-iphone-development) as a microphone and remote for a Mac or Windows PC on the same network. No provider account, Compi installation or desktop microphone is required for local controls.

**Development builds:** Use matching desktop and iPhone apps, including the Live Activity extension. Updating the desktop does not update the phone. Updating an existing pairing grants no new permissions.

[Product spec](../spec.md) · [Getting started](getting-started.md) · [Desktop control rules](control-layer-plan.md) · [Roadmap](next-steps.md#iphone-remote)

## Keep sharing after quitting

With **Share this Mac** or **Share this PC** on, quitting Haste stops desktop recording, shortcuts and desktop tasks. Keep the computer awake and unlocked. You can still see Activity and reply to supported Compi and OMP sessions with the permissions you already granted. Reopen the Mac app to use its dictation, app controls or desktop intelligence. A draft tied to a Mac text field needs a fresh recording after you quit.

Turn sharing off in **Settings → Devices** to disconnect. `haste host` runs the host without opening the desktop. After quitting the app, `haste host --stop` from the same build and profile stops sharing without changing permissions. The `cargo dev` runner stops its host on exit or rebuild.

## Add a Windows PC

Sharing and all phone permissions start off. You can view work without granting control or sharing file names.

1. On the PC, open **Settings → Devices**, turn on **Share this PC** and choose **Pair iPhone**. Use the same private network as the iPhone. Allow Haste on private networks if Windows prompts.
2. On iPhone Home, start pairing. If you already have a computer, tap its name to add another. Select the PC by name and confirm only if the codes match on both screens.
3. On the PC, enable **View Activity**. Start work in Haste or Compi. Check **Activity** on iPhone for live updates and **Machines** for idle sessions. **File names** optionally adds reported file names, not folders or contents.
4. Enable **Direct work** to follow up in a ready Compi session. Type or record a reply, check the PC, session and words, then tap **Send**. Folding Duo, changing the Home destination or reconnecting must not redirect or repeat a reply. If confirmation is lost, check Compi before sending again.

Direct work also allows stopping supported Haste work and dismissing results without deleting History. Answer Compi questions and approvals on the PC. Turning off **View Activity** clears the dependent permissions and disconnects the stream. **Forget iPhone** ends only this pairing.

**System uptime**, **System readings** (including uptime) and **Media and volume** work independently of Activity. Try “How long has this PC been running?” with uptime enabled. Check `haste trace list --source phone` and `haste trace show <id>` in the same desktop profile for the Windows destination and zero model calls. Remote dictation into PC fields is not available.

### Link a standalone OMP terminal on Windows

With the Windows host running, use PowerShell in your project. Set the first path to the **same** `haste.exe` as the host and the second to the extension in this checkout.

```powershell
$env:HASTE_OMP_BRIDGE = 'C:\\Apps\\Haste\\haste.exe'
omp -e C:\\src\\haste\\tools\\haste-omp.mjs
```

Use OMP’s `--resume <session-id>` to reopen a saved session with the extension. `haste work --json` shows the live sessions this profile can see. A terminal without the extension is not a reply target.

**View Activity** shares the linked session’s status. To send follow-ups or answer `haste_choice` preferences, enable **Direct work** and **OMP replies** for that iPhone. Turning off Direct work clears OMP replies. Tool approvals and sign-in stay in the terminal. To allow stopping an active turn, set `$env:HASTE_ALLOW_STOP = '1'` before launching OMP. Exit the linked terminal before replacing the Windows executable.

## Try Haste for iPhone (development)

The iPhone app is a separate Xcode install, not part of the desktop download. Use matching development builds on each Mac and your iPhone.

1. In Haste on Mac, choose **Settings → Devices → Share this Mac → Pair iPhone**. If you’re already paired, leave sharing on. Haste and Haste Dev have separate pairings.
2. Open `ios/Haste.xcodeproj` in Xcode with the iOS 27.1 SDK or later and the Metal Toolchain. Run the **Haste** scheme:
   - **Physical iPhone:** Choose a signing team and enable Developer Mode on the phone. Use the same Wi-Fi as the Mac, allow incoming connections to Haste through the Mac firewall and grant Local Network access on iPhone. Start pairing and select the Mac by name.
   - **Simulator:** Run `cargo dev --settings` and enable pairing in Haste Dev instead. Choose **Haste Dev (Simulator)**. For sample data without a Mac connection, run the **Haste Preview** scheme.
3. Confirm the matching codes on both devices. Hold Mercury on Home, ask “What can you do?” and release to send. To check speech first, open **More → Settings → Voice** and turn on **Review before sending**. Typed drafts still need **Send**.

Tap the computer name on Home to pair another computer or change where new tasks go. Each computer controls its own permissions. Swiping through tasks, opening a notification or replying to another computer doesn’t switch the destination.

With no active work, Home suggests shortcuts based on what you use on that Mac at this time of day. Tap one to edit it before sending. Only counts for built-in shortcuts are saved on the phone, not the words you said. Forgetting the Mac clears its counts.

When work is active, swipe below Mercury. Decisions come first. Tap a task to review it without leaving Home, or choose **View in Activity**. Filter Activity by machine to focus on one computer. **Clear results** asks which computer when needed and leaves History intact.

On an open Duo, select a task in **Activity** and tap the sidebar icon to give it the whole screen. Tap again to bring back the list without losing your choice or draft. Use **… → Close task** for the full list. **Answer sent** and **Follow-up sent** appear briefly after the original session accepts your reply. They don’t mean the work finished.

**Try again** reloads the selected answer without resending your request. **Copy answer** copies it on this iPhone only. Type or speak a follow-up below the answer. After a disconnect, check the restored draft and tap Send. If the session changed, Haste keeps your draft but won’t send it to another turn.

On Mac or Windows, turn on **View Activity → Agent answers** for this iPhone to read the latest completed response in an open task. It starts off, doesn’t require **Direct work** and turns off with **View Activity**. An answer can contain private details, including code or file names the agent mentions. Grant access only to a trusted phone. The **File names** switch controls the separate file list.

Look under **Recently finished**. The answer comes from a linked OMP terminal running the current extension or a compatible Compi daemon. Older versions, ended sessions and responses over 24 KiB may require checking the original session. Haste doesn’t fetch a transcript, put the answer in History or send it in a notification.

Tap the pill to start a recording that can continue outside Haste. Long-press the Dynamic Island or use the Lock Screen to stop or cancel. You’ll see microphone levels and status there, not your words or the reply.

The Brave tab shortcut appears when [Haste Tabs](browser-setup.md#pair-a-browser) is ready in one Brave profile and the Mac allows the action. Check its status in the iPhone’s **Settings → Devices**. Choose what else to allow in **Settings → Devices** on the Mac:

- **View Activity** shares session labels, projects, models, workers, milestones, reported test counts, optional pull request links and Haste request status while connected. It doesn't share dictation, chat history or the Mac process list.
- **File names** under **Advanced access** adds the names of files read or edited and reported line changes to task details. It starts off and requires View Activity. Turning off View Activity clears this permission. No folders, file contents or diffs are shared. Names stay out of History, notifications and the Lock Screen.
- **Direct work** lets you send follow-ups, answer shared questions, dismiss updates, clear results and stop work where the source allows it. It requires View Activity.
- **Review plans** lets this iPhone accept or decline plans and answer shared questions. Confirm to enable View Activity and Direct work together. Unlock to answer a plan from a notification or Live Activity. If the plan changed, review it again. Tool permissions, website messages and Strict approvals stay on Mac.
- **App control** lets you open, show and minimize apps.
- **Profile** shares your Mac’s activity totals, most-used apps and personal vocabulary when you open **More → Profile**. It’s off by default.
- **Dictation** enables **More → Dictate on Mac**. Select the Mac field before recording. Haste checks the field and selection again before inserting. It never submits the text. Typed requests stay commands unless you start with “Dictate”.
- **Remote controls** shows apps, displays and task status in Machines. Tap **Machines** in the dock to adjust Mac volume with the slider, ±10 points or mute. You can also control playback or arrange a window. Window layout and dictation require Accessibility for the Mac app you paired.
- **Desktop intelligence** lets you ask questions through the Mac’s provider and request desktop tasks. **Send** submits a request, not an approval.

![Haste Remote on an unfolded iPhone Duo hears “Haste, split Calendar left.” On the paired Mac, Calendar moves to the left half of the screen while the editor keeps focus.](../assets/haste-remote.svg)

## Using the remote

Before pairing, tap the Mercury pill to test the microphone. Tap again to stop and see if Haste heard sound. This check runs for up to 30 seconds without transcribing or sending anything.

After pairing, tap to start and tap again to send, or hold the pill while speaking and release to send. Slide up and release to cancel. The hare slides left as the pill opens to reveal the 27 × 7 voice matrix. Open **More → Settings → Voice** and turn on **Review before sending** to edit speech first. Settings also shows what the selected Mac allows and lets you forget it. Discover examples run on tap. Silence, cancellation and unfinished recognition never send a request automatically.

Slide right on the pill to switch to **Command**, even mid-sentence. The whole recording goes with you. The hare and dots turn purple and silver, including on the Island and Lock Screen. Commands don’t show live words. During dictation, the latest words appear beside the pearl hare and dots once the Mac confirms a writable field. Turn off **Settings → Show live words** to hide them. If the Mac can’t confirm the field, **Not inserted on Mac** shows your words and the reason. Click in a writable Mac field, tap **Check Mac field**, then **Insert on Mac**. Checking alone never sends anything. Tap **Edit** only if you want to change the words.

Tap to start if you want to switch apps while speaking. Long-press the Dynamic Island or use the Lock Screen to **Stop** or **Cancel**. Unlock the phone if prompted. Stop follows **Review before sending**; return to Haste to edit a draft. Cancel discards the recording. A hold interrupted by switching apps cancels instead. The Island shows status, never your words or the reply.

Use **Home** for commands and questions. Turn on **Remote controls** on the Mac for “What’s running on my Mac?” Under **Settings → Devices → Advanced access**, choose the other permissions you want:

- **Dictation** works without an AI provider or browser setup. Allow Accessibility for Haste on the Mac, click in an editable field and choose **More → Dictate on Mac**. Even “Haste, open Spotify” inserts those words. Without a field, your words stay on the phone. Home starts a command. Start a typed request with “Dictate” to force insertion.
  If the browser reports only a page or window, Haste waits briefly for the field. If it still can't identify the control, it stops rather than sending the speech as a command.
  Haste checks the original field, text and available selection before inserting one line. Some web editors need **Settings → Voice → Text insertion → Allow clipboard access** on Mac. Haste sends Paste only to the verified app and restores the previous clipboard unless another copy intervenes. It never presses Return or edits a protected field. If the field changes, the connection drops or three minutes pass, start again.
- **App control** lets you say “Open Spotify”, “Show Spotify” or “Minimize Spotify”. Open and Show ask macOS to bring the app forward, restoring its window if needed. Haste confirms the app is running even if you immediately switch away. Enable **Remote controls** as well to use the Apps list.
- **Profile** lets this iPhone read your Mac’s retained word count, estimated time saved, successful tasks, top apps by task count and personal vocabulary. Turn it on separately, then tap **More → Profile**. Device status is available without sharing statistics. Edit vocabulary on the Mac. No task or dictation history is sent, and the phone clears the profile when you leave it or disconnect.

In Simulator, choose **Device → Sound → Sound Input → System** to use the Mac’s microphone. Click the pill and allow microphone access when prompted. Some runtimes report that English speech is installed but cannot load it. In that case the matrix still responds to sound, and you can type commands.

For offline voice commands on Apple silicon, download Haste Voice in Haste Dev and run `tools/ios-simulator-voice.sh` from the repo root (requires CMake and jq). Then clean the Xcode build folder and run the Debug app again. The script prepares Parakeet under `target/ios-voice` for this checkout. Simulator transcribes up to 30 seconds locally. Neither the model nor the library ships in the iPhone app.

Try “Hello”, “Can you hear me?” or “Who are you?” without signing in. Ask **“What can you do?”** for examples based on your Mac’s permissions. Replies appear under the pill. Dismiss with × or use **Edit** to revise a blocked command before sending again.

The **Brave tab** shortcut and Discover example appear only when the Mac allows the action and Haste Tabs is connected in one Brave profile. Check the status in iPhone **Settings → Devices → Advanced access**. For **“Open one new tab in Brave”**, set up **Settings → Devices → Browser → Advanced → Background tabs** on the Mac. Haste verifies the new inactive tab without switching tabs or bringing Brave forward. Dictation and website chat don’t need Haste Tabs.

**Remote controls** grants access to:

- **Apps and displays.** Ask “What’s running?” for app icons and window counts. Tap a group to see windows and available actions. Copies with the same name share one tile. “How many displays?” shows the arrangement, resolutions and the display with the front app’s top visible window. No screenshots or window titles.
- **Mac status.** Ask “How long has my Mac been running?” or check CPU usage, RAM, storage, battery or network status. These are readings from the paired Mac, not the iPhone. No Desktop intelligence or AI account required.
- **Window layout.** Select an app or say “Center Calendar” or “Split Calendar left”. Use the name shown in Apps. Active and minimized windows work too. If the app has several windows, select one on the Mac and say “Split this window left”. Window placement requires Accessibility on the Mac.
- **Playback and speakers.** Ask “What’s playing?” or expand Spotify or Music in Apps. An open player can share the current track and cover while its card is visible if Haste already has Mac Automation access. Apple Music artwork comes from the Mac; Spotify covers load from Spotify’s image service on iPhone. Try “Pause Spotify” or “Resume Apple Music”.
- **Mac volume.** Tap **Machines** in the dock. Drag the slider, tap the left speaker to mute or unmute, or tap the right speaker for 10-point steps. Tap outside to close. “Volume down” and “Volume up” also work by voice. Only the Mac’s output changes.
- **Tasks.** Check the current step and review pending decisions in Activity. Dismiss hides the current update without stopping work. Clear results keeps History.

**Desktop intelligence** is independent of the other permissions. It adds:

- **Questions.** Ask “What is a mutex?” then speak a follow-up or tap **Tell me more**. Expand, collapse or copy the answer under the pill. Haste uses the provider signed in on the Mac. No phone login, desktop context, tools or History entry. Follow-ups use only this phone’s last three exchanges for up to three minutes. A command clears that context.
- **Website chat.** After [Mac browser setup](browser-setup.md#pair-a-browser), try “Ask Grok about Rust”, “Send that in ChatGPT”, or “Clear the message in Grok”. Approve the exact text on Mac. “Show me the response from Grok” asks the Mac to share the latest finished answer with the phone. “Read me the response from Grok” also reads it aloud on an active iPhone. These commands don’t need a Haste AI account. Website replies aren’t saved to Haste History or used for follow-up questions.
- **Desktop tasks.** By default the Mac asks before checking desktop context or using a model. With Review plans on, an explicit task can start planning without the current window. Review the proposal before it runs. The Mac’s task limits, exclusions and action approvals still apply.

A blocked or failed control never retries through an agent. A lost reply is not proof of failure. Check the result before trying again.

### Tasks to try in 0.4.1

With Desktop intelligence and Review plans enabled, start on Home and watch the same task in Activity. Closing the view doesn’t stop the task.

- **Connect GitHub.** Use a GitHub OAuth app with Device Flow enabled. Set the public `HASTE_GITHUB_CLIENT_ID` when building or launching the Mac app. Open GitHub on iPhone, enter the displayed code, then confirm the verified account. Haste saves read-only profile access on the Mac, not repository access. **Check GitHub** verifies it again. **Disconnect GitHub** removes the local sign-in. ChatGPT and OpenRouter sign-in still finish in Mac Settings.
- **Download Firefox** or **Install Blender on BruisedPear.** Choose a folder and review the source. The catalog includes Blender, Firefox and Visual Studio Code. Mac uses Homebrew, Windows uses WinGet or portable Blender, and Linux uses the per-user Flatpak store. Browse subfolders and authorize remote writes on Mac.
- **Use Oh My Pi to update sign-in across all three repos on BruisedPear.** Configure the SSH alias in Machines first. The target needs Python 3, Git and a signed-in Oh My Pi or Claude Code. Select up to eight checkouts. Only accepted work sends selected clean, tracked source to the chosen agent. Haste checks the edits and reports line counts. It doesn’t run project tests, commit or push.

## iPhone Duo and standard iPhone

Keep the SwiftUI and Metal project in `ios/` in this repository. Build with the **iOS 27.1 SDK or later** and install Xcode’s Metal Toolchain. Mercury follows the phone’s appearance: Pearl in light mode, Obsidian in dark mode. Command stays purple and silver. Desktop UI continues to use Inter.

| Layout | Experience |
| --- | --- |
| Standard iPhone | Speak or type on Home. Tap Review to open a decision in Activity. |
| Duo closed · 466 × 678 pt | Open a task to review it. Drafts, Send and Cancel stay reachable with the keyboard visible. |
| Duo open · 951 × 669 pt | In Activity, scroll the list beside the selected task. Machines puts controls beside sessions and displays. |

**Automatic** places navigation on the right on iPhone Duo, open or closed, and at the bottom on standard iPhone. Choose **More → Settings → Navigation** to keep it on the **Side** or **Bottom** instead. Tap **Machines** for playback, volume, running apps, Brave controls and **Type**. Tap outside to close. Swipe up on **Machines** or tap **Machines ↗** in the remote for the full view.

Home shows up to two workers on a running task. For a two-choice question, select an option and tap **Send answer**. Folding Duo never sends your selection. Tap the task title for the full review. After dictation, **Copy** is available on the result when **Show live words** is on.

**More** also contains History, Discover and Profile. Clearing results in Activity keeps recent Mac receipts in History until they expire or you remove them on Mac. Compi and OMP results depend on the original session. Private dictation stays on the Mac.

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
4. Leave sharing on and your Mac awake and unlocked. Lock your iPhone and wait for an observed job to finish, fail or need input. You can also ask to be notified when a working group of identified workers finishes. A watch expires after 24 hours. A missing worker doesn’t count as finished.
5. Alerts group by task. They tell you what changed without including titles, questions, answers, models or machine names. Long-press and unlock to **Review**. **Follow up** opens an unsent draft only when the same session still accepts a reply. Try an old notification, revoke View Activity and disable notifications separately. Reopen the phone app to sync changes.
6. Open a working or waiting task in Activity and choose **••• → Track on Lock Screen** to see status and counts on the Lock Screen and Dynamic Island. Tap to review after unlocking. If the status goes stale, reopen Haste to check the latest update. **••• → End Live Activity** stops tracking without stopping the work.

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

## Test Activity and Machines

1. Start work in Compi on the Mac. Check that Activity shows the same project and agent. A terminal alone isn't a task. Look under Machines for idle sessions.
2. Enable **View Activity** for your paired phone. Compare the same work on both devices. Turn on **Agent answers**, open a finished turn and compare its text with the original. Turn it off and confirm the text disappears. Without **Direct work**, you can read a shared answer but can’t reply.
3. Enable **Direct work**. In Activity, open a ready session. Tap the hare to record a follow-up or **Follow up** to type. Check the destination and text before tapping **Send**. Fold Duo and reconnect. Check that the original session received one message. If the result is unknown, check the source before sending anything else. **Open Compi** means the question or approval must be handled in Compi.
4. To connect a standalone Mac terminal, start OMP with `omp -e /absolute/path/to/haste/tools/haste-omp.mjs`. Only use this on a trusted account: the extension accepts local requests from the same Mac user. Ask OMP to “Use haste_choice to ask whether I prefer Split or Inline.” Answer from one device and confirm the other can't answer again. Quit that OMP session to disconnect. Normal OMP permission prompts still require the terminal.
5. Open a task and expand its workers. The silver thread shows observed steps, not a percentage or a predicted plan. A violet ring means the task needs you, amber means it failed and a check means the turn finished. A check doesn't mean tests passed or anything shipped.
   To see files, turn on **File names** on the Mac and expand **Files** in a code task. Standalone OMP also needs `HASTE_SHARE_FILES=1` before the `omp` command. [How to read the counts](activity.md).
6. In a connected OMP terminal, ask OMP to run tests and use `haste_report` with the passed and failed counts. Only the current turn’s reported results appear. To also share GitHub pull request links, start that session with `HASTE_SHARE_PR=1` and ask OMP to include the PR link. Opening it leaves Haste.
7. To allow stopping just that terminal’s active turn, start OMP with `HASTE_ALLOW_STOP=1` before the `omp` command. Tap **Stop**, then **Stop turn**. Acknowledging the request isn't confirmation that work stopped. Check for cancellation in Activity. The phone also needs Direct work.
8. Check that revoking access removes private detail and a pending reply can't become dictation or a new command. Test alerts with Haste open.

Existing pairings gain no access automatically. See the [roadmap](next-steps.md#iphone-remote) for recording shortcuts, StandBy and physical device checks.
