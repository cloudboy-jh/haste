# Decision triage queue (pill)

Design for a **source-agnostic** keyboard and voice loop that clears pending decisions from the Mercury pill without stealing focus or moving the system pointer. Implements the background-only contract in [control-layer-plan.md](control-layer-plan.md).

## Problem

Approvals and blocked tasks today surface per task inside the attached panel (`Waiting for your approval`, task rows, Steer). That works for one pause, but a developer can accumulate unrelated blocks across Compi, browser tabs, native automation, and future agents. Each block expects a context switch or a hunt through History. The pill should become a single **linear triage queue**: one decision at a time, seconds per item, zero focus change.

## Goals

| Goal | Requirement |
| --- | --- |
| Source-agnostic | Ingest pending decisions from any connected producer: Compi daemon sessions, Haste agent tasks (CDP, UIA, Cua), browser/Haste Tabs work, and later external agents via a shared envelope. No Compi-only UI. |
| Zero-focus triage | Queue UI is non-activating like the rest of the pill. No `SetForegroundWindow`, no global keys outside Haste's registered hotkeys, no pointer motion. |
| Keyboard-first | One-key approve/deny/skip where safe; hold **Left Alt** (Windows) or **Left Option** (macOS) to voice-steer only the **active queue item**, then auto-advance. |
| Decision-first layout | Pin the blocking question and a tight structured preview **above** the action bar so the user never reads a full transcript to decide. |

## Non-goals

- Foreground fallbacks, global shortcut injection, or "click through to the app that owns the task."
- Replacing per-task Steer in History or removing gold approval accents from `spec.md`.
- Calendar, email, or PM tool integrations (unchanged from `spec.md`).

## Unified decision envelope

Every producer maps into one type (name illustrative until implementation):

```text
DecisionItem {
  id, source { compi | haste_task | browser | external },
  created_at, priority,
  state { needs_you | in_progress | done },
  question,           // one line: what blocks progress
  preview { outcome, evidence[], risk },  // compact, copyable
  actions { approve, deny, steer, dismiss },
  task_ref,           // optional link back to owning run
}
```

**Needs you** means the run cannot proceed without an explicit human choice (approval gate, ambiguous target, policy denial recoverable by user). **In progress** means Haste or the source is still working; the queue may show it for context but keyboard shortcuts do not apply. **Done** means resolved or superseded; items roll off after a short TTL or when the user clears Done.

Ordering: stable sort by `priority`, then `created_at`, then `id`. Conflicting mutations on one `task_ref` serialize per [control-layer-plan.md](control-layer-plan.md) (task owns events and approvals).

## Pill UX

### Queue panel

When any `needs_you` item exists, the attached panel opens (or promotes) a **Decision queue** strip:

1. **Header state** (matches queue health):
   - `Needs you (N)` when N > 0 (gold rim per `spec.md` approval accent).
   - `In progress` when no pending decisions but tasks still run (reuse existing copy where possible).
   - `Done` or hidden when the queue is empty and nothing is running.

2. **Decision card** (always one active item):
   - **Question** (large, one or two lines): e.g. "Allow Haste to paste into Terminal.app?"
   - **Preview** (structured, scrollable within the card):
     - Intended outcome (verb + target).
     - Evidence bullets (tab IDs, window title, policy rule id), no secrets or field contents in learning telemetry.
     - Risk hint when approval policy is "ask every time."

3. **Action bar** (fixed bottom of card):
   - Primary: **Approve** / **Deny** (buttons plus bound keys when the panel is expanded and focus stays elsewhere).
   - **Steer**: arms the active item only; command shortcut then sends transcript as steering input, not as approval (same rule as `spec.md`: normal dictation never authorizes).
   - **Skip for now**: moves item to end without denying (still `needs_you`).

4. **Auto-advance**: On approve, deny, or successful steer handoff, dismiss the card and select the next `needs_you` item within one frame. No animation gate on recording start (pill contract: recording never waits for animation).

### Keyboard loop (when expanded)

Proposed defaults (Settings → Shortcuts → Decision queue, all rebindable):

| Key | Action |
| --- | --- |
| `Y` or `Enter` | Approve displayed action |
| `N` or `Backspace` | Deny |
| `S` | Arm Steer for active item |
| `J` / `K` | Next / previous queue item (without resolving) |
| Hold command shortcut | While Steer armed, voice-steer active item; release sends and auto-advances if the item left `needs_you` |

Hotkeys register only while the decision panel is expanded and must not steal typing from other apps when the pill is collapsed. **Ctrl+Alt+K** still cancels the owning task globally.

### Voice loop

Mirrors keyboard: user expands queue (or policy auto-expands on new `needs_you`), arms Steer or uses spoken approve/deny only when the UI shows an explicit approval prompt (per control layer: conversation and menu clicks never authorize). After release, Parakeet transcript routes to the armed item's `steer` or gated `approve`/`deny` parser; then advance.

## Ingestion (by source)

| Source | `needs_you` examples |
| --- | --- |
| Haste agent / safety gate | Tool call waiting on approval policy; uncertain write stopped for user direction |
| Compi daemon | Session blocked on user input surfaced through existing IPC (mapped to `question` + `preview`, not Compi UI clicks) |
| Browser / Haste Tabs | Tab create/nav blocked on setup or policy |
| External agent (future) | Adapter submits `DecisionItem` JSON; Haste does not run foreign code in the foreground |

All paths use the same gate and evidence rules as tasks: check authorization again after waiting, denial ends dispatch for that branch.

## Control-layer alignment

- **Background only:** queue rendering and buttons live in the non-activating pill; actions execute through existing background tool routes.
- **Dictation vs command:** queue shortcuts and Steer use the command path; Right Ctrl dictation never pops the queue or approves silently.
- **No interruption:** triage input applies only to the active item; other tasks keep serialized mutation rules.
- **Evidence:** each resolution logs strategy, stable error code, and copyable preview in History without raw audio or secrets.

## Implementation phases

1. **Envelope + reducer:** internal queue state, map existing `TaskView` approvals into `DecisionItem`, single active pointer.
2. **Panel layout:** decision card above action bar; wire Approve/Deny to existing session `Decide` commands.
3. **Auto-advance + header states:** `Needs you (N)` / `In progress` / Done roll-up.
4. **Keyboard bindings** behind Settings; Steer arm semantics shared with task rows.
5. **Source adapters:** Compi blocked-reason fields, then external webhook or IPC for third agents.

## Verification

- With two tasks blocked on approval, approve first with `Y`: second card appears with no focus change to another app.
- Steer armed + command shortcut: transcript steers task A only; task B approval unchanged.
- Collapsed pill + dictation in editor: no approve/deny side effects.
- Concurrent deny + agent mutation: serialized; no duplicate partial operations (control-layer release criteria).
- `cargo run -p haste-cli -- snap`: PNG states for `Needs you (2)`, decision card, and empty Done queue.

## Related docs

- [control-layer-plan.md](control-layer-plan.md) — background-only contract and task ownership
- [spec.md](../spec.md) — pill states, approvals, Steer, hotkeys
- [README.md](../README.md) — user-facing pill and shortcut overview