//! A phone is a source of new tasks, never a control channel for existing ones.
use super::*;
use futures_util::future::BoxFuture;
use tokio::sync::watch;

#[derive(Debug)]
pub struct RemoteTask {
    pub(crate) activity: Option<crate::daemon::Ticket>,
    pub(crate) review_plans: bool,
    pub text: String,
    pub cancel: CancellationToken,
    pub approval: watch::Sender<bool>,
    pub result: oneshot::Sender<std::result::Result<String, String>>,
}

pub(super) enum ApprovalError {
    Cancelled,
    Timeout,
    Capture(&'static str),
}

impl From<ApprovalError> for RunOutcome {
    fn from(error: ApprovalError) -> Self {
        match error {
            ApprovalError::Cancelled => Self::Cancelled,
            ApprovalError::Timeout => Self::Limit {
                reason: "Time limit reached while waiting for Mac approval.".into(),
                manage_usage_url: None,
            },
            ApprovalError::Capture(message) => Self::Error {
                message: message.into(),
            },
        }
    }
}

type Pending = BoxFuture<'static, Result<(tasks::Launch, WindowContext), ApprovalError>>;

pub(super) struct Phone {
    pub(super) workflow_receipt: bool,
    pub(super) approval: watch::Sender<bool>,
    pub(super) result: oneshot::Sender<std::result::Result<String, String>>,
    pub(super) pending: Option<Pending>,
}

pub(crate) const DECLINED: &str = "The task was declined or cancelled on your Mac.";

impl Phone {
    // Model summaries, tool results and even error fixes may contain private
    // desktop data. Only send receipts, never excerpts from the desktop UI.
    pub(super) fn finish(self, outcome: &RunOutcome, attempted: bool) {
        self.approval.send_replace(false);
        let reply = match outcome {
            RunOutcome::Done { summary, .. } if self.workflow_receipt => Ok(summary.clone()),
            RunOutcome::Done { .. } => Ok("Completed on your Mac.".into()),
            // Once dispatch started we cannot promise nothing changed. A
            // closed result channel tells the remote runtime to report unknown.
            _ if attempted => return,
            RunOutcome::Cancelled => Err(DECLINED.into()),
            RunOutcome::Question { .. } => Err("Haste needs more detail. Check your Mac.".into()),
            RunOutcome::Limit { .. } => Err("The task reached a limit on your Mac.".into()),
            _ => Err("Couldn’t complete the task. Check Haste on your Mac.".into()),
        };
        let _ = self.result.send(reply);
    }
}

// A single explicit close or quit already needs a target-specific confirmation
// in dispatch. Don't ask twice. No active-window capture, skills or planner.
pub(super) fn confirmation_only(text: &str) -> Option<crate::brain::Plan> {
    use crate::brain::{Direct, Plan};
    let steps = Direct::plan(text)?;
    match steps.as_slice() {
        [Direct::Action("browser_tabs", args)] if args["op"] == "close" => {}
        [Direct::Action("native_action" | "window_control", args)]
            if matches!(args["op"].as_str(), Some("close" | "quit"))
                && args["application"].is_string() => {}
        _ => return None,
    }
    Some(Plan::Steps(steps))
}

// Broader requests can access desktop context, skills and a planner only
// after confirmation. A withdrawn approval (including steering) fails closed.
pub(super) async fn authorize(
    decision: oneshot::Receiver<bool>,
    mut paused: watch::Receiver<bool>,
    cancel: &CancellationToken,
    deadline: Instant,
    settings: Arc<RwLock<Settings>>,
    capture: fn(&[String]) -> Result<WindowContext>,
) -> Result<WindowContext, ApprovalError> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(ApprovalError::Cancelled),
        _ = tokio::time::sleep_until(deadline.into()) => Err(ApprovalError::Timeout),
        result = async {
            if !decision.await.unwrap_or(false) || paused.wait_for(|p| !*p).await.is_err() {
                return Err(ApprovalError::Cancelled);
            }
            let cancel = cancel.clone();
            tokio::task::spawn_blocking(move || {
                let settings = settings.read().unwrap();
                if cancel.is_cancelled() {
                    return Err(ApprovalError::Cancelled);
                }
                capture(&settings.excluded_apps)
                    .map_err(|e| ApprovalError::Capture(Failure::Access(e).summary()))
            })
            .await
            .map_err(|_| ApprovalError::Capture("Couldn’t check the active Mac app."))?
        } => result,
    }
}
