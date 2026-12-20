# Haste next steps

**First priority: check Mac dictation with both apps rebuilt.** The original Compi chat field did not expose the selection Haste needs. Updating Haste alone cannot add that information to an older Compi build.

[Control behavior](control-layer-plan.md) · [Release runbook](release-runbook.md) · [Product spec](../spec.md)

## 1. Check Compi chat dictation

- [ ] In a test chat, focus the composer, hold the configured **Dictation** shortcut, say “Review the changes” and release. Record whether Haste starts listening, produces a transcript, identifies an editable field and inserts text. Compare with a plain text field on the same Mac. Do not submit the message.
- [ ] Dictate enough words to make the composer grow. Haste should recognize the same field after it resizes and verify the new text and caret. For failures, check [speech routing](../crates/haste-core/src/session/mic.rs), [target capture](../crates/haste-core/src/dictation.rs) and [macOS Accessibility](../crates/haste-core/src/platform/native/macos.rs). Record failure reasons, not message contents.
- [ ] Verify an empty draft, insertion at the caret, replacing a selection and text next to emoji. The dictated words should appear exactly once. Preserve surrounding text, leave the message unsent and keep the clipboard unchanged.
- [ ] Switch fields before releasing the shortcut. Neither field should be edited. Keep the dictation available for explicit recovery. Repeat while an agent task needs approval: speech must not approve the task or start a command.

## 2. Replay the Mac commands

Use the candidate desktop app, not a previously downloaded copy. Keep a different editor in front for named-window and player commands. Check foreground focus throughout, not just after completion. Compare **History** with the actual desktop result. Each command below should use zero remote model calls.

| Setup and request | What to verify |
| --- | --- |
| One visible Compi window: “Move copy split left”, then “Move compy split left” | Both identify Compi and place it on the left half. No clipboard action. “Restore Compi” returns to the original frame. |
| Two displays: “Put this window in the top right corner on display two” | The intended window occupies the correct quarter without covering the menu bar or Dock. A disconnected display must not redirect the command. |
| Spotify closed, then running: “Open Spotify” | Closed: explain why Haste won't start it. Running: report it without reopening or activating it. |
| Spotify playing: “Pause Spotify”, then “Resume Spotify” | Playback actually changes. Repeat with Automation denied and with the player excluded. No global media key or substitute player. |
| Settings closed, open and minimized: “Open Haste Settings”, “Open Haste's history”, “Show Haste microphone settings” | Show the requested page without taking focus or looking in Applications. If the page cannot be shown, report that instead of claiming success. |

- [ ] Check ambiguous app names, more than one candidate window, missing Accessibility permission and multiple active players. Require a clear reason when Haste cannot safely choose.
- [ ] Save the app version, OS, command, expected result, observed result and non-sensitive attempt details for each failure. Do not attach raw history or audio.

## 3. Verify Windows on Windows

- [ ] Build and run the [Windows release checks](release-runbook.md) on x64. The Mac cross-check covered Rust code, not a complete native build or desktop behavior.
- [ ] Repeat the command checks with Windows media sessions, a minimized window and two displays with different scale factors. Check focus during restore and when a target disappears.
- [ ] Test Haste Tabs and authorized browser debugging separately. A partial reply must not cause a second batch of tabs.

## 4. Prove installed upgrades before promising them

- [ ] Add Developer ID signing, required entitlements, notarization and stapling to the Mac publishing process. Verify the final downloaded app with quarantine intact.
- [ ] Follow the [installed upgrade test](release-runbook.md#5-test-an-installed-upgrade) on both platforms, including failed trust checks, a damaged archive, a read-only installation and a failed restart. Verify the previous version remains usable or can be recovered.
- [ ] Confirm a successful restart leaves one Haste instance, working shortcuts, saved settings, history and the existing speech model. Record the old and new versions. Archive validation alone does not prove replacement or restart.
