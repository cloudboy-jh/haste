# Haste next steps

**First priority: check Mac dictation with both apps rebuilt.** The original Compi chat field did not expose the selection Haste needs. Updating Haste alone cannot add that information to an older Compi build.

[Control behavior](control-layer-plan.md) · [Release runbook](release-runbook.md) · [Product spec](../spec.md)

## iPhone remote

[Haste for iPhone](haste-remote-ios.md) controls one Mac. Haste Tabs is only needed for the Brave command.

- [x] Build Home and the voice/text composer in SwiftUI with the iOS 27.1 SDK or later. Check standard iPhone, Duo closed and Duo open in Simulator from the first build.
- [ ] Pair with one Mac running Haste Dev. In Simulator, choose **Haste Dev (Simulator)**. Check **iPhone** in the Mac sidebar, reconnect and revoke access.
- [ ] Enable iPhone Dictation and check a selection, changed field and locked Mac. In an editable field, speaking “Open Spotify” should insert text; saying “Haste, open Spotify” or typing “Open Spotify” should request a command. Typing “Dictate open Spotify” should insert text.
- [ ] Send “Open one new tab in Brave” from Simulator. Verify one inactive tab, unchanged focus and the matching result. Fold mid-request and reconnect without a second tab.
- [ ] Check Remote controls on and off, app exclusions, display changes and active task status. Verify playback and window layout against the actual Mac without changing focus.
- [ ] On a signed-in Mac, compare “What is a mutex?” and “Explain that further” on both microphones. Check that phone questions do not include desktop conversations. Approve and decline separate phone tasks on the Mac.
- [ ] Check blocked requests and lost connections. Verify local speech, permission denial and Wi-Fi pairing on a physical iPhone.

## 1. Check Compi chat dictation

- [ ] In a test chat, focus the composer, hold the configured **Talk** shortcut, say “Dictation test” and release. Repeat with “Review the changes” and “What time is it?” Each should insert text without running a command, asking an agent or submitting the message. Compare with Grok and a plain text field on the same Mac.
- [ ] Dictate enough words to make the composer grow. Haste should recognize the same field after it resizes and verify the new text and caret. For failures, check [speech routing](../crates/haste-core/src/session/mic.rs), [target capture](../crates/haste-core/src/dictation.rs) and [macOS Accessibility](../crates/haste-core/src/platform/native/macos.rs). Record failure reasons, not message contents.
- [ ] Verify an empty draft, insertion at the caret, replacing a selection and text next to emoji. The dictated words should appear exactly once. Preserve surrounding text, leave the message unsent and keep the clipboard unchanged.
- [ ] Switch fields before releasing the shortcut. Neither field should be edited. Keep the dictation available for explicit recovery. Repeat while an agent task needs approval: speech must not approve the task or start a command.

## 2. Replay the Mac commands

Use the candidate desktop app, not a previously downloaded copy. Keep a different editor in front for named-window and player commands. Start each spoken command below with “Haste” when editing. Check foreground focus throughout, not just after completion. Compare **History** with the actual desktop result. Each command below should use zero remote model calls.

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

- [ ] Add Developer ID signing, required entitlements, notarization and stapling to the Mac publishing process. Verify the final downloaded app with quarantine intact.
- [ ] Follow the [installed upgrade test](release-runbook.md#5-test-an-installed-upgrade) on both platforms, including failed trust checks, a damaged archive, a read-only installation and a failed restart. Verify the previous version remains usable or can be recovered.
- [ ] Confirm a successful restart leaves one Haste instance, working shortcuts, saved settings, history and the existing speech model. Record the old and new versions. Archive validation alone does not prove replacement or restart.
