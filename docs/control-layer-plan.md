# Haste control layer

[Product spec](../spec.md) · [Release checks](release-runbook.md) · [Open work](next-steps.md)

Haste interprets speech before choosing how to act. **Finding an app, starting it, arranging its window and controlling its player are separate operations.** For example, “Pause Spotify” must never start Spotify.

## Contract

- Explicit “Open” and “Show” requests bring the named app forward. Other work stays in the background. Never move the real pointer, synthesize global input or briefly take and restore focus. If the requested result can’t be verified, explain why and stop.
- Respect excluded apps even for reads. Do not enter passwords or use an approval for another task. A browser profile, an isolated browser and an external service are separate targets.
- Only explicit local controls change playback or set speaker volume. During desktop recording on Mac, temporarily lower supported speaker output and restore it only if the device and lowered level are unchanged. Do not change meeting controls, microphones, audio routing or per-app volume. Do not expose these controls to the planner.

## iPhone requests

[Haste for iPhone](haste-remote-ios.md) sends submitted text and specific control requests, not audio, keystrokes or arbitrary tool calls. Authenticate the phone and check the request ID before acting. Pairing enables local conversation, Discover and one inactive blank tab in an authorized Brave profile. **Remote controls** adds desktop status, window layout, playback and speaker output. **App control** allows opening, showing and minimizing named apps. Never send window titles, task text or approval details.

The volume drawer reads the Mac’s default output while open. A change sets one percentage (0–100) or mute state. Verify it on the Mac and return the actual level. Never turn a slider drag into an agent task.

**Profile** is opt-in separately. Share activity totals, permitted top apps and vocabulary only when requested. Never share raw history. Clear the phone’s copy when leaving Profile, backgrounding or disconnecting.

**Dictation** is a separate permission. When enabled, capture the Mac field when the phone starts recording. Speech types in an editable field unless it starts with “Haste” for a command. Typed requests remain commands unless prefixed with “Dictate”. Recheck the selection, field, text and access before inserting. Never route dictation to commands, steering, approvals or a provider.

**Desktop intelligence** is a separate opt-in. General questions use the Mac’s provider without tools or desktop context. A single named close or quit needs the specific action approved on the Mac. Broader tasks require confirmation before accessing desktop context, skills or a planner. A refused or failed control must not fall through to an agent.

Apply desktop exclusions, permissions and [browser verification](#browser). Report only verified outcomes. Changing access ends the connection, cancels outstanding requests and clears phone conversation memory. Reconnecting can retrieve a result, never repeat a mutation. If verification was interrupted, report an unknown outcome rather than retrying.

## Where the app starts

[CLI `main`](../crates/haste-cli/src/main.rs) starts the desktop app through [UI `run_desktop_app`](../crates/haste-ui/src/lib.rs). The UI starts [`session::run`](../crates/haste-core/src/session.rs) for voice input. [`haste-core/src/lib.rs`](../crates/haste-core/src/lib.rs) is the library root, not an executable. [`AgentRun`](../crates/haste-core/src/agent/run.rs) handles individual tasks, not dictation.

**Mac dictation into Compi** uses the focused chat field, not the daemon's send or queue commands. It needs a Compi build that exposes the draft and selection through macOS Accessibility. See the [paired-build check](next-steps.md#1-check-compi-chat-dictation).

## From speech to action

Paths below are relative to [haste-core/src](../crates/haste-core/src/).

| Decision | Where to look |
| --- | --- |
| Capture speech, choose dictation or command, handle conversation | `voice/`, `session/mic.rs`, `session/conversation.rs`, `dictation/` |
| Expand a saved workflow and parse the whole request | `skills.rs`, `brain.rs`, `brain/desktop.rs`, `brain/grammar.rs` |
| Recognize layouts, playback and Haste's own pages | `brain/commands.rs` |
| Resolve a spoken app name against installed and running apps | `actions/launch.rs`, `actions/launch/index.rs` and the OS discovery code |
| Choose local execution or model planning | `agent/run.rs`, `brain/local.rs` |
| Check permissions, bind the target and serialize conflicting changes | `safety.rs`, `agent/run/dispatch.rs`, `agent/run/desktop.rs`, `control.rs` |
| Execute and report | `actions/`, `platform/`, `integrations/`, `overlay.rs`, `storage/events.rs` |

Keep phrasing in the shared parser, not in the OS implementations. Add a transcript test for each new interpretation and a separate test for resolving or acting on its target.

## Routing and verification

- Talk types in the focused editor and requests commands or answers elsewhere. Command works anywhere. On Mac, add Command to a held Option without restarting the recording. The desktop “Haste” wake word is opt-in. **Dictate** forces insertion, including **Dictate Haste, open Spotify**. Explicit steering and approval replies take priority over automatic dictation. Pointer position chooses the pill’s monitor, not the speech target.
- **Dictation** captures the focused control at press. Recheck identity before insertion; on mismatch retain the transcript for explicit recovery. Never reinterpret dictation as instructions or approval. See [Freefall's identity check](https://github.com/walidboulanouar/freefall/blob/9f629e4941/clients/core/src/session.rs#L575-L607) and [OpenSkydive's focus checks](https://github.com/nafisfaysal/OpenSkydive/blob/3fdacc372d/Sources/OpenSkydive/MacDesktop.swift).
- **Conversation** handles greetings, microphone checks, capabilities and status locally. General questions use recent conversation only, without desktop context or tools. A reply or menu click never authorizes a task. Use Steer to address a specific task.
- Parse the whole request before doing anything. Reject invalid counts, unsafe combinations and ambiguous targets. A supported compound observation such as “Open GitHub in Chrome and check the console for errors” goes to the planner as one request, not after running the first command. Saved workflows and planner calls still pass through dispatch and permission checks.
- A task owns its events, observations, approvals, cancellation and history. Serialize conflicting mutations, not unrelated work. A foreground text target belongs to the person dictating. Check authorization again after waiting. See [DeskDive stale scene rejection](https://github.com/lymvista/DeskDive/blob/acabc64eae/src/control/owner.rs#L628-L662) and [Freefall recovery](https://github.com/walidboulanouar/freefall/blob/9f629e4941/src/freefall/server/dispatch.py#L346-L379).
- Check preconditions, then try a safe strategy and independently verify its requested effect. A successful send is not completion. On unavailable capability or confirmed no effect, try the next safe strategy. Refresh stale targets. Resume only proven missing work. On an uncertain write, re-observe and stop if still uncertain. Denial or cancellation ends dispatch. Sources: [Optimus receipts](https://github.com/cosmicstack-labs/mercury-agent/blob/9a2d27c09e/plugins/optimus/companion/src/ops.rs#L299-L318), [opensky guard](https://github.com/saadkamal/opensky/blob/e21370cffe/app/controls/guard.js#L203-L268) and [DeskDive predicates](https://github.com/lymvista/DeskDive/blob/acabc64eae/src/models/verify/mod.rs).

## Local commands

Say these outside a text field or use the Command shortcut while editing.

| Say | Expected behavior |
| --- | --- |
| “Move compy split left” or “Move copy split left” | Resolve the app in the window command and place one matching Compi window on the left half. “Copy” is not a general alias for launching Compi. |
| “Move Compi to the left monitor” | Move between displays rather than split the current one. |
| “Put this window in the top right corner on display two” | Use the captured window and the second display's usable area. Halves, quarters, maximize and center also use the work area. |
| “Move Compi full screen” or “Maximize Compi” | Fill the usable desktop. On Mac this keeps the same Space rather than entering native full screen. |
| “Restore Compi” | Return to the frame saved before the first consecutive layout. A manual move or resize invalidates it. Windows can also restore a native minimized or maximized window. |
| “Open Haste Settings”, “Open Haste's history”, “Show Haste microphone settings” | Ask the running desktop UI to show General, History or the microphone controls in Voice. Do not search for another application. |
| “Pause Spotify”, “Resume Apple Music”, “Skip track on Spotify” | Address an existing player. An unnamed request needs exactly one eligible playing session. |
| “Set volume to 40 percent”, “Mute”, “Unmute” | Change the default speaker output only. Absolute volume is 0–100%. |

**Names.** Resolve app names in their command context, not by rewriting the transcript. Use the user's `spoken=written` vocabulary, discovered names, joined words and limited sound-alike endings. Reject collisions rather than guessing. Keep literal clipboard text intact.

**Launch.** “Open Spotify” and “Show Spotify” mean a visible, frontmost app, not just a running process. Restore a minimized window. “Minimize” hides the window, “Close” closes one window and “Quit” exits the app. Ask before closing or quitting. Check exclusions and the actual app identity. Background launches and planner calls never inherit permission to bring an app forward.

**Playback.** macOS uses targeted Apple events for Spotify and Music; the user may need to grant Automation permission. Windows uses media sessions for Spotify, Apple Music, iTunes, VLC and Media Player. Do not send a global media key. A player acknowledging a command is not proof that the track or playback state changed.

## Browser

On **Mac**, use the authorized running Brave or Chrome first for listing, selecting, reloading and navigating tab history. Only check normal windows. Do not substitute a selected new tab for a requested background tab. [Haste Tabs](browser-setup.md#pair-a-browser) remains optional for actions such as background creation and closing. On **Windows**, a verified existing Chromium debugging connection is also available under Advanced in browser setup. The isolated development browser is never a substitute for a signed-in profile.

**Website commands** target an open HTTPS tab on grok.com or chatgpt.com. An unnamed chat must be in front. Confirm sends and clears against the exact draft, never click twice, and check for a new matching user message before reporting submission. Confirm sharing a reply with iPhone on the Mac. Never forward a website reply to the planner or History. Ordinary dictation requires no website access.

For Windows remote debugging, enable it in the intended browser at `brave://inspect/#remote-debugging` or `chrome://inspect/#remote-debugging` and accept the browser's connection request. Validate the loopback socket owner before attaching. Never automate consent, copy a profile, scan ports or restart the browser. See [Chrome's consent flow](https://developer.chrome.com/blog/chrome-devtools-mcp-debug-your-browser-session) and [default-profile restrictions](https://developer.chrome.com/blog/remote-debugging-port).

Use CDP for unambiguous inactive creation. [Chromium chooses an eligible window](https://github.com/chromium/chromium/blob/main/chrome/browser/devtools/protocol/target_handler.cc#L155-L189); it does not accept an exact destination window ID. When ambiguous or CDP is off, use the paired extension's [explicit window ID and inactive tabs](https://github.com/chromium/chromium/blob/main/chrome/browser/extensions/api/tabs/tabs_api.cc#L901-L978) or report setup required. Verify tab IDs in that window, not just a count. For navigation verify the committed destination; for closure, absence of the specific tab. Never select a different tab in the foreground window. Avoid activation and focus-changing dialogs even on failure.

## Native applications and limits

Use macOS Accessibility or Windows UI Automation for supported controls. A background driver may help locate or invoke a control only within the authorized window. Screenshots never authorize system input. Recheck identity and read back control state. Verify a launch against the intended process, not the existence of a new foreground window. Verify a layout against the resulting frame and display.

On Windows, use standard Win32 buttons, checkboxes and radio buttons yourself. Haste can identify these controls but declines background clicks on them because they can take keyboard focus.

Translate shortcuts to semantic operations or decline. Clipboard changes require explicit intent. With permission, Mac dictation can temporarily stage text for the verified app’s Paste command. In Chromium, send Command-V only to that browser process, never globally. Allow time for the app to read the clipboard. Once it reads the text, treat the paste as delivered, even if the editor reformats it. If nothing reads it, report a failure without retrying. Preserve previous clipboard formats, never overwrite a newer copy, and stop if the original contents cannot be safely preserved. Leave secure desktops, password entry, arbitrary global shortcuts, raw-input games and manual dialogs to the user.

### Prior art and techniques to avoid

| Desktop implementation | How it handles focus and what not to copy |
|---|---|
| [DeskDive](https://github.com/lymvista/DeskDive/blob/acabc64eae/src/desktop/win32/input.rs) | Recognizes Brave; global SendInput and app activation. |
| [localdive](https://github.com/EschatiaLabs/localdive/blob/902032f695/src/localdive/actions/input.py) | Reads accessibility; moves the real pointer and types globally. |
| [opensky](https://github.com/saadkamal/opensky/blob/e21370cffe/app/native.js) | Foreground checks and UIA for some buttons, otherwise global keys and pointer. |
| [Optimus](https://github.com/cosmicstack-labs/mercury-agent/blob/9a2d27c09e/plugins/optimus/companion/src/ops.rs) | Global input batches, stops on takeover. |
| [freefall](https://github.com/walidboulanouar/freefall/blob/9f629e4941/clients/windows/src/background.rs) | Targeted messages, refuses modifier chords in background. Do not use Drive mode. |
| [altitude](https://github.com/carbongotfound/altitude/blob/2bc7d2fad6/Sources/AltitudeCore/Input.swift) | Process-directed keys but activates windows and posts real pointer events. |
| [opendive](https://github.com/BOT-HARI-01/opendive/blob/edc1d9cc61/native/windows/opendive-input.ps1) | Windows global input. Accessibility-enabled Chromium launches are not session attachment. |
| [OpenSkydive](https://github.com/nafisfaysal/OpenSkydive/blob/3fdacc372d/Sources/OpenSkydive/MacDesktop.swift) | PID-scoped keys, foreground checks, global pointer and activating launches. |

## Evidence and release criteria

Start with **Settings → History**: compare the transcript, interpretation, attempted action and result. A parsing failure differs from a refused start, missing permission or unverified change. **Profile** shows aggregates, not the task transcript. Installed data lives in `~/Library/Application Support/haste` on macOS and `%APPDATA%\haste` on Windows. `cargo dev` uses `target/haste-dev/data`. Treat `history.jsonl` as private; `events.jsonl` is a separate, filtered record.

Log strategy, counts requested and verified, timing, stable error code, usage and result per action. Show copyable evidence in History and local aggregates in Profile. No secrets, field contents, raw audio or private URLs in learning data. Learning is optional; suggest workflows but require explicit promotion. Sources: [opendive event log](https://github.com/BOT-HARI-01/opendive/blob/edc1d9cc61/src/core/logger.ts), [localdive redaction](https://github.com/EschatiaLabs/localdive/blob/902032f695/src/localdive/agent/loop.py#L409-L424).

- Both “Start three new tabs in Brave Browser” and “Open three new tabs in Brave”: under 2 seconds on an authorized warm connection, zero model calls, exactly three new tab IDs in the existing intended window, unchanged selected tab and foreground.
- Exercise disabled access, multiple windows, lost replies, cancellation, concurrent tasks, conflicting targets and per-task approvals. Never duplicate a partially completed operation.
- Dictation during agent activity, including a pending approval: no interruption or accidental command. Target <300 ms release to insertion for warm short speech. Check high-quality playback with alternate capture, without modifying another audio session. Profile estimates must identify missing data. Require a left-monitor-only desktop preview.
