//! A small catalog, not a package-name search or a shell tool. Nothing from the
//! transcript is interpreted as a URL, path, package ID, or executable.
use super::*;

#[cfg(target_os = "macos")]
mod backend;
#[cfg(target_os = "macos")]
mod mac;

fn imperative(text: &str) -> &str {
    let text = text.trim().trim_end_matches(['.', '?', '!']);
    let text = ["can you ", "could you ", "would you "]
        .iter()
        .find_map(|p| text.strip_prefix(p))
        .unwrap_or(text);
    text.strip_prefix("please ").unwrap_or(text)
}

pub(super) fn matches(text: &str) -> bool {
    // Don't capture repo work mentioning install scripts or ordinary browser
    // downloads. Route incomplete software requests here rather than to tools.
    if !text.split_whitespace().next().is_some_and(|first| {
        ["install", "download", "please", "can", "could", "would"]
            .iter()
            .any(|s| {
                first
                    .trim_end_matches(['.', '?', '!'])
                    .eq_ignore_ascii_case(s)
            })
    }) {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    let mut words = imperative(&lower).split_whitespace();
    match words.next() {
        Some("install") => true,
        Some("download") => {
            let mut target = words.next();
            if matches!(target, Some("an" | "the")) {
                target = words.next();
            }
            matches!(
                target,
                None | Some(
                    "app"
                        | "software"
                        | "blender"
                        | "firefox"
                        | "mozilla"
                        | "visual"
                        | "vs"
                        | "vscode"
                        | "installer"
                )
            )
        }
        _ => false,
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) async fn run(_: &mut AgentRun) -> RunOutcome {
    RunOutcome::Stuck {
        note: "Use Haste on your Mac to review software installations and downloads.".into(),
    }
}

#[cfg(target_os = "macos")]
pub(super) async fn run(run: &mut AgentRun) -> RunOutcome {
    match workflow::request(&run.transcript, &run.settings) {
        Ok(request) => match request.execute(run).await {
            Ok(summary) => run.done(summary),
            Err(outcome) => outcome,
        },
        Err(outcome) => outcome,
    }
}

#[cfg(target_os = "macos")]
mod workflow;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_imperatives_without_intercepting_other_tasks() {
        for request in [
            "Install",
            "Please install unknown on --bad",
            "Can you download Firefox?",
            "Install Blender on BruisedPear",
            "Install $(touch x)",
        ] {
            assert!(matches(request), "{request}");
        }
        for other in [
            "Use Oh My Pi to fix install scripts across repos",
            "Download my bank statement",
            "Download an invoice",
            "Download report.pdf",
            "Open the Blender download page",
            "Uninstall Firefox",
        ] {
            assert!(!matches(other), "{other}");
        }
    }
}
