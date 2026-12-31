# <img src="site/assets/hare.webp" width="58" alt=""> Haste

**Lightning-fast local dictation and a voice remote for the agents you already use.**

Speak into a draft on Windows or Mac. Haste types your words without pressing Send. In development builds, you can also read your agent’s answer on iPhone and speak a follow-up to the same session. Your agent keeps the conversation and runs the work.

[Download for Windows or Mac](https://github.com/cloudboy-jh/haste/releases/latest) · [Get started](#get-started) · [Pair an iPhone](#pair-your-iphone) · [Build from source](#development)

<picture>
  <source media="(max-width: 600px)" srcset="assets/readme/iphone.webp">
  <img src="assets/readme/activity.webp" alt="Haste Activity on Mac and Home on iPhone Duo show the same OMP question: when restoring split panes, should each pane reopen its previous folder?">
</picture>

*Development preview with sample work: a Mac terminal asks a question on iPhone Duo.*

## Get started

The [public release, 0.2.1](https://github.com/cloudboy-jh/haste/releases/tag/v0.2.1), runs on Windows x64 and Apple silicon Macs. Dictation and built-in commands need neither an iPhone nor an AI account.

1. Unzip the download. On Windows, open `haste.exe`. On Mac, move `Haste.app` to Applications and open it.
2. Allow microphone access and, on Mac, Accessibility. Download the English Parakeet speech model during setup (about 731 MB).
3. Click in a draft. Hold **Left Alt** (**Left Option** on Mac), say “Open Spotify” and release. The words appear in the draft.
4. Hold the same key and say **“Haste, open Spotify”** to launch the app instead. You can also click the floating **Mercury** pill to start and stop listening. **Ctrl+Alt+K** cancels.

Try “Haste, split Calendar left”, “Haste, pause Spotify” or “Haste, what’s running?” For tab commands, [connect Brave or Chrome](https://github.com/cloudboy-jh/haste/tree/v0.2.1#pair-a-browser). Dictating into a website needs no extension.

The [0.2.1 iPhone companion](https://github.com/cloudboy-jh/haste/tree/v0.2.1#try-haste-for-iphone-development) installs separately through Xcode and pairs with **one Mac**.

## In development

**Agent Remote · 0.5.0 · iPhone build 25.** Use matching development builds. The public download doesn’t include the changes below. [What’s ready to try and what still needs device testing](docs/next-steps.md)

Haste Dev gives dictation and commands separate shortcuts. Hold **Left Alt** (**Left Option** on Mac) to type, even if you say “Haste, open Spotify”. Hold **Left Alt+Win** (**Option+Command** on Mac) to run a command. Double-tap either shortcut for hands-free recording. [Voice shortcuts and live dictation](docs/getting-started.md#voice-and-the-pill)

### Pair your iPhone

1. [Install the iPhone app from Xcode](docs/haste-remote-ios.md#try-haste-for-iphone-development). On the same private Wi-Fi, open **Settings → Devices** on your computer. Turn on **Share this PC** or **Share this Mac**, then choose **Pair iPhone**.
2. Select the computer on iPhone and confirm the codes match. Tap the computer name on **Home** to [add a Windows PC](docs/haste-remote-ios.md#add-a-windows-pc) alongside your Mac or change the destination for new requests.
3. On each computer, enable **View Activity** for that iPhone. Choose **Agent answers** to read final responses, **Direct work** to reply and **File names** for file details. Turning off **View Activity** clears all three. Existing pairings gain no new access.

**Hardware checks still pending:** pairing one iPhone with both a PC and a Mac, voice input, and sending a reply while folding iPhone Duo or losing Wi-Fi. [Device checklist](docs/layer-2.md#build-order-and-proof)

### Follow up in the original session

Open **Activity** on desktop or iPhone. **Needs you** shows decisions, **Working** shows progress and **Recently finished** shows results. Open a finished turn to read the answer above the checks and changes. A finished turn doesn’t mean the tests passed.

Answers come from the current [OMP extension](docs/haste-remote-ios.md#test-activity-and-machines) or a compatible Compi daemon. Restart older OMP sessions with the updated extension for new turns. If the source can’t return that exact answer, check the original session. Haste doesn’t copy the conversation into History.

> “Try it with three panes on a second display.”

**Windows and Mac:** With **Direct work** enabled, open a ready session in Activity. Tap the hare to speak or **Follow up** to type. Check the computer, session and text, then tap **Send**. Replies stay with the original session even if you switch computers on Home. **Open Compi** means the question or approval must be handled there.

**On Mac:** [Connect an Oh My Pi (OMP) terminal](docs/haste-remote-ios.md#test-activity-and-machines) to answer a shared choice like the one pictured above. Select **Layout and folder** and tap **Send answer**. Tool approvals stay in the terminal. The Mac-only **Review plans** permission lets you accept or decline Haste plans on iPhone.

On Windows, you can also [link an OMP terminal without Compi](docs/haste-remote-ios.md#link-a-standalone-omp-terminal-on-windows). **OMP replies** is a separate phone permission. Approvals stay in the terminal. System readings and media controls have their own permissions. Dictating from iPhone into a desktop text field is Mac only.

### Leave work running

With **Share this Mac** or **Share this PC** on, quit the desktop app and keep following Compi and linked OMP sessions on iPhone. The background host keeps Activity and permitted replies available without listening to the microphone or registering hotkeys. Keep the computer awake and unlocked. Reopen Haste for Mac dictation, desktop commands and Haste tasks.

Turn sharing off in **Settings → Devices** to disconnect. To stop the host after quitting without forgetting your phone, run `haste host --stop` from the same build and profile. The `cargo dev` runner stops its host on exit or rebuild.

### Around the app

**Home** shows what needs you now. **Activity** shows reported steps and results. A finished turn alone doesn’t mean tests passed. Open iPhone Duo to see the task list beside the selected task.

<details>
<summary><strong>Home</strong> — review a result and ask for another check</summary>

![Mac Home showing a completed sign-in fix, reported test results and a Follow up button](assets/readme/home.webp)

</details>

<details>
<summary><strong>Machines</strong> — inspect apps, terminals and agent sessions</summary>

![Mac Machines overview showing active projects, running apps and Spotify playback](assets/readme/machines.webp)

Look here for idle sessions. A desktop SSH connection doesn’t pair another computer with your phone.

</details>

<details>
<summary><strong>History</strong> — find a previous task or recover dictated text</summary>

![Mac History with Dictation selected, showing a previous insertion in Notes](assets/readme/history.webp)

Dictation history stays on your computer. Clearing results in Activity leaves History intact.

</details>

## What stays private

- **Audio** stays on the device you speak into. The iPhone sends submitted text to the selected computer, not recordings or partial transcripts.
- **Dictation and built-in commands** run locally. A failed dictation never becomes an agent request.
- **AI is optional.** Connect ChatGPT or OpenRouter for Haste’s AI features. General questions don’t include desktop context. Agent tasks can share the transcript, window context and tool results with your provider.

[Privacy and permissions](docs/getting-started.md#privacy) · [Private Mac alerts and Live Activities](docs/haste-remote-ios.md#private-alerts-for-personal-development-builds) · [Background control rules](docs/control-layer-plan.md)

## Development

```sh
cargo dev              # Run Haste Dev with hot reload
cargo dev --settings   # Start with Settings open
cargo dev --stop       # Stop this checkout’s instance
```

Haste Dev has separate settings, history and iPhone pairing. For sample work without a computer connection, run **Haste Preview** in Xcode. For real commands in Simulator, pair the **Haste** scheme with **Haste Dev (Simulator)**. [Simulator and device checks](docs/haste-remote-ios.md#testing)

[Contributor guide](AGENTS.md) · [Product spec](spec.md) · [Activity design](docs/activity.md) · [Release runbook](docs/release-runbook.md)
