---
name: haste
description: Standalone Windows voice companion for developers. Built on Rune with local NVIDIA Parakeet recognition, a voice-reactive Holofilm pill, verified dictation, Haste Direct commands, paired browser control, Compi and Cua Driver background tools. Use when building, testing, or debugging Haste.
---

# haste

Standalone voice companion for developers: hold a global hotkey to dictate
into a field, run a built-in command locally, or ask the agent to work in the
browser (CDP), Compi (daemon IPC), or native apps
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
haste model status             # Haste Voice version, NVIDIA Parakeet model and source
haste model locate <path>      # use verified local weights in place
haste model automatic          # forget the manual choice and rediscover
haste model download           # only if missing (731 MB, offline thereafter)
python extension/package.py    # package Haste Tabs for Brave or Chrome
haste context [--json]         # inspect active foreground window
```

- Every CLI command supports `--json`; failures print `error:` / `fix:` to stderr and exit 1.
- Never wire Haste to foreground/real input (`SendInput`, `SetForegroundWindow`, foreground Cua).
