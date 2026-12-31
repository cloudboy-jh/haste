# Send work to the right project without picking an agent

Proposed implementation brief. First prove this request with an existing session: “Review Haste's iPhone navigation for layout bugs. Read-only. Give me three findings.” The result should come from the relevant checkout, not a browser tab or a desktop window inventory. Return fewer findings if fewer can be verified.

## Resolve the destination

1. Keep dictation, native controls and general questions on their own paths. For a task follow-up, retain the original computer, project, checkout and session. Never pick a new owner because a different window became active.
2. For new work, respect a named target. Otherwise prefer the requesting desktop when it has a single permitted match. On iPhone, use the selected work or a unique, reachable, trusted project match. Check actual connectivity and available actions. Wi-Fi, cellular, device name, OS, uptime and recent use provide context, not proof of identity or permission.
3. If two checkouts match, ask one question showing the project, machine and distinguishing branch or folder. If the owner is asleep, offline or no longer authorized, keep the draft unsent and explain why. No automatic transfer, delayed execution or model picker.
4. Prefer the channel already controlling the work. A Compi-hosted OMP session is one destination, not two. Use the existing OMP extension for opted-in standalone sessions. Starting a fresh process isn't reconnecting. If a source is read-only, say so and offer to open it rather than showing a broken reply box.

## Deliver and verify

- Start from [Activity's ownership rules](activity.md#how-work-finds-its-destination). The current desktop daemon, Machines and phone server are Mac-only. On Windows, first prove local dispatch against a supported agent connection. Treat a Windows phone host as separate work requiring explicit pairing and controls, not a property of SSH reachability.
- Pass the user's constraints with the task. A read-only review needs an enforceable read-only path. If the source cannot honor that, stop before dispatch. Do not broaden access to windows, browser tabs, credentials or unrelated repositories.
- Show **Sent** only after the owner acknowledges. Correlate retries and reconnects with the original request. When delivery is uncertain, look it up rather than sending twice. Keep one Activity item through progress, questions, checks and completion. Preserve the original agent's tools, login and model choices.
- For the navigation review, require the affected file and line, trigger, impact and proposed fix for each finding. Distinguish source inspection from a reproduced device bug. “Check the second one on Duo” must reach the same work.

## Demonstrate before merging

Run `node --test tools/haste-omp.test.mjs` on Mac and `cargo test -p haste-core --lib -- integrations::compi:: daemon::omp:: session::tasks::` where supported. Demonstrate a renamed session, two same-name checkouts, a sleeping host, a dropped acknowledgement, an unavailable agent and an external task Haste didn't start. Record destination, receipt count and whether the checkout stayed unchanged. A process list or replay alone isn't evidence of delivery.
