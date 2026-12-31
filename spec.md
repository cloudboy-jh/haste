---
title: "Haste spec"
type: spec
status: approved
created: 2026-12-15
tags:
  - spec
  - haste
  - voice
  - computer-use
  - cua-driver
  - rune
  - transcribe-cpp
  - windows
  - macos
---

# Haste spec

> [!info] Status
> Haste 0.5.0 Agent Remote development build. Desktop builds run on Windows x64 and Apple silicon Macs. The separately installed iPhone app can pair with multiple Macs and Windows PCs on the same network. Speech stays on the recording device. ChatGPT and OpenRouter are optional.

## Pitch

**Haste** is a voice remote for your computers. It transcribes speech on the recording device. Dictation goes to the field you’re editing, and built-in commands run without a remote model. For tasks that need reasoning, Haste’s agent uses your chosen provider and background tools while you keep working.

**In development: [Activity and Machines](docs/activity.md).** Group work by **Needs you**, **Working** and **Recently finished**. Keep idle sessions in Machines. Open the latest finished turn to read the agent’s answer before reported checks, files and workers. A finished turn alone doesn't verify a result. Follow up in the original session without moving the project or starting another chat.

**Proposed: [Layer 2](docs/layer-2.md).** Ask for an agent by name, choose between matching projects or start a new session. The harness owns the conversation. Local dictation works independently.

- **Built for dev surfaces.** The browser (including devtools and dev dashboards), Compi, the editor, terminals and the file explorer. Disappears when idle unless pinned.
- **Its own agent.** Haste runs a small, tight agent loop of its own, with a system prompt built around dev tasks. There is no bundled general-purpose coding agent.
- **Direct control first.** Open and Show bring the requested app forward. Browser work, playback and agent actions stay in the background. On Mac, use Brave or Chrome Automation for supported tab actions and explicit website chat commands. Keep Haste Tabs optional for background tabs. Use the Compi daemon for Compi and Cua Driver's background tools for other screen actions.
- **Standalone on-device voice.** No Hex installation required. Haste captures mic audio directly (`cpal`) and runs local streaming speech-to-text (`transcribe-cpp`, Parakeet Unified English by default — the same engine Hex uses), giving live streaming transcripts and frequency levels for the pill’s voice matrix.

## Where Haste fits in development

Coding agents work in your repository and terminal. Haste handles the work around them in browsers, desktop apps and Compi.

- **Dashboard chores with no CLI.** Setting up an OAuth app, App Store Connect and signing, Cloudflare or Vercel settings, GitHub repo settings, Stripe test products. You say it, and it clicks through in the background while you keep coding.
- **Checking what your agents built.** "Open the app, sign up as a new user, tell me what breaks." It clicks through the real UI and reports back with console errors and screenshots.
- **Bug repros.** "Reproduce the checkout bug in Chrome and grab the network logs."
- **Steering Compi by voice.** Kick off or nudge your Compi sessions, or check on a run, without leaving the file you're in.
- **Staying in flow.** Your hands never leave the editor. The side quest happens in another window.

### Scope

- **Everyday use:** dictation, applications, windows, displays, media, audio and supported browser actions. Developer tools get deeper integrations, not a separate product.
- **Development:** the browser, devtools, Compi, editors, terminals and file explorer. Haste can operate other allowed apps without building a dedicated workflow for each.

## Why separate from Compi

- **Form factor.** Compi is a multi-pane developer workspace. Haste runs in the background with a floating pill, quick tray controls and a desktop window.
- **No Compi bloat.** Voice, global hotkeys and overlay chrome stay out of Compi's daemon, protocol and installer.
- **Fast Rune app.** Built cleanly on Rune without rewriting Compi.
- **Separate process, Compi as a target.** Haste is its own app and process, not a mode inside Compi. It controls Compi as one of its dev surfaces through Compi's daemon rather than by clicking Compi's UI, and it can send task results and artifacts directly to a Compi session.

## Haste for iPhone (development)

An iPhone can select a Windows PC alongside a Mac. Windows sharing and each permission start off. Pair with matching codes. **System uptime**, **System readings** and **Media and volume** run locally without a provider. **View Activity** streams Windows Haste, Compi and linked OMP status. **File names**, **Agent answers** and **Direct work** require View Activity and turn off with it. Windows also requires **OMP replies** to send a follow-up or answer a shared OMP choice. Compi decisions and tool approvals stay on the PC. Reconnecting or looking up a request must not repeat it. Record the phone source and Windows destination without the submitted words or result.

The phone is another way to use Haste across apps, not a Compi client or a switch for the desktop microphone. The user chooses a computer, speaks or types and sees the response. The desktop owns execution, permissions and approvals.

[Haste for iPhone](docs/haste-remote-ios.md) remembers each paired computer separately. Select the destination for new tasks on Home. Swipe through active work on all connected computers without changing that destination. Decisions come first. Open a task on Home or in Activity; replies and notification taps stay with the original computer and task. When idle, suggest available shortcuts using local counts per computer and time of day, never saved speech or task text.

Test the microphone before pairing. Tap or hold Mercury on Home to give the Mac a task, or choose Type instead. Open More → Dictate on Mac to insert words literally in the original Mac field. If the field is unavailable, dictation stays on the phone for review and never becomes a command. Show live words only for confirmed dictation, unless hidden in Settings. Command recording uses purple and silver without live words. Stopping sends the final transcript unless review is enabled, a draft is open or the field is uncertain. Typed drafts require Send and remain commands unless prefixed with “Dictate”. Unfold Duo to see the Activity list beside the selected task.

The paired phone uses desktop Haste’s greetings, microphone checks and Discover without sign-in. It can request a background tab in an authorized Brave window. **Remote controls** adds running apps, window layout, displays, Haste task status and playback. **Desktop intelligence** separately enables questions through the Mac’s provider and new desktop tasks. Phone follow-ups have their own three-exchange, three-minute memory. General questions receive no desktop context or tools. By default, broader tasks require approval on the Mac before checking desktop context or using a model. With Review plans enabled, explicit phone tasks can propose a plan without capturing the foreground window. Neither sending a request nor approving a plan grants permission for a sensitive action.

**App control** allows opening, showing and minimizing named apps. **Dictation** inserts literal text into the field selected on the Mac when dictation starts. Recheck the field, contents, available selection and permissions before inserting. Editors that require Paste can use temporary Mac clipboard access with permission, without a browser connection. Never submit the field, execute the words or send them to a provider. Each permission is independent and starts off.

**View Activity** shares permitted session labels, workers, observed milestones and reported results while connected. Only share a GitHub pull request link when enabled for that session. **Direct work** allows replies, exact choices, dismissal, clearing results and stopping Haste or an opted-in OMP turn. **Review plans** separately shares proposed Haste plans and lets the paired phone approve or decline the current proposal. All three permissions start off. Strict mode keeps approvals on Mac. Never turn a stale reply into a new command or a dictation. Private alerts and tracked Live Activities show status and counts, not session labels. Unlock and check the latest version before reviewing or starting a draft.

**Agent answers** is off by default per phone, independent of sending replies. Fetch only the selected live OMP or Compi session’s exact finished turn while reviewing it. Never substitute an older answer, infer one from status or read terminal output. If unavailable, point to the original session. Keep answers out of alerts, receipts and History. Remove the answer when the task changes, the review closes or access ends. Keep the selected task, reading position and unsent draft through Duo folds. A spoken or typed follow-up requires explicit Send to that same session.

**Profile** is a separate, off-by-default Mac permission. Show the paired devices under More → Profile on iPhone and Duo. Only while viewing Profile, read retained word and task totals, the most-used allowed apps by task count and personal vocabulary. Never share task history, dictated text or provider details. Keep vocabulary editing on the Mac.

**Mercury and Dynamic Island.** With Remote controls enabled, tap Machines for Mac volume, 10-point steps and mute without a new task. A tap recording can continue outside the app. Stop or cancel from the Island or Lock Screen. Show status and levels, never private text. Unlock to review decisions in Activity.

**Website chat** is an explicit command, not dictation. Use open Grok or ChatGPT tabs in the authorized Mac browser. Require one Mac approval to send or clear the exact text. Only share a website reply with the iPhone after approval under Desktop intelligence. Keep website content out of Haste History and provider memory.

Build with the **iOS 27.1 SDK or later**. Standard iPhone and both iPhone Duo layouts are required from Phase 1. Folding must preserve the draft and request without repeating the action. Test primarily in Simulator against a real desktop, then verify voice and pairing on hardware.

## User experience

The goal is very low friction: install once, sign in once, then hold and talk.

1. **Start Haste.** Unzip the desktop release. On Mac, move the signed and notarized app to Applications. For an isolated development profile, run `cargo dev --settings` from source. Grant Accessibility for the chosen Mac app (`Haste` or `Haste Dev`); screen recording is optional.
2. **First run.** Haste Voice verifies and reuses a compatible local NVIDIA Parakeet model. If none is available, locate one or explicitly download it. ChatGPT and OpenRouter are optional for tasks requiring reasoning. Credentials stay in the OS keychain.
3. **Use it.** Hold Left Alt on Windows or Left Option on Mac to dictate. Select a text field before releasing. For commands, click Mercury on the desktop or Home, or hold Left Alt+Win on Windows or Option+Command on Mac. Adding Win or Command while dictating keeps the recording and switches to command mode. Release either key to finish.
4. **Long instructions.** Double-tap the hotkey to lock recording on. Press it once more to stop and send.
5. **Steer.** Choose Steer on a task and use the Command shortcut shown in General.
6. **Approvals.** Approve or deny the displayed action, or use the Command shortcut after choosing Steer. Dictation never answers an approval.
7. **Stop.** Escape discards unsent speech without stopping tasks. Ctrl+Alt+K stops everything. Option+Command+Escape remains macOS Force Quit.

## Task complexity

Use the simplest execution path that can deliver the requested outcome. These are product rules, not modes the user selects. A long sentence can still describe one local action. Ask about an unclear target instead of escalating to an agent.

1. **Dictation** — “Open Discord.” Insert those words in the field selected when recording finishes. Never execute them, even if insertion fails.
2. **Machine action** — “What’s running?” or “Pause Spotify.” Read or control the named machine directly. Return the answer or a short confirmation.
3. **Compound command** — “Pause Spotify, then open Discord.” Check the whole request before acting. Use native controls in order. Report what ran and where execution stopped; don't send failed actions to an agent.
4. **Guided workflow** — “Sign in to GitHub” or “Install Blender.” Use the provider or installer, ask for a missing choice such as the destination, then verify the outcome.
5. **Agent task** — “Find why the build failed.” Give one agent the investigation. Show findings and evidence. Propose edits separately if the request was read-only.
6. **Chained agent work** — “Use OMP to update sign-in across the API, desktop and iPhone repos on BruisedPear.” Show one goal and a plan per repository. Let the user accept or decline each. Run independent parts together, wait for prerequisites, then check the combined result. Show which parts failed or were skipped. Arbitrary agent chains and combined verification are design targets, not promises of the current build.

Permission depends on the action, not its complexity. Answer a shared decision once. A separate sensitive action may need its own approval. Dictation stays private, quick controls need no persistent task, and longer work stays available in Activity after closing the task view.

## Core loop (v1)

1. You are on the desktop or in any app.
2. You press and hold Haste's global hotkey.
3. Haste:
   - Uses window context when available and permitted. A global command does not require a focused app.
   - Shows the non-activating pill on the monitor under the pointer, unless you have saved a position.
   - Starts local microphone capture and streaming recognition. Show optional provisional words only during dictation in an allowed app. Commands and task replies never show words. Switching to Command hides the preview without restarting the recording.
   - On Mac, lower supported speaker output during recording without muting it. Restore the level when recording ends unless the output or volume changed.
4. You let go (or, after a double-tap lock, press again).
5. Dictation treats questions, commands and leading “Haste” or “Dictate” as text. Verify the field selected at release and recheck it before insertion. No field means a recoverable local draft, never a command. Protected fields and excluded apps block dictation. Silence takes no action. Commands and armed task replies use the Command shortcut regardless of focus.
   - Busy microphone or app: at most three attempts total before a write. Never automatically repeat an uncertain edit or retry denied permissions.
   - Questions about local time, date, weekday, time zone, battery and OS version need no AI provider, task slot or active window.
   - Uptime since boot, CPU usage, memory, startup disk space, battery level, network status, running apps and displays use local readings. A paired iPhone needs Remote controls to check these on the Mac. Unsupported hardware measurements stop locally, without an AI call.
6. Haste handles app requests, window placement, explicit playback and speaker controls, its own Settings, navigation and tab lookup locally. Familiar commands run directly. Running apps, displays and, on Mac, the current track are read from the system without a model. Haste interprets paraphrases on-device without a sign-in. “This window” and “that app” refer to the window at shortcut press. If Haste is in front, they refer to the last app you were in, except closing or quitting, which needs a name. “Other monitor” is relative to the window being moved. Ambiguous commands ask for clarification. Complex tasks can use the model with the transcript and available context. “Open Spotify” launches, restores or brings Spotify forward. “Split Spotify left” arranges its window even if active or minimized. “Pause Spotify” controls playback without bringing it forward. Confirm before closing a window or quitting an app.
7. The agent calls the model and runs actions until verified complete, preferring direct control (browser via CDP, Compi via Compi's daemon) and falling back to Cua Driver background tools.
   - When the task ends, History keeps the attempted steps, timing, and available artifacts, even on cancellation. Copy or send results to Compi from History. If Haste needs more detail, it asks and History records a question, not a failure.
   - History lists tasks and dictation separately. Dictation keeps the last 500 entries with their text, app and time on this device, including words that didn’t reach the app. iPhone dictation isn’t saved. Dictation and microphone problems appear briefly in the pill.
   - If a Mac editor reports only its window or a container, Haste waits briefly for the text field. If it still can’t identify the field, recover the words from History → Dictation. On iPhone, show unsent dictation separately from the request box. The user can explicitly check a new field, then tap Insert on Mac. Never send automatically on a late confirmation or a new field check. To give a command instead, slide right on the pill while recording.
   - Simple actions confirm briefly. Dictation shows no message because the words appear in the field. Lists and longer results stay open until dismissed. While tasks run, the pill stays visible with a task count. The list opens on the roomier side. Dictation can run alongside tasks.
   - The agent cursor glides to each action's position.

## Loop details

Some loop ideas below are borrowed from [Freefall](https://github.com/walidboulanouar/freefall) (MIT).

- **Direct control before clicking.**
  - **Browser:** driven through the **Chrome DevTools Protocol** (CDP) first (attaches if a debug port is open, otherwise launches an isolated background browser profile without stealing focus), reading and acting on the DOM/accessibility tree and capturing console errors and network logs.
  - **Compi:** driven through **Compi's daemon** IPC rather than clicking Compi's UI.
  - **Fallback:** **Cua Driver** background screen control (`cua-driver mcp`, curated background-only toolset). The never-take-real-input rule applies to every route.
- **Dev-task system prompt.** Focused on dev tasks and dev surfaces.
- **Observation.** Accessibility tree / element tokens from Cua Driver or DOM/AX tree from CDP. Stale targets are refused and trigger re-observation instead of blind clicks.
- **Act while streaming.** Tool calls stream and dispatch cleanly without waiting on unrelated prose.
- **Done verification.** Re-observes the target before accepting "done"; refuses "done" if the last action changed nothing on screen.
- **Stuck detection.** Repeated identical actions nudge the model to change approach, then cleanly stop as stuck.
- **Unexpected change.** Re-observes and replans when state shifts unexpectedly.
- **Per-task limits (configurable in Settings).** Starting values: **12 turns**, **90 seconds** wall time, and an output token cap (60k default, tuned on OpenRouter; omitted on ChatGPT Responses route where `max_output_tokens` is disallowed).
- **Safety gate.** Every action passes through the app allowlist, excluded-apps list, and approval rules before running.
- **Dev artifacts as output.** Console errors, network logs, screenshots, and repro steps — saved to History, copied to clipboard, or sent to Compi.
- **Cleanup.** On every exit path (done, cancel, error, stuck, limit), Haste calls Cua Driver `end_session` so no held input remains.

## Hard constraints

- **Never take the user's real mouse or keyboard.** Only explicit user requests to open or show an app may bring it forward. Keep automation in the background (`cua-driver mcp`, CDP, Compi daemon). Never use `SendInput`, `SendKeys`, `SetCursorPos` or Cua Driver foreground delivery.
- **On-device speech only.** Audio stays on the recording device. Desktop uses `cpal` + `transcribe-cpp` without Hex. The iPhone app transcribes locally and sends only submitted text to the paired computer. No cloud audio uploads.
- **Don't rebuild Compi.** No terminal multiplexer, worktree manager, git/diff viewer, or agent login/updater matrix.
- **Stay a separate app from Compi.** Separate process; Compi is a target surface via its daemon.

## Architecture

```mermaid
flowchart TD
    U([Hold shortcut and speak]) --> V[Parakeet on your PC]
    U --> X[Check exclusions and capture command context]
    X --> R{Speech route}
    V -->|Transcript| R
    R -->|Dictation shortcut| F{Verify field at release}
    R -->|Explicit task reply| S[Respond to selected task]
    F -->|Writable| D[Recheck field and insert text]
    R -->|Command shortcut or Mercury click| P{Local command match?}
    F -->|Protected, changed or uncertain| E1[Stop without running a command]
    P -->|Yes| G[Check permissions and approvals]
    P -->|No| A[Haste agent]
    A -->|Transcript, context and tool results| M[Model via ChatGPT or OpenRouter]
    M -->|Proposed action| G
    G -->|Allowed| T[Background tools]
    T --> B[Browser or Compi daemon]
    T --> N[Windows UI Automation or Cua Driver]
    B --> E[Check result]
    N --> E
    E -->|More agent steps| A
    E -->|Outcome and artifacts| H[Task history]
```

| Layer | Implementation |
| --- | --- |
| **Platforms** | Windows and macOS, with native hotkeys, context capture, dictation, window control, app launch, and extension bridge backends. |
| **UI, tray and overlay** | **Rune** ([anomalyco/rune](https://github.com/anomalyco/rune)), pinned to rev `21b8b993`: tray icon, non-activating Mercury pill, click-through gliding pointer and grouped Settings. |
| **Local dev loop** | `cargo dev` shares one development ChatGPT session across linked worktrees, separate from the installed app. Settings, history and OpenRouter are per checkout. The dev window opens on the leftmost display. Rebuilds defer restart until idle. `cargo dev --preview` runs only the UI. |
| **Global hotkey** | Native hotkey (`RegisterHotKey` on Windows; Carbon/CGEventTap on macOS). Hold-to-talk, double-tap to lock, mid-task steering, spoken approval answers, and a separate kill chord. |
| **Voice input** | Haste Voice uses `cpal` and `transcribe-cpp` with NVIDIA Parakeet Unified English (0.6B Q8_0). Check a saved location, Haste and Hex model folders and Hugging Face caches before offering a download. Never change another app's weights. No Hex dependency. |
| **Context capture** | Foreground window title, PID, and process name on press (Win32 `GetForegroundWindow` + `QueryFullProcessImageNameW`; macOS `NSWorkspace`). |
| **Agent** | Haste's own Rust + tokio agent loop with dev-task prompt, limits, stuck detection, done verification, steering, and safety gate. |
| **Model access** | **Continue with ChatGPT** (primary, OpenAI Responses API) or **Sign in with OpenRouter** / key paste (fallback). |
| **Computer use** | Direct control first: browser via CDP, Compi via Compi's daemon. Fallback: Cua Driver (`cua-driver mcp`, 48 curated background tools). |
| **Secrets** | OS keychain: Windows Credential Manager and macOS Keychain (`keyring`). |

### Project conventions

Haste follows splice's conventions: one Rust binary (`haste`), `--json` on every command, failures printing `error:` / `fix:` lines to stderr and exiting 1, `AGENTS.md`, `SKILL.md`, and `spec.md` in the repo, and `cargo dev` matching Compi.

## Model access

There is no Haste account. Secrets are stored in the OS keychain (never plain files).

| Path | How it works | Notes |
| --- | --- | --- |
| **Continue with ChatGPT** (primary) | OpenAI's documented open-source local OAuth flow: Authorization Code + S256 PKCE on `http://127.0.0.1:<port>/auth/callback` (must be `127.0.0.1`, not `localhost`), self-registering with `client_id=dynamic_agent_client`, `agent_name_hint=Haste`, and persistent `ext_agent_host_id`. Scopes: `openid profile email offline_access resource.invoke chatgpt.tokens.use.direct`, resource `https://api.openai.com/v1`. | No waitlist for locally run open-source apps (paid/hosted apps need the interest form). Calls `POST https://api.openai.com/v1/responses` with `store: false`, `stream: true`, `instructions` (no `role: "system"`), omitting `max_output_tokens`/`temperature`/`previous_response_id`. Discovers models via `GET /v1/models` (`visibility: "list"`). Rotating 30-day refresh tokens serialized under a lock. Must show **Continue with ChatGPT**, one-time plan-usage notice, **Using ChatGPT plan**, and **Manage usage** (`https://chatgpt.com/settings/usage`) as primary action on `429` (`subscription_sharing_usage_limit_exceeded`). |
| **Sign in with OpenRouter** (fallback) | OAuth PKCE (`https://openrouter.ai/auth?callback_url=http://localhost:<port>/callback&code_challenge=...&key_label=Haste`) exchanged at `POST /api/v1/auth/keys` for a user-owned API key, plus manual key paste. | Calls `POST https://openrouter.ai/api/v1/chat/completions` with streaming. Deep-link key management via `https://openrouter.ai/keys/<sha256>`. Supports Claude, Gemini, GPT, etc. |

- **Not offered:** Claude Pro/Max/Ultra and Google AI Pro/Ultra subscription logins (prohibited for unlisted third-party apps; reach Claude/Gemini through OpenRouter). Do not reuse `~/.codex` tokens or call `chatgpt.com/backend-api`.

## UI specification

### Visual identity & palette

The original holographic hare in `assets/app-icon/` is Haste's application artwork.

- **Settings:** graphite window, integrated navigation, Inter typography and restrained purple selections. No foil effects on controls or panels.
- **Overlays:** obsidian pill, pearl text and sculpted pointer. Moving silver, lavender, violet, pink and cool blue foil reflections wrap both perimeters. Reduce motion keeps a static rim and removes glides and trails.
- **Semantic states:** approvals shift the pill rim to **warm gold/amber** (`#F59E0B` / `#FDE68A`) so pauses stand out in peripheral vision; errors/limits use muted coral (`#F87171`).

### 1. Floating status pill (centerpiece)

- **Default position:** bottom-center above the taskbar on the monitor under the pointer when the pill appears. It stays put during a task.
- **Drag & pin:**
  - Drag anywhere on the pill to reposition it; remembers the last spot (resettable in Settings).
  - Normally **disappears completely when idle** (0 opacity / unmounted).
  - **Always show pill** in Appearance or the tray keeps a 96 × 38 pt obsidian capsule visible. The centered gummy hare head and beveled 3 pt rim with thicker reflective ends match the iPhone pill. The hare rests between occasional ear flicks, with no continuous redraws.
  - **Hare motion:** the ears perk up for listening and snap forward for Command. The head bounces while working, tilts with a pulsing glow for attention and hops once for a verified success. Cancellation stops the hop immediately. Reduce Motion uses still poses instead.
  - **Hover** shifts the reflections and reveals a pearl chevron pointing toward the roomier side. Click the pill body to listen using the primary shortcut's routing, then click again to send. Click the chevron or right-click the pill to open the attached Settings and Auto-hide menu. Clicking the pill again, clicking outside, Escape or starting speech closes it. Dragging only moves the pill. The pill does not take focus; transparent margins pass clicks through.
- **States of the same capsule:**
  - **Pinned idle ↔ voice matrix:** recording starts immediately. Chrome gathers around the hare (0–60 ms), the shell widens and the hare slides left (60–160 ms), the matrix emerges (100–220 ms) and the hare turns pearl (180–280 ms). A direct return to idle reverses the motion from its current frame. Reduced motion switches immediately. Listening never opens a panel.
  - **Listening (hold):** 156 × 38 pt obsidian shell with a beveled graphite rim, no halo. The hare bobs gently to the left of a 27 × 7 matrix. Speech lights the dots symmetrically from a dim centerline, with a single holographic reflection and pearl peaks. Attack 25 ms, decay 160 ms. Reduced motion changes only centerline brightness. Show the lock indicator when locked. By default, the same pill expands on the first words of verified dictation. Keep the newest words on one line and fade overflow on the left. **Appearance → While dictating → Voice matrix** hides words.
  - **Thinking / working:** a wave travels across the matrix, then makes way for one live step line (e.g., `Reading console errors in Chrome`).
  - **Conversation:** greetings and microphone checks get a three-second reply. “What can you do?” opens Discover with clickable examples. General questions open an answer with Copy, Collapse and Dismiss. The provider receives only the question and recent conversation, never tools or window context. Keep the last three exchanges in memory for three minutes, separate from tasks, approvals and History.
  - **Expansion:** answers, Discover, tasks, approvals and error details grow out of the pill on the roomier side of the screen. A single obsidian silhouette with a liquid metal join expands over 460 ms and returns to the capsule on collapse. New speech can interrupt it. Reduced motion switches immediately.
  - **Needs approval:** open task controls with the complete pending action and gold approval accent. Approve or deny only the displayed request.
  - **Done / error / stuck / limit:** the rim settles to pearl-violet or coral. Open **Details** to read and copy a failure without a timeout. A ChatGPT plan limit offers **Manage usage**.

### 2. Agent cursor & trail

- **Always 100% click-through** and non-activating.
- A sculpted arrow with a holographic edge, distinct from the user's pointer. The hare is never the cursor.
- Glides along a 100–150 ms eased arc to each tool action's target position, leaving a short fading iridescent ribbon trail and a subtle click ripple. Clicks never wait on the animation.

### 3. System tray icon & menu

- The full-color hare identifies Haste in the Dock, taskbar and app switcher. The menu bar and notification area use a monochrome hare that follows the system theme.
- Click the hare to see voice and task status, fix permissions, choose a microphone, switch Voice Isolation and Always show pill, pause or resume voice, open recent activity or Settings, or quit. Click the header to open Home. Escape, another click on the hare or a click outside closes the panel.

### 4. Desktop window

On Mac, Haste opens to Home after setup. Click Mercury to speak a new task or type one. Keep decisions separate from the pill. Review model-driven work before tools run. Dictate with Talk in the original text field. Saved dictations stay in local History. In Activity, search or filter the list and select a task to review plans, results, workers or follow up in the original session. Dismiss hides the displayed revision. Clear results hides finished, failed, cancelled and unknown results. Neither stops a task or deletes History. Mercury follows the selected theme and returns to the floating pill when you leave. Closing the window leaves shortcuts and tasks running. Pause Haste stops voice input without cancelling tasks; Quit ends the app.

**Machines** shows local activity, apps and windows, playback, displays, project file search, terminals, agents and system status. Add a Windows PC or Ubuntu server using an existing trusted SSH alias. Remote status is read-only. On Mac, click Mercury and review the request for the selected computer. No automatic delegation or fallback to this Mac. On Windows, voice commands stay on this PC. Open iPhone sharing from Machines to pair the PC in Devices. Preview a supported terminal pane only on request, without attaching or saving the screen. See [Machines](docs/activity.md#machines).

1. **General** — status, shortcuts, Hold or Tap activation and launch at login.
2. **Voice** — Haste Voice, model location, microphone selection, text style, vocabulary and sound effects. Voice Isolation is on by default. It favors foreground speech and adapts to room noise on the device. The pill and live transcription use the filtered audio without waiting to identify a speaker. Equally loud voices can still mix. Compare records four seconds and plays the original, then the filtered version. Neither recording is saved.
3. **Intelligence** — optional providers and models.
4. **Devices** on Mac — pair an iPhone, allow Remote controls or Review plans and inspect Advanced access. Browser and Media open from here. **Connect** requests browser Automation and **Request access** asks for Spotify or Apple Music permission. Keep optional background tabs under **Browser → Advanced**. Windows keeps **Connections** for browser setup.
5. **Privacy & permissions** — approval policy, app exclusions and permissions. Appearance, including System, Light, Dark and reduced motion, lives under General on Mac.

The collapsible Mac sidebar shows Home, Activity, Machines, History and Discover, with Profile and Settings below. The Activity count shows items that need attention. Open Settings to see the desktop preferences. General → Advanced contains Projects and Skills.

Dispatch opens the task on Home. Close or start a new task without cancelling work. View in Activity opens the same task, never another task with a similar title. Plans use **Decline** and **Accept**. Folder, account and agent choices require an explicit selection. Never interpret a generic “yes” as a selection.

- **Connect GitHub** uses GitHub device sign-in and requests read-only profile access. Verify the identity before offering to save it. Keep codes and credentials out of History, notifications and model prompts.
- **Install Blender on BruisedPear** uses the configured machine, never a guessed substitute. Show the source, destination and permission before writing. Check the result. Trusted SSH connections remain read-only outside individually approved operations.
- **Use Oh My Pi to update sign-in across all three repos on BruisedPear** requires an exact match. Review each checkout and agent before sharing selected clean, tracked source. Report observed file and line changes separately from test results. No push, commit or project commands. Remote writes require one-time approval on Mac.

On iPhone, More → Settings → Navigation offers Automatic, Bottom and Side. Automatic uses right-side icons below the clock on open and closed Duo and centered bottom navigation on standard iPhone. Show Home, Activity, Machines and More. Mark Activity when an item needs attention. Tap Machines for the compact remote, tap outside to close, or swipe up on Machines to see controls, sessions and displays. More contains History, Discover, Profile and Settings. Use Pearl glass in light mode and Obsidian in dark mode. Only show connected progress for multiple reported steps. Keep workers separate from steps. Home can show up to two worker updates or a short decision. Only Send answer submits a choice.

### 5. First-run onboarding

The main Rune window opens with the same hare and Haste wordmark as Settings.
1. Haste Voice shows the local model source or offers Download model and Locate model. Audio stays on-device. Show the configured shortcuts and macOS permissions where applicable.
   - On Mac, microphone access enables voice. Accessibility enables shortcuts, insertion and window control. Without it, click Command on the pill. Screen Recording is optional in Privacy. Guide permissions beside System Settings and dismiss on grant. Losing shortcut access discards unsent speech, not running tasks.
2. Optional provider sign-in explains what may leave the device. Offer ChatGPT or OpenRouter, including API key entry. The browser directs users back to Haste for connection status or retry; receiving a code alone does not prove sign-in.
3. Continue when ready or finish setup later.

## Approvals and control

- **Autonomous (default):** routine actions on identified targets run without interruption. Sensitive actions such as sending, deleting, submitting or purchasing require confirmation.
- **Balanced:** also ask before controlling an unfamiliar app for the current task. **Strict:** confirm each input.
- **Voice answers:** explicitly arm the task with Steer, then answer with the Command shortcut. A normal dictation gesture never supplies consent.
- **Excluded apps:** windows of excluded apps (e.g., 1Password, Bitwarden, KeePass) are never captured and never targeted.
- **Kill switch:** dedicated kill chord stops dictation and the running agent immediately and calls cleanup.

## Steering (mid-task)

- Use Steer on the intended task, then the Command shortcut to change direction.
- Saying `"stop"`, `"cancel"`, or `"never mind"` cancels the task.
- Double-tap lock applies to the initial recording; kill cancels from any state.

## Non-goals (v1)

- Streaming desktop video to a vision model.
- Foreground mouse/keyboard takeover.
- A multi-agent harness or managing logins for other agents.
- Building Haste into Compi, or a Compi voice mode.
- Generalist personal-assistant workflows (calendar, email, booking, shopping, Jira).
- Automatic spoken replies or continuous always-on-mic listening. Explicit “Read me the response” reads the website reply on the requesting device.

## Build milestones & next steps

[Desktop and iPhone roadmap](docs/next-steps.md#iphone-remote), in release order:

- [x] **0.2.1 — Mercury and Dynamic Island.** Task and result cards, Mac volume drawer, optional Profile, both Duo displays, standard iPhone and Lock Screen recording controls.
- [ ] **0.2.2 — Dictation and commands.** Live words for verified dictation, a dedicated Command control and mid-recording switching on desktop and iPhone. Verify on paired devices before release.
- [ ] **0.3.0 — Activity and Machines.** Start with Mac and iPhone. Discover work already running, follow up in the original session and answer specific decisions with separate permission. Verify results against the source. Extend direct access to existing private networks.
- [ ] **0.4.0 — Shortcuts, glances and alerts.** Prove recording shortcuts, StandBy and private notifications for decisions, requested milestones and completion while the app is suspended.

### Desktop milestones

- [x] **Spec + `cargo dev`** — `spec.md`, `[profile.preview]`, `.cargo/config.toml`, `tools/haste-dev` isolated watch/hot-restart runner.
- [x] **Rune shell, Mercury pill, agent cursor and tray** — persistent placement, attached idle menu, reactive voice matrix and reversible transitions. Verified with GPU snapshots and Windows preview.
- [x] **Conversation** — local greetings, microphone checks and Discover, plus provider answers and short follow-ups without desktop tools.
- [x] **First-run design** — local voice first, shared Haste wordmark and branded browser sign-in return.
- [x] **Embedded Voice & Dictation** — `cpal` + `transcribe-cpp` Parakeet Unified English, single-key `Left Alt` hold-to-talk, Bluetooth-avoidance mic hygiene, and UIA `ValuePattern`/`TextPattern` dictation (including GPUI/Compi composers).
- [x] **Auth, Settings, Profile & Safety** — OS keychain, ChatGPT Responses API PKCE, OpenRouter PKCE/key paste, grouped Rune Settings, Profile with nested My System, allowlist and excluded apps.
- [x] **Direct Control Layer (Windows)** — local app and window commands, multi-monitor placement, authorized Brave/Chrome sessions, Windows UI Automation, Compi daemon IPC and Cua Driver background tools.
- [ ] **Browser extension rollout** — publish/sideload and verify the companion extension (`extension/`) for full multi-window tab control (switch/close/reopen/explicit window targeting).
- [ ] **Workflow promotion & multi-step recovery** — promote frequent local patterns to skills and harden Cua/UIA fallback recovery on multi-step LLM tasks.
- [x] **Second platform (macOS)** — native CGEventTap hotkeys, Accessibility onboarding, AX dictation/context/window backends, app launch and Tabs bridge, native menu-bar dropdown tray, rounded app icon, and `tools/package-macos.sh`.
- [x] **Desktop distribution** — GitHub Actions builds Windows and Haste Tabs. Sign and notarize the Mac app locally, then publish all three archives with checksums.
- [ ] **Installed upgrades** — verify upgrades from a published release on both platforms, including recovery from a failed restart.

## Decisions

- Name: **Haste** (`publish = false`, binary `haste`).
- Standalone embedded STT (`cpal` + `transcribe-cpp`, Parakeet Unified English — offline, no Hex dependency).
- Visual identity: graphite Settings, violet accents, an obsidian Mercury pill and a pearl hare beside the active voice matrix.
- Floating pill: bottom-center on the pointer’s monitor unless dragged to a saved position. Appearance controls visibility and placement reset.
- Model access: **Continue with ChatGPT** (public Responses API + `127.0.0.1` PKCE) and **Sign in with OpenRouter** (PKCE on `localhost` + paste), stored in OS keychain.
- Fast Compi-style `cargo dev` workflow (`tools/haste-dev` + `[profile.preview]`).
- Separate process from Compi; controls Compi through Compi's daemon and dictates into its composer via UIA.
