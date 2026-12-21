# Haste Remote (iOS)

Planned native iOS companion for driving Haste and Compi from an iPhone on the same network. Haste on the desktop remains the hub; the iOS app is a thin renderer over Haste's protocol, not a second implementation of desktop automation.

## Goals

- Reach Haste and Compi from a phone without reimplementing Windows or macOS control logic on iOS.
- Keep every desktop mutation on the machine where Haste runs, under the same background-only contract as the desktop app.
- Show the paired iPhone in Haste's device list on both macOS and Windows hosts.

## 1. Haste as the network hub

Haste is the common denominator, not the host OS. A Haste install on **macOS** or **Windows** advertises itself on the local network so clients can discover and connect to it.

- **Advertisement:** Bonjour/mDNS (or equivalent) service record keyed to this checkout's Haste identity; optional manual pairing by host name and one-time code when discovery is blocked.
- **Transport:** Use TLS from the first pairing request. Confirm the pairing code on both devices before trusting the hub or issuing a per-device credential. Store trust records in the platform keychains. Discovery alone grants no access.
- **Authority:** Only the desktop Haste process runs Parakeet, issues agent tasks, talks to CDP, Compi daemon, Cua Driver, and enforces gates. Remote clients send intents and render state; they do not execute desktop tools locally.

In v1 the phone controls the **desktop microphone**. Speak near the Mac or PC. The iPhone sends start and stop requests, not audio. Away from the desktop, use typed Compi prompts and approvals.

## 2. Device list integration

When connected through Haste Remote, the iPhone appears in **Settings → Devices** (or the equivalent device list in Haste on macOS and Windows) like any other paired client.

- Show device name, model, last seen, and connection state.
- Allow revoke pairing from either side.
- Do not treat the phone as a desktop automation target; it is a **remote control surface** for the hub.

## 3. Swift iOS thin client (Liquid Glass)

Keep the native SwiftUI app in `ios/` in this repository, with its own Xcode project and release process outside the Rust workspace. Update the shared protocol and the desktop and iOS compatibility tests in the same pull request. A desktop update must not require a simultaneous App Store release.

The app uses Apple's Liquid Glass styling. It implements:

- Discovery and pairing UI.
- Session chrome: connection status, active hub (which Mac or PC), and Steer/task picker surfaced from the hub.
- Compi-forward views: inbox, review queue, and PR queue when the hub exposes them over the remote protocol (read and lightweight actions only; heavy work stays in Compi on the desktop).
- Pill-adjacent affordances mirrored from the hub (listening state, task transcript snippets, approval prompts) as **rendered payloads**, not local Mercury/WGPU.

The iOS app does **not** ship Parakeet, CDP, UIA, or Cua Driver. It speaks Haste's remote API (versioned messages for subscribe, command, approval, and snapshot). Breaking protocol changes bump a negotiated API version.

## 4. Activation

**v1:** Button-first remote activation only.

- Label the control with the active desktop microphone. Hold or tap to start and stop capture. The hub uses the same command vs dictation routing as local hotkeys (`spec.md`, `docs/control-layer-plan.md`).
- Require explicit desktop permission for remote microphone activation. Show the listening state on both devices. On disconnect or revocation, stop remote capture and discard unfinished speech without dispatching it.
- Double-tap or an on-screen control maps to the same semantics as hands-free lock where the hub supports it.
- **Ctrl+Alt+K** equivalent: prominent cancel in the remote UI that asks the hub to cancel the active task.

**Follow-on (explicitly out of v1):** Wake-word activation on iOS (e.g. "Hey Haste") with on-device wake detection and the same no-cloud-audio rule as desktop. Document and gate behind a separate milestone; do not block v1 pairing and Compi driving on wake word.

## 5. Compi integration

Compi remains the primary interface for work: decision inbox, review flows, and the PR queue. Haste Remote is the thin iOS client for **driving** that surface remotely.

- Prefer **Compi daemon IPC on the hub** (already used by desktop Haste) for session list, run status, and artifact handoff; expose a reduced, read-heavy API to the phone.
- Approvals that would appear on the desktop pill should render on the phone; approving on the phone must go through the same gate and evidence paths as desktop (`docs/control-layer-plan.md`).
- Sending prompts or artifacts into Compi from the phone is allowed when the hub verifies the user and Compi session; never bypass Haste's permission matrix.

## Hard rules

These apply to Haste Remote and any hub changes that support it. They align with `docs/control-layer-plan.md` and `spec.md`.

| Rule | Requirement |
| --- | --- |
| Input and focus | **Never** hijack mouse, keyboard, or window focus on the hub. No `SendInput`, `SendKeys`, `SetCursorPos`, `SetForegroundWindow`, or foreground Cua delivery. Remote actions use the same background-only strategies as local voice tasks. |
| Desktop typography | **Inter only** on Haste desktop UI (Settings, pill chrome, History). Do not introduce other desktop fonts for Remote-specific panels; remote-only UI lives on iOS. |
| iOS typography | Follow Apple HIG and Liquid Glass; no requirement to use Inter on iOS. |
| Secrets | Pairing tokens and provider credentials stay in platform keychains; never log tokens or field contents in remote telemetry. |
| Excluded apps | Same deny list as desktop; remote commands cannot target password managers or other excluded processes. |
| Scope of this document | **Docs only** until implementation PRs land. No Rust, Swift, or script changes in the planning doc PR. |

## Protocol sketch (non-normative)

Normative behavior stays in `spec.md` and the control layer doc. Expected message families for implementers:

1. **Pairing** — advertise, confirm code, persist trust.
2. **Snapshot** — hub → client: pill state, active tasks, pending approvals, Compi summary cards.
3. **Intent** — client → hub: begin/end capture, steer task id, approve/deny, send Compi prompt (typed).
4. **Event stream** — hub → client: task progress, errors with stable codes, History snippets safe for mobile.

## Verification (when implemented)

- Pair phone to macOS and Windows hubs; device appears in both device lists; revoke from phone and desktop.
- Remote hold-to-talk uses only the desktop microphone and triggers a hub command without changing focus on an authorized Brave tab (`docs/control-layer-plan.md` release criteria).
- Disconnect or revoke the phone mid-recording. Verify the microphone stops and no command or dictation is sent.
- Approval on phone matches desktop gate behavior; denial ends dispatch without duplicate side effects.
- `haste doctor` on the hub reports remote listener health and paired device count (future CLI work).

## Related docs

- [spec.md](../spec.md) — product contract and Compi separation.
- [docs/control-layer-plan.md](control-layer-plan.md) — background-only routing and verification.
- [AGENTS.md](../AGENTS.md) — workspace layout and agent constraints.