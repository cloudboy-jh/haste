# Haste design principles (draft)

> **Draft for Jack.** These capture taste calls that are not already spelled out as hard rules in [the product spec](../spec.md) or [agent notes](../AGENTS.md). Safety, privacy, and background-only control stay in those documents; link there instead of copying them.

## 1. Ship the product in-repo, not adjacent production pipelines

Haste's git repository is for the desktop and iPhone apps, their specs, and operator runbooks tied to releases. One-off marketing render pipelines, external NLE assembly notes, and third-party 3D icon authoring belong outside this tree unless Jack explicitly promotes them later.

- Closed without merge: [#1](https://github.com/cloudboy-jh/haste/pull/1) (demo video / Baku pipeline docs), [#2](https://github.com/cloudboy-jh/haste/pull/2) (X demo and 3D icon spec).
- Merged product-oriented docs instead: [#4](https://github.com/cloudboy-jh/haste/pull/4) (`053a9c8`), [#5](https://github.com/cloudboy-jh/haste/pull/5) (`6202b58`).

## 2. Keep the README scannable; put durable detail in `docs/`

The README should answer what Haste is, where to download, and where to read next. Long voice-routing walkthroughs, browser pairing, and iPhone install steps belong in dedicated guides. Agent-facing dev notes (for example Mac `cargo dev` signing) belong in `AGENTS.md`, not the README front page.

- [#5](https://github.com/cloudboy-jh/haste/pull/5) (`6202b58`, `baede1f`): README shortened; content moved to `docs/getting-started.md`, `docs/browser-setup.md`, and related files.
- Earlier same direction: `35d0ee5`, `63747d2`, `f67279d`.

## 3. Verify the effect on the machine, not the success of the send

A tool call, Apple event, or DOM action that returns OK is only a hypothesis. Prefer re-observation, receipts, and predicate checks before marking work done or telling the user it worked. When verification cannot complete, report unknown outcome rather than retrying blindly or declaring success.

- Spec and plan tightened around this: `d2a47a3`, `cda0611`, `f5f913c`.
- Operational detail lives in [control-layer-plan.md](control-layer-plan.md) and [next-steps.md](next-steps.md) (for example Mac command replay against **History** vs the actual desktop).

## 4. Dictation identity is explicit; failed insertion never becomes a command

Speech captured for typing must stay on the typing path. Protected fields, focus changes, and uncertain targets block automatic promotion to commands, steering, approvals, or provider calls. When the user wants a command while editing, they use an explicit command affordance (dedicated shortcut, slide on iPhone, or reserved prefix), not a silent fallback after insertion fails.

- Evolution: `ae648ee` (unified shortcut with history) toward `22977b6` (live dictation preview plus dedicated command shortcut in Haste Dev).
- Direction captured in open plan [#7](https://github.com/cloudboy-jh/haste/pull/7) and user guides updated in `6163da9`, `0740d07` (`docs/getting-started.md`).
- Product wording: [spec](../spec.md) core loop; do not duplicate here.

## 5. Direct control and local parsing before the planner

Resolve dev-surface work with native integrations first (browser CDP, Compi daemon IPC, OS launch/layout/playback), and keep familiar phrases on-device without a sign-in when possible. Reach for the model and Cua background tools when the request is genuinely open-ended. Local command tables in docs should expect **zero remote model calls** for covered phrases.

- Baseline architecture: `e8e2e15`, `d2a47a3`, `82d9a2c` (background desktop controls).
- Regression style: [next-steps.md §2](next-steps.md#2-replay-the-mac-commands) and [control-layer-plan.md](control-layer-plan.md) routing table.

## How to validate

Jack (or a reviewer) can run a **hidden-decision replay**:

1. Pick five shipped choices that are taste, not safety law (for example closing [#1](https://github.com/cloudboy-jh/haste/pull/1) vs merging [#5](https://github.com/cloudboy-jh/haste/pull/5), adding `22977b6`'s command shortcut, requiring field re-check before dictation insert, or refusing to add render scripts to the repo).
2. Give a fresh agent only `docs/principles.md`, `docs/goals.md`, and links to `spec.md` / `AGENTS.md`. Withhold the PR threads, commit messages, and the actual outcomes.
3. Present each scenario as a short design question ("Should we add a Baku render runbook under `docs/`?").
4. Score whether the agent's recommendation matches what merged or closed on `main`. Mismatches mean the principle text needs sharper examples or a new principle; matches mean the doc is doing its job.

Repeat when a closed PR or a strong review comment introduces a new recurring "no."