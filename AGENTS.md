# haste — agent notes

Rust workspace (`crates/haste-core`, `crates/haste-ui`, `crates/haste-cli`, `tools/haste-dev`). Haste is a standalone voice-driven dev companion: global hold-to-talk hotkey, embedded on-device Parakeet STT (`cpal` + `transcribe-cpp`, no Hex dependency), a holographic Rune pill & gliding agent cursor, a dedicated 4-tab Rune Settings window, and a background agent loop (direct browser CDP + Compi daemon first, Cua Driver MCP fallback). `spec.md` is the source of truth.

## Fast dev loop (`cargo dev`)

1. `cargo dev` — builds with `[profile.preview]` (`opt-level = 2` on deps, fast incremental relink on Haste crates), stages a copy into `target/haste-dev/bin/` (never locks Cargo's linker on Windows), isolates data/keychain under `target/haste-dev/data/` (`HASTE_DATA_DIR` + `HASTE_INSTANCE`), watches `crates/` & `assets/`, and hot-restarts on save.
2. `cargo dev --settings` — launch with the 4-tab Settings window open.
3. `cargo dev --stop` — stop any dev instance for this checkout.
4. `cargo dev --build-only` — build + stage preview once without launching.

## CLI commands

- `haste app [--settings]` — Rune desktop companion (tray, holo pill, agent cursor, 4-tab Settings).
- `haste snap [--out target/haste-snaps]` — headless GPU PNG renders of all pill states, agent cursor, Settings tabs, and First-Run onboarding.
- `haste auth chatgpt | openrouter [--key <k>] | status | signout` — Continue with ChatGPT (127.0.0.1 PKCE + Responses API) or OpenRouter PKCE/key paste, stored in OS keychain.
- `haste model download | status` — Parakeet Unified English (~650 MB Q8_0 GGUF, offline once downloaded).
- `haste doctor` — microphones, Parakeet model, Cua Driver MCP, Compi daemon IPC, hotkeys, and keychain auth.
- `haste context` — active foreground window (title, process, pid).
- `haste run` — console-overlay headless loop.

## Contract

- stdout: summary line or `--json` payload. stderr: `error:` then `fix:`. Exit 0 ok, 1 otherwise.
- Never take the user's real mouse, keyboard, or window focus. Background tools only; excluded apps (password managers, etc.) are denied even for reads.
- Voice audio never leaves the machine; silence/empty speech is a clean no-op.
- Sign in with ChatGPT calls public `POST https://api.openai.com/v1/responses` (`store: false`, `stream: true`, `instructions`, no `role: "system"`, no `max_output_tokens`, `GET /v1/models`), never `chatgpt.com/backend-api`.

## Layout

- `crates/haste-core`: `voice.rs` (`cpal` + `transcribe-cpp` Parakeet streaming), `auth/` (OS keychain, ChatGPT 127.0.0.1 PKCE, OpenRouter PKCE, Responses API client), `context.rs`, `hotkey.rs`, `macos.rs` (shared macOS FFI), `native/`, `workspace/`, `storage.rs` (Settings + HistoryStore + DevArtifacts), `clipboard.rs`, `compi.rs` (daemon IPC v50), `session.rs`, `overlay.rs`, `agent/` (`cdp.rs`, `cua.rs`, `mcp.rs`, `gate.rs`, `model.rs`, `prompt.rs`, `tools.rs`, `run.rs`).
- `crates/haste-ui`: `palette.rs` (obsidian + pearl-chrome + `#22D3EE` cyan), `holo.wgsl` + `holo_painter.rs`, `pill.rs` (bottom-center draggable/pinnable pill), `cursor.wgsl` + `cursor.rs` (click-through gliding pointer + iridescent trail), `settings.rs` (Hex-style Settings + First-Run), `tray.rs`, `macos_tray.rs` (native menu-bar dropdown), `icons.rs`, `headless.rs`.
- `crates/haste-cli`: `haste` binary (`app`, `snap`, `run`, `auth`, `model`, `context`, `doctor`).
- `tools/haste-dev`: `cargo dev` isolated preview runner.

## Verify

- `cargo test --workspace` (unit tests).
- `cargo run -p haste-cli -- snap --out target/haste-snaps` (GPU PNGs of every UI state).
- `cargo run -p haste-cli -- doctor` (live voice/Cua/Compi/hotkey/auth check).
- `cargo dev --build-only` (preview profile + staging verification).
- `tools/package-macos.sh` (build and ad-hoc sign `target/Haste.app`; `cargo dev` creates the stable `target/haste-dev/Haste Dev.app` bundle so macOS permission grants survive rebuilds).
