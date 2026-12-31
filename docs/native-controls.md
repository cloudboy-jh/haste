# Prove everyday controls on Windows

Proposed implementation brief. Start with the commands already present in Haste 0.4.1. A correct interpretation is not proof that Windows performed the action. Run one development build, with the installed app closed and no AI account. Note the revision, Windows version, permissions and connected displays.

## First run

From PowerShell with stable Rust, native Windows C++ tools and CMake installed:

```powershell
cargo dev --build-only
cargo test --locked -p haste-core --lib -- brain:: session::replay:: actions::report:: actions::launch:: actions::media::
cargo run --locked -p haste-cli -- --json replay "What's my uptime on this machine" "What's running on my PC" "Show my tasks" "Check CPU usage and memory usage"
cargo dev --settings
```

Replay checks interpretation only. Now use the Command shortcut in Haste Dev. Compare every answer with the OS or the affected app, and check History for unintended provider calls. Fix the shared behavior behind any failure, not just the exact sentence.

| Request or condition | Required outcome |
| --- | --- |
| “What's my uptime on this machine?” and “How long has this PC been running?” | Match Windows uptime to displayed precision, not the age of the Haste process. |
| “Check CPU usage and memory usage” twice in succession | Two readings, in spoken order. Compare adjacent samples with Task Manager; CPU varies. Don't turn an unavailable sample into 0%. |
| “How much storage is left?” from another drive | Report free and total space for the Windows volume. Check a desktop without a battery and a connection without internet. Don't invent a charge or claim a reachability test. |
| “What's running on my PC?” vs “Show my tasks” | Permitted running apps vs Haste work. No launch of an app named Tasks. Excluded apps stay absent. |
| “Open Notepad, actually open Calculator” | Only the corrected target opens. Test closed, minimized and ambiguous targets. No silent substitution. |
| “Pause Spotify and turn it down” | Only the named player changes. No global media key, focus change or retry through an agent when permission is denied. |
| Move a window to display two, then disconnect that display | Confirm placement with mixed scaling. If the display disappears before execution, stop rather than moving the window elsewhere. |
| “Open Notepad and check my fan speed” | Reject the unsupported chain before opening anything. A general question such as “What is RAM?” remains a question. |

## Completion

Keep native readings, controls and refusals at zero model calls. Separate a denied action from an unavailable reading or unknown outcome. For partial execution, name what ran and what remains unverified. Never repeat a write because its reply was lost. Include a regression case and a short, redacted record of expected vs actual results for each fix. Compare the same wording on Mac and the paired phone where supported. Don't assume the Mac phone server runs on Windows. Use the [release checks](release-runbook.md) before claiming a Windows package works.
