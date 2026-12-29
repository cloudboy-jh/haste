# <img src="site/assets/hare.webp" width="58" alt=""> Haste

**Control your computer by voice. Keep work moving from your phone.**

Dictate a message, arrange your windows or give an agent a job while you keep typing. Open Activity on Windows or Mac to answer a question or send a follow-up to the same session. The iPhone preview supports Activity on paired Macs.

[Download for Mac or Windows](https://github.com/cloudboy-jh/haste/releases/latest) · [Get started](#get-started) · [Pair an iPhone](docs/haste-remote-ios.md) · [Build the preview](#development)

<picture>
  <source media="(max-width: 600px)" srcset="assets/readme/iphone.webp">
  <img src="assets/readme/activity.webp" alt="Haste Activity on Mac and Home on iPhone Duo show the same OMP question: when restoring split panes, should each pane reopen its previous folder?">
</picture>

*Haste 0.3.0 preview with sample work. The [public release](https://github.com/cloudboy-jh/haste/releases/tag/v0.2.1) is 0.2.1.*

## Start on Mac, answer on iPhone

> “Restore my split panes when I reopen the project. Show me your plan first, then run the layout tests.”

Start that job in a connected **Oh My Pi (OMP)** terminal on your Mac. Haste can follow work you started elsewhere, including open **Compi** sessions. You don’t need to copy the conversation into another chat.

1. **Review the plan** in the original session. As work starts, **Activity** shows the project, active workers and the steps they report.
2. **Make a choice.** OMP asks whether to restore each pane’s folder too. Open the question on your iPhone, choose **Layout and folder** and tap **Send answer**. The original terminal continues.
3. **Check the result.** Look for reported test counts and a pull request link if shared. A finished turn alone doesn’t mean the tests passed. Send a voice follow-up: “Try it with three panes on a second display.”

In the **0.3.0 preview**, enable **View Activity** on the Mac to share status. **Direct work** adds replies, OMP choices and Stop for sessions that allow it. A phone reply can’t approve a tool or a release. Compi approvals stay in Compi.

[Connect OMP and try a decision](docs/haste-remote-ios.md#test-activity-and-machines-030) · [Set up private alerts](docs/haste-remote-ios.md#private-alerts-for-personal-development-builds)

### Around the app

**Home** shows what needs you now. Open **Activity** for the full task, or track it with a Live Activity on the Lock Screen and Dynamic Island. On an open iPhone Duo, the task list and selected task sit side by side.

<details>
<summary><strong>Home</strong> — review a result and ask for another check</summary>

![Mac Home showing a completed sign-in fix, reported test results and a Follow up button](assets/readme/home.webp)

</details>

<details>
<summary><strong>Machines</strong> — inspect apps, terminals and agent sessions</summary>

![Mac Machines overview showing active projects, running apps and Spotify playback](assets/readme/machines.webp)

The phone pairs with one Mac. Read-only SSH connections on the desktop don’t give the phone control of other computers.

</details>

<details>
<summary><strong>History</strong> — find a previous task or recover dictated text</summary>

![Mac History with Dictation selected, showing a previous insertion in Notes](assets/readme/history.webp)

Your Mac’s dictation history stays on the Mac. Choose what the phone can see and control in **Settings → iPhone**.

</details>

## Get started

**Desktop 0.2.1** runs on Apple silicon Macs and Windows x64. You don’t need an iPhone or an AI account for dictation and built-in commands.

1. [Download and unzip Haste](https://github.com/cloudboy-jh/haste/releases/latest). On Mac, move `Haste.app` to Applications. On Windows, open `haste.exe`.
2. Allow microphone access and, on Mac, Accessibility. Download the English Parakeet speech model during setup (about 731 MB).
3. Click the floating **Mercury** pill, ask **“What can you do?”** and click again to finish. **Ctrl+Alt+K** stops all work.

### Try the same words in two modes in Haste Dev

Hold **Left Alt** (**Left Option** on Mac), say **“Open Spotify”** and select a draft before releasing. Haste types the words without sending the message. Hold **Left Alt+Win** (**Option+Command** on Mac) and say the same words to open Spotify.

- **Arrange a window:** “Split Calendar left.”
- **Control playback:** “Pause Spotify.” On Mac, allow Automation for the player when prompted.
- **Browse:** “List my tabs in Brave.” [Connect Brave or Chrome](docs/browser-setup.md) for tab commands. Dictating into a website needs no extension.
- **Check your desktop:** “What’s running?” or “How many displays?”

Double-tap either shortcut for hands-free recording. [Voice shortcuts and live dictation](docs/getting-started.md#voice-and-the-pill)

### Pair your iPhone

**Windows development builds:** Turn on **Settings → Devices → Share this PC**, then choose **Pair iPhone**. [Add the PC alongside your Mac](docs/haste-remote-ios.md#add-a-windows-pc). Enable **View Activity** to see Windows work, then **Direct work** to send a voice or typed follow-up to a ready Compi session. System readings and media controls have separate permissions.

Install the [matching iPhone app from Xcode](docs/haste-remote-ios.md#try-haste-for-iphone-development) separately. On the same Wi-Fi, choose **iPhone → Share this Mac → Pair iPhone** on Mac, select the Mac on the phone and confirm the matching codes. Enable only the controls you want, such as playback, volume or window layout. Desktop action approvals stay on the Mac.

## What stays private

- **Audio** stays on the device you speak into. The iPhone sends submitted text to the selected computer, not recordings or partial transcripts.
- **Dictation and built-in commands** run locally. A failed dictation never becomes an agent request.
- **AI is optional.** Connect ChatGPT or OpenRouter for Haste’s AI features. General questions don’t include desktop context. Agent tasks can share the transcript, window context and tool results with your provider.

[Privacy and permissions](docs/getting-started.md#privacy) · [Background control rules](docs/control-layer-plan.md)

## Where Haste is headed

**Proposed for 0.4.0, not in the download or preview:**

> “Set up my other Mac like this one, then have OMP run the checks across all three projects.”

Haste would show what’s missing on the other machine, let you sign in from your phone and ask where to install software. You’d review a plan for each project, accept or decline it, then see the checks for each result. Clearing finished work from Activity would leave the results in History.

## Development

```sh
cargo dev              # Run Haste Dev with hot reload
cargo dev --settings   # Start with Settings open
cargo dev --stop       # Stop this checkout’s instance
```

Haste Dev has separate settings, history and iPhone pairing. For sample work without a Mac connection, run **Haste Preview** in Xcode. For real commands, pair the **Haste** scheme with **Haste Dev (Simulator)**. [Simulator and device checks](docs/haste-remote-ios.md#testing)

[Contributor guide](AGENTS.md) · [Product spec](spec.md) · [Activity design](docs/activity.md) · [Release checklist](docs/next-steps.md) · [Release runbook](docs/release-runbook.md)
