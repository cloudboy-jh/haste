# Haste: speak, observe, decide

**Product and engineering direction · December 24, 2026 · Proposed for 0.3 and beyond.** [Current behavior](../spec.md) · [Release checklist](next-steps.md) · [Build order](#build-order) · [Research](#research-and-design-references)

Haste is a voice remote for the computers you already use. You can dictate a sentence, turn down your Mac, or give an agent a job and put your phone away. When the work needs you, Haste brings back the result, what proves it and the decision you can make. The work stays where it started.

**The first test is work Haste didn’t start.** Start OMP in Compi on a Mac. Walk away. Open Haste on iPhone. The same work is there. Answer a question, ask for another check by voice and return to the original session on the Mac. No send-to-phone step, away switch, project import or second chat.

## What comes back to you

Imagine asking, “Get split panes in Compi ready to ship. Show me the test results and ask before releasing.” The same item changes as the work changes:

| What happened | What you see | What you can do |
| --- | --- | --- |
| OMP is editing in an existing checkout | **Restore split panes** · OMP in Compi · MacBook Pro | Follow up or open the source |
| The agent needs a product choice | **Restore the previous folder too?** · Layout only / Layout and folder | Answer once from either device |
| The agent reports completion; checks are running | **Checking the change** · 12 of 14 passed | View results so far; no release button |
| The same revision has a preview, review and passing checks | **Ready for review** · PR #482 · 14 passed | Inspect the evidence or say “Try three panes first” |
| A new commit lands | **Checking the new revision** | See why the old verdict no longer applies |
| A release is prepared and authorized for review | **Publish Compi 0.11?** · Exact tag, revision, artifacts and destination | Confirm that publication or decline it |
| The release service confirms publication | **Published** · Link to the release | Open it or ask a follow-up |

This example describes a target experience, not current release tooling. A plan, PR, merge and publication are different decisions. Approval of one never implies another.

The same pattern works without a repository. “Did the backup finish?” returns the job’s result, not a guess from a missing process. “Show me the invoice I downloaded yesterday” can return a permitted file reference. “Pause Spotify” should just pause Spotify. Simple commands don’t need a permanent card, a model call or a conversation.

**Why pick up Haste instead of a coding app?** Use the editor, terminal or agent client to study a diff, debug or have a long conversation. Use Haste when you want to give direction, see what changed or make one decision across tools. It should work just as well if a human, another agent, a schedule or a desktop app started the work. The phone holds neither the checkout nor the agent runtime.

## One experience on both devices

**Activity** answers “What changed or needs me?” **Machines** answers “What’s on that computer, and what can I do there?” **Mercury** is always close enough to speak. These are views of the same work. History, Profile and Settings stay available without becoming the home screen.

The five images below are design studies with sample data, not product screenshots. The [revised icon study](../assets/activity/Agent-icons.webp) takes precedence over the smaller badges in the earlier layouts. The machines, names and numbers illustrate possible states, not connected devices or test results.

### Activity

![iPhone Activity list and a review of Restore split panes](../assets/activity/iPhone.webp)

- **Needs you** comes first: a real question, a concrete choice, or a failure that can’t recover without you. Lead with the question or consequence, not “Task 42”. Distinguish a request for feedback from permission to act.
- **Working** shows meaningful work in progress, including checks and waits on other systems. Show the latest confirmed step and elapsed time. Use counts only when the source supplies a total. A busy process isn’t a progress bar.
- **Recently finished** shows outcomes, when they happened and supporting evidence. Stopped, failed and unverified are different from succeeded. Move older results to local history under the user’s retention settings. An unresolved decision doesn’t disappear with age; show an expired request as expired.

Keep one row per outcome. An agent finishing a turn, three workers reporting and CI starting should update that row, not create five tasks. Keep its position stable while someone reads or presses a control. If it changes during review, replace the stale action and explain why. No jumping to a different item under the user’s finger.

At a glance, show the work, who is doing it, the machine and the most useful fact. Expand for a short explanation, a result or preview, remaining uncertainty and the next action. Put details behind **Evidence**: test counts and failing cases, a document excerpt, a short preview or a link to the original. Offer **Open in Compi** or **Open PR** for depth. No embedded terminal, diff viewer or endless chat.

### Desktop

![Mac Activity window with a selected change, preview and review actions](../assets/activity/Mac.webp)

Keep the floating pill fast. Idle is the hare. Dictation shows a pearl hare, the live matrix and optional words; Command switches to purple and silver without losing the start of the recording. Don’t wait for animation or discovery to start the mic. A compact status can show the current source and a count. Pin a decision rather than cycling it away. Expand for a quick answer, pause or follow-up. Ordinary dictation never answers a decision.

Open **Home** to speak or type a new task. A pending decision appears separately below Mercury. For a model-driven task, check the proposed steps and how Haste will verify the result. Choose **Yes, run plan** or **No, cancel**. A plan never replaces confirmation for a sensitive action.

Open **Activity** to inspect a result, follow live work or answer a question. Check the destination before sending a follow-up. The clock shows time since the source’s last update. File counts and +/− totals reflect observed edits, not the net Git diff. App actions show the target and outcome instead. **Stop** asks the source to cancel supported work. **Dismiss** hides one update; a new turn can reappear. **Clear results** removes the displayed results from Activity on both devices. Neither cleanup action stops work or deletes History.

**Needs you** puts decisions first. **Working** shows live work. In **Recently finished**, open a completed turn to read its answer above the reported checks, files and workers. Only the latest response from a compatible live source is available. The agent’s words and the evidence are separate: “All fixed” isn’t a passing test. On iPhone, enable **Agent answers** on the source computer. You can read without granting permission to reply.

With a compatible Compi build, Activity shows the session name, project, model, current step and any reported worker, edit or test counts. A branch appears only when Compi can share it safely. On older builds, you may see the project and agent instead. Connected OMP terminals share the live session name when available. Renaming a session doesn’t change where a draft goes. A new turn or decision requires a fresh review. Answer Compi permissions and sign-in requests in Compi.

Expand **Files** in a code task to see reported edits and reads. An edit takes precedence over a read. The plus and minus counts add up the changes made during the turn, not the net Git diff. Missing counts mean the source didn’t report both sides. The list shows up to 24 names, without folders or contents. Two files in different folders can have the same name. Some names are withheld for privacy. Older Compi versions show totals only. For standalone OMP, start the [Haste extension](haste-remote-ios.md#test-activity-and-machines) with `HASTE_SHARE_FILES=1`.

Use the collapsible sidebar for Home, Activity, Machines, History and Discover, with Profile and Settings below. Dictation stays in local History. Mercury is centered on Home and sits below the detail pane in Activity. Both the window and floating pill follow your Appearance setting. Closing the window doesn’t stop a job. Background updates never open a window, move the pointer or take focus.

### iPhone and Duo

![Unfolded Duo with Activity beside the selected change and a spoken follow-up](../assets/activity/Duo.webp)

On Mac or iPhone, speak or type a task on **Home**. Watch it there or choose **View in Activity**. Closing the task view doesn’t stop work. On Mac, **Settings → Devices → Review plans** lets the paired phone accept or decline a plan. Haste asks before also enabling View Activity and Direct work. Tool permissions stay on the Mac. Clearing results in Activity keeps History.

On open Duo, keep Activity beside the selected item. Show the destination above Mercury: **Follow up with OMP · Compi · MacBook Pro**. A follow-up goes to that session, not the current text field. Preserve selection, draft, mic ownership, request ID and review state through folding, rotation and reconnects. A layout change never sends, approves or restarts anything. If the target disappears, keep an unsent draft and say why.

### Identity and first run

![First pass versus the preferred agent-first icons in StandBy, on the Lock Screen and in Activity](../assets/activity/Agent-icons.webp)

Use the **right-hand treatment**. Give the responsible app or harness a recognizable, consistently sized tile. Keep its colors and silhouette. Show the machine glyph separately; the terminal or host app supplies context, not a second competing logo. For a PR decision the change can lead, with its authoring harness in the detail. A task without an agent gets its own app or operation icon, not a fake assistant.

For **OMP → Astra → three workers**, keep OMP as the identity. Show the confirmed model in detail, not a tiny provider badge on every row. Expand a small overlapping stack or count to see each worker’s role, harness, model and state. A worker asking a question comes forward with its parent visible. A model switch updates the label, not the identity. Don’t infer a running model from a default, proxy or installed provider. Use accessible names, text and symbols alongside color. Respect large type, contrast and Reduce Motion.

First run should show what works already. Try the mic, show the two shortcuts and a row of **actually detected** app, terminal and harness icons. Distinguish **Found**, **Can show progress** and **Can take a reply** in plain language. Offer pairing and explain what the phone would see. Ask for new access at the relevant action. If an integration needs a hook, offer it here or on the item with an explanation and a way to remove it. Never edit tool configuration silently. Settings is for preferences, exclusions and revocation, not a checklist of accounts.

### Machines

Use a stable list with a hardware glyph, friendly name, connection and a few useful counts. **Active here**, **reachable**, **running work** and **last seen** mean different things. A paired Mac, a PC reachable over a private network and a server hosting another tool can all be online while only one is being used.

| Inside a machine | What belongs there |
| --- | --- |
| Activity | The same items filtered to this machine, including decisions |
| Apps and windows | Allowed running apps, open/show, layout and displays; playback and speaker controls |
| Files | Explicit searches and permitted results on demand, not a mirrored filesystem |
| Terminals | Host → session → window/tab → pane or block, including detached and idle sessions when available |
| Agents | Live sessions, workers, confirmed models and available actions, linked back to their host |
| System | Resource use, permitted processes, services, containers and connectivity where supported |

Keep that order and omit unsupported sections. Don’t rearrange the interface based on guesses about the foreground app. A headless server has no display controls. A shell with no known job stays in Terminals. A long build with a reliable start and result belongs in Activity too.

On Mac, choose **Machines → This Mac** to see activity, playback and displays. Expand an app to minimize a visible window without bringing it forward. **Files** searches names inside configured project folders only. Open **Agents** to review a follow-up for a live session. A running process alone doesn’t mean you can send it a message. The machine menu opens voice, media and privacy settings. iPhone sharing stays below the computer list.

Use **+** to add a Windows PC or Ubuntu server by its trusted SSH alias. Set up key access and verify the host key in OpenSSH first. Only the selected computer refreshes. Windows uses PowerShell; Ubuntu uses Python 3. Mercury names its destination. Click it to record a request such as “Show system status,” click again to finish and review before refreshing. Remote requests can only read status. They never run shell commands or switch to the Mac if the computer goes offline.

**Terminals** lists detected hosts and shells. Where Compi or tmux can identify a live pane, expand the session and choose **Preview** for a read-only snapshot of its visible text. **Refresh** reads it again. Haste never attaches, types, reads scrollback or saves the preview. A Windows Terminal process alone cannot provide a screen over SSH.

### Glances and interruptions

![StandBy, Lock Screen, widget and Dynamic Island concepts](../assets/activity/Glance.webp)

A widget is a glance or shortcut. A Live Activity follows a bounded piece of work. Neither is a permanent socket. At a distance, emphasize who needs attention and how many others are working. During recording, mic state and Stop/Cancel take priority. Keep the [StandBy microphone design and hardware checks](haste-standby-ios.md). Treat named examples in the studies as private previews: by default show the hare, safe counts and **Unlock to review**, not app names, machine names, words, replies or approval details. Expire old status visibly.

- **Quiet:** starts, ordinary progress, worker churn and recovered errors update the item. Never buzz for each tool call.
- **Notify:** a question, a decision, an unrecovered failure, a meaningful job finishing or a requested condition becoming true. “Tell me when all checks pass” means this change’s current required checks, not the next green event. Persist the condition at the owner, not as a timer on the phone.
- **Choose attention, not authority:** if the item is being viewed, update it inline. Otherwise use the active desktop or notify the phone when the desktop is idle, locked or the decision remains unseen. Honor explicit phone alerts, Focus and notification preferences. Acknowledging an alert doesn’t answer the question. Resolve it once and withdraw stale prompts wherever possible.
- **No away switch or surveillance:** use short-lived local lock, idle and relevant-view signals. Share only the delivery choice. No key or pointer logs, continuous screen capture, GPS, proximity tracking, app timelines or saved presence history. A missing signal doesn’t hide work or grant access.

## How work finds its destination

A loop is the relationship between a request, ongoing work, evidence and the next human decision. It isn’t a project users create. A session may handle several outcomes; a single change may outlive several sessions. Start with explicit links, not a model continuously reading everything.

1. **Protect the input mode.** Keep [existing speech and control rules](control-layer-plan.md). Verify the original field for dictation. A failed insertion stays local and never becomes a command. A general question gets no desktop context. Voice follow-up is explicit and visibly addressed.
2. **Resolve references.** Use an explicit target, selected item, exact native session or change, then a unique relevant working context. “Continue that” refers to the selected work even after switching devices. Contradictory targets require clarification. Never choose the newest chat merely because it was updated last.
3. **For new work**, prefer the current machine when it has one clear, permitted destination. Show two short icon-led choices if there are two checkouts or plausible sessions. If none can act, say what is missing. Availability alone never moves a job. A sleeping Mac means **Mac unavailable**, not “run it on the server”. Keep an unsent draft rather than silently queuing a future action.
4. **Dispatch one typed operation** to its owner. Use local controls first. Use the existing optional provider only for interpretation or reasoning that needs it. The harness keeps its own login, tools, model, workers and execution policy. No second coding agent, token-consuming background planner or cloud inference requirement.
5. **Return proof.** Show where the request came from, where it ran and who verified it. If CI ran elsewhere, attach its result. Haste does not schedule machines, synchronize checkouts, translate arbitrary shell commands or distribute work between them.

### Source control is part of the outcome

Track the actual checkout from the first edit. Keep repository identity, worktree, base, branch, current revision and whether there are local changes. A branch name isn’t a snapshot. Two dirty checkouts on the same branch are different work. If the tested local contents can’t be identified, label the result local and unverified for the PR. Never stash, switch, push or copy changes just to observe them.

Attach a PR by host, repository and number with its exact head and base. Collect required checks, review verdicts, unresolved feedback and merge status from authorized sources. Record the tested revision, including a synthetic merge revision where applicable. Don’t count skipped, missing, stale or unrelated tests as passing. An agent saying “done” is a report, not a successful check. A document review follows the same rule: bind feedback to the document version.

A new head, changed target, new blocking feedback or changed requirements can invalidate readiness and pending decisions. Refresh before acting. Use an operation that checks the expected revision at the source; if that protection isn’t available, open the original tool for the final action. A queued merge is **Queued**, not **Merged**. A merged PR is not a shipped release. Keep the item open until the requested outcome is confirmed or clearly blocked.

## Engineering design

```text
Mac apps, terminals, agents, Git and checks
           ↓ observations             ↑ authorized operations
Haste Daemon on the owning machine ── local state and receipts
           ↕                            ↕
Desktop Mercury / Activity          Paired iPhone / Duo
                                    LAN → private network → optional relay
```

**One owner per machine.** Start with a per-user service inside the existing Rust runtime, independent of the window. It owns discovery, subscriptions, state, grants, decisions and request admission. Move that same owner to a separate process when the desktop can reconnect without losing work. Use user-restricted local IPC and one writer; don’t start two listeners. Leave hotkeys, mic, foreground permissions and GUI-only operations with the interactive app. If that app is gone or locked, those capabilities are unavailable. Test macOS signing, Keychain and permission ownership before separating processes. Later, headless Linux runs the same owner without a GUI or speech stack.

**Haste Server is optional.** A self-hosted relay can forward encrypted traffic where direct paths fail. It never owns work, grants, provider keys or plaintext results. No Haste account, subscription, operated relay, hosted compute, billing system or mandatory VPS. Aim for an open-source project people can run themselves. Choose a repository license and check third-party marks, fonts and dependencies before redistribution; the studies are not an icon license.

### What to keep and what to change

| Existing foundation | Next change |
| --- | --- |
| [Speech routing](../crates/haste-core/src/session/mic.rs), [local intent](../crates/haste-core/src/brain.rs), [dispatch](../crates/haste-core/src/agent/run/dispatch.rs) | Keep the fast path and exclusions. Resolve an Activity target only for relevant commands. |
| [Desktop tasks](../crates/haste-core/src/session/tasks.rs) and [phone tasks](../crates/haste-core/src/session/remote_task.rs) | Feed Haste-owned tasks into Activity. Today a phone can initiate a new task, not control arbitrary existing work. Add explicitly authorized operations rather than exposing desktop session commands. |
| [Compi client](../crates/haste-core/src/integrations/compi.rs) | Keep negotiation and explicit chat IDs. The request reader skips unsolicited changes. Add a separate event reader for supported live subscriptions; never attach or resume a dormant chat just to discover it. |
| [Remote task summary](../crates/haste-core/src/remote.rs), [server](../crates/haste-core/src/remote/server.rs) and [store](../crates/haste-core/src/remote/server/store.rs) | Preserve the existing ID/state/selection summary, single authorization owner, TLS pairing and request reservation. Introduce a versioned, opt-in Activity subscription. Never send new frames to an old client. |
| [History](../crates/haste-core/src/storage.rs) and [usage events](../crates/haste-core/src/storage/events.rs) | Keep dictation, task history and text-free statistics separate. Store only operational state needed for continuity in a bounded local SQLite store. No import of transcripts or dependency on Mimir. |
| [Mercury tasks](../crates/haste-ui/src/pill/tasks.rs), [iPhone remote](../ios/Haste/Remote.swift), [computer panel](../ios/Haste/ComputerPanel.swift) and [Live Activity](../ios/Haste/LiveActivityController.swift) | Render the same permitted state in Rune and SwiftUI. Retain current controls and sample-data previews; the view never decides what is authorized. |

### Discover, connect, report

| Evidence | What Haste may say | What it cannot assume |
| --- | --- | --- |
| OS reports an app or process, or a multiplexer lists a pane | **Open** or **Running**, with host and last observation | Intent, model, progress, waiting, success or permission to type into it |
| A native API, event stream or explicitly enabled hook reports a session and turn | **Editing**, **Running tests**, **Waiting for an answer** or **Stopped**, as reported | Permission to drive that session or proof of the larger outcome |
| A tool reports a result, requests a decision or links an artifact | Attribute the report and show the available evidence | That a message grants authority or independently verifies itself |

Start with an inventory snapshot and subscribe where supported. Where only a list exists, refresh on demand and use bounded, low-frequency reads while visible. Back off on errors, stop when disabled and mark stale sources. Don’t scrape terminal contents, capture keystrokes, tail private conversation files or ingest process arguments and environments. Apply exclusions before collecting or sharing metadata.

| Integration | First useful connection | Limit |
| --- | --- | --- |
| Mac and Haste | Allowed running apps, existing controls and local task transitions | Don’t require a focused window to answer a machine-wide question |
| Compi | Enumerate open threads and terminal panes separately. Bind chat, environment, session and worktree. Consume changes for an already live chat where observation is safe. | A thread list isn’t a list of live jobs. An OMP process in a terminal isn’t necessarily a Compi chat. |
| OMP | Use the owning Compi channel when available. For independently started sessions, use a consented local extension to report lifecycle, model, workers and input requests. Use RPC or ACP for sessions actually controlled through them. | Launching a new RPC process does not attach to a running TUI. Without a return channel, show **Open in source**, not a reply box. |
| tmux, Tern, Rex, Herdr | Enumerate native sessions, tabs, panes or blocks through available local APIs or CLIs. Preserve detached identities. | Verify each installed version. Listing never implies input or permission support. |
| Git, code hosts and CI | Read permitted local metadata and use existing authorized clients such as `gh` for linked PRs, checks and receipts. | No GitHub requirement for local work. No credential extraction or automatic publishing. |
| OpenCode, Pi, Codex, Claude Code and others | Add native events, hooks, RPC or ACP after proving the same lifecycle on Compi and OMP. | Advertise only operations that the specific connection supports now. |

For tools that want to reach the user, offer the same narrow operations locally through CLI or MCP: report progress, attach evidence, ask a question, request a decision and subscribe to its answer. A tool such as Grok Bot can use a compatible, explicitly authorized bridge; never assume a cloud client can access a local socket. Authenticate the producer, bind it to its own work, rate-limit requests and treat all supplied text as data. No public shell or generic “approve anything” tool. Haste can consume authorized tools too, without replacing their setup.

### State, events and evidence

Keep four concepts distinct: **events** say what happened, **state** says what’s true now, **artifacts** hold evidence and **decisions** describe an outstanding choice. Use a small versioned envelope with source-specific data. Example local event, not the phone payload:

```json
{
  "v": 1,
  "id": "evt-83",
  "machine": "mac-7",
  "source": "compi",
  "subject": "chat-42",
  "type": "turn.progress",
  "time": "2026-12-24T16:10:00Z",
  "sequence": 83,
  "work": "work-18",
  "data": { "turn": "turn-9", "step": "testing", "artifacts": ["test-3"] }
}
```

- **Identity:** scope native IDs by machine, source instance and session lifetime. Scope process IDs by boot and start time. Link children, terminals, checkouts, commits, PRs and decisions by explicit IDs. Prefer the native owner’s report over process hints. Never merge by title, folder, model or timestamp alone. Conflicting reports stay attributed until reconciled.
- **Ordering:** deduplicate by source instance and event ID. Use source sequence numbers where available, not clocks across machines. On gaps, restart or expired cursors, reconcile against a fresh snapshot. A disappeared source means **Last seen** or **Unknown**, not success. A late update cannot revive a completed turn.
- **Storage:** commit current state, revision, pending decisions, requested alerts and minimal receipts together. Bound event size, backlog and retention. Compact superseded progress, not unanswered choices or replay protection. Never persist raw adapter payloads by default. Rebuild live inventory on restart. Respect history deletion and retention; no hidden transcript archive.
- **Sharing:** project an allowlisted snapshot per paired device and permission set, then send ordered changes and removals. On slow clients, replace obsolete progress with a fresh snapshot. Reset the cursor on grant changes. Clear private detail on backgrounding, disconnect or revocation. Offline, show only safe connection state and last contact, never stale controls.
- **Evolution:** tolerate new descriptive fields and skip unknown events. Reject unknown actions, capability versions and decision types. Validate sizes, types and ownership before use. An adapter’s metadata must never become executable instructions.
- **Artifacts:** keep an opaque reference, kind, producer, revision, time and safe summary. Resolve content on demand after a fresh permission check. A missing preview is unavailable, not a reason to send the entire log. Don’t sync local paths, signed URLs, arbitrary files or raw test output by default.

### Commands and decisions

Each operation names a request ID, paired actor, owner, exact target, expected version and typed arguments. Separate **start**, **continue**, **steer now**, **queue after this turn**, **pause**, **stop**, **answer** and **approve/decline**. A missing capability means the action is unavailable. Never substitute a new session, terminal paste, process kill or planner when an operation fails.

1. On the owner, recheck actor, grants, exclusions, live target, expected turn or revision and action policy. For a consequential decision also match the one-time ID, exact effect and expiry. Show what will change and where. Require an unlocked app and fresh device authentication for sensitive actions. Voice can prepare a choice, not silently authorize it.
2. Serialize competing replies on the owner. Atomically claim the pending decision and reserve the request before dispatch. Use native duplicate protection where available. A second device sees **Already answered**. A changed or expired request needs a fresh review. Recheck native state at execution; never override stricter tool or desktop rules.
3. Distinguish **Sent**, **Accepted by source**, **Running** and **Verified**. If a reply is lost, look up the original ID and reconcile with the source. Never blindly repeat a mutation, even after restart. If the result can’t be recovered, show **Outcome unknown**. Stopping requires confirmation from the source; cancellation can’t undo effects already applied.
4. A network drop ends a connection, not independently running work. Revocation invalidates subscriptions, pending remote authority and unsent requests immediately. Cancel owned outstanding phone requests under existing policy. Don’t kill unrelated work simply because a viewer disconnected or lost access.

### Pairing, remote access and alerts

Keep local pairing with the same code on both devices and credentials in platform keychains. Existing pairings gain nothing. Explain **View Activity**, **Direct work** and **Approve specific actions** separately at pairing or first use. Start with observation only when permitted. Keep existing Remote controls, App control, Dictation, Desktop intelligence and Profile independent. A status grant isn’t access to task text, files or approvals. Respect desktop-only actions, protected apps and lock state even on a trusted network. Never remotely unlock a machine.

| Route | Behavior |
| --- | --- |
| Same network | Prefer Bonjour and a direct authenticated connection. Discovery is not trust. |
| Existing private network | With away access enabled, try the paired machine’s private address or MagicDNS name. A desktop with authorized Tailscale access can suggest visible peers. Show unpaired suggestions separately. No scan, admin token or second Tailscale login. Don’t assume iOS can enumerate the tailnet. |
| Optional self-hosted relay | Later, both peers connect outbound. Keep authenticated encryption between paired endpoints, with no public desktop listener. Limit routing metadata and lifetime. Never weaken trust on a route change. |
| Unreachable | Show last contact. No live claim, fallback machine or delayed execution. Reconnect to the same owner and refresh before offering actions. |

A route can change from Wi-Fi to cellular without changing identity. A private route still requires a reachable host and network policy that allows it. A server forwarding traffic is not the machine doing the work. **Test direct connections first; no relay is required to build Activity.**

**Suspended iPhone alerts are a separate engineering problem.** A local socket can update an open app. It cannot promise an alert after iOS suspends it. For personal signed builds, prove a private APNs provider under the developer’s control, with matching app identity and signing permissions. Keep provider credentials out of distributed binaries. A self-hosted relay by itself cannot send push for someone else’s app. Don’t promise background alerts to installs without a valid push path.

Send only a generic alert and opaque reference. On tap, authenticate and fetch current state; the notification never performs the action. Deduplicate by work, condition and revision. Handle delayed, collapsed, disabled or missed notifications by reconciling on open. No audio session kept alive for polling. When push is unavailable, say so and keep the decision available in Activity.

## Build order

**December 24: push the whole Mac → iPhone path in development.** Keep the 0.2.2 release candidate separate from 0.3 work. Physical testing holds publication, not development. These are targets, not completed features.

| Order | Deliverable | Proof before calling it done |
| --- | --- | --- |
| 1 | Preserve the 0.2.2 voice build and finish [device checks](haste-remote-ios.md#testing) | Real dictation inserts once, Command switches mid-sentence, cancellation and changed fields do nothing. Publish only after signed Mac and physical Duo work together. |
| 2 | Per-user Activity owner, local snapshot and subscriptions; feed Haste tasks, Mac apps and terminal inventory | A job started elsewhere appears without opening a Haste task. An idle pane stays in Machines. Excluded apps never appear. |
| 3 | Compi and OMP observation, stable links to checkouts, models, workers and results | One real session appears once. Distinguish two checkouts, a pending question, a worker finishing and a lost source. |
| 4 | Desktop Activity window, Machines and compact Mercury; paired read-only Activity on iPhone and Duo | Same IDs, order, icons and freshness on both. Old clients still work. Fold during a request and reconnect without duplication. |
| 5 | Addressed voice follow-up, one answerable decision and a revision-bound check result | The original session gets one reply. Race Mac and phone, change the revision, revoke access and lose a reply. No second action. |
| 6 | Completion conditions, desktop and foreground phone alerts, StandBy and widget studies, private-network route | A requested check produces one useful alert. Switch routes and reconcile. Demonstrate stale and offline states, not just the happy path. |

**December 25–27:** repeat with real work on Mac, standard iPhone and both Duo layouts. Exercise sleep, lock, app restart, two similar sessions, disabled notifications and permission loss. Refine Machines and the decision view against actual content. Measure idle CPU, memory, battery, update delay and time to first recorded word against the voice build. Pull work forward as soon as its proof is available.

**December 28–29 onward:** test Windows pairing, controls, terminals and reconnection on **torchedleek**. Bring up a headless owner on **jserv** for services, terminals and agents. Verify multiple paired machines, same-named sessions and relay versus execution identity. Neither machine blocks Mac and iPhone work. Add other harnesses one verified capability at a time.

**Release boundaries:** 0.2.2 is the voice change. 0.3.0 is Activity and Machines, first proven on Mac and iPhone with actual external work, follow-ups, decisions and evidence. Expand direct private access and platform support as tested. 0.4.0 targets quick recording, glances and proven suspended delivery. A self-hosted relay is independent, not a subscription or a prerequisite.

**The demo:** leave an editor focused. Start OMP in Compi, not Haste. Pick up the phone without changing any mode. See the same change and its Mac, ask for one more test, put the phone down and receive the result through the supported alert path. Answer on either device. Return to the original session with the editor untouched, one reply and evidence tied to the correct revision. Repeat with the connection cut after Send. If that requires searching a chat, moving the project or guessing whether the action ran twice, it isn’t ready.

## Research and design references

| Reference | What changes in Haste |
| --- | --- |
| [Flighty design interview](https://developer.apple.com/news/?id=970ncww4) and [Linear’s design refresh](https://linear.app/now/behind-the-latest-design-refresh) | Keep one recognizable object as the important fact changes. Use spacing, alignment and restrained color across the list. Give motion to meaningful changes, not every row. |
| [OpenCode worker icons](https://github.com/anomalyco/opencode/pull/68460), [Bento session identity](https://github.com/danielpang/bento/pull/365), [Agents View](https://github.com/H0nGzA1/agents-view) | Distinguish harness, model and worker. Expose the tree when asked, not on every glance. |
| [Skydive](https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows), [Grok Bot MCP](https://docs.x.ai/grok-bot/mcp), [OpenCode Mobile](https://opencode.ai/docs/mobile/), [T3 remote access](https://t3.codes/docs/remote-access) and [Codex remote connections](https://developers.openai.com/codex/remote-connections) | Voice and remote sessions already exist. The useful distinction is following work across existing tools and returning a decision without requiring their workspace on the phone. |
| [Warp work items](https://docs.warp.dev/factories/how-factories-work), [Factory Missions](https://docs.factory.ai/features/missions/planning) and [Prime Intellect’s Rust rewrite](https://www.primeintellect.ai/blog/prime-agent-rust) | Keep the outcome across runs. Separate implementation, review and verification. Don’t build a factory scheduler. |
| [Delta review and sync](https://delta.dev/docs/agents/review-and-sync), [DeltaDB](https://delta.dev/docs/concepts/delta-and-git), [Codex worktrees](https://developers.openai.com/codex/app/worktrees/) and [GitHub protected branches](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches) | Track local changes before a PR exists. Tie evidence to the right contents and defer to source protection rules. |
| [Warp artifacts](https://docs.warp.dev/factories/artifacts), [Factory streaming output](https://docs.factory.ai/droid-exec/overview), [Delta plugin records](https://delta.dev/docs/cli/build-a-plugin) and [OpenCode events](https://opencode.ai/docs/server/) | Separate events, final results and retrievable evidence. Support replay where available and snapshots when events can be missed. |
| [OMP RPC](https://github.com/can1357/oh-my-pi/blob/main/docs/rpc.md), [Pi RPC](https://pi.dev/docs/latest/rpc-commands), [Codex app server](https://developers.openai.com/codex/app-server/) and [ACP prompt lifecycle](https://agentclientprotocol.com/protocol/v2/prompt-lifecycle) | Distinguish admission from completion, steering from queuing and session identity from the active turn. Negotiate support rather than assuming parity. |
| [Code Mode](https://blog.cloudflare.com/code-mode-mcp/) and [OpenCode tools](https://opencode.ai/docs/tools/) | Discover only relevant capabilities. Keep the user interaction small and the operations underneath explicit. No arbitrary code execution feature in the remote. |
| [tmux](https://man.openbsd.org/tmux), [Tern sessions](https://docs.stencil.so/tern/guide/tabs-panes-sessions.html), [Rex CLI](https://www.superlogical.com/rex/docs/automate/cli) and [Herdr automation](https://herdr.dev/docs/agent-automation) | Ask the terminal host about sessions and panes rather than equating a project, process or window with a job. |
| [Tailscale visibility](https://tailscale.com/docs/concepts/device-visibility), [connection types](https://tailscale.com/docs/reference/connection-types), [Syncthing trust](https://docs.syncthing.net/users/security.html) and [OpenTunnel](https://github.com/anomalyco/opentunnel) | Separate discovery, device identity and network route. A reachable address is not authorization. |
| [Apple Live Activities](https://developer.apple.com/design/human-interface-guidelines/live-activities), [widget timing](https://developer.apple.com/documentation/widgetkit/keeping-a-widget-up-to-date) and [APNs provider requirements](https://developer.apple.com/documentation/usernotifications/setting-up-a-remote-notification-server) | Keep private content off shared displays. Test delivery independently of the open-app connection. |
