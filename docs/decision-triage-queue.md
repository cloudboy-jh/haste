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
  exact_call {         // what would run if approved (canonical, sorted keys)
    tool, args_json,
    action_digest,     // hash(tool + args_json)
  },
  observation {        // interface snapshot the user and model saw
    id, version,       // monotonic per target surface (tab set, window, repo)
    state_digest,      // hash of salient target fields at observe time
  },
  approval {           // single-use, exact-call + state-bound (invalid on drift)
    token,             // issued at queue time; consumed once on execute
    bound_digest,      // hash(action_digest, state_digest, observation.version)
    status { pending | consumed | invalidated },
  },
  execution {          // optimistic concurrency + reconciliation (NOCA-style)
    intent_id,         // persisted before dispatch
    outcome { pending | uncertain | verified | failed },
    observed_version_at_execute,  // must match observation.version or reject
  },
  completion {         // evidence-gated Done cards only
    requirement_ids[], // what “done” means for this item
    citations[],       // eligible observations recorded during the run
  },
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

## Safety and execution contract

Deterministic guardrails outside the model, aligned with NVIDIA’s [five controls for computer-use agents](https://research.nvidia.com/ai-security/five-controls-help-keep-computer-use-agents-within-scope) (NOCA). Haste’s gate and task runtime own this state; the model only proposes.

### Exact-call, state-bound single-use approvals

Human approve (`Y` / **Approve**) consumes `approval.token` only when `approval.bound_digest` still matches the live `exact_call` and `observation.state_digest` (+ `observation.version`). One token, one execution attempt.

- **Exact-call:** the card and History show the same `exact_call` the user reviewed (tool name plus normalized arguments). Paraphrased summaries are not sufficient to execute.
- **State-bound:** if the target drifts (new tab selected, window closed, git HEAD moved, Compi session state changed) before approve, set `approval.status = invalidated`, return the item to `needs_you` with an updated preview, and do not run the stale call.
- **Single-use:** after a successful execute or explicit deny, the token cannot authorize another dispatch. Steer that changes the proposed action mints a new `approval` with a fresh `bound_digest`.

### Observation-bound execution (optimistic concurrency)

Close time-of-check/time-of-use gaps the way NOCA’s controllers do: every execute carries `observation.id` and `observation.version`.

1. Re-read the target and compute `state_digest`.
2. If `state_digest` or `version` differs from the bound observation, **reject**, set `execution.outcome = uncertain` only when an in-flight intent may have partially applied; otherwise re-queue with `invalidated` approval.
3. Run the existing control-layer preflight (focus geometry, tab ID, UIA identity) against the live surface.
4. On match, set `execution.observed_version_at_execute` and dispatch.

Steer and skip do not bypass this check on the next approval.

### Reconciliation instead of replay; evidence-gated completion

- **Before dispatch:** persist `execution.intent_id` and `exact_call` to durable task history (intent journal). Mark `execution.outcome = pending`.
- **After crash, timeout, or dropped IPC:** do not blindly retry the same `action_digest`. Reconcile from fresh observations: if the effect is already present, mark `verified` and advance; if absent and still authorized, require a new `needs_you` card with a new `approval.token`; if ambiguous, surface `uncertain` and ask the user.
- **Done / resolved cards:** transition to `done` only when every `completion.requirement_ids` entry cites at least one `completion.citations` entry drawn from eligible recorded evidence (command stdout/stderr, verified tab URL, file diff hash, UIA read-back). A model or summary line alone is not completion. Copyable citations appear in the decision card preview and History.

## Control-layer alignment

- **Background only:** queue rendering and buttons live in the non-activating pill; actions execute through existing background tool routes.
- **Dictation vs command:** queue shortcuts and Steer use the command path; Right Ctrl dictation never pops the queue or approves silently.
- **No interruption:** triage input applies only to the active item; other tasks keep serialized mutation rules.
- **Evidence:** each resolution logs strategy, stable error code, and copyable preview in History without raw audio or secrets.

## Implementation phases

1. **Envelope + reducer:** internal queue state, map existing `TaskView` approvals into `DecisionItem` (including `exact_call`, `observation`, `approval`), single active pointer.
2. **Safety runtime:** invalidation on drift, OCC at execute, intent journal + reconciliation paths.
3. **Panel layout:** decision card above action bar; wire Approve/Deny to existing session `Decide` commands; show `exact_call` digest and observation version in preview.
4. **Auto-advance + header states:** `Needs you (N)` / `In progress` / Done roll-up.
5. **Keyboard bindings** behind Settings; Steer arm semantics shared with task rows.
6. **Source adapters:** Compi blocked-reason fields, then external webhook or IPC for third agents.

## Verification

- With two tasks blocked on approval, approve first with `Y`: second card appears with no focus change to another app.
- Steer armed + command shortcut: transcript steers task A only; task B approval unchanged.
- Collapsed pill + dictation in editor: no approve/deny side effects.
- Concurrent deny + agent mutation: serialized; no duplicate partial operations (control-layer release criteria).
- **Exact-call invalidation:** queue approval for tab create; background task selects another tab; approve must invalidate, refresh preview, and not run the old `action_digest`.
- **OCC reject:** approve with matching token but `observation.version` stale after target change; execute refuses, no side effect, card returns `needs_you`.
- **Reconciliation:** kill Haste mid-dispatch with intent journaled; on restart, reconcile without second write (or prompt new approval if effect absent).
- **Evidence-gated Done:** resolve card only when preview lists cited command output or verified state; reject transition if citations missing.
- `cargo run -p haste-cli -- snap`: PNG states for `Needs you (2)`, decision card, and empty Done queue.

## Related docs

- [NVIDIA: Five controls for computer-use agents](https://research.nvidia.com/ai-security/five-controls-help-keep-computer-use-agents-within-scope) — exact-call approvals, observation-bound actions, reconciliation, evidence-gated completion
- [control-layer-plan.md](control-layer-plan.md) — background-only contract and task ownership
- [spec.md](../spec.md) — pill states, approvals, Steer, hotkeys
- [README.md](../README.md) — user-facing pill and shortcut overview