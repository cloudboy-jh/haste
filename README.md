![Haste wordmark and holographic hare](assets/haste-readme-banner.jpeg)

# Haste

**Skydive for developers.** Haste is a voice agent for Windows and macOS. Your coding agents live in the terminal; Haste handles the GUI work outside it.

Hold the global hotkey and say what you want done. Haste controls Chrome and Compi in the background, with Cua Driver as a fallback. You keep your mouse, keyboard, and focus.

Speech recognition runs entirely on-device with Parakeet Unified English (`cpal` + `transcribe-cpp`). The Rune pill shows your words and live status, and a click-through cursor shows where Haste acts.

Sign in with your ChatGPT plan (via the official Responses API) or OpenRouter (OAuth PKCE or API key). Credentials stay in your OS keychain.

## Quick start (Windows)

```sh
cargo run -p haste-cli -- model download  # Parakeet Unified English (~650 MB; works offline after download)
cargo run -p haste-cli -- auth chatgpt    # Or use auth openrouter
cargo dev                                 # Launch an isolated preview with hot reload
```

## Development

| Command | What it does |
| --- | --- |
| `cargo dev --settings` | Open the four-tab Settings window at launch. |
| `cargo run -p haste-cli -- doctor` | Check microphones, the model, Cua MCP, Compi, hotkeys, and auth. |
| `cargo run -p haste-cli -- snap` | Render PNGs of every UI state without opening the app. |

See [spec.md](spec.md) for the design and [AGENTS.md](AGENTS.md) for workspace conventions.
