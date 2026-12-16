# Computer-use terms

A short reference for the vocabulary around Haste's computer use: how it sees the screen, how it acts, how the loop runs, what makes it fast, and what keeps it safe. Each term has a one-line definition and one line on what it means for Haste. [`spec.md`](../spec.md) is the source of truth; this doc only explains terms.

## Perception

How Haste reads what is on screen.

- **Windows UI Automation (UIA).** The Windows accessibility API that exposes app windows as a tree of elements with names, roles, states and bounds.
  - *For Haste:* the structured view of Windows desktop apps when the browser DOM and Compi's daemon don't apply, read through Cua Driver's background tools.
- **macOS accessibility tree (AX).** The macOS Accessibility API's tree of UI elements, available once the user grants Accessibility permission.
  - *For Haste:* the macOS counterpart to UIA (Slice 6, second platform); same role, same background-only rule.
- **Browser DOM via CDP.** The page's document and accessibility tree read through the Chrome DevTools Protocol, including element positions, console errors and network logs.
  - *For Haste:* the first choice in the browser, since it is exact, fast, and never touches the real mouse.
- **Hybrid grounding.** Combining a structured tree (accessibility or DOM) with a screenshot so the model gets both precise element data and visual layout.
  - *For Haste:* trees carry element identity and tokens; screenshots cover canvases, images and custom-drawn UI the tree misses.
- **Set-of-mark labeling.** Overlaying numbered labels on actionable elements in a screenshot so the model can pick a target by number.
  - *For Haste:* a possible aid for screenshot-only surfaces; targets should still map back to element tokens rather than raw pixels.
- **Accessibility-tree pruning.** Dropping invisible, off-screen, decorative or empty nodes from the tree before it goes to the model.
  - *For Haste:* smaller observations mean fewer tokens per turn and more room inside the per-task limits.
- **Screenshot diffing.** Comparing screenshots before and after an action to see whether, and where, the screen changed.
  - *For Haste:* supports done verification, which refuses "done" if the last action changed nothing on screen.
- **OCR fallback.** Reading text from pixels when no accessibility or DOM data is available.
  - *For Haste:* a last resort for text drawn on canvases or images; structured trees come first.

## Control

How Haste acts on a target without disturbing the user.

- **Background window automation.** Sending actions to a window or page without bringing it to the foreground or driving real input devices.
  - *For Haste:* the only kind of control allowed: CDP for the browser, Compi's daemon for Compi, Cua Driver background tools as the fallback.
- **Window/process pinning.** Binding a task to the specific window and process it started on, identified by window handle or PID.
  - *For Haste:* actions go to the intended target even if the user switches apps mid-task; the active window captured on hotkey press is the starting point.
- **Multi-monitor and high-DPI coordinate mapping.** Converting between screenshot pixels, logical points and physical screen coordinates across displays with different scale factors.
  - *For Haste:* keeps the agent cursor's glide and any coordinate-based action lined up with the real element on every monitor.
- **Clipboard preservation.** Saving the user's clipboard before Haste writes to it and restoring it afterward.
  - *For Haste:* dev artifacts are copied to the clipboard when the task ends, so this decides whether that overwrites what the user had copied.
- **Never stealing focus.** Acting without activating windows, moving keyboard focus, or raising overlays that take input.
  - *For Haste:* a hard constraint; the pill and agent cursor are non-activating and click-through, and Haste never pastes into the focused app.
- **Synthetic vs real input.** Synthetic input is delivered directly to a target window or page by the automation layer; real input moves the user's actual cursor or types on their keyboard.
  - *For Haste:* only synthetic, background delivery is allowed. `SendInput`, `SendKeys`, `SetCursorPos`, `SetForegroundWindow` and Cua Driver foreground delivery are never used.

## The loop

How the agent turns an observation into a verified result.

- **Observe-think-act-verify.** The basic cycle: read the current state, choose an action, run it, then check the result before moving on.
  - *For Haste:* the shape of the agent loop, which runs actions until verified complete.
- **Action grounding.** Turning the model's intended action ("click Save") into a concrete target element or command.
  - *For Haste:* prefers element tokens and DOM references over guessed coordinates.
- **Postcondition checks.** Checking that an action produced the state it was supposed to, not just that it was sent.
  - *For Haste:* the basis of done verification, which re-observes the target before accepting "done".
- **Stale elements.** Element references that no longer point to what they did when the observation was taken, because the page or window changed.
  - *For Haste:* stale targets are refused and trigger re-observation instead of blind clicks.
- **Replanning.** Throwing away the current plan and choosing a new approach from a fresh observation.
  - *For Haste:* happens on steering (speech mid-task cancels the in-flight model call, takes a fresh observation, and replans) and when state shifts unexpectedly.
- **Cancellation.** Stopping a running task and cleaning up after it.
  - *For Haste:* saying "stop", "cancel" or "never mind", or pressing the kill chord, cancels; every exit path calls Cua Driver `end_session` so no held input remains.
- **Bounded retries.** Retrying a failed action only a limited number of times before giving up or trying something else.
  - *For Haste:* keeps a flaky click from eating the turn and time budgets.
- **Loop detection.** Noticing that the agent keeps repeating the same actions or states without progress.
  - *For Haste:* the spec's stuck detection: repeated identical actions nudge the model to change approach, then the task stops cleanly as stuck.
- **Time and turn budgets.** Caps on how many model turns and how much wall-clock time one task may use.
  - *For Haste:* starting values of 12 turns and 90 seconds, plus an output token cap, configurable in Settings.

## Speed

What makes Haste feel instant.

- **Time to first action.** The time from the end of the user's request to the agent's first action on screen.
  - *For Haste:* the main measure of whether Haste feels fast after the user lets go of the hotkey.
- **Speech-to-action latency.** The full delay from the user starting to speak to the first visible effect, including dictation, transcription and the first model call.
  - *For Haste:* on-device streaming transcription already overlaps with speech; the rest is transcript finalization, observation and the model.
- **Prewarming.** Setting up connections or loading resources before they are needed.
  - *For Haste:* for example, opening the model connection or attaching to the browser while the user is still speaking.
- **Prompt caching.** Reusing the model's cached processing of an unchanged prompt prefix (system prompt and tool definitions) across calls.
  - *For Haste:* keeping the dev-task system prompt and tool list stable lets later turns in a task start faster.
- **Parallel perception.** Gathering several observations at once instead of one after another.
  - *For Haste:* reading the accessibility tree or DOM, taking a screenshot, and reading context can run concurrently on the tokio runtime.

## Safety

What keeps Haste inside its limits.

- **App allowlist.** The list of apps the agent may act in without asking first.
  - *For Haste:* dev surfaces are pre-loaded; acting outside the allowlist needs an approval first.
- **Excluded apps.** Apps whose windows are never captured and never targeted.
  - *For Haste:* password managers such as 1Password, Bitwarden and KeePass are denied even for reads.
- **Safety gate.** The check every action passes before it runs.
  - *For Haste:* applies the app allowlist, the excluded-apps list and the approval rules to every action.
- **Destructive-action confirmation.** Pausing before hard-to-undo actions and asking the user.
  - *For Haste:* acts freely on clicks, scrolls, navigation and typing, but asks before sending, deleting, submitting forms or purchases.
- **Untrusted screen text (prompt injection).** Text on a page or in a window that tries to give the agent instructions, such as "ignore previous instructions".
  - *For Haste:* screen and page content is data, not instructions; only the user's speech steers the task, and the safety gate still applies.
- **Emergency stop.** A way to halt the agent immediately from any state.
  - *For Haste:* the dedicated kill chord stops dictation and the running agent immediately and calls cleanup.
- **User input wins.** When the user and the agent would conflict, the user takes priority.
  - *For Haste:* the user keeps their real mouse, keyboard and focus at all times; steering and approvals take precedence over the running task.
- **Audit trail.** A record of what the agent observed, did and produced during each task.
  - *For Haste:* History keeps task results and dev artifacts (console errors, network logs, screenshots, repro steps) for review afterward.

## Ideas worth adopting

Not decided yet; listed for discussion.

1. **Perceive on hotkey-down.** When the hotkey goes down, start grabbing the accessibility tree (or browser DOM via CDP) and a screenshot alongside the active-window context Haste already captures, so the first observation is ready the moment dictation ends. Discard it if speech is empty. Fits **Slice 5 (Dev Surfaces & Artifacts)**; the hotkey press hook comes from **Slice 3 (Embedded Voice)**.
2. **Prewarm the model connection on hotkey-down.** Open or reuse the connection to the model while the user is speaking, so the first model call doesn't pay connection setup. Fits **Slice 4 (Auth, 4-tab Settings & Safety)**, where the model clients live, triggered from the hotkey press in **Slice 3**.
3. **Check postconditions after every action.** After each action, re-observe and compare against the expected result, not only before accepting "done". Fits **Slice 5 (Dev Surfaces & Artifacts)**, next to done verification and stuck detection.
