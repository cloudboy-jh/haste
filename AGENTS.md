# haste — agent notes

Rust workspace (`crates/haste-core`, `crates/haste-ui`, `crates/haste-cli`, `tools/haste-dev`). Haste is a standalone voice-driven dev companion: global hold-to-talk hotkey, on-device Parakeet STT (`cpal` + `transcribe-cpp`, no Hex dependency), a Mercury pill, gliding agent cursor, grouped Rune Settings and a background agent loop (direct browser CDP + Compi daemon first, Cua Driver MCP fallback). `spec.md` is the source of truth.

## Fast dev loop (`cargo dev`)

1. `cargo dev` — builds with `[profile.preview]`, stages a copy into `target/haste-dev/bin/` and hot-restarts on save when idle. Settings and history use `target/haste-dev/data/`. OpenRouter is per checkout. Linked worktrees share one dev ChatGPT sign-in and sign-out, separate from the installed app.
2. `cargo dev --settings` — launch with Settings open.
3. `cargo dev --stop` — stop any dev instance for this checkout.
4. `cargo dev --build-only` — build + stage preview once without launching.

## CLI commands

- `haste app [--settings]` — Rune desktop companion (tray, Mercury pill, agent cursor, Settings).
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
- One talk shortcut. Speech types in the original editable field and runs commands or asks questions elsewhere. Leading “Haste” requests a command anywhere; “Dictate” forces insertion only. Never route failed dictation to the agent. Local greetings, microphone checks and Discover need no sign-in. General questions get no desktop context or tools.
- Always show keeps the idle hare visible. Hover reveals direction; click opens Settings and Auto-hide. Drag only moves the pill. Recording never waits for animation or opens a listening panel.
- Sign in with ChatGPT calls public `POST https://api.openai.com/v1/responses` (`store: false`, `stream: true`, `instructions`, no `role: "system"`, no `max_output_tokens`, `GET /v1/models`), never `chatgpt.com/backend-api`.

## Layout

- `crates/haste-core`: `voice.rs` (`cpal` + `transcribe-cpp` Parakeet streaming), `auth/` (OS keychain, ChatGPT 127.0.0.1 PKCE, OpenRouter PKCE, Responses API client), `context.rs`, `hotkey.rs`, `macos.rs` (shared macOS FFI), `native/`, `workspace/`, `storage.rs` (Settings + HistoryStore + DevArtifacts), `clipboard.rs`, `compi.rs` (daemon IPC v50), `session.rs`, `overlay.rs`, `agent/` (`cdp.rs`, `cua.rs`, `mcp.rs`, `gate.rs`, `model.rs`, `prompt.rs`, `tools.rs`, `run.rs`).
- `crates/haste-ui`: `palette.rs`, `holo.wgsl` + `holo_painter.rs` (Mercury and matrix), `pill.rs` + `pill/` (motion, menu, tasks, conversation), `cursor.wgsl` + `cursor.rs` (click-through pointer), `settings.rs` + `settings/`, `tray.rs`, `macos_tray.rs`, `icons.rs`, `headless.rs`.
- `crates/haste-cli`: `haste` binary (`app`, `snap`, `run`, `auth`, `model`, `context`, `doctor`).
- `tools/haste-dev`: `cargo dev` isolated preview runner.

## Docs

- `spec.md` — product source of truth.
- `docs/control-layer-plan.md` — background-only control contract.
- `docs/decision-triage-queue.md` — source-agnostic pill decision queue (keyboard + voice triage, NOCA guardrails).
- `docs/haste-remote-ios.md` — Haste for iPhone (`ios/Haste.xcodeproj`, SwiftUI + Metal, iOS 27.1 SDK or later). Pair one Mac. Remote controls are opt-in per phone; speech stays on the phone. No agent or Compi required.
- `docs/release-runbook.md` — local `v*` release process.

## Verify

- `cargo test --workspace` (unit tests).
- iPhone: `xcodebuild test -project ios/Haste.xcodeproj -scheme Haste -destination 'platform=iOS Simulator,name=iPhone Duo'`. Check standard iPhone and Duo closed/open against Haste Dev, including folding during a request. Confirm microphone and local network behavior on hardware. See `docs/haste-remote-ios.md`.
- `cargo run -p haste-cli -- snap --out target/haste-snaps` (GPU PNGs of every UI state).
- First run: compare `onboarding.png` and `onboarding-local.png` with `settings-general.png` for the shared wordmark, model actions and configured shortcuts.
- Browser sign-in: `cargo test -p haste-core --lib auth::` covers the loopback response. The page may acknowledge a callback, but only Haste can confirm connection after provider verification.
- `cargo run -p haste-cli -- doctor` (live voice/Cua/Compi/hotkey/auth check).
- `cargo dev --build-only` (preview profile + staging verification).
- `tools/package-macos.sh` (build and ad-hoc sign `target/Haste.app`; `cargo dev` creates the stable `target/haste-dev/Haste Dev.app` bundle so macOS permission grants survive rebuilds).
