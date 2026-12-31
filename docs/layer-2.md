# Layer 2: Dictation and an agent remote

**0.5.0 Agent Remote and proposed next steps** · [Product spec](../spec.md) · [Activity and Machines](activity.md) · [iPhone testing](haste-remote-ios.md)

**Hold Left Alt to type. Hold Left Alt + Win to ask.** “Ask Codex on my PC why the build failed.” If two sessions match, ask which one. Show the destination before sending. Bring the answer back to Mercury on desktop or iPhone. “Try the failing test again” stays with that session, even if the user selects a different computer for new requests.

The harness owns the conversation and execution. Haste connects the user to it. No task setup, workflow engine, automatic handoffs or second chat history.

**In 0.5.0:** select existing work in Activity. Read the latest completed answer from a linked OMP terminal or a compatible Compi session. On iPhone, **Agent answers** is a separate opt-in on each computer. A follow-up still needs **Direct work**. Asking by agent name, starting new sessions and choosing between matching projects are design goals, not automatic routing in this build.

## One owner per user and profile

**Share this Mac** and **Share this PC** keep the [background host](../crates/haste-core/src/daemon/host.rs) available after quitting the desktop. Reopen Haste to reconnect. The desktop owns the microphone and hotkeys. On Mac it also owns the selected field, app controls, model access and approval prompts.

| Component | Responsibility |
| --- | --- |
| Interactive desktop | Hotkeys, Mercury, local speech, field identity and insertion. Dictation never waits for the daemon, discovery or a model service. Failure leaves recoverable text, never an agent request. |
| Per-user daemon | Hold the existing profile lock. Own pairing, grants, request receipts, the [Activity feed](../crates/haste-core/src/daemon/feed.rs) and agent connections. Keep supported sessions available when the UI exits or the phone disconnects. |
| [iPhone fleet](../ios/Haste/MachineFleet.swift) | One authenticated connection per computer. Combine active sessions in Activity. Keep idle sessions in Machines. Record and transcribe locally. |

The desktop connects through a same-user named pipe on Windows or a private Unix socket on Mac. A second desktop cannot take over a connection. When the Mac app quits, the host drops pending desktop controls and keeps the phone connection and agent sessions. After restart, rediscover sessions from their source. Never replay prompts or relaunch work automatically.

## A common contract, different capabilities

- **Connect or launch.** Each adapter advertises what this connection supports: observe, ask, return an answer, start, resume, follow up, stop, answer a question or approve one action. A running process alone grants none of these. No terminal scraping or simulated typing.
- **Start explicitly.** Resolve the chosen harness and project on the host. Offer an isolated worktree through a supported launcher. Never switch the user’s checkout. A missing session cannot silently become a new one.
- **Separate status from content.** Activity shares permitted metadata. Reading an agent’s answer requires separate consent and a source-provided response tied to that turn. Otherwise offer to open the source. Keep prompts and answers out of receipts and notifications.
- **Authorize on the host.** New permissions start off per phone. Grant viewing, sending, launching, stopping, answering questions and approving actions separately. Respect exclusions and Strict mode. Sign-in stays in the source. Voice can draft a decision, never silently approve it.
- **Send once.** Bind a reply to the pairing, source instance, session, turn and revision. Match the exact pending decision and effect. Recheck access and claim it once before dispatch. On lost acknowledgement, look up the request ID or show **Outcome unknown**. Revocation invalidates pending authority.

## Build order and proof

1. **Windows and Mac together.** Share the existing Activity subscription and checked [Compi follow-up](../crates/haste-core/src/integrations/compi/work.rs) path. Keep speakers independent of desktop inventory. Prove remote dictation inserts only into the original field.
2. **Independent host.** Exit and reopen the UI during a live session. Confirm one owner, uninterrupted work and no duplicate send. With the daemon offline, verify warm local dictation against the [voice target](control-layer-plan.md#evidence-and-release-criteria).
3. **Beyond Compi.** Prove launch, question, answer and resume with a standalone harness. Add OMP, Codex, Claude Code, OpenCode and Pi by verified capability. Compi metadata identifies pending decisions but cannot answer them. Require a checked source API before enabling those controls.
4. **Physical verification.** Pair one signed iPhone build with Windows and Mac development hosts. Test standard iPhone and Duo closed, open and folding mid-reply. Race a desktop answer, revoke access and interrupt Wi-Fi after Send. Repeat over a private network. Verify suspended alerts separately from live connections.
