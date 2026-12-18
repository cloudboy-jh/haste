# Haste demo video pipeline

Instructions for the next product demo: **live UI screen capture** on macOS or Windows, **3D B-roll** rendered headlessly on the Windows GPU box, then assembled into one cut. This document is the runbook only — no render scripts, Psychoscript sources, or encoded masters live in this repository.

## Machines

| Host | Platform | Role |
| --- | --- | --- |
| **thedeck** | macOS Apple Silicon | Primary **UI capture** (Haste app, pill, Settings, voice flows). Optional light 3D via Baku (Metal). |
| **therig** | Windows x64 | Primary **GPU 3D** (Cycles / EEVEE via [Baku](https://github.com/anomalyco/baku) v0.7.5). Secondary UI capture if needed. |

Share footage between hosts with a agreed sync folder (cloud drive, `scp`, or internal NAS). Use **absolute paths** in Baku session names and MCP config so agents on either machine do not guess locations.

## Outcomes

The demo should interleave:

1. **Product UI** — real Haste on desktop: Mercury pill states, Settings, dictation vs command, browser/Compi snippets where scripted.
2. **3D shots** — hero hare / rune imagery, environment plates, or title cards authored in Blender through Baku.
3. **Assembly** — human or agent-guided edit in an NLE (Final Cut, Premiere, DaVinci, etc.) using the ISO/UI files and rendered image sequences or ProRes/PNG stacks from Baku. Encoding settings and timeline projects stay outside this repo unless Jack adds them later.

Reference stills for UI fidelity without recording: `haste snap --out target/haste-snaps` and `cargo dev --preview` (see [AGENTS.md](../AGENTS.md)).

## Pre-flight (both machines)

1. **Haste build** — `cargo dev --build-only` or installed `Haste.app` / Windows dev binary; `haste doctor` clean for mic, model, hotkeys.
2. **Display hygiene** — dock hidden, notifications off, unrelated windows closed; solid or blurred wallpaper; 100% UI scale on capture monitor.
3. **Shot list** — numbered beats (e.g. `01-cold-open-3d`, `02-pill-idle`, `03-smart-mode-brave`). One row per beat: source (UI vs 3D), host, duration target, audio (voiceover vs diegetic), handoff filename prefix.
4. **Permissions** — macOS: Screen Recording (+ Accessibility if driving UI). Windows: no extra permission for game-bar-free tools; confirm GPU drivers current on **therig**.

## Install tools

### Baku (3D) — v0.7.5

Headless Blender daemon for agents: `ba` CLI, `ba mcp`, bundled `baku` skill, [Psychoscript](https://github.com/anomalyco/psychoscript) instead of arbitrary Python.

**thedeck (macOS Apple Silicon):**

```sh
curl -fsSL https://anoma.ly/release/baku/cli/stable/install | sh
```

**therig (Windows x64, PowerShell):**

```powershell
irm https://anoma.ly/release/baku/cli/stable/install-ps1 | iex
```

Sandbox / non-writable home: set `BAKU_RUNTIME_DIR` (e.g. `/tmp/baku` or `%TEMP%\baku`) before invoking `ba`.

Verify:

```sh
ba --session haste-demo-preflight session.ping
ba --session haste-demo-preflight session.shutdown
```

On **therig**, warm GPU once before the shoot day:

```sh
ba --session haste-demo-preflight session.ping   # with init_gpu via MCP session.ping init_gpu: true when using tools
```

Use **therig** for heavy Cycles/EEVEE; keep editing sessions on CPU, submit GPU frames from the same or linked session per [Baku GPU docs](https://github.com/anomalyco/baku/tree/v0.7.5#editing-and-rendering).

### UI capture — macOS (**thedeck**)

| Tool | Use when |
| --- | --- |
| [Clip](https://github.com/anomalyco/clip) | Fast **screen regions**: double-tap Control, trim, export a clip for a single UI beat. |
| [Isocast](https://github.com/anomalyco/isocast) | **Multi-source ISO recording** (display + mic + optional camera) with CLI/MCP — one file per source for cleaner assembly and retries. |

Install each project per its README (Rune/macOS apps). Grant Screen Recording to Clip, Isocast, and Haste.

### UI capture — Windows (**therig**)

Use whichever approved recorder the team already trusts (Xbox Game Bar, OBS, or Isocast if ported). Prefer **display-only** tracks without system UI chrome. Match resolution and frame rate to **thedeck** (recommend **1920×1080 @ 60 fps** or **30 fps** consistently across all beats).

## Agent and MCP setup

Do this once per machine that will run Baku agents.

1. **Install Baku** (commands above).
2. **Copy the skill** into the agent skills folder:
   - macOS/Linux: `~/.local/share/baku/current/skills/baku`
   - Windows: `%LOCALAPPDATA%\baku\current\skills\baku`
3. **Refresh** the IDE/agent skill list; confirm `baku` appears.
4. **MCP server** — add local server with command `ba mcp --session <unique-id>` (example: `haste-demo-shot04`). For shared processes across workspaces, OpenCode-style config: `{"type":"local","command":["ba","mcp"],"cwd":"~","pool":true}` and open sessions with `session_open({session:"haste-demo-shot04", path:"/absolute/path/to/scene.blend"})`.
5. **Sanity check** — `ba guide`, `ba describe`, MCP `ba_describe {topic}`; `ba session.list` should show open sessions on that host only.

Agents authoring Psychoscript or `.blend` files work in a **separate asset repo or scratch tree**, not in `cloudboy-jh/haste`, unless Jack promotes specific assets later.

## Haste UI prep (capture day)

1. Reset dev data if needed: isolated `target/haste-dev/data/` via `cargo dev`.
2. **Scripted flows** — load browser extension / Compi / auth state before rolling; rehearse hold-to-talk timing so the pill animation reads on camera.
3. **States to cover** (minimum): idle pill (Always show), hover menu, listening + matrix, attached answer panel, Settings (General, Dictation, Automation, Intelligence), onboarding vs signed-in, one local command and one agent task with visible **Steer** / approval if showing safety story.
4. **Snapshots as ground truth** — `cargo run -p haste-cli -- snap --out target/haste-snaps`; compare recorded frames to PNGs for regression before declaring a take final.
5. Record **handles** per take: shot id, host, take number, timecode, optional slate spoken aloud for sync.

## Capture workflow (UI)

**On thedeck (preferred for UI):**

1. Configure Isocast scene: Display (Haste monitor), Microphone (if capturing VO), optional scratch audio track.
2. Start ISO recording via CLI/MCP or UI; perform the beat; stop.
3. For ad-hoc UI inserts, Clip a region; export to the shared folder with shot id in the filename.
4. Copy ISO outputs to the sync folder; note which file is which source (display vs mic).

**On therig (UI fallback or Windows-specific beats):**

1. Run Haste via `cargo dev` on the capture display.
2. Record display track only unless audio is required.
3. Export with the same naming convention as **thedeck**.

Never capture passwords, real API keys, or private window titles; use demo accounts and sanitized Compi/browser sessions.

## 3D workflow (Baku on **therig**)

1. **Session per shot** (or per sequence): `haste-demo-01-hero`, `haste-demo-02-title`, etc.
2. **Author** in Blender through Baku tools; save `.blend` beside outputs using `//` roots in `post.save` blocks (see Baku README).
3. **Render** — `render.frame` / `render.sequence` / `await ba.render.frame(...)` inside scripts; EEVEE or GPU Cycles on **therig**; use CPU only for sim-heavy scenes that fail GPU bake checks.
4. **Review** — each round: `post.preview` against reference PNGs from `haste snap` or art direction stills; keep `post.log` JSONL in the scratch tree for take notes.
5. **Deliver** to sync folder: image sequence or movie per shot id, plus optional OpenEXR/PNG stills for the editor.

**thedeck** may render light EEVEE tests; ship finals from **therig** when NVIDIA GPU throughput matters.

## Handoff and assembly

1. **Ingest folder layout** (convention only):

   ```
   haste-demo-YYYY-MM-DD/
     shot-list.md          # copy of the day’s shot list with take winners circled
     ui/                   # ISO or trimmed UI clips by shot id
     3d/                   # Baku outputs by shot id
     refs/                 # haste snap PNGs, style frames
   ```

2. **Sync** UI folder from **thedeck** and 3D folder from **therig** into one editor workspace.
3. **Assembly** — align with slates or clap; grade UI and 3D to match (exposure, cyan `#22D3EE` accent consistency with [palette in product](../crates/haste-ui/src/palette.rs)). Export master per distribution (YouTube 4K, social 1080p vertical cuts if needed).
4. **No automated concat in this repo** — if automation is added later, it lives in a separate tooling repo.

## Visual verification checklist

Before locking the master:

- [ ] Pill: holographic hare readable at target export resolution; no accidental menu open during drag.
- [ ] Listening state matches `target/haste-snaps` listening variants (matrix on, reduced-motion path if claimed).
- [ ] Smart-mode beat matches README story (field vs desktop) without focus theft visible.
- [ ] 3D shots: no fireflies / denoise surprises; alpha handled if compositing over UI.
- [ ] Audio: VO level-safe; no notification sounds; Parakeet mic test not left hot by mistake.
- [ ] Legal/safety: no real credentials; demo browser profile only.
- [ ] Credits: Baku/Blender, Haste, music/fonts per team template.

## Quick reference

| Task | Command / tool |
| --- | --- |
| UI stills | `cargo run -p haste-cli -- snap --out target/haste-snaps` |
| Live UI dev | `cargo dev` / `cargo dev --settings` |
| UI preview keys | `cargo dev --preview` |
| Health check | `haste doctor` |
| Baku install (macOS) | `curl -fsSL https://anoma.ly/release/baku/cli/stable/install` then pipe to `sh` |
| Baku install (Windows) | PowerShell: `irm …/install-ps1` then pipe to `iex` (full URL in **Install tools** above) |
| Baku MCP | `ba mcp --session <id>` + `baku` skill |
| macOS quick capture | [Clip](https://github.com/anomalyco/clip) |
| macOS ISO capture | [Isocast](https://github.com/anomalyco/isocast) |

When this pipeline changes, update this file and the pointer in [AGENTS.md](../AGENTS.md).