# Getting started

[Back to README](../README.md)

Haste is a voice companion for **Windows** and **macOS**. Speech is transcribed on the device you speak into. Dictation and built-in commands work without an AI account; connect ChatGPT or OpenRouter under **Intelligence** for questions and agent tasks.

## Install

Download the Windows x64 or Apple silicon Mac archive from [GitHub Releases](https://github.com/cloudboy-jh/haste/releases/latest). Unzip it. On Windows, open `haste.exe`. On Mac, move the signed and notarized `Haste.app` to Applications and open it. Allow microphone access and, on macOS, Accessibility. Download or locate the Parakeet speech model during setup.

Try “Haste, what can you do?” for examples.

**Dictation into a website needs no browser connection.** Click in the message box and speak your message. For Mac editors that need Paste, choose **Settings → Voice → Text insertion → Allow clipboard access** and select **Always Allow**. Haste temporarily puts the words on the Mac clipboard and restores the previous contents unless you’ve copied something else. Dictation never clicks Send.

## Voice and the pill

In Haste Dev, your shortcut selects the mode. You can change both in **General → Shortcuts**.

- **Dictate:** Hold **Left Alt** (**Left Option** on Mac). Start speaking anywhere. Select a text box before releasing. “Haste, open Spotify” stays text. Haste never submits the draft or sends failed dictation to the agent.
- **Command:** Hold **Left Alt+Win** (**Option+Command** on Mac) or click Mercury on the desktop or Home. Say “Open Spotify” to open the app, even while editing. Adding Win or Command mid-sentence keeps the recording and switches to command mode.

Release to finish, or click again if you started by clicking. Double-tap either shortcut for hands-free recording, then tap **Left Alt** (**Left Option** on Mac) to finish. **Escape** discards the recording. **Ctrl+Alt+K** stops all work.

**Windows pointing preview in Haste Dev:** Hold the Command shortcut, move the pointer to a control and pause briefly. A highlight shows the app and control type if Windows can identify them. Release the shortcut to hide it. The highlight is visual only: it doesn't click, send the control to an agent or change what your command does. Dictation, hands-free recording and a parked pointer don't trigger it.

![Use the dictation shortcut to type a sentence or the command shortcut to open a background tab.](../assets/haste-smart-mode.svg)

To hide live words, choose **Appearance → While dictating → Voice matrix**. Only the final text goes into the draft.

If there’s no text box, look in **History → Dictation**. Choose **Copy**, or **Paste again** and press the shortcut shown within 30 seconds in the destination field. On Mac, choose **Insert again**. If Haste couldn’t verify an edit, check the field first. Haste won’t repeat an uncertain write.

Ask “What's running?”, “How many displays?” or, on Mac, “What's playing?” for an answer without an AI provider.

In Haste Dev, ask “How long has this computer been running?”, “What’s my CPU usage?”, “How much RAM am I using?”, “How much disk space is free?”, “What’s my battery level?” or “Am I connected?” These checks stay on your computer. A network connection doesn’t guarantee internet access. If Haste can’t verify a reading, it says so rather than asking an AI to guess.

Haste Dev also answers “What time is it?” and “What’s today’s date?” locally. Say “Move Compi full screen” or “Maximize Compi” to fill the available desktop without changing Spaces. Say “Restore Compi” to return to its previous size and position.

### Media and volume

“Haste, pause Spotify” controls playback without switching apps. On Mac, start Spotify and choose **Settings → Devices → Media → Spotify → Request access** the first time. While the Mac microphone is listening, Haste lowers the volume on supported outputs instead of muting them. It restores the level afterward unless you changed the volume or switched outputs.

## Request diagnostics in Haste Dev

Open a task or dictation in **History** to see its execution details. **Copy diagnostic report** copies one request’s timings, route, outcome and usage without the transcript, result, window title, device name or tool arguments. Copy the task with results separately only when you want to share that content.

On Windows, **History → Dictation** also shows failed field checks, even when no words were saved. If an edit couldn’t be verified, check the destination before pasting again. Select the saved draft and choose **Copy** to paste it yourself. A diagnostics-only entry has no text to copy.

Run `haste trace list` for retained requests, `haste trace last` for the latest completion, `haste trace show <id>` for one receipt or `haste trace stats` for timing distributions. Add `--json` before `trace` for structured output. Point `HASTE_DATA_DIR` at `target/haste-dev/data` to inspect a development instance instead of the installed app.

`haste trace stats --group-by source` separates Home clicks, floating Mercury pill clicks and shortcut gestures. The source is where you started, even if you stopped another way. Older “Pill” entries may include Home clicks, so they appear separately as legacy and `--source pill` excludes them. History shows the source in the expanded receipt.

Combine filters on `list` or `stats`, for example `haste trace stats --source shortcut --activation hold --mode dictation`, `haste trace stats --source home --route native` or `haste trace list --failed`. Failure rate is failures divided by all matching requests. Silence, cancellation and clarification aren't failures. Release-to-completion timing uses only completed requests with a recorded release.

- Provider calls count text requests, including failed attempts, not on-device speech recognition. A successful dispatch alone doesn't prove that an app changed.
- Speech detection is when the local speech gate confirms speech. Missing timings are excluded from the sample count. Warm and cold starts are reported separately.
- Traces follow local statistics collection, retention and clearing. A request without a retained trace may still have a History entry. Silence and cancelled recordings can appear in diagnostics without creating a task or saving any words.

## Privacy

![Haste Remote keeps audio on iPhone and sends submitted text to your Mac. With App control on, opening Safari runs locally. Quitting Safari needs Mac approval. General questions go to your provider without desktop context.](../assets/haste-model-boundary.svg)

Agent tasks can share the transcript, window context and tool results with your provider. For tasks requested through **Desktop intelligence** on iPhone, Haste asks on the Mac before reading desktop context or starting work.

## Related

- [Pair a browser](browser-setup.md#pair-a-browser)
- [Haste for iPhone](haste-remote-ios.md#try-haste-for-iphone-development)
- [Product spec](../spec.md) · [Roadmap](next-steps.md#iphone-remote)