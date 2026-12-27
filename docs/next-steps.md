# Haste next steps

**Published: 0.2.1. Candidate: 0.3.0 — Activity and Machines.** This includes the dictation and command changes originally planned for 0.2.2. Pair one iPhone with one Mac. Desktop SSH connections to Windows and Ubuntu do not pair those computers with the phone.

[Control behavior](control-layer-plan.md) · [Release runbook](release-runbook.md) · [Product spec](../spec.md)

## iPhone remote

### 0.2.2 — Dictation and commands

- Speak to type in a verified Mac field. Use the desktop Command shortcut or slide right on the iPhone pill, even mid-sentence. Live words disappear and the hare turns purple and silver.
- [ ] Check real voice input, field changes, cancellation and reconnects on standard iPhone and both Duo displays. [Device checks](haste-remote-ios.md#testing).
- [ ] Review the preview, then verify the signed builds together over Wi-Fi before publishing.

### In 0.2.1

- The Mercury pill opens into task cards, answers and Mac volume controls. Drag to set volume, tap − or + for 10-point changes, or mute without leaving the drawer.
- Start recording in Haste. Stop or cancel from the Dynamic Island or Lock Screen. The Island shows levels and progress, not words or replies. Duo uses a steady running symbol to avoid movement on refresh.
- Profile is optional. The Mac shares activity totals and vocabulary only when you allow it and open Profile on the phone.
- [Haste Preview](haste-remote-ios.md#testing) runs without a desktop server. Use the [paired device checks](haste-remote-ios.md#testing) for actual commands, dictation and folding during a request.

### 0.3.0 — Activity and Machines

[Product direction, five design studies and engineering plan](activity.md) · [Build order and device checks](activity.md#build-order)

**Mac and iPhone first.** Start work in Compi without involving Haste. Walk away, see it on iPhone, answer a question and ask for another check by voice. The original session should receive one reply per send, even if the connection drops.

- Mac development builds: `haste --json machine` lists permitted apps, processes, windows, terminals, agent processes and live Haste tasks. Add `--watch` for changes. An open terminal or agent isn't evidence of work.
- `haste activity` shows local command outcomes. Add `--json` for request, execution, app dispatch and completion times. This isn't the Activity screen or a phone permission.
- `haste --json work --watch` shows the Mac Activity feed including open Compi sessions and connected OMP terminals. [Try Activity with a paired iPhone](haste-remote-ios.md#test-activity-and-machines-030). **View Activity** shares status and reported results. **Direct work** adds replies and Stop for opted-in OMP turns, not approvals.
- [ ] Connect Compi and OMP. Identify the actual session, machine, checkout and workers. Never guess progress from a process name.
- [ ] Build desktop Activity and Machines alongside Mercury. Show **Needs you**, **Working** and **Recently finished** on iPhone and both Duo displays. Keep the selected work and draft when folding.
- [ ] Share only permitted Activity details. Allow follow-ups and specific decisions separately. Existing pairings gain no new permissions. Test competing answers, expired requests, access changes and offline recovery.
- [ ] Return results, previews and checks for the right revision. Invalidate stale decisions when it changes. Notify for decisions, completion and requested milestones while connected.
- [ ] Test [Tailscale fallback](haste-remote-ios.md#away-from-wi-fi) from Wi-Fi to cellular and back, lost replies, sleep and lock. Never unlock a desktop remotely or repeat a mutation.
- [ ] Test [personal Mac push alerts](haste-remote-ios.md#private-alerts-for-personal-development-builds) on a locked Duo. Confirm questions, failures, completion and requested worker updates reach the phone without private details. Check that old alerts can’t answer newer questions.

**After the Mac and iPhone path works:** test Windows pairing and controls, headless Linux services and terminals, and multiple trusted machines. Keep any future relay optional and self-hosted. A relay carries encrypted traffic, not execution authority.

### 0.4.0 — Shortcuts, glances and alerts

- [ ] Start the same on-device recording from a Lock Screen widget, Control Center or the Action button. Reuse the Island and Stop and Cancel controls from 0.2.1.
- [ ] Test a [StandBy](https://support.apple.com/guide/iphone/iph878d77632/ios) widget on Duo in book and tent positions. Try starting a recording after unlocking and expanding the Live Activity for a larger matrix. Check first-word capture, Night Mode and battery use. Never show an old connection as live.
- [ ] Prove a private APNs delivery path for decisions, requested milestones and completion while Haste is suspended. Keep routine progress quiet. Open the matching item on tap, refresh it and require authentication for decisions. Keep private content off the Lock Screen.
- [ ] Verify on a physical Duo over cellular with the app closed, notifications disabled and a revoked pairing. Opening an old notification must never repeat an action.

## 1. Check Compi chat dictation

The original Compi chat field did not expose the selection Haste needs. Check with both apps rebuilt; updating Haste alone cannot add that information to an older Compi build.

- [ ] In a test chat, focus the composer, hold the configured **Talk** shortcut, say “Dictation test” and release. Repeat with “Review the changes” and “What time is it?” Each should insert text without running a command, asking an agent or submitting the message. Compare with Grok and a plain text field on the same Mac.
- [ ] Dictate enough words to make the composer grow. Haste should recognize the same field after it resizes and verify the new text and caret. For failures, check [speech routing](../crates/haste-core/src/session/mic.rs), [target capture](../crates/haste-core/src/dictation.rs) and [macOS Accessibility](../crates/haste-core/src/platform/native/macos.rs). Record failure reasons, not message contents.
- [ ] Verify an empty draft, insertion at the caret, replacing a selection and text next to emoji. The dictated words should appear exactly once. Preserve surrounding text, leave the message unsent and keep the clipboard unchanged.
- [ ] Switch fields before releasing the shortcut. Neither field should be edited. Keep the dictation available for explicit recovery. Repeat while an agent task needs approval: speech must not approve the task or start a command.

## 2. Replay the Mac commands

Use the candidate desktop app, not a previously downloaded copy. Keep a different editor in front for named-window and player commands. Hold **Option+Command** while editing. Also try starting with Left Option and adding Command mid-sentence. Check foreground focus throughout, not just after completion. Compare **History** with the actual desktop result. Each command below should use zero remote model calls.

| Setup and request | What to verify |
| --- | --- |
| One visible Compi window: “Move copy split left”, then “Move compy split left” | Both identify Compi and place it on the left half. No clipboard action. “Restore Compi” returns to the original frame. |
| Two displays: “Put this window in the top right corner on display two” | The intended window occupies the correct quarter without covering the menu bar or Dock. A disconnected display must not redirect the command. |
| Spotify closed, running behind another app, then minimized: “Open Spotify” | Show the player in front each time. Check “Minimize Spotify” and “Split Spotify left” from both desktop and iPhone. |
| Spotify playing: “Pause Spotify”, then “Resume Spotify” | Playback actually changes. Repeat with Automation denied and with the player excluded. No global media key or substitute player. |
| Settings closed, open and minimized: “Open Haste Settings”, “Open Haste's history”, “Show Haste microphone settings” | Show the requested page without taking focus or looking in Applications. If the page cannot be shown, report that instead of claiming success. |

- [ ] Check ambiguous app names, more than one candidate window, missing Accessibility permission and multiple active players. Require a clear reason when Haste cannot safely choose.
- [ ] Save the app version, OS, command, expected result, observed result and non-sensitive attempt details for each failure. Do not attach raw history or audio.

## 3. Verify Windows on Windows

- [ ] Build and run the [Windows release checks](release-runbook.md) on x64. The Mac cross-check covered Rust code, not a complete native build or desktop behavior.
- [ ] Repeat the command checks with Windows media sessions, a minimized window and two displays with different scale factors. Check focus during restore and when a target disappears.
- [ ] Test Haste Tabs and authorized browser debugging separately. A partial reply must not cause a second batch of tabs.

## 4. Prove installed upgrades before promising them

- [x] Add Developer ID signing, required entitlements, notarization and stapling to the Mac publishing process.
- [ ] Verify the published Mac download with quarantine intact.
- [ ] Follow the [installed upgrade test](release-runbook.md#5-test-an-installed-upgrade) on both platforms, including failed trust checks, a damaged archive, a read-only installation and a failed restart. Verify the previous version remains usable or can be recovered.
- [ ] Confirm a successful restart leaves one Haste instance, working shortcuts, saved settings, history and the existing speech model. Record the old and new versions. Archive validation alone does not prove replacement or restart.
