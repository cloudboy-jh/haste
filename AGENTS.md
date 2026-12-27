# haste — agent notes

Rust workspace (`crates/haste-core`, `crates/haste-ui`, `crates/haste-cli`, `tools/haste-dev`). Haste is a standalone voice-driven dev companion: global hold-to-talk hotkey, on-device Parakeet STT (`cpal` + `transcribe-cpp`, no Hex dependency), a Mercury pill, gliding agent cursor, grouped Rune Settings and a background agent loop (direct browser CDP + Compi daemon first, Cua Driver MCP fallback). `spec.md` is the source of truth.

## Fast dev loop (`cargo dev`)

1. `cargo dev` — builds with `[profile.preview]`, stages a copy into `target/haste-dev/bin/` and hot-restarts on save when idle. Settings and history use `target/haste-dev/data/`. OpenRouter is per checkout. Linked worktrees share one dev ChatGPT sign-in and sign-out, separate from the installed app.
2. `cargo dev --settings` — launch with Settings open.
3. `cargo dev --stop` — stop any dev instance for this checkout.
4. `cargo dev --build-only` — build + stage preview once without launching.

On Mac, `cargo dev` signs each build with your Apple Development certificate from Xcode. Turn on **Share this Mac** and choose **Always Allow** when Keychain asks so iPhone Simulator pairing survives rebuilds. Set `HASTE_DEV_SIGN_IDENTITY` if you have several certificates. Without a certificate, re-enable sharing under **iPhone** after a rebuild (no re-pair).

## Desktop and iPhone development flow

1. Implement and test in development builds. Leave the installed apps alone during iteration.
2. Hand the build to the user in Device Hub. Use **Haste Preview** for clicks, layouts and animation with sample data, no `cargo dev` required. For real voice commands and desktop actions, run **Haste** paired with **Haste Dev (Simulator)**. Follow the [Simulator microphone setup](docs/haste-remote-ios.md#using-the-remote).
3. Let the user try clicks and voice on iPhone Duo closed and open. Check folding mid-request and standard iPhone too. Refine and repeat until the user signs off.
4. Match the desktop version in `Cargo.toml` and `Cargo.lock` with `MARKETING_VERSION` for the iPhone app and its Live Activity extension. Keep the iOS build number separate.
5. Install the notarized Mac build and signed iPhone build on the user's devices. Verify pairing, microphone input and a real command over Wi-Fi on the physical Duo before publishing. Follow the [desktop release runbook](docs/release-runbook.md); a desktop release doesn't install the iPhone app.

## CLI commands

- `haste app [--settings]` — Rune desktop companion (tray, Mercury pill, agent cursor, Settings).
- `haste snap [--out target/haste-snaps]` — headless GPU PNG renders of all pill states, agent cursor, Settings tabs, and First-Run onboarding.
- `haste auth chatgpt | openrouter [--key <k>] | status | signout` — Continue with ChatGPT (127.0.0.1 PKCE + Responses API) or OpenRouter PKCE/key paste, stored in OS keychain.
- `haste model download | status` — Parakeet Unified English (~731 MB Q8_0 GGUF, offline once downloaded).
- `haste doctor` — microphones, Parakeet model, Cua Driver MCP, Compi daemon IPC, hotkeys, and keychain auth.
- `haste context` — active foreground window (title, process, pid).
- `haste run` — console-overlay headless loop.

## Contract

- stdout: summary line or `--json` payload. stderr: `error:` then `fix:`. Exit 0 ok, 1 otherwise.
- Never take the user's real mouse, keyboard, or window focus. Background tools only; excluded apps (password managers, etc.) are denied even for reads.
- Voice audio never leaves the machine; silence/empty speech is a clean no-op.
- One talk shortcut. Speech types in the original editable field and runs commands or asks questions elsewhere. Leading “Haste” requests a command anywhere; “Dictate” forces insertion only. Never route failed dictation to the agent. Local greetings, microphone checks and Discover need no sign-in. General questions get no desktop context or tools.
- Always show keeps the idle hare visible. Click the pill to start or stop listening; click the chevron or right-click for Settings and Auto-hide. Drag only moves the pill. Recording never waits for animation or opens a listening panel.
- Sign in with ChatGPT calls public `POST https://api.openai.com/v1/responses` (`store: false`, `stream: true`, `instructions`, no `role: "system"`, no `max_output_tokens`, `GET /v1/models`), never `chatgpt.com/backend-api`.

## Layout

- `crates/haste-core`: `voice.rs` and `voice/` (Parakeet), `auth/`, `context.rs`, `hotkey.rs`, `platform/` (macOS, Windows, native controls and workspace), `storage.rs`, `clipboard.rs`, `brain/` and `actions/` (local commands), `integrations/` (browser, Compi, Cua and MCP), `safety.rs`, `session/`, `agent/` and `remote/` (iPhone server).
- `crates/haste-ui`: `palette.rs`, `holo.wgsl` + `holo_painter.rs` (Mercury and matrix), `pill.rs` + `pill/`, `cursor.wgsl` + `cursor.rs`, `settings.rs` + `settings/`, `tray.rs` + `tray/`, `icons.rs`, `headless.rs`.
- `ios/`: `Haste/` (SwiftUI, Metal, microphone and remote), `HasteLiveActivity/` (Dynamic Island and Lock Screen), `Shared/`, `HasteUITests/`.
- `crates/haste-cli`: `haste` binary (`app`, `snap`, `run`, `auth`, `model`, `context`, `doctor`).
- `tools/haste-dev`: `cargo dev` isolated preview runner.

## Docs

- `spec.md` — product source of truth.
- `docs/getting-started.md` — install, voice routing, privacy (user-facing detail moved from README).
- `docs/browser-setup.md` — Brave/Chrome pairing, Haste Tabs, Grok/ChatGPT chat commands.
- `docs/control-layer-plan.md` — background-only control contract.
- `docs/activity.md` — Mac Activity and iPhone remote task surfaces (preview).
- `docs/decision-triage-queue.md` — source-agnostic pill decision queue (keyboard + voice triage, NOCA guardrails).
- `docs/next-steps.md` — versioned roadmap (iPhone remote, Compi dictation checks, desktop follow-ons).
- `docs/haste-remote-ios.md` — Haste for iPhone (`ios/Haste.xcodeproj`, SwiftUI + Metal, iOS 27.1 SDK or later). Pair one Mac. Remote controls are opt-in per phone; speech stays on the phone. No agent or Compi required.
- `docs/release-runbook.md` — `v*` tags create drafts. Publish the tested notarized Mac build and checksums with `tools/publish-macos.sh`.

## Verify

- `cargo test --workspace` (unit tests).
- iPhone: `xcodebuild test -project ios/Haste.xcodeproj -scheme Haste -destination 'platform=iOS Simulator,name=iPhone Duo'`. Check standard iPhone and Duo closed/open against Haste Dev, including folding during a request. Confirm microphone and local network behavior on hardware. See `docs/haste-remote-ios.md`.
- `cargo run -p haste-cli -- snap --out target/haste-snaps` (GPU PNGs of every UI state).
- First run: compare `onboarding.png` and `onboarding-local.png` with `settings-general.png` for the shared wordmark, model actions and configured shortcuts.
- Browser sign-in: `cargo test -p haste-core --lib auth::` covers the loopback response. The page may acknowledge a callback, but only Haste can confirm connection after provider verification.
- `cargo run -p haste-cli -- doctor` (live voice/Cua/Compi/hotkey/auth check).
- `cargo dev --build-only` (preview profile + staging verification).
- `tools/package-macos.sh` (build `target/Haste.app`, signed ad hoc unless `CODESIGN_IDENTITY` is set and notarized when `NOTARY_PROFILE` is set; `cargo dev` creates the stable `target/haste-dev/Haste Dev.app` bundle so macOS permission grants survive rebuilds).
