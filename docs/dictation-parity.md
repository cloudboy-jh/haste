# Can Haste replace Hex for a working week?

Proposed research and implementation brief. Start on Windows x64. The goal is reliable writing in any app, with the model installed, offline and signed out. No command or agent setup should be necessary.

## Establish the gap before building

1. Compare Haste with Hex, Wispr Flow, Superwhisper, Handy and VoiceInk. Use current product documentation, release notes and hands-on trials where available. Record source links, date, OS, version, plan, model and whether audio or text leaves the device. Distinguish observed, documented, unavailable on this OS and untested. Don't infer Windows behavior from Mac behavior.
2. For each product, try immediate speech after pressing the shortcut, hands-free capture, live words, pause and resume within a paragraph, spoken punctuation, lists, self-correction, filler words, technical vocabulary, selected-text editing, recovery and deletion. Check whether a literal mode preserves code, filenames and deliberate repetitions.
3. Rank gaps by lost or misdirected text first, everyday correction effort second, speed third. Report the smallest change that would remove each blocker. Get agreement on the missing behavior before changing the defaults. Keep shortcut policy separate from recognition and formatting.

## Repeatable trial

Use the same consented or synthetic inputs and order. Include silence, noise alone, a quiet voice, background speech, three quick consecutive holds and a cold start. Use a test document in Notepad, a browser editor and a Compi draft. Compare the words recognized, the final formatting and what actually appeared in the field separately.

| Say or do | Check |
| --- | --- |
| “Pause Spotify” immediately after pressing Talk | Both words survive with Voice Isolation on and off. In a draft, nothing plays or pauses. |
| “Hello comma my name is Jack period new line see you tomorrow” | In Smart mode, check punctuation, capitalization and the line break in the inserted text. Score these separately from word errors. |
| “Check the GitHub API and the TypeScript build in Visual Studio Code” | Record name errors before and after an explicit vocabulary correction. Confirm the correction can be removed. |
| Replace text beside an emoji, then change fields mid-hold | Replace only the original selection once. If the field changes, leave both fields alone and offer local recovery. |
| Cancel, deny microphone access, disconnect a headset | No late insert, unintended command, clipboard loss or submission. |

## Evidence for the implementation PR

- Report device, power mode, sample counts, cold vs warm runs, missing first words and empty controls. Separate first live word, release to final transcript and release to verified insertion. Use at least 30 warm trials per timed path. Don't compare a CLI startup time with a warm decoder.
- Starting reference, not a Windows result: a Mac synthetic replay after tuning measured a 658 ms median first partial and 94 ms p95 release to final text. Word errors increased from 1 to 3 in 143 reference words on the small fixture set. Check punctuation before optimizing further. Aim below 750 ms median first partial and 100 ms p95 release to final text, without losing accuracy.
- Repeat on real microphones and both battery and AC where available. Keep recordings, private transcripts and field contents out of GitHub. Publish only aggregate numbers, synthetic examples and reproducible steps.
- Start with `cargo test -p haste-core --lib -- voice:: dictation::`. Use [the Windows checks](release-runbook.md) for a native build. The final trial is five days of normal dictation: record when another product was needed and why. Don't claim parity from replay alone.
