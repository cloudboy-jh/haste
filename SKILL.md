---
name: haste
description: Standalone voice-driven dev companion (Windows/macOS). Built on Rune with an embedded Parakeet speech engine, holographic pill, gliding agent cursor, CDP/Compi direct control, and Cua Driver background fallback. Use when building, testing, or debugging Haste.
---

# haste

Voice-driven dev companion ("Skydive for developers"): hold a global hotkey,
speak, see live streaming words on a bottom-center holographic Rune pill, and
let Haste drive the browser (CDP), Compi (daemon IPC), or native apps
(Cua Driver background tools) without ever taking your mouse, keyboard, or focus.
Runs on-device Parakeet STT directly (`cpal` + `transcribe-cpp`) — no Hex
dependency.

## Commands

```sh
cargo dev                      # live agent, isolated credentials and data, watch + restart
cargo dev --preview            # UI only, no mic, sign-in or global shortcuts
cargo dev --stop               # stop any running dev instance for this checkout

haste app [--settings]         # run desktop companion (tray + holo pill + cursor + Settings)
haste snap --out <dir>         # render headless GPU PNG snapshots of all UI surfaces
haste doctor [--json]          # check voice/mics, Cua MCP, Compi daemon, hotkeys, auth
haste auth chatgpt             # Continue with ChatGPT (127.0.0.1 PKCE, OS keychain)
haste auth openrouter          # Sign in with OpenRouter (PKCE or --key, OS keychain)
haste model download           # download Parakeet Unified English (~650 MB, offline)
haste context [--json]         # inspect active foreground window
```

- Every CLI command supports `--json`; failures print `error:` / `fix:` to stderr and exit 1.
- Never wire Haste to foreground/real input (`SendInput`, `SetForegroundWindow`, foreground Cua).
