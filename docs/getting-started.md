# Getting started

[Back to README](../README.md)

Haste is a voice companion for **Windows** and **macOS**. Speech is transcribed on the device you speak into. Dictation and built-in commands work without an AI account; connect ChatGPT or OpenRouter under **Intelligence** for questions and agent tasks.

## Install

Download the Windows x64 or Apple silicon Mac archive from [GitHub Releases](https://github.com/cloudboy-jh/haste/releases/latest). Unzip it. On Windows, open `haste.exe`. On Mac, move the signed and notarized `Haste.app` to Applications and open it. Allow microphone access and, on macOS, Accessibility. Download or locate the Parakeet speech model during setup.

Try “Haste, what can you do?” for examples.

**Dictation into a website needs no browser connection.** Click in the message box and speak your message. For Mac editors that need Paste, choose **Settings → Voice → Text insertion → Allow clipboard access** and select **Always Allow**. Haste temporarily puts the words on the Mac clipboard and restores the previous contents unless you’ve copied something else. Dictation never clicks Send.

## Voice and the pill

Hold **Left Alt** (**Left Option** on Mac) and speak. Release to finish. **Ctrl+Alt+K** cancels on desktop. You can also click the pill to start or stop listening. Click the chevron or right-click for its menu.

![Say “Open one new tab in Brave” in a field to type it. Start with “Haste” to open a background tab with the Haste Tabs extension.](../assets/haste-smart-mode.svg)

### Same words, different results

- **In a text field**, just speak. “Open Spotify” and “What time is it?” appear as text, even in a Grok or Compi draft. Haste never submits the draft or sends your dictation to the agent.
- **Outside a text field**, give a command or ask a question normally. “Open Spotify” launches it or brings its window forward, even if minimized.
- **Anywhere**, say **“Haste, open Spotify”** to run the command. To type those words, say “Dictate Haste, open Spotify”. Otherwise, “Dictate” is optional.

If Haste mishears its name, as in “Paste, list applications”, it still runs commands it knows.

If Brave or Chrome on Mac doesn't report a text box, Haste runs a command it knows. Otherwise it saves your words in **History → Dictation** and never sends them to the agent.

Ask “What's running?”, “How many displays?” or, on Mac, “What's playing?” for an answer without an AI provider.

### Media and volume

“Haste, pause Spotify” controls playback without switching apps. On Mac, start Spotify and choose **Settings → Media → Spotify → Request access** the first time. While the Mac microphone is listening, Haste lowers the volume on supported outputs instead of muting them. It restores the level afterward unless you changed the volume or switched outputs.

## Privacy

![Haste Remote keeps audio on iPhone and sends submitted text to your Mac. With App control on, opening Safari runs locally. Quitting Safari needs Mac approval. General questions go to your provider without desktop context.](../assets/haste-model-boundary.svg)

Agent tasks can share the transcript, window context and tool results with your provider. For tasks requested through **Desktop intelligence** on iPhone, Haste asks on the Mac before reading desktop context or starting work.

## Related

- [Pair a browser](browser-setup.md#pair-a-browser)
- [Haste for iPhone](haste-remote-ios.md#try-haste-for-iphone-development)
- [Product spec](../spec.md) · [Roadmap](next-steps.md#iphone-remote)