# Haste in StandBy: a desk microphone for iPhone Duo

**Design proposal · iOS 27.1 and later.** Leave Duo beside the keyboard. Tap the hare, speak a command and see whether the Mac acted, without picking up the phone. StandBy needs a microphone and a short status, not a chat window.

Use one small widget when idle and one Live Activity for the recording and its result. The widget is not a permanent Live Activity. Keep drafts, replies and computer details in [Haste for iPhone](haste-remote-ios.md). Approvals stay on the Mac.

This proposal covers the microphone. The separate [Activity glance](activity.md#glances-and-interruptions) would show safe counts and point to work that needs attention when not recording. Recording takes priority. Even with future phone approvals enabled, decisions belong in the authenticated app, never on StandBy.

## Start with Duo in book position

| Position | What the user sees |
| --- | --- |
| Duo, book | Inner display in landscape. Modular is the only face. Place Haste beside the clock. |
| Duo, tent | Outer display in landscape. Use the same widget on a face that supports it. Keep the controls readable from farther away. |
| Standard iPhone | Stationary on its side and charging. Use the existing StandBy widget view on 27.1 and 27.2. Customizable faces arrive on these models in 27.3. |

Start from the Lock Screen. Duo can enter StandBy unplugged in either position unless **Only While Charging** is on. People choose which positions activate it. Apple controls the face, widget placement, rotation and display sleep. The sketches show one arrangement, not a layout Haste can reserve.

[Apple: Pose iPhone Duo](https://support.apple.com/guide/iphone/pose-iphone-duo-iphv3p93k1bm/ios) · [Use StandBy on iPhone](https://support.apple.com/guide/iphone/use-standby-iph878d77632/27/ios/27)

## Idle: one quiet target

```text
╭─────────────────┬─────────────────╮
│                 │                 │
│      10:42      │    ╭───────╮    │
│     Tuesday     │    │ hare  │    │
│                 │    ╰───────╯    │
│                 │   Tap to talk   │
╰─────────────────┴─────────────────╯
   Apple clock        Haste widget
```

Center the existing Mercury hare in a short pill. Give the entire small widget one action. No idle animation, microphone levels, green connection dot or last request. Use a removable background so the mark sits naturally on the face. Keep the silhouette legible without the iridescent rim.

[Apple: Adding StandBy support to a widget](https://developer.apple.com/documentation/widgetkit/adding-standby-and-carplay-support-to-your-widget)

## Recording: make listening unmistakable

StandBy first shows the minimal Live Activity. Use the hare with a microphone badge. Tapping that indicator expands the Lock Screen presentation to fill the display. Don't assume recording automatically opens the full-screen view.

```text
╭──────────────────────────────────────╮
│  hare     Listening           00:08  │
│                                      │
│             ····●·······             │
│             ···●●···●···             │
│             ·●●●●●·●●●··             │
│             ●●●●●●●●●●●●             │
│             ·●●●●●·●●●··             │
│             ···●●···●···             │
│             ····●·······             │
│                                      │
│    ( × Cancel )       ( ■ Stop )     │
╰──────────────────────────────────────╯
```

In the app, the hare glides left as Mercury opens to reveal the 27 × 7 Metal matrix. In StandBy, enlarge the existing 12 × 7 stepped matrix instead. It samples real microphone peaks between ActivityKit updates. Silence leaves a flat center row. Never loop a pretend waveform. The label and elapsed time should carry the meaning even when meter updates slow down.

Keep the buttons still and separated. Use a filled Stop button and a quieter Cancel button with distinct symbols and text. Night Mode dims and tints the display red. Use brightness and shape, not lavender, green or orange alone. Avoid decorative motion when dimmed or Reduce Motion is on.

[Apple: Live Activities design and Night Mode](https://developer.apple.com/design/human-interface-guidelines/live-activities) · [Custom StandBy layouts](https://developer.apple.com/documentation/activitykit/creating-custom-views-for-live-activities)

## Starting is different from finishing

**Start.** The design target is an explicit, authenticated tap on the hare. A pose change, wake, unlock or reconnect must never start recording. Haste currently starts capture in the foreground. A direct StandBy start is unproven: Apple's `AudioRecordingIntent` requires a Live Activity to start with recording and stay active throughout. Starting a Live Activity alone doesn't grant microphone access. Prove the widget can start a real session before labeling it **Tap to talk**. If opening Haste is required, label the action **Open Haste** and start from the pill.

**Unlock.** Apple says widget and Live Activity buttons are inactive while locked until the person authenticates and unlocks. Design for side-button Touch ID or a passcode on Duo, not hands-free unlock. Require local device authentication for actions that can send a request. Handle pairing, microphone, local speech and network permissions in Haste before desk use.

**Finish.** An existing tap-started recording can continue outside Haste. Stop follows **Review before sending** and the original dictation destination. If review is required, keep the draft in Haste. Cancel discards it. An interrupted hold, silence, unfinished recognition, lost access or a changed destination must never trigger a command. A button from an old recording must not affect a new one.

[Apple: AudioRecordingIntent](https://developer.apple.com/documentation/appintents/audiorecordingintent) · [Widget and Live Activity interactions](https://developer.apple.com/documentation/widgetkit/adding-interactivity-to-widgets-and-live-activities) · [Local authentication](https://developer.apple.com/documentation/appintents/intentauthenticationpolicy/requireslocaldeviceauthentication) · [Touch ID on Duo](https://support.apple.com/guide/iphone/set-up-touch-id-iph672384a0b/ios)

## After speaking: one status, then quiet

```text
╭──────────────────────────────────────╮
│                                      │
│          hare   Working…             │
│                                      │
╰──────────────────────────────────────╯

Finishing… → Working… → Approve on Mac → Done
                      → Check Haste
```

Remove the meter and recording controls as soon as input stops. Show **Approve on Mac** only when the Mac requests it. Show **Done** briefly after confirmation, then return to idle. Keep the Mac name, transcript, draft, app names, task details, answer and approval text off StandBy, even when unlocked. Audio stays on the phone.

**Don't promise a live Mac connection.** Apple sets the StandBy widget refresh rate. The Live Activity itself can't access the network. Haste stops refreshing desktop details when inactive and has limited background time to finish a request. A five-minute Mac task window isn't evidence of five minutes of fresh status.

Show **Working…** only while recent Mac replies support it. After 15 seconds without confirmation, replace it with **Check Haste** instead of implying success or failure. Reopen Haste to look up the original request ID, never to repeat the action.

[Apple: Widget refresh timing](https://developer.apple.com/documentation/widgetkit/keeping-a-widget-up-to-date) · [Live Activity updates and network limits](https://developer.apple.com/documentation/activitykit/displaying-live-data-with-live-activities) · [Stale dates](https://developer.apple.com/documentation/activitykit/activitycontent/staledate)

## What to prove on a physical Duo

1. Set Duo down locked in book and tent positions, plugged in and unplugged. Check position settings, Only While Charging, widget placement and wake behavior. Compare a standard iPhone on a charger.
2. Start with Haste open, suspended and not running. Count taps and unlock prompts. Check whether StandBy remains visible, whether expansion needs another tap and whether the first word reaches on-device recognition. Repeat with Live Activities disabled and permissions denied.
3. Speak from normal keyboard distance. Check the microphone indicator, silent center row, short syllables, timer and button stability. Compare daylight, red Night Mode, dimmed display, large text and Reduce Motion. Measure unplugged battery use against the same face without Haste.
4. Lock, fold and change poses during recording and again after Stop. Test Cancel, canceled authentication, review, silence, timeout and audio interruption. Confirm at most one submission and no action from an old button.
5. Change the Mac field, revoke access, disconnect Wi-Fi and sleep the Mac in separate runs. Verify stale progress clears, approval stays on the Mac and reconnect checks the result without executing twice. Check that a bystander never sees private content.

The deciding test: can someone speak a command and tell what happened without picking up Duo or leaving the keyboard to check the Mac, except when approval is required?
