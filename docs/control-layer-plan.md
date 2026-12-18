# Haste control layer

## Contract

Background only. Never move the system pointer, synthesize global input, change the foreground application, or briefly take and restore focus. No changes to other applications' volume, mute, streams or system defaults. Protect passwords and excluded apps. Existing sessions, isolated development targets and external services have separate authority. Never substitute one for another.

## Routing and verification

- **Command first** skips editor inspection. Hovering over Compi or typing in an editor must not block a command. Pointer position chooses the pill’s monitor, not the speech target.
- **Dictation** captures the focused control at press. **Smart** checks whether the field is editable before choosing a route. Recheck identity before insertion; on mismatch retain the transcript for explicit recovery. Never reinterpret dictation as instructions or approval. See [Freefall's identity check](https://github.com/walidboulanouar/freefall/blob/9f629e4941/clients/core/src/session.rs#L575-L607) and [OpenSkydive's focus checks](https://github.com/nafisfaysal/OpenSkydive/blob/3fdacc372d/Sources/OpenSkydive/MacDesktop.swift).
- **Conversation** handles greetings, microphone checks, capabilities and status locally. General questions use recent conversation only, without desktop context or tools. A reply or menu click never authorizes a task. Use Steer to address a specific task.
- Parse the entire request first. Map counts, shortcuts, tab creation/closure/selection, URLs, apps and clipboard intents to typed operations. Don't run the first half of an unrecognized compound command. Reuse the same dispatch, gate and evidence for saved workflows and model calls. Only unmatched requests require reasoning. Sources: [OpenSkydive sequences](https://github.com/nafisfaysal/OpenSkydive/blob/3fdacc372d/Sources/OpenSkydive/Commands.swift), [opensky shortcuts](https://github.com/saadkamal/opensky/blob/e21370cffe/app/shortcuts.js), [Freefall instant commands](https://github.com/walidboulanouar/freefall/blob/9f629e4941/src/freefall/instant.py), [Altitude validation](https://github.com/carbongotfound/altitude/blob/2bc7d2fad6/Sources/AltitudeCore/Agent.swift#L336-L406).
- A task owns its events, observations, approvals, cancellation and history. Serialize conflicting mutations, not unrelated work. A foreground text target belongs to the person dictating. Check authorization again after waiting. See [DeskDive stale scene rejection](https://github.com/lymvista/DeskDive/blob/acabc64eae/src/control/owner.rs#L628-L662) and [Freefall recovery](https://github.com/walidboulanouar/freefall/blob/9f629e4941/src/freefall/server/dispatch.py#L346-L379).
- Check preconditions, then try a safe strategy and independently verify its requested effect. A successful send is not completion. On unavailable capability or confirmed no effect, try the next safe strategy. Refresh stale targets. Resume only proven missing work. On an uncertain write, re-observe and stop if still uncertain. Denial or cancellation ends dispatch. Sources: [Optimus receipts](https://github.com/cosmicstack-labs/mercury-agent/blob/9a2d27c09e/plugins/optimus/companion/src/ops.rs#L299-L318), [opensky guard](https://github.com/saadkamal/opensky/blob/e21370cffe/app/controls/guard.js#L203-L268) and [DeskDive predicates](https://github.com/lymvista/DeskDive/blob/acabc64eae/src/models/verify/mod.rs).

## Browser

None of the eight desktop agents attaches to a live signed-in Brave session. [Mercury's separate browser reader](https://github.com/cosmicstack-labs/mercury-agent/blob/9a2d27c09e/src/capabilities/browser/launch.ts) uses a separate profile. Haste must instead reuse the user's own authorized instance.

Enable remote debugging yourself on supported builds at `brave://inspect/#remote-debugging` or `chrome://inspect/#remote-debugging` and accept the browser's connection request. Discover the loopback browser socket from the intended user-data directory's DevToolsActivePort, validate the owner, reuse the connection. Do not automate consent, change preferences, copy the profile, scan ports, restart or launch a substitute browser. [Chrome's consent flow](https://developer.chrome.com/blog/chrome-devtools-mcp-debug-your-browser-session), [endpoint discovery](https://github.com/ChromeDevTools/chrome-devtools-mcp/blob/57eb74e3c9/src/BrowserManager.ts#L495-L526), [Brave Windows evidence](https://github.com/trycua/cua/pull/4390), [default-profile restrictions](https://developer.chrome.com/blog/remote-debugging-port).

Use CDP for unambiguous inactive creation. [Chromium chooses an eligible window](https://github.com/chromium/chromium/blob/main/chrome/browser/devtools/protocol/target_handler.cc#L155-L189); it does not accept an exact destination window ID. When ambiguous or CDP is off, use the paired extension's [explicit window ID and inactive tabs](https://github.com/chromium/chromium/blob/main/chrome/browser/extensions/api/tabs/tabs_api.cc#L901-L978) or report setup required. Verify tab IDs in that window, not just a count. For navigation verify the committed destination; for closure, absence of the specific tab. Never select a different tab in the foreground window. Avoid activation and focus-changing dialogs even on failure.

## Native applications and limits

Use [Windows accessibility patterns](https://github.com/walidboulanouar/freefall/blob/9f629e4941/clients/windows/src/uia.rs#L240-L280) first, then bound background driver actions, then a fresh window-only screenshot to locate the control. Pixels never authorize system input. Recheck identity and read back control state. Reject actions that require activation or cannot be safely scoped. Confirm app launch by matching an actual window. A focus request may identify a target but cannot foreground it. Translate shortcuts to semantic operations or decline. Clipboard changes require explicit intent. No secure desktop, password entry, arbitrary global shortcuts, raw-input games or manual dialog handling. These remain manual handoffs, not a foreground fallback.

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

Log strategy, counts requested and verified, timing, stable error code, usage and result per action. Show copyable evidence in History and local aggregates in Profile. No secrets, field contents, raw audio or private URLs in learning data. Learning is optional; suggest workflows but require explicit promotion. Sources: [opendive event log](https://github.com/BOT-HARI-01/opendive/blob/edc1d9cc61/src/core/logger.ts), [localdive redaction](https://github.com/EschatiaLabs/localdive/blob/902032f695/src/localdive/agent/loop.py#L409-L424).

- Both “Start three new tabs in Brave Browser” and “Open three new tabs in Brave”: under 2 seconds on an authorized warm connection, zero model calls, exactly three new tab IDs in the existing intended window, unchanged selected tab and foreground.
- Exercise disabled access, multiple windows, lost replies, cancellation, concurrent tasks, conflicting targets and per-task approvals. Never duplicate a partially completed operation.
- Dictation during agent activity, including a pending approval: no interruption or accidental command. Target <300 ms release to insertion for warm short speech. Check high-quality playback with alternate capture, without modifying another audio session. Profile estimates must identify missing data. Require a left-monitor-only desktop preview.
