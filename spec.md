---
title: "Haste spec"
type: spec
status: draft
created: 2026-12-15
tags:
  - spec
  - haste
  - voice
  - computer-use
  - cua-driver
  - rune
  - hex
  - windows
  - macos
---

# Haste spec

> [!info] Status
> Draft, December 15, 2026. This merges Jack's Rune app spec (`rune-voice-cua-spec.md`) with the earlier voice computer-use spec, plus the decisions made on December 15, and the loop, steering and build-plan additions from later the same day. Updated later on December 15 to make Haste a dev-focused voice agent: dev-surface scope, an app allowlist, direct control before clicking, a tighter loop, and dev artifacts as output. Docs only. Nothing gets built until Jack explicitly approves.

## Pitch

**Haste** is an open, lightweight desktop companion for Windows and macOS, and a voice agent with a specialty: **Skydive for developers**, not a generalist voice agent. Your coding agents live in the terminal; Haste handles the GUI-only dev work outside it. You hold a global hotkey from any app, say what you want done, and Haste's own small agent does it in the background, using direct control where it can (the browser through the Chrome DevTools Protocol, Compi through Compi's daemon) and **Cua Driver** background screen control as the fallback. While it works, an agent cursor glides to where it acts and a small pill shows its status. It never takes your mouse, keyboard or window focus, so you keep working while it runs.

- **Built for dev surfaces.** The browser (including devtools and dev dashboards), Compi, the editor, terminals and the file explorer. It disappears when idle.
- **Its own agent.** Haste runs a small, tight agent loop of its own, with a system prompt built around dev tasks. There is no bundled general-purpose coding agent.
- **Direct control first, background only.** The browser is driven through the Chrome DevTools Protocol and Compi through its daemon. Screen actions fall back to Cua Driver's background tools.
- **No speech engine of its own.** It uses **Hex** (already running locally) for on-device dictation.

## Skydive for developers

Coding agents already handle code, the terminal and APIs. What they can't touch is the GUI-only work around development, and that's where time gets lost. Haste is the voice agent for that work: instead of being a generalist, it is fast and reliable at the dev surfaces a developer actually uses.

- **Dashboard chores with no CLI.** Setting up an OAuth app, App Store Connect and signing, Cloudflare or Vercel settings, GitHub repo settings, Stripe test products. You say it, and it clicks through in the background while you keep coding.
- **Checking what your agents built.** "Open the app, sign up as a new user, tell me what breaks." It clicks through the real UI and reports back with console errors and screenshots.
- **Bug repros.** "Reproduce the checkout bug in Chrome and grab the network logs."
- **Steering Compi by voice.** Kick off or nudge your Compi sessions, or check on a run, without leaving the file you're in.
- **Staying in flow.** Your hands never leave the editor. The side quest happens in another window.

### Scope

- **In scope (dev surfaces):** the browser, including devtools and dev dashboards; Compi; the editor; terminals; the file explorer.
- **Out of scope:** calendar, email, booking, shopping, and PM tools like Jira. Haste gets no prompting or tuning for these. It can still operate other apps, but it isn't designed for them, and acting outside the app allowlist needs an approval first (see Approvals and control).

## Why separate from Compi

- **Form factor.** Compi is a multi-pane developer workspace. Haste is a tiny tray app plus a floating pill.
- **No Compi bloat.** Voice, global hotkeys and overlay chrome stay out of Compi's daemon, protocol and installer.
- **Fast Rune experiment.** A real Rune app can be built and dogfooded without rewriting Compi.
- **Separate process, Compi as a target.** Haste is its own app and process, not a mode inside Compi. It does control Compi as one of its dev surfaces, through Compi's daemon rather than by clicking Compi's UI, and it can send task results to a Compi session.

## User experience

The goal is very low friction: install once, sign in once, then hold and talk.

1. **Install.** One install command (PowerShell on Windows, a shell script on macOS) sets up Haste plus Hex and Cua Driver if they are missing, adds Haste to startup, and puts a tray icon in place.
2. **First run.** It asks you to choose how to reach a model: **Sign in with ChatGPT**, or paste an **OpenRouter key**. Secrets are stored in the OS keychain. There is no Haste account.
3. **Use it.** Hold the hotkey and speak. Let go to send. The pill shows that it's listening, then what the agent is doing. The agent's cursor glides to where it acts.
4. **Long instructions.** Double-tap the hotkey to lock recording on. Press it once more to stop and send.
5. **Steer.** Talk again while it runs to change direction.
6. **Approvals.** When the agent needs approval, the pill shows the pending action. You hold the hotkey and say "yes" or "no".
7. **Stop.** A kill hotkey stops it immediately.

## Core loop (v1)

1. You are in any app.
2. You press and hold Haste's global hotkey.
3. Haste:
   - Captures **ambient context** at that moment: the active window title and app/process name, plus a screenshot, captured immediately on press so the first model call doesn't wait after release. It does not change OS focus.
   - Shows a compact, non-activating **Rune floating pill** with the listening state.
   - Starts dictation with `hex dictation start`.
4. You let go (or, after a double-tap lock, press again).
5. Haste calls `hex dictation stop --print` and reads the transcript from stdout. It never pastes into the focused app, skips Hex's Paste Last, and treats exit code `4` (`no-speech`) as a silent no-op.
6. Haste sends `{ transcript, active_window_context }` to its agent loop with the computer-use policy.
7. The agent calls the model and runs actions until the task is done. It uses direct control where it can (the browser through the Chrome DevTools Protocol, Compi through Compi's daemon) and falls back to background screen actions through Cua Driver.
   - When the task ends, the result comes back as dev artifacts (console errors, network logs, screenshots, repro steps), copied to the clipboard or sent to a Compi session.
   - The pill shows compact live status (tool running, done, needs approval) and collapses when finished.
   - The agent cursor glides to each action's position.
   - An approval shows up as a compact card in the pill, without stealing focus.

## Loop details

Some loop ideas below are borrowed from [Freefall](https://github.com/walidboulanouar/freefall) (MIT), an open-source voice computer-use agent.

- **Direct control before clicking.** The loop picks the most direct route to the target:
  - **Browser:** driven through the **Chrome DevTools Protocol** (CDP) first, reading and acting on the DOM and accessibility tree rather than working from screenshots alone. CDP also gives Haste the console errors and network logs it reports back.
  - **Compi:** driven through **Compi's daemon** rather than by clicking Compi's UI.
  - **Fallback:** **Cua Driver** background screen control, for anything direct control can't reach. The never-take-real-input rule applies to every route.
- **Dev-task system prompt.** The system prompt is built around dev tasks on dev surfaces, instead of a general computer-use prompt.
- **Observation.** Each observation is a screenshot plus the accessibility element list (element id, role, name, rect) from Cua Driver, or the DOM/accessibility tree from CDP for the browser, so the model can target elements by id. If a target is stale (the element is gone or changed since the observation), the action is refused and the loop re-observes instead of clicking blind.
- **Act while streaming.** Each tool call runs as soon as it finishes streaming from the model, rather than waiting for the full reply.
- **Done verification.** Before accepting "done", the loop waits for the screen to settle. It refuses "done" if the last action changed nothing on screen, and runs a separate quick done check to confirm the task is really finished.
- **Stuck detection.** If the same actions repeat with no screen change, the loop warns the model to try something else. If it stays stuck, the task stops as stuck and the pill says so.
- **Unexpected change.** If the screen changes in a way the last action doesn't explain (the user did something, or an app reacted), the loop takes a fresh observation and replans.
- **Per-task limits (settings, to tune).** Starting values: about **12 turns** and **90 seconds** wall time, with a per-task output token cap kept (starting value to be tuned). Hitting a limit stops the task cleanly and reports it in the pill.
- **Safety gate.** Every action passes through the app allowlist and the existing approval rules (see Approvals and control) before it runs.
- **Dev artifacts as output.** When a task ends, the result comes back as dev artifacts: console errors, network logs, screenshots and repro steps. They are copied to the clipboard or sent to a Compi session, so a coding agent can pick them up.
- **Cleanup.** Whenever a task ends (done, cancel, error, stuck, limit), Haste releases any input Cua Driver was holding (keys, buttons).

## Hard constraints

- **Never take the user's real mouse, keyboard or focus.** All GUI automation goes through Cua Driver's background tools (`cua-driver mcp`). Never use `SendInput`, `SendKeys`, `SetCursorPos`, `SetForegroundWindow`, or Cua Driver foreground delivery. If background input isn't available for a target app, the agent asks the user instead. Direct control (CDP, Compi's daemon) must not take real input or focus either.
- **No bundled speech engine in v1.** Don't embed local speech models or decoders. Use Hex's CLI.
- **Don't rebuild Compi.** No terminal multiplexer, worktree manager, git/diff viewer, or agent login/updater matrix in v1.
- **Stay a separate app from Compi.** Haste runs as its own process and keeps voice, hotkeys and overlay chrome out of Compi. Controlling Compi through its daemon is a target-app route, not a merge.

## Architecture

```mermaid
flowchart LR
    U([User holds hotkey and speaks]) --> K[Haste global hotkey]
    K -->|on press| X[Context capture: active window]
    K --> H[Hex dictation]
    H -->|transcript| A[Haste agent loop, Rust + tokio]
    X --> A
    A <-->|chat + tool calls| M[Model: ChatGPT plan or OpenRouter]
    A -->|direct control: DOM / accessibility tree| B[Browser via Chrome DevTools Protocol]
    A -->|direct control| P[Compi daemon]
    A -->|fallback: background screen actions| C[Cua Driver, cua-driver mcp]
    B --> D[(Windows / macOS desktop apps)]
    P --> D
    C --> D
    B -->|console errors, network logs| A
    A -->|dev artifacts| R[Clipboard or Compi session]
    C -->|action positions| O[Overlay: agent cursor + status pill]
    A -->|status, approvals| O
```

| Layer | Implementation |
| --- | --- |
| **Platforms** | Windows and macOS, both in v1. |
| **UI, tray and overlay** | **Rune** ([anomalyco/rune](https://github.com/anomalyco/rune)), pinned to a `dev` revision: tray icon, non-activating floating pill and agent cursor overlay, and a simple settings panel. |
| **Global hotkey** | Haste's own native hotkey (`RegisterHotKey` on Windows; Carbon/CGEventTap on macOS). Hold-to-talk with key-down `start` and key-up `stop --print`, plus double-tap to lock. Haste uses its own hotkey because Hex's built-in hotkey always pastes on Windows. |
| **Voice input** | **Hex** ([anoma.ly/hex](https://anoma.ly/hex/)): `hex status --json`, `hex dictation start`, `hex dictation stop --print`. On Windows the Hex CLI is `hex.com`. `hex dictation start --print` is macOS-only today, and `hex.config.ts` QuickJS is sandboxed, so Haste drives `start` and `stop --print` itself. |
| **Context capture** | Read the foreground window title, PID and app name on hotkey press (Win32 `GetForegroundWindow`, macOS `NSWorkspace`). Optional on-demand window screenshot. |
| **Agent** | Haste's own small agent loop in Rust on tokio. It calls the model directly and runs the model's tool calls itself. |
| **Model access** | **Sign in with ChatGPT** (primary) or the user's own **OpenRouter key** (fallback). See Model access. |
| **Computer use** | Direct control first: the browser through the **Chrome DevTools Protocol** (DOM/accessibility tree), and Compi through **Compi's daemon**. **Cua Driver** ([cua.ai/cua-driver](https://cua.ai/cua-driver)) as `cua-driver mcp`, background tools only, is the fallback. The never-take-real-input rule is restated in the system prompt. |
| **Secrets** | OS keychain: Windows Credential Manager and macOS Keychain. |

### Project conventions

Haste follows splice's conventions: one Rust binary, `--json` on every command, failures that print `error:` / `fix:` lines, an `mcp` subcommand, and AGENTS.md, SKILL.md and spec.md in the repo. The installer checks the download's checksum. Releases come from GitHub Actions on `v*` tags.

## Model access

There is no Haste account. The user brings their own access, in one of two ways.

| Path | How it works | Notes |
| --- | --- | --- |
| **Sign in with ChatGPT** (primary) | The user signs in with their ChatGPT account. Requests count against the plan's allowance (Go, Plus, Pro or Business). No API key, no per-token bill. | OpenAI supports plan usage for open-source and locally run apps ([Sign in with ChatGPT](https://developers.openai.com/cookbook/articles/sign-in-with-chatgpt)). A paid or hosted version would need to join OpenAI's waitlist first. GPT models only. |
| **OpenRouter key** (fallback) | The user pastes their own OpenRouter key. Any model OpenRouter offers, such as Gemini or Claude, chosen by model id. | For users without a ChatGPT plan, or who want another model. Paid per token. |

- **Not offered:** Claude Pro/Max and Google AI Pro/Ultra plans. Their providers don't allow third-party apps to use those plans. Only API keys work, and those can be reached through OpenRouter.

### Model candidates

From the earlier spec. The default model for each path is still open.

| Model | Price (per M tokens, in/out) | Notes |
| --- | --- | --- |
| Gemini 3.8 Flash | $0.75 / $3.75 until Dec 31, then $1.50 / $7.50 | About $0.11 and about 90 s per task on cua-speedrun. OpenRouter path only. |
| Claude Haiku 5.5 | $0.10 / $0.50 | 72.4% OSWorld 2.1. OpenRouter path only. |
| Claude Sonnet 5.5 | $2 / $10 | 80.1% OSWorld 2.1. OpenRouter path only. |
| GPT-6.1 Terra | $1 / $5 | Works on both paths through the API price; plan usage is billed to the ChatGPT allowance. |

No local model is competitive at computer use.

## Overlay and cursor

The cursor glide is required in v1.

- **Main visual:** the agent's cursor. It glides 100–150 ms along an eased arc to where the agent acts and leaves a short fading trail.
- **Status:** a tiny fixed status pill that never takes focus. It shows listening, thinking, tool running, needs approval, done and error.
- **Timing:** clicks don't wait for the animation.
- **Look:** dark with lime.

**Cua Driver facts:**

- `set_agent_cursor_motion` path styles: `signature_arc` (the default), `spring_settle`, `magnetic`, `comet_swoop`, `adaptive` and `classic`.
- Timing modes:
  - `steady`: 600 ms minimum by default.
  - `fixed`: set with `--glide-ms`, 0–5000.
  - Reduced motion: 120 ms.
- On Windows, Cua's click waits for its glide.

**Approach (proposed):** Haste draws its own fast overlay cursor, and/or sets Cua to a fixed short glide, so clicks aren't held back by a 600 ms glide. **To verify:** Cua glide latency on Windows and macOS, and whether Haste's cursor stays in sync with Cua's actions.

### Rune

- **Why Rune:** it has a built-in tray (`examples/background`), non-activating always-on-top overlays (`App::overlay`), springs, and headless rendering to PNG. GPUI stays the fallback.
- **How it's pinned:** forked and pinned to a `dev` revision with a `[patch.crates-io]` block. Rune is pre-release, and upstream takes issues only, no PRs.
- **Risk:** Rune's windowed overlay is described as "compile-checked, not exercised on a desktop". Prove it with a throwaway overlay app on Windows and macOS before building Haste on top of it.
- **Risk:** desktop click-through for Rune overlays is unconfirmed, because `click_through_empty` is web only.

## Approvals and control

- **Settings panel.** Approvals are configured in a simple settings panel, like Hex's.
- **Default.** The agent acts freely on clicks, scrolls, navigation and typing. It asks before actions that are hard to undo: sending a message, deleting something, submitting a form, or buying something.
- **Asking.** The pill shows the pending action. The user holds the hotkey and says "yes" or "no", so they never have to click.
- **Kill switch.** A kill hotkey stops the agent immediately.
- **App allowlist.** The agent acts freely only in allowlisted apps. The allowlist is user-configurable in the settings panel and starts with the dev surfaces (the browser, Compi, the editor, terminals, the file explorer). Acting in any other app requires an approval first.
- **Never real input.** The agent never takes the user's real mouse, keyboard or focus.

## Steering (mid-task)

Hold-to-talk stays the input model, with steering added on top.

- **Steer while working.** If a task is running and the user holds the hotkey and speaks, the new transcript is injected into the running task as a user steering message. The loop cancels the in-flight model call, takes a fresh observation, and replans with the new instruction.
- **Cancel by voice.** "stop", "cancel" or "never mind" cancels the task.
- **Approvals.** A spoken "yes" or "no" counts as an approval answer only while an approval is pending. Otherwise it is a normal steering message.
- **Kill hotkey.** Cancels immediately.
- **Cleanup.** On any end (done, cancel, error), release any input Cua was holding.
- **Early capture.** On hotkey press, capture a screenshot and window context immediately, so the first model call doesn't wait after release.

**Not in v1: continuous/live listening.** A continuous mode needs raw mic audio streamed to a realtime model. That is incompatible with Hex giving final text only on `stop --print`, and it can't use Sign in with ChatGPT. A local streaming speech-to-text engine could enable "act before you finish talking" later.

## Non-goals (v1)

- Bundling Whisper/Parakeet or replacing Hex.
- Streaming desktop video to a vision model.
- Foreground mouse/keyboard takeover.
- A multi-agent harness or managing logins for other agents.
- Auto-updater or signed installers (local build and dogfood first).
- Building Haste into Compi, or a Compi voice mode.
- Being a generalist voice agent. Calendar, email, booking, shopping and PM tools like Jira get no prompting or tuning.
- Spoken replies.
- Continuous/live listening mode.

## Icon

The icon set lives in `assets/`: `assets/app-icon` is the holographic hare app icon, and `assets/tray` has the monochrome tray hare plus the cyan active state (listening or working).

## Other coverage

- **First-run OS permissions.** On macOS, first launch walks the user through granting **Accessibility** and **Screen Recording** (and checks Cua Driver's own permissions). On Windows there is no equivalent consent prompt for these, but capturing or acting on apps running as administrator needs Haste/Cua Driver to run elevated too; detect this and tell the user.
- **Code signing.** A downloadable app should be signed: a code-signing certificate on Windows to avoid SmartScreen warnings, and Developer ID signing plus notarization on macOS to pass Gatekeeper. Dogfood builds can stay unsigned.
- **Privacy.** Screenshots and element lists go to the model. Say so plainly on first run. Add an **excluded apps** list (for example password managers): windows of those apps are never captured, and the agent doesn't act in them.
- **Progress.** The status pill shows the current step while the task runs, and a one-line result when it ends (done, cancelled, stuck, error, limit hit). Fuller results come back as dev artifacts (see Loop details).
- **Rune overlay is the biggest risk.** Prove it first, before anything else is built on top of it.

## Install and distribution

- **Install:** one command per platform installs Haste (plus Hex and Cua Driver if missing), registers it at startup, and checks the download's checksum, following splice's `install.ps1`. The macOS equivalent is a shell script.
- **Releases:** from GitHub Actions on `v*` tags, like splice.
- **Accounts:** none. The only secrets are the ChatGPT sign-in tokens or the OpenRouter key, stored in the OS keychain.

## Milestones

> [!note]
> Proposed order. No build starts without explicit approval.

**v0: throwaway and prototype**

- Throwaway Rune overlay app to prove the windowed overlay, non-activation and click-through on Windows and macOS.
- Tray app on pinned Rune, with Haste's own hold-to-talk hotkey.
- Hex dictation through `start` and `stop --print`.
- Active-window context capture.
- The agent loop calling the model through OpenRouter, with the dev-task system prompt.
- Direct control of the browser through CDP, with Cua Driver background actions as the fallback, a basic status pill, and the kill hotkey.

**v1**

- Windows and macOS installers and startup registration.
- Sign in with ChatGPT, with the OpenRouter key as the fallback.
- Double-tap to lock recording.
- The full overlay: the eased-arc cursor, the trail, and the status pill.
- Steering by talking again mid-task.
- Compi control through Compi's daemon.
- Dev artifacts (console errors, network logs, screenshots, repro steps) to the clipboard or a Compi session.
- The settings panel with approval settings and the app allowlist.
- Releases from GitHub Actions.

## Build plan (in Compi)

Haste is built by Compi's agents in the Compi workspace, with Jack in the loop. Haste itself stays a separate app from Compi at runtime, and controls Compi through Compi's daemon. The loop is small, so the goal is speed: ship a rough Windows build early, then fill in the rest.

v1 is split into small vertical slices. Each slice is built and verified on its own, ends with an explicit approval from Jack, and has a concrete acceptance check.

| # | Slice | Acceptance check |
| --- | --- | --- |
| 1 | **Rune overlay proof:** agent cursor glide plus non-activating status pill on Windows (then macOS). | Overlay draws over other apps, never takes focus, is click-through, and the cursor glides to given positions. Headless PNG renders of pill states reviewed. |
| 2 | **Hotkey + Hex dictation:** hold-to-talk, double-tap lock, context + screenshot capture on press. | Transcript printed from `stop --print`; nothing pasted into the focused app; focus never stolen; Hex exit `4` is a clean no-op. |
| 3 | **Model auth:** Sign in with ChatGPT, OpenRouter key fallback, keychain storage. | A test request succeeds on each path; tokens and key are in the OS keychain, not in plain files. |
| 4 | **Loop on one platform (Windows):** direct control first (browser through CDP, Compi through Compi's daemon), Cua Driver background actions as the fallback; dev-task system prompt; observation, streaming tool execution, done checks, stuck detection, tighter limits, cleanup; dev artifacts as output (see Loop details). | On Windows, a spoken dev command runs a multi-step background task to verified completion, using CDP for the browser; the result comes back as dev artifacts on the clipboard or in a Compi session; real mouse, keyboard and focus are never touched. |
| 5 | **Steering and cancel:** mid-task steering, voice cancel, kill hotkey, cleanup. | Speaking mid-task redirects the task; "stop" and the kill hotkey end it; no held input is left behind. |
| 6 | **Approvals, app allowlist and settings panel.** | A send/delete/submit/purchase action pauses and asks; acting outside the allowlist asks first; voice "yes"/"no" works; settings change the behavior and the allowlist. |
| 7 | **Second platform (macOS):** port and verify slices 1–6, including first-run permissions. | The live test passes on macOS. |
| 8 | **Packaging and signing:** installers, startup registration, code signing/notarization. | A downloaded build installs and runs without SmartScreen/Gatekeeper warnings. |

Each slice is approved by Jack before the next one starts.

## Verification and dogfooding bar

- **Headless Rune checks:** render pill states (idle, listening, thinking, tool-running, approval, error) and the cursor glide to PNG, and inspect the element tree with Rune's headless runner.
- **Live test on Windows and macOS:** focus Notepad/TextEdit or Chrome, hold the hotkey, and speak a command. Check that:
  - no text is pasted into the focused app;
  - focus is never stolen, and the real cursor never moves;
  - the active window name is captured;
  - the agent runs a shell command, drives the browser through CDP, and falls back to a Cua Driver background action;
  - a task result comes back as dev artifacts (console errors, network logs, screenshots, repro steps);
  - the agent cursor glides to where it acts;
  - a hard-to-undo action asks for approval, and "yes" or "no" by voice works;
  - `no-speech` (Hex exit `4`) is a clean no-op;
  - talking again mid-task steers it, and "stop" cancels it;
  - the agent refuses a stale target and re-observes;
  - acting in an app outside the allowlist asks for approval first;
  - excluded apps are never captured.
- **Keep-or-kill check:** dogfood for one week. Only invest in packaging or polish if Haste genuinely beats alt-tabbing to a coding agent plus Hex dictation.

## Open questions

- [ ] **Crate/binary name.** The `haste` crate on crates.io is already taken, so the Rust crate and binary need a different name. TBD.
- [ ] **Default model.** Which model is the default for Sign in with ChatGPT, and which for OpenRouter?
- [ ] **Default hotkey.** Which key combination Haste uses by default on each platform.
- [ ] **Rune overlay.** Does the windowed overlay work on a real desktop on both platforms, including click-through?
- [ ] **Glide latency.** How much Cua's glide adds to clicks, and whether Haste's own cursor stays in sync.
- [ ] **Per-task limits.** Final values for max turns, wall time and output tokens (starting values: about 12 turns, 90 seconds, and a token cap to tune).
- [ ] **Default app allowlist.** Which apps are on the allowlist by default, beyond the dev surfaces.
- [ ] **Browser CDP access.** How Haste connects to the user's running browser over the Chrome DevTools Protocol.
- [ ] **Excluded apps.** The default list of apps Haste never captures.

## Decisions (December 15, 2026)

- Name: **Haste**.
- Haste runs its own small agent loop. No external agent backend.
- Model access: Sign in with ChatGPT first, OpenRouter key as the fallback.
- Windows and macOS, both in v1.
- Hold-to-talk on Haste's own hotkey, with double-tap to lock.
- Cursor glide overlay is required.
- Approvals live in a simple settings panel. Default: ask before hard-to-undo actions, answered by voice.
- No spoken replies.
- Fully separate from Compi as an app and process. Haste controls Compi through Compi's daemon as one of its dev surfaces.
- Hold-to-talk with mid-task steering (not continuous listening).
- Built in the Compi workspace by its agents, in small slices with Jack approving each one.

## Rejected options

- A voice mode inside Compi.
- A Compi chat as the target.
- A pluggable multi-target tray app.
- Reusing an external coding agent as the brain.
- A Compi CLI fast path.
- Mac first.
- Toggle-only trigger.
- Positioning: a voice agent with a specialty, **Skydive for developers**, not a generalist voice agent. Your coding agents live in the terminal; Haste handles the GUI-only dev work outside it.
- Scope: dev surfaces (the browser including devtools and dev dashboards, Compi, the editor, terminals, the file explorer). Calendar, email, booking, shopping and PM tools like Jira are out of scope: no prompting or tuning.
- App allowlist: acts freely only in allowlisted apps (user-configurable in settings). Any other app needs an approval first.
- Direct control before clicking: browser through the Chrome DevTools Protocol, Compi through Compi's daemon, Cua Driver background screen control as the fallback. Never takes the user's real mouse, keyboard or focus.
- Tighter loop: about 12 turns and 90 seconds by default, with a token cap kept (tune later), and a dev-task system prompt.
- Dev artifacts as output: console errors, network logs, screenshots and repro steps, copied to the clipboard or sent to a Compi session.
