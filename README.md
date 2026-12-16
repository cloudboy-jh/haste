# Haste

Haste is a lightweight desktop companion for Windows and macOS, and a voice agent with a specialty: **Skydive for developers**. Your coding agents live in the terminal; Haste handles the GUI-only dev work outside it. Hold a global hotkey, say what you want done, and Haste's own small agent does it in the background — driving the browser through the Chrome DevTools Protocol and Compi through Compi's daemon, with Cua Driver background control as the fallback.

Voice runs **100% on-device** (`cpal` + `transcribe-cpp` Parakeet Unified English, no external dictation app required). While you speak and while Haste works, a bottom-center **holographic Rune pill** streams your words and live status, and a click-through **agent cursor** glides to where it acts with an iridescent trail — while you keep your mouse, keyboard, and focus. Sign in with your **ChatGPT plan** (official local open-source Responses API flow) or **OpenRouter** (OAuth PKCE or API key), stored in the OS keychain.

## Quick start (Windows)

```sh
cargo dev                                 # isolated preview build + watch + hot-restart
cargo dev --settings                      # open the 4-tab Settings window right away
cargo run -p haste-cli -- doctor          # check mics, Parakeet model, Cua MCP, Compi, hotkeys, auth
cargo run -p haste-cli -- model download  # download Parakeet Unified English (~650 MB, offline)
cargo run -p haste-cli -- auth chatgpt    # Continue with ChatGPT (or `auth openrouter`)
cargo run -p haste-cli -- snap            # render headless GPU PNGs of every UI state
```

See [spec.md](spec.md) for the full design and [AGENTS.md](AGENTS.md) for workspace conventions.
