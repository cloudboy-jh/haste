![Haste wordmark and holographic hare](assets/haste-readme-banner.jpeg)

# Haste

**Skydive for developers.** A lightweight voice companion for Windows (macOS planned) that handles GUI work and fast dictation without stealing your mouse, keyboard, or focus.

- **100% on-device speech:** Embedded Parakeet Unified English (`cpal` + `transcribe-cpp`) with live streaming text and Bluetooth-avoiding mic selection.
- **Zero-LLM fast path:** App launching & surfacing (Win32 + Store), multi-monitor window moves (`Move Spotify to display two`, `Bring Spotify here`), and Brave/Chrome tab control run locally in milliseconds with 0 model calls.
- **Smart dictation:** Hold **Left Alt** inside an editable field (including Compi's composer) to dictate straight into it; speak anywhere else to run a command.
- **Background agent fallback:** Multi-step tasks use your ChatGPT plan (Responses API) or OpenRouter (stored in OS keychain) over CDP, Compi's daemon, Windows UI Automation, and Cua Driver MCP.
- **Holographic Rune UI:** Bottom-center pill anchored to your cursor's monitor, gliding agent cursor, downward task/details drawer, and a local Profile tab with execution stats and diagnostics.

## Quick start (Windows)

```sh
cargo run -p haste-cli -- model download  # Parakeet Unified English (~650 MB, offline)
cargo run -p haste-cli -- auth chatgpt    # Continue with ChatGPT (or `auth openrouter`)
cargo dev                                 # Isolated live companion with hot reload
```

Hold **Left Alt** to talk and release to send (double-tap for hands-free; **Ctrl+Alt+K** cancels).

## Development

| Command | Purpose |
| --- | --- |
| `cargo dev` | Live companion on your leftmost display, isolated dev data, auto-rebuild. |
| `cargo dev --settings` | Launch with the Settings window open. |
| `cargo dev --preview` | UI-only preview (`p` pill, `c` cursor, `o` onboarding, `s` settings, `r` restart, `q` quit). |
| `cargo run -p haste-cli -- doctor` | Check mics, Parakeet model, Cua MCP, Compi, hotkeys, and auth. |
| `cargo run -p haste-cli -- snap` | Render headless GPU PNGs of every UI state. |

## Next steps

- **Browser extension pairing:** Package and test the Brave/Chrome companion extension (`extension/`) alongside CDP auto-connect for multi-window tab operations.
- **Workflow skills & learning:** Promote repeated local commands into one-phrase skills from Profile/Skills and surface strategy win-rates automatically.
- **Multi-step agent reliability:** Expand structured UIA + Cua recovery for complex cross-app tasks outside the direct fast path.
- **macOS port & packaging:** Native macOS Accessibility/Screen Recording onboarding, signed installers, and `v*` release builds.

See [spec.md](spec.md), [docs/control-layer-plan.md](docs/control-layer-plan.md), and [AGENTS.md](AGENTS.md).
