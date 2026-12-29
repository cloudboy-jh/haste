//! Multi-step native requests use the owning session's task slot, deadline and
//! cancellation. A reply selects one value from that exact live question.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Workflow {
    Account,
    Repositories,
    Software,
}

impl Workflow {
    pub(super) fn parse(text: &str) -> Option<Self> {
        if accounts::matches(text) {
            Some(Self::Account)
        } else if software::matches(text) {
            Some(Self::Software)
        } else if repositories::matches(text) {
            Some(Self::Repositories)
        } else {
            None
        }
    }

    pub(super) async fn execute(self, run: &mut AgentRun) -> RunOutcome {
        if run.cancel.is_cancelled() {
            return RunOutcome::Cancelled;
        }
        #[cfg(target_os = "macos")]
        if let Some(ticket) = crate::daemon::current() {
            ticket.kind(match self {
                Self::Account => "account",
                Self::Repositories => "repositories",
                Self::Software => "software",
            });
        }
        match self {
            Self::Account => accounts::run(run).await,
            Self::Software => software::run(run).await,
            Self::Repositories => repositories::run(run).await,
        }
    }
}

impl AgentRun {
    pub(crate) fn account_request(text: &str) -> bool {
        accounts::matches(text)
    }

    // Only these native workflows produce bounded receipts from fixed text,
    // catalog versions and reviewed checkout names, never model/tool output.
    #[cfg(target_os = "macos")]
    pub(crate) fn has_workflow_receipt(&self) -> bool {
        self.workflow.is_some()
    }

    pub(super) async fn choose(
        &mut self,
        prompt: String,
        options: Vec<String>,
        share: bool,
    ) -> Option<usize> {
        if !(2..=8).contains(&options.len())
            || prompt.len() > 2048
            || prompt.trim().is_empty()
            || options.iter().enumerate().any(|(i, label)| {
                label.trim().is_empty()
                    || label.len() > 64
                    || label.chars().any(char::is_control)
                    || options[..i].contains(label)
            })
            || options == ["No, cancel", "Yes, run plan"]
            || options == ["Deny", "Approve"]
        {
            return None;
        }
        self.wait_running().await;
        let (respond, rx) = oneshot::channel();
        let count = options.len();
        self.events
            .send(RunEvent::Choice {
                prompt,
                options,
                share,
                respond,
            })
            .ok()?;
        let index = tokio::select! {
            biased;
            _ = self.steer.recv() => return None,
            index = rx => index.ok()?,
        };
        self.wait_running().await;
        (index < count && !self.cancel.is_cancelled()).then_some(index)
    }

    pub(super) async fn github_code(&mut self, code: String) -> bool {
        self.choose(
            format!("GitHub device code: {code}\nOpen github.com/login/device and enter this code. Continue after signing in."),
            vec!["Cancel".into(), "Continue".into()], true,
        ).await == Some(1)
    }

    pub(super) fn progress(&mut self, message: &str) {
        self.overlay.set(PillState::ToolRunning {
            tool: "workflow".into(),
            activity: message.to_owned(),
        });
    }

    #[cfg(target_os = "macos")]
    pub(super) fn changes(&self, files: u32, added: u32, removed: u32) {
        if let Some(ticket) = crate::daemon::current() {
            ticket.changes(crate::daemon::feed::Changes {
                files,
                added,
                removed,
            });
        }
    }
    pub(super) fn started(&mut self) {
        self.first_action.get_or_insert_with(Instant::now);
    }
}
