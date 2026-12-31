//! The Mac owns interpretation. A phone gets its own short answer memory, never
//! the Mac microphone's armed reply, dictation target, or previous questions.
use super::command::BraveTabs;
use super::{command, Card, Example, ModelClient, Outcome, SessionCommand, Settings, TaskInfo};
use crate::integrations::extension;
use crate::platform::workspace;
use crate::session::{PhoneConversation, PhoneIntent, RemoteTask};
use std::sync::{Arc, RwLock};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

pub(super) struct Desktop {
    pub tasks: watch::Receiver<Vec<TaskInfo>>,
    pub commands: mpsc::UnboundedSender<SessionCommand>,
    pub model: Arc<RwLock<Option<Arc<dyn ModelClient>>>>,
    pub settings: Arc<RwLock<Settings>>,
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Access {
    pub expanded: bool,
    pub intelligence: bool,
    pub review_plans: bool,
    pub apps: bool,
    pub dictation: bool,
    // None for clients that don't subscribe. Never an authorization to write.
    pub brave_tabs: Option<bool>,
}

impl Desktop {
    pub async fn respond(
        &self,
        conversation: &mut PhoneConversation,
        text: String,
        automatic: bool,
        access: Access,
        approval: watch::Sender<bool>,
    ) -> Outcome {
        if text.trim().is_empty() {
            return Outcome::Blocked("Say something or type a request.".into());
        }
        // Older clients can send the literal prefix without preparing a field.
        if crate::session::dictated(&text).is_some() {
            return Outcome::Blocked("Start dictation again with the latest iPhone app and a text field selected on your Mac.".into());
        }
        match conversation.classify(&text, &self.model) {
            PhoneIntent::Reply(message) => Outcome::Reply(message),
            PhoneIntent::Discover => self.discover(access).await,
            PhoneIntent::Status if access.expanded => self.task_status(),
            PhoneIntent::Status => controls_disabled(),
            PhoneIntent::Question(_) if !access.intelligence => intelligence_disabled(),
            PhoneIntent::Question(question) => {
                match conversation.ask(question, &self.model).await {
                    Ok(answer) => Outcome::Answer(answer),
                    Err(message) => Outcome::Blocked(message),
                }
            }
            PhoneIntent::Command(command) => {
                // Recognize restricted controls even when unavailable: never ask a
                // planner to reinterpret a refused control or retry a failed write.
                // “Show the response” is a chat read, not an app named “the response”.
                let chat = crate::session::chat::parse(&command);
                let control = if chat.is_none() {
                    match command::resolve(&command) {
                        Ok(request) => request,
                        Err(error) => return Outcome::Blocked(error.message),
                    }
                } else {
                    None
                };
                if let Some(request) = control {
                    if let Some(ticket) = crate::daemon::current() {
                        use command::Request;
                        ticket.kind(match &request {
                            Request::App { verb, .. } => verb.label(),
                            Request::Apps => "apps",
                            Request::Displays => "displays",
                            Request::Reading(_) => "system",
                            Request::NowPlaying => "playback",
                            Request::Brave(_) => "browser",
                            Request::Local(tool, _) => tool,
                            Request::Sequence(_) => "multiple",
                        });
                    }
                    if !request.allowed(access) {
                        return if matches!(request, command::Request::App { .. }) {
                            Outcome::Blocked(
                                "Enable App control in Haste → Settings → Devices → Advanced access on your Mac."
                                    .into(),
                            )
                        } else {
                            controls_disabled()
                        };
                    }
                    return command::execute(request).await;
                }
                // A missed field must not turn arbitrary speech into a request
                // for desktop access. Parse built-ins without reading skills.
                if automatic
                    && chat.is_none()
                    && !matches!(crate::brain::Plan::parse(&command), Ok(Some(_)))
                {
                    return Outcome::Blocked(
                        "Click in the Mac text box and speak again. For a task, switch to Command."
                            .into(),
                    );
                }
                if !access.intelligence {
                    return intelligence_disabled();
                }
                let reading = chat.and_then(|c| c.reading());
                let review = access.review_plans
                    && !automatic
                    && self.settings.read().unwrap().approval_policy
                        != crate::storage::ApprovalPolicy::Strict;
                match (reading, self.submit(command, approval, review).await) {
                    (Some(aloud), Outcome::Verified(text)) => {
                        conversation.expire_chat_reply();
                        Outcome::Chat { text, aloud }
                    }
                    (_, outcome) => outcome,
                }
            }
        }
    }

    pub(super) async fn brave_tabs(&self) -> BraveTabs {
        let allowed = || command::brave_policy(&self.settings.read().unwrap());
        if let Err(status) = allowed() {
            return status;
        }
        if !workspace::interactive() {
            return BraveTabs::Locked;
        }
        // Only the authenticated extension can create an inactive tab. Native
        // Automation and a debugging connection are not substitutes.
        match extension::status("brave").await {
            "connected" => allowed().err().unwrap_or(BraveTabs::Ready),
            "not paired" => BraveTabs::NotPaired,
            _ => BraveTabs::Offline,
        }
    }

    async fn discover(&self, access: Access) -> Outcome {
        let mut examples = Vec::new();
        let mut add = |group: &'static str, phrase: &'static str| {
            examples.push(Example {
                group: group.into(),
                phrase: phrase.into(),
            })
        };
        add("Voice", "Can you hear me?");
        add("Voice", "Who are you?");
        if access.expanded {
            add("On your Mac", "What’s running?");
            add("On your Mac", "How many displays?");
            add("On your Mac", "How long has my Mac been running?");
            add("On your Mac", "What are you doing?");
            add("Sound", "What’s playing?");
            add("Sound", "Mute speakers");
            add("Sound", "Volume down");
            add("Sound", "Volume up");
        }
        let can_answer = access.intelligence && self.model.read().unwrap().is_some();
        let tabs = match access.brave_tabs {
            Some(ready) => ready,
            None => self.brave_tabs().await == BraveTabs::Ready,
        };
        if tabs {
            add("Browser", "Open one new tab in Brave");
        }
        if can_answer {
            add("Questions", "What is a mutex?");
        }
        if access.apps && !self.settings.read().unwrap().is_excluded("Safari") {
            add("Apps", "Open Safari");
        }
        Outcome::Discover(examples)
    }

    fn task_status(&self) -> Outcome {
        if !workspace::interactive() {
            return Outcome::Blocked("Unlock your Mac to check tasks.".into());
        }
        let tasks = self.tasks.borrow();
        if tasks.is_empty() {
            return Outcome::Card("No tasks running.".into(), Card::Tasks);
        }
        let lines = tasks
            .iter()
            .map(|task| {
                let state = if task.state == "approval" {
                    "waiting for approval on Mac"
                } else {
                    task.state
                };
                format!("Task {}: {state}", task.id)
            })
            .collect::<Vec<_>>();
        Outcome::Card(lines.join("\n"), Card::Tasks)
    }

    async fn submit(
        &self,
        text: String,
        approval: watch::Sender<bool>,
        review_plans: bool,
    ) -> Outcome {
        let (result, response) = oneshot::channel();
        let cancel = CancellationToken::new();
        // The server drops this future on revocation, shutdown or expiry. A
        // transient network disconnect alone doesn't cancel or resubmit it.
        let _guard = cancel.clone().drop_guard();
        let activity = crate::daemon::current();
        if let Some(ticket) = &activity {
            ticket.kind("task");
        }
        let task = RemoteTask {
            activity,
            review_plans,
            text,
            approval,
            result,
            cancel,
        };
        if self.commands.send(SessionCommand::Remote(task)).is_err() {
            return Outcome::Blocked("Haste isn’t running on the Mac.".into());
        }
        match response.await {
            Ok(Ok(message)) => Outcome::Verified(message),
            Ok(Err(message)) => Outcome::Blocked(message),
            Err(_) => Outcome::Unknown("Check the task on your Mac before trying again.".into()),
        }
    }

    #[cfg(test)]
    pub fn test() -> (Self, mpsc::UnboundedReceiver<SessionCommand>) {
        let (commands, rx) = mpsc::unbounded_channel();
        (
            Self {
                commands,
                tasks: watch::channel(Vec::new()).1,
                model: Default::default(),
                settings: Default::default(),
            },
            rx,
        )
    }
}

fn controls_disabled() -> Outcome {
    Outcome::Blocked("Enable Remote controls in Haste → Settings → Devices on your Mac.".into())
}

fn intelligence_disabled() -> Outcome {
    Outcome::Blocked(
        "Enable Desktop intelligence in Haste → Settings → Devices → Advanced access on your Mac."
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn intelligence_cannot_retry_refused_or_ambiguous_phone_controls() {
        let (desktop, mut commands) = Desktop::test();
        commands.close();
        let access = Access {
            intelligence: true,
            ..Default::default()
        };
        let mut phone = PhoneConversation::default();
        for (text, reason) in [
            ("Show my tasks", "Remote controls"),
            ("Could you list my active tasks?", "Remote controls"),
            ("What’s running?", "Remote controls"),
            ("What’s playing?", "Remote controls"),
            ("How many displays?", "Remote controls"),
            ("What's my uptime on this machine", "Remote controls"),
            ("How much battery do I have left?", "Remote controls"),
            ("Check CPU usage and memory usage", "Remote controls"),
            ("Show me my GPU temperature", "Nothing ran"),
            ("Pause Spotify and check battery health", "Nothing ran"),
            ("Open Tasks", "App control"),
            ("Show the Tasks app", "App control"),
            ("Show my tasks and open Notes", "Nothing ran"),
            ("What's running on my Mac", "Remote controls"),
            ("What’s running on my Mac?", "Remote controls"),
            (
                "Could you show me what apps are running on my Mac?",
                "Remote controls",
            ),
            ("Pause Spotify, no, resume Spotify", "Remote controls"),
            (
                "Pause Spotify and turn it down, then list apps",
                "Remote controls",
            ),
            ("Open Spotify", "App control"),
            (
                "What's running on my Mac and close the slow ones?",
                "Nothing ran",
            ),
            ("Pause Spotify, never mind", "Nothing ran"),
        ] {
            let outcome = desktop
                .respond(
                    &mut phone,
                    text.into(),
                    false,
                    access,
                    watch::channel(false).0,
                )
                .await;
            assert!(
                matches!(&outcome, Outcome::Blocked(message) if message.contains(reason)),
                "{text}: {outcome:?}"
            );
        }
    }
}
