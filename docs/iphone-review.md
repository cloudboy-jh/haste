# Review the outcome from iPhone and continue on desktop

Proposed design and implementation brief. Make Review a destination inside the existing task, reachable from Home, Activity, a notification or Live Activity. Don't add another queue or require a new chat. Coordinate desktop decision behavior with [the pill proposal](https://github.com/cloudboy-jh/haste/pull/3).

## Design the decision first

Show the outcome, source computer, evidence, anything still unverified and the action the user can take. Prototype these examples on standard iPhone and Duo closed and open before changing product UI:

| Work | What to inspect | Meaningful next action |
| --- | --- | --- |
| Fix iPhone navigation | Before and after at the same size, changed files, relevant tests and any untested layouts | Dictate “Keep the animation, revert the layout.” Show what changed since the last review. |
| Review code | Ranked findings, file and line, exact revision and checks. Distinguish reported edit totals from a net diff. | Inspect a permitted excerpt or open the original PR. Request changes without merging. |
| Research | Findings with sources and gaps | Ask for another source or finish. No approval required to read a result. |
| Sign in or install | Verified account and requested access, or publisher, package, destination picker and computer | Confirm only the named step. Use the provider's own sign-in and OS prompts. No password in a task. |
| Control an app | Target and verified result, or the reason it couldn't be verified | Offer Undo only if the original state is known and safe to restore. |

## Respect what is shared

Today [File names](haste-remote-ios.md) does not grant access to contents, screenshots or diffs. Keep existing pairings unchanged. Start with permitted summaries and links. Propose separate, revocable access to a specific preview before sharing new content. Load it only on demand after checking the owner and revision. If it is unavailable, explain that instead of showing an empty preview. Keep raw logs, account details and filenames off the Lock Screen.

A plan, a tool permission and publishing a change are separate decisions. Keep **Accept** and **Decline** for a live plan. Use precise actions for other decisions. Don't imply phone approval for Mac-only requests. State where to finish them. A newer revision invalidates an earlier decision. If another device answered first, show **Already answered**. Never infer success from a tap.

## Walk through the same task

Start in Compi, leave the desk, open the relevant review directly from a private alert, dictate a correction and return to the original session. Ordinary progress stays quiet. Preserve the selection, draft and reading position across folds. Losing connectivity must not submit, approve or restart work.

Run the [device checks](haste-remote-ios.md) on Mac with Xcode, including the Activity, plan alert and work feed tests. Test simultaneous answers, an old notification, revocation, a locked Mac, Wi-Fi to cellular with a configured private route and no route at all. Verify suspended delivery on hardware. Record which checks need a real phone; simulator screenshots cannot prove push delivery.
