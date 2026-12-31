# Haste next steps

**[Public download: 0.2.1](https://github.com/cloudboy-jh/haste/releases/latest) · Development: 0.5.0 Agent Remote, iPhone build 25.** The 0.3.0 tag is not the public download. Use matching builds from this checkout for the checks below.

[Control behavior](control-layer-plan.md) · [Release runbook](release-runbook.md) · [Product spec](../spec.md)

## iPhone remote

### Ready to try in development

- **Dictation and commands:** hold Left Option to type or Option+Command to ask. On Windows use Left Alt or Left Alt+Win. Dictation checks the destination again before writing. On iPhone, choose **Dictate on Mac** for literal text.
- **Agent Remote:** open a result in **Recently finished** on desktop or iPhone. Read the answer first, check the reported changes, then type or speak a follow-up. **Agent answers** is separate from **Direct work** and **File names**. Use an updated OMP extension or a Compi daemon that supports answers. [Computer and session rules](layer-2.md)
- **Activity and Machines:** pair a Mac and a Windows PC separately. Look for decisions in **Needs you**, progress in **Working** and idle sessions in **Machines**. Private alerts take you to the matching task after unlock.
- **Background sharing:** quit the desktop app without losing Activity or authorized agent replies. On Mac, reopen the app for desktop controls. [How to stop sharing](haste-remote-ios.md#keep-sharing-after-quitting)

### Next: verify the Mac and iPhone together

- [ ] Use [matching development builds](haste-remote-ios.md#testing). Try real voice input on standard iPhone and Duo closed and open. Confirm cancellation, changed fields and a lost connection never send speech to another destination.
- [ ] [Connect OMP](haste-remote-ios.md#test-activity-and-machines). Enable **Agent answers** and **Direct work**. Ask “Use haste_choice to ask me coffee or tea.” Lock the Duo, open the private alert and choose Coffee. Speak “Recommend three varieties of my choice.” Read the three names, then ask “Which should I try first?” Fold while reviewing and again after Send. Expect each reply once in the original terminal.
- [ ] Compare the answer with the same turn in Compi. Try an older daemon, then turn off **Agent answers** during a read. Keep status and permitted replies available without showing a previous answer.
- [ ] With sharing on outside the hot-reload runner, quit Haste during a live session. Check Activity and reply from iPhone. Confirm Mac edits are unavailable. Reopen Haste and check one connection, working shortcuts and no repeated action.
- [ ] Pair the same phone with Windows. Change the Home computer mid-draft, race a desktop answer, revoke access and disconnect Wi-Fi after Send. A stale decision must never reach a later turn.
- [ ] Test [private alerts](haste-remote-ios.md#private-alerts-for-personal-development-builds) for questions, failures, completion and requested worker updates. Confirm no private details on the Lock Screen. Try a stale alert, notifications off and a revoked pairing.
- [ ] Test [Tailscale fallback](haste-remote-ios.md#away-from-wi-fi) from Wi-Fi to cellular and back, sleep and lock. Never unlock a desktop remotely or repeat a request.
- [ ] Verify the signed builds together on physical hardware over Wi-Fi before publishing. [Release checks](release-runbook.md)

### Later: shortcuts, glances and alerts

- [ ] Start the same on-device recording from a Lock Screen widget, Control Center or the Action button. Reuse the Island and Stop and Cancel controls from 0.2.1.
- [ ] Test a [StandBy](https://support.apple.com/guide/iphone/iph878d77632/ios) widget on Duo in book and tent positions. Try starting a recording after unlocking and expanding the Live Activity for a larger matrix. Check first-word capture, Night Mode and battery use. Never show an old connection as live.
- [ ] Extend private alerts beyond personal development builds. Keep routine progress quiet and require authentication for decisions.

## 1. Check Compi chat dictation

The original Compi chat field did not expose the selection Haste needs. Check with both apps rebuilt; updating Haste alone cannot add that information to an older Compi build.

- [ ] In a test chat, focus the composer, hold the configured **Talk** shortcut, say “Dictation test” and release. Repeat with “Review the changes” and “What time is it?” Each should insert text without running a command, asking an agent or submitting the message. Compare with Grok and a plain text field on the same Mac.
- [ ] Dictate enough words to make the composer grow. Haste should recognize the same field after it resizes and verify the new text and caret. For failures, check [speech routing](../crates/haste-core/src/session/mic.rs), [target capture](../crates/haste-core/src/dictation.rs) and [macOS Accessibility](../crates/haste-core/src/platform/native/macos.rs). Record failure reasons, not message contents.
- [ ] Verify an empty draft, insertion at the caret, replacing a selection and text next to emoji. The dictated words should appear exactly once. Preserve surrounding text, leave the message unsent and keep the clipboard unchanged.
- [ ] Switch fields before releasing the shortcut. Neither field should be edited. Keep the dictation available for explicit recovery. Repeat while an agent task needs approval: speech must not approve the task or start a command.

## 2. Replay the Mac commands

Use the development app, not a previously downloaded copy. Keep a different editor in front for named-window and player commands. Hold **Option+Command** while editing. Also try starting with Left Option and adding Command mid-sentence. Check foreground focus throughout, not just after completion. Compare **History** with the actual desktop result. Each command below should use zero remote model calls.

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
