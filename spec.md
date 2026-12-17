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
> Approved for build, December 15, 2026. Updated from the initial draft with: standalone embedded speech-to-text (no Hex dependency — same `cpal` + `transcribe-cpp` Parakeet brain as Hex), the full holographic UI spec (palette, pill, cursor, 4-tab Settings window, tray, first-run), verified Sign in with ChatGPT (Responses API) and OpenRouter PKCE auth flows, and a Compi-style `cargo dev` hot-restart workflow.

## Pitch

**Haste** is an open, lightweight desktop companion for Windows and macOS, and a voice agent with a specialty: **Skydive for developers**, not a generalist voice agent. Your coding agents live in the terminal; Haste handles the GUI-only dev work outside it. You hold a global hotkey from any app, say what you want done, and Haste's own small agent does it in the background, using direct control where it can (the browser through the Chrome DevTools Protocol, Compi through Compi's daemon) and **Cua Driver** background screen control as the fallback. While it listens and works, a holographic dark pill tracks your voice live and an agent cursor glides to where it acts. It never takes your mouse, keyboard or window focus, so you keep working while it runs.

- **Built for dev surfaces.** The browser (including devtools and dev dashboards), Compi, the editor, terminals and the file explorer. Disappears when idle unless pinned.
- **Its own agent.** Haste runs a small, tight agent loop of its own, with a system prompt built around dev tasks. There is no bundled general-purpose coding agent.
- **Direct control first, background only.** The browser is driven through the Chrome DevTools Protocol and Compi through its daemon. Screen actions fall back to Cua Driver's background tools.
- **Standalone on-device voice.** No Hex installation required. Haste captures mic audio directly (`cpal`) and runs local streaming speech-to-text (`transcribe-cpp`, Parakeet Unified English by default — the same engine Hex uses), giving live streaming transcripts and real mic amplitude for the pill's holographic shimmer.

## Skydive for developers

Coding agents already handle code, the terminal and APIs. What they can't touch is the GUI-only work around development, and that's where time gets lost. Haste is the voice agent for that work: instead of being a generalist, it is fast and reliable at the dev surfaces a developer actually uses.

- **Dashboard chores with no CLI.** Setting up an OAuth app, App Store Connect and signing, Cloudflare or Vercel settings, GitHub repo settings, Stripe test products. You say it, and it clicks through in the background while you keep coding.
- **Checking what your agents built.** "Open the app, sign up as a new user, tell me what breaks." It clicks through the real UI and reports back with console errors and screenshots.
- **Bug repros.** "Reproduce the checkout bug in Chrome and grab the network logs."
- **Steering Compi by voice.** Kick off or nudge your Compi sessions, or check on a run, without leaving the file you're in.
- **Staying in flow.** Your hands never leave the editor. The side quest happens in another window.

### Scope

- **In scope (dev surfaces):** the browser, including devtools and dev dashboards; Compi; the editor; terminals; the file explorer.
- **Out of scope:** calendar, email, booking, shopping, and PM tools like Jira. Haste gets no prompting or tuning for these. It can still operate other apps under the chosen approval policy.

## Why separate from Compi

- **Form factor.** Compi is a multi-pane developer workspace. Haste is a tiny tray app plus a floating pill and a dedicated settings window.
- **No Compi bloat.** Voice, global hotkeys and overlay chrome stay out of Compi's daemon, protocol and installer.
- **Fast Rune app.** Built cleanly on Rune without rewriting Compi.
- **Separate process, Compi as a target.** Haste is its own app and process, not a mode inside Compi. It controls Compi as one of its dev surfaces through Compi's daemon rather than by clicking Compi's UI, and it can send task results and artifacts directly to a Compi session.

## User experience

The goal is very low friction: install once, sign in once, then hold and talk.

1. **Install.** One install command (PowerShell on Windows, shell script on macOS) sets up Haste plus Cua Driver if missing, adds Haste to startup, and puts the tray icon in place.
2. **First run.** Plain privacy notice (screenshots and element lists go to your chosen model; audio stays on-device), then choose how to reach a model: **Continue with ChatGPT** or **Sign in with OpenRouter** (PKCE or paste key). Secrets live in the OS keychain. Downloads the local Parakeet Unified English speech model automatically. There is no Haste account.
3. **Use it.** Hold Left Alt on Windows and speak. Words stream onto the holographic pill as you talk; let go to send. The pill switches to live step status and the agent cursor glides to where it acts.
4. **Long instructions.** Double-tap the hotkey to lock recording on. Press it once more to stop and send.
5. **Steer.** Talk again while it runs to change direction.
6. **Approvals.** When the agent needs approval, the pill expands into a warm-gold card showing the pending action. Hold the hotkey and say "yes" or "no" (or click if pinned).
7. **Stop.** Ctrl+Alt+K cancels dictation or the active task.

## Core loop (v1)

1. You are on the desktop or in any app.
2. You press and hold Haste's global hotkey.
3. Haste:
   - Uses window context when available and permitted. A global command does not require a focused app.
   - Shows the non-activating pill on the monitor under the pointer, unless you have saved a position.
   - Starts local mic capture (`cpal`) and streaming transcription (`transcribe-cpp`, Parakeet Unified English), feeding live RMS amplitude into the holo shader and streaming partial words into the pill.
4. You let go (or, after a double-tap lock, press again).
5. In Smart mode, Haste inserts dictated words only into a verified editable field. Silence closes the pill without taking action.
6. Haste handles simple launch, navigation, and localhost tab lookup commands directly. Other tasks use the model with the transcript and available context.
7. The agent calls the model and runs actions until verified complete, preferring direct control (browser via CDP, Compi via Compi's daemon) and falling back to Cua Driver background tools.
   - When the task ends, History keeps the attempted steps, timing, and available artifacts, even on cancellation. Copy or send results to Compi from History.
   - Simple actions and dictation confirm briefly. While tasks run, the pill stays visible with a task count and a downward list. Dictation can run alongside them.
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

- **Never take the user's real mouse, keyboard or focus.** All GUI automation goes through background tools (`cua-driver mcp`, CDP, Compi daemon). Never use `SendInput`, `SendKeys`, `SetCursorPos`, `SetForegroundWindow`, or Cua Driver foreground delivery.
- **On-device speech only.** Mic audio never leaves the machine; local transcription via `cpal` + `transcribe-cpp` (no cloud audio uploads, no Hex requirement).
- **Don't rebuild Compi.** No terminal multiplexer, worktree manager, git/diff viewer, or agent login/updater matrix.
- **Stay a separate app from Compi.** Separate process; Compi is a target surface via its daemon.

## Architecture

```mermaid
flowchart LR
    U([User holds hotkey and speaks]) --> K[Haste global hotkey]
    K -->|on press| X[Context capture: active window]
    K --> V[Embedded STT: cpal + transcribe-cpp]
    V -->|live RMS + partials| O[Rune overlay: holo pill + cursor]
    V -->|final transcript| A[Haste agent loop, Rust + tokio]
    X --> A
    A <-->|streaming + tools| M[Model: ChatGPT Responses API or OpenRouter]
    A -->|direct control: DOM / console / network| B[Browser via CDP]
    A -->|direct control| P[Compi daemon]
    A -->|fallback: background screen actions| C[Cua Driver, cua-driver mcp]
    B --> D[(Windows / macOS desktop apps)]
    P --> D
    C --> D
    B -->|console errors, network logs| A
    A -->|dev artifacts| R[History, Clipboard, or Compi session]
    C -->|action positions| O
    A -->|status, approvals| O
```

| Layer | Implementation |
| --- | --- |
| **Platforms** | Windows first, macOS in Slice 7. |
| **UI, tray and overlay** | **Rune** ([anomalyco/rune](https://github.com/anomalyco/rune)), pinned to rev `21b8b993`: tray icon, non-activating holographic pill, click-through gliding pointer and five-tab Settings. |
| **Local dev loop** | `cargo dev` runs the live agent with isolated settings and credentials. The dev window opens on the leftmost display. Rebuilds defer restart until idle. `cargo dev --preview` runs only the UI. |
| **Global hotkey** | Native hotkey (`RegisterHotKey` on Windows; Carbon/CGEventTap on macOS). Hold-to-talk, double-tap to lock, mid-task steering, spoken approval answers, and a separate kill chord. |
| **Voice input** | Embedded `cpal` mic capture + `transcribe-cpp` (Parakeet Unified English default, auto-downloaded on first run). Streams partial words as you speak and feeds live mic amplitude into the pill's holo shader. No Hex dependency. |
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
  - **Always show pill** in Appearance or the tray keeps a compact pill visible when idle. The pill accepts clicks without taking window focus; its transparent margins pass clicks through.
- **States (same capsule morphing via Rune springs):**
  - **Listening (hold):** compact obsidian capsule (`~38px` tall), springs up from bottom-center. Left: tiny hare mark. Center: starts compact (`Listening…`) and smoothly widens up to `~440px` as **live streaming words** appear while you speak (single tail-anchored line with soft left fade, **no timer**). Right: subtle locked dot only when double-tapped. Moving holo rim + faint outer halo speed up and brighten directly with live mic RMS amplitude.
  - **Thinking / working:** holo shifts from voice-reactive to a steady directional sweep; center text swaps to one crisp live step line (e.g., `Reading console errors in Chrome`).
  - **Needs approval:** pill springs taller into a compact 2-line card; rim shifts to warm gold/amber. Shows the pending action, a voice hint and Approve/Deny buttons.
  - **Done / error / stuck / limit:** the rim settles to pearl-violet or coral. Open **Details** to read and copy a failure without a timeout. A ChatGPT plan limit offers **Manage usage**.

### 2. Agent cursor & trail

- **Always 100% click-through** and non-activating.
- A sculpted arrow with a holographic edge, distinct from the user's pointer. The hare is never the cursor.
- Glides along a 100–150 ms eased arc to each tool action's target position, leaving a short fading iridescent ribbon trail and a subtle click ripple. Clicks never wait on the animation.

### 3. System tray icon & menu

- Use the original hare artwork in the Windows title bar, taskbar, executable and tray. Show state in the tooltip and menu.
- Quick menu: current status, **Open Settings**, **History & Artifacts**, **Always show pill**, and **Quit Haste**.

### 4. Dedicated Settings window

Two-column window with the hare and Haste wordmark above navigation, grouped settings rows, and Quit and Version in the footer.

1. **General** — status, talk shortcut, Hold or Tap activation, microphone, local speech model and launch at login.
2. **Appearance** — pin or reset the pill, toggle the pointer, holographic edges and reduced motion.
3. **Models** — ChatGPT sign-in, usage and sign-out, OpenRouter sign-in or API key, model selection and per-task limits.
4. **Safety** — emergency stop shortcut, approval policy, allowed and excluded apps.
5. **History** — searchable task list, transcript, target, steps, artifacts, Copy and Send to Compi.

### 5. First-run onboarding

Shown inside the main Rune window on first launch (no separate wizard bloat):
1. Plain privacy statement (mic audio stays on-device; screenshots & accessibility trees go to your chosen model).
2. Model sign-in (**Continue with ChatGPT** or **Sign in with OpenRouter** / paste key) + one-time ChatGPT plan-usage confirmation after grant.
3. Automatic Parakeet Unified English download bar (works offline once downloaded) + Cua Driver / OS permission check (macOS Accessibility & Screen Recording walkthrough; Windows admin elevation hint).

## Approvals and control

- **Autonomous (default):** routine actions on identified targets run without interruption. Sensitive actions such as sending, deleting, submitting or purchasing require confirmation.
- **Balanced:** also ask before controlling an unfamiliar app for the current task. **Strict:** confirm each input.
- **Voice answers:** hold the hotkey while an approval card is showing and say `"yes"` or `"no"`. Precedence on the shared hotkey: **approval answer > mid-task steering > new task**.
- **Excluded apps:** windows of excluded apps (e.g., 1Password, Bitwarden, KeePass) are never captured and never targeted.
- **Kill switch:** dedicated kill chord stops dictation and the running agent immediately and calls cleanup.

## Steering (mid-task)

- Hold the hotkey while a task runs to inject a steering utterance: cancels the in-flight model call, takes a fresh observation, and replans.
- Saying `"stop"`, `"cancel"`, or `"never mind"` cancels the task.
- Double-tap lock applies to the initial recording; kill cancels from any state.

## Non-goals (v1)

- Streaming desktop video to a vision model.
- Foreground mouse/keyboard takeover.
- A multi-agent harness or managing logins for other agents.
- Building Haste into Compi, or a Compi voice mode.
- Generalist personal-assistant workflows (calendar, email, booking, shopping, Jira).
- Spoken TTS replies or continuous always-on-mic listening.

## Build milestones & next steps

- [x] **Spec + `cargo dev`** — `spec.md`, `[profile.preview]`, `.cargo/config.toml`, `tools/haste-dev` isolated watch/hot-restart runner.
- [x] **Rune shell, Holo Pill, Agent Cursor & Tray** — `wgpu` moving holo rim on the pill & gliding pointer, cursor-monitor bottom-center anchoring, downward task/details drawer, native app/tray icons, verified with headless GPU PNG renders.
- [x] **Embedded Voice & Smart Dictation** — `cpal` + `transcribe-cpp` Parakeet Unified English, single-key `Left Alt` hold-to-talk, Bluetooth-avoidance mic hygiene, and UIA `ValuePattern`/`TextPattern` dictation (including GPUI/Compi composers).
- [x] **Auth, Settings, Profile & Safety** — OS keychain, ChatGPT Responses API PKCE, OpenRouter PKCE/key paste, flush dark Rune Settings (General, Dictation, Sound, Intelligence, Automation, Skills, Appearance, Privacy & Safety, History, Profile with nested My System), allowlist & excluded-app safety gate.
- [x] **Direct Control Layer (Windows)** — zero-LLM fast path for Win32/Store app launch & non-activating window surfacing, multi-monitor window placement, Brave/Chrome `DevToolsActivePort` auto-connect, Windows UIA, Compi daemon IPC, and Cua Driver MCP fallback with copyable execution receipts.
- [ ] **Browser extension rollout** — publish/sideload and verify the companion extension (`extension/`) for full multi-window tab control (switch/close/reopen/explicit window targeting).
- [ ] **Workflow promotion & multi-step recovery** — promote frequent local patterns to skills and harden Cua/UIA fallback recovery on multi-step LLM tasks.
- [ ] **Second platform (macOS) & Packaging** — macOS Accessibility/Screen Recording port, signed installers, and GitHub Actions `v*` releases.

## Decisions

- Name: **Haste** (`publish = false`, binary `haste`).
- Standalone embedded STT (`cpal` + `transcribe-cpp`, Parakeet Unified English — offline, no Hex dependency).
- Visual identity: flush neutral dark settings, violet accent, moving holofoil edges on the active pill and pointer.
- Floating pill: starts bottom-center on the cursor's monitor, follows cursor monitor on each Left Alt press, session-draggable, optional "Always show pill" in Settings.
- Model access: **Continue with ChatGPT** (public Responses API + `127.0.0.1` PKCE) and **Sign in with OpenRouter** (PKCE on `localhost` + paste), stored in OS keychain.
- Fast Compi-style `cargo dev` workflow (`tools/haste-dev` + `[profile.preview]`).
- Separate process from Compi; controls Compi through Compi's daemon and dictates into its composer via UIA.
