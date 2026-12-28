# Browser setup

[Back to README](../README.md)

Haste can list, switch, reload and navigate tabs in Brave and Chrome without an extension. Background tab creation and closing need the optional **Haste Tabs** extension.

## Pair a browser

**On Mac**, open Brave or Chrome. In Haste, choose **Settings → Devices → Browser**, select the browser and click **Connect**. Allow macOS Automation when asked. Try “Haste, list my tabs in Brave”. Listing, switching, reloading and going back or forward need no extension. This applies to normal windows across profiles, not private windows.

**On Windows**, open **Settings → Connections** and choose **Connect** under Brave & Chrome. Choose your browser and turn on **Allow tab control**.

**Grok and ChatGPT on Mac:** For chat commands only, turn on **View → Developer → Allow JavaScript from Apple Events** in the browser. This also lets other apps with Automation access run scripts on your pages. Leave it off if you only dictate.

### Website chat commands

- Open a normal `grok.com` or `chatgpt.com` tab. Try “Haste, ask Grok about the latest Rust release” or “Haste, ask ChatGPT how a mutex works.” Haste uses the open website, not your Haste provider. Select the conversation if multiple tabs match.
- With the chat in front, try “Haste, send that” or “Haste, clear the message”. Review the draft on your Mac before either action. Haste won’t replace an existing draft with a new question.
- “Haste, show me the response” displays the latest finished reply. “Haste, read me the response” also reads it aloud. Name the site for a background tab, for example “Haste, read me the response from Grok”.

### Background tabs (Haste Tabs)

On Mac, open **Settings → Devices → Browser → Advanced → Background tabs → Show** for the optional Haste Tabs extension. On Windows, follow the browser setup guide in Settings. Download and unzip **Haste Tabs** from [GitHub Releases](https://github.com/cloudboy-jh/haste/releases). In `brave://extensions` or `chrome://extensions`, enable **Developer mode**, choose **Load unpacked** and select that folder. Choose **Continue** in Haste, paste the extension ID and click **Pair extension**. Reload Haste Tabs, then click **Refresh** in Haste. Try “Haste, open one new tab in Brave”. Your current tab should stay selected.

## Related

- [Getting started](getting-started.md)
- [Haste for iPhone](haste-remote-ios.md) (website chat from the phone)
- [Background control rules](control-layer-plan.md)