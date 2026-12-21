//! A phone is a source of new tasks, never a control channel for existing ones.
use super::*;
use futures_util::future::BoxFuture;
use tokio::sync::watch;

#[derive(Debug)]
pub struct RemoteTask {
    pub text: String,
    pub cancel: CancellationToken,
    pub approval: watch::Sender<bool>,
    pub result: oneshot::Sender<std::result::Result<String, String>>,
}

type Pending = BoxFuture<'static, Result<(tasks::Launch, WindowContext), RunOutcome>>;

pub(super) struct Phone {
    pub(super) approval: watch::Sender<bool>,
    pub(super) result: oneshot::Sender<std::result::Result<String, String>>,
    pub(super) pending: Option<Pending>,
}

impl Phone {
    // Model summaries, tool results and even error fixes may contain private
    // desktop data. Only send receipts, never excerpts from the desktop UI.
    pub(super) fn finish(self, outcome: &RunOutcome, attempted: bool) {
        self.approval.send_replace(false);
        let reply = match outcome {
            RunOutcome::Done { .. } => Ok("Completed on your Mac.".into()),
            // Once dispatch started we cannot promise nothing changed. A
            // closed result channel tells the remote runtime to report unknown.
            _ if attempted => return,
            RunOutcome::Cancelled => Err("The task was declined or cancelled on your Mac.".into()),
            RunOutcome::Limit { .. } => Err("The task reached a limit on your Mac.".into()),
            _ => Err("Couldn’t complete the task. Check Haste on your Mac.".into()),
        };
        let _ = self.result.send(reply);
    }
}

// Do not even construct AgentRun before the Mac confirms: planning can look
// up a saved workflow. A withdrawn approval (including steering) fails closed.
pub(super) async fn authorize(
    decision: oneshot::Receiver<bool>,
    mut paused: watch::Receiver<bool>,
    cancel: &CancellationToken,
    deadline: Instant,
    settings: Arc<RwLock<Settings>>,
    capture: fn(&[String]) -> Result<WindowContext>,
) -> Result<WindowContext, RunOutcome> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(RunOutcome::Cancelled),
        _ = tokio::time::sleep_until(deadline.into()) => Err(RunOutcome::Limit {
            reason: "Time limit reached while waiting for Mac approval.".into(),
            manage_usage_url: None,
        }),
        result = async {
            if !decision.await.unwrap_or(false) || paused.wait_for(|p| !*p).await.is_err() {
                return Err(RunOutcome::Cancelled);
            }
            let cancel = cancel.clone();
            tokio::task::spawn_blocking(move || {
                let settings = settings.read().unwrap();
                if cancel.is_cancelled() {
                    return Err(RunOutcome::Cancelled);
                }
                capture(&settings.excluded_apps).map_err(|e| RunOutcome::Error {
                    message: Failure::Access(e).summary().into(),
                })
            })
            .await
            .unwrap_or_else(|_| Err(RunOutcome::Error {
                message: "Couldn’t check the active Mac app.".into(),
            }))
        } => result,
    }
}
