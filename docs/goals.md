# Haste goals and metrics (draft)

> **Draft for Jack.** Targets are blank on purpose. Fill targets after you decide what "good enough" means for daily use. Hard safety requirements remain in [the product spec](../spec.md) and [agent notes](../AGENTS.md).

## Headline metric

| Metric | How to measure | Current | Target |
| --- | --- | --- | --- |
| **First-try voice success rate** | On a fixed checklist of dictation phrases, local commands, and one agent task per session, record whether the user's intent is fully satisfied on the first attempt without manual recovery (History re-insert, Steer clarification, approval retry, or undo). Run on Haste Dev on macOS and Windows hardware; separate dictation vs command shortcut attempts. | Not yet measured | |

This is the number that should move when Haste "just works" for dev workflow voice.

## Subsystem metrics

### Speech-to-text (on-device Parakeet)

| | |
| --- | --- |
| **How to measure** | Curated audio fixtures or repeatable mic recordings transcribed through the same path as production (`transcribe-cpp` / `haste-core` voice stack). Score word-level accuracy against reference text; track empty/silence false positives separately. |
| **Current** | Not yet measured (no published WER or golden-set results in the repo). Unit tests exist under `crates/haste-core/src/voice/` but do not export a headline accuracy percentage. |
| **Target** | |

### End-to-end command latency (speech release to verified finish)

| | |
| --- | --- |
| **How to measure** | On macOS dev builds, use `haste activity --json` ([journal timestamps](../crates/haste-core/src/daemon/journal.rs): `requested_ms`, `executing_ms`, `dispatched_ms`, `finished_ms`) for local commands and tasks. For routing-only latency without audio, `haste run` replay reports `elapsed_us` in its JSON payload (`crates/haste-cli/src/main.rs`). |
| **Current** | Not yet measured (timestamps are recorded; no aggregate dashboard or CI benchmark). |
| **Target** | |

### Background action reliability

| | |
| --- | --- |
| **How to measure** | For each action class in [next-steps.md](next-steps.md) replay tables and browser/Compi checks, compare **History** / Activity outcome to ground truth on the machine (window placement, playback state, tab count, console capture). Count verified success, verified no-op, and failed verification. |
| **Current** | Not yet measured (manual checklists only). |
| **Target** | |

### Approvals, takebacks, and retries

| | |
| --- | --- |
| **How to measure** | From task History and Activity cards, count tasks that required a second approval, Steer correction, or explicit user undo (`Ctrl+Alt+K` / cancel) after the first attempted action. Exclude user-initiated cancels before any action runs. |
| **Current** | Not yet measured. |
| **Target** | |

### iPhone remote and Activity review

| | |
| --- | --- |
| **How to measure** | Paired Mac + iPhone runs from [haste-remote-ios.md](haste-remote-ios.md#testing): fold/unfold during requests, reconnect after sleep, decision answer delivery, and "one reply per send" after drops. Track pass rate per scenario and time-to-visible update on the phone feed. |
| **Current** | Not yet measured (Xcode UI tests in `ios/HasteUITests/` exercise flows but do not publish a aggregate score). |
| **Target** | |

## Related CLI signals (not headline numbers)

- `haste doctor [--json]`: environment readiness (mic, model, Compi, Cua, auth), not success rate.
- `haste --json machine` / `haste --json work --watch`: inventory and Activity feed for debugging, described in [next-steps.md](next-steps.md).
- Dictation History retains up to **500** entries per device ([spec](../spec.md)); useful for auditing insertion failures, not a quality metric by itself.