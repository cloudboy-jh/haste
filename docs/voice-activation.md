# Make writing and commands predictable

Proposed change, not the current shortcut guide. Today [Talk uses the focused field](getting-started.md) and can run commands elsewhere. The proposed default is stricter: the gesture selects the mode before Haste interprets any words. Someone replacing a dictation app should never have to phrase a sentence defensively.

## Interaction to prototype

| Start here | Meaning of “Open Spotify” |
| --- | --- |
| Hold Left Alt on Windows or Left Option on Mac, double-tap for hands-free, or click the floating pill | Write the words. No verified field? Keep a recoverable local draft, never open the app. |
| Hold Ctrl+Shift+Space on Windows or Option+Command on Mac | Run the command, even inside a text editor. Never insert the words. |
| Speak from Home on desktop or iPhone | Start a command. Keep **Dictate on Mac** explicitly addressed to a verified field. |
| Choose Follow up on a task | Send only to the named task. Ordinary dictation never answers a pending decision. |

Prototype the two states before changing defaults. Use pearl with live words for writing and purple with a command indicator for commands. Provide a text or accessibility label, not color alone. Keep the microphone start independent of animation. Respect custom shortcuts and preserve existing users' configured behavior through upgrades. Explain any opt-in change to existing users.

## Implementation boundaries

- Use one capture. Preserve the existing deliberate mid-recording switch on Mac and iPhone, including the start of the recording. Changing focus, unfolding Duo or receiving an alert never switches modes. Releasing overlapping keys must finish only once.
- Keep the spoken “Haste” override opt-in. With it off, “Haste, open Spotify” is literal in dictation. With it on, only a leading address may switch modes. Explicit literal dictation must still be possible. Never inspect an arbitrary sentence for something executable.
- Verify the original app, field and selection before insertion. On focus loss, protected input, cancellation or uncertain delivery, do not fall back to a command, send to a provider or retry blindly. Don't retain protected input. Never click Send. Checking a new field must not insert a saved draft until the user asks.
- Handle mixed requests only in command mode. For example, “Write a note saying open Spotify” owns a literal payload. If the destination is unclear, ask; never execute the payload. Rewriting and sending are separate actions.

## Proof

Start with `cargo test -p haste-core --lib -- hotkey:: session::mic:: session::conversation:: dictation::` and the [iPhone device checks](haste-remote-ios.md). Add cases for the same words in both modes, shortcut conflicts, hands-free stop, empty audio, cancellation and mid-hold switches. Verify in a real Windows editor, browser and Compi draft with an approval waiting. Confirm the clipboard, surrounding text and pending decision are unchanged. Repeat on Mac and fold Duo mid-recording. Record the mode, final destination and number of insertions or commands, not private text.
