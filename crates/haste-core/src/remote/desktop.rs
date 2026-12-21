//! The Mac owns interpretation. A phone gets its own short answer memory, never
//! the Mac microphone's armed reply, dictation target, or previous questions.
use super::{command, Card, Example, ModelClient, Outcome, SessionCommand, Settings, TaskInfo};
use crate::integrations::browser;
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

#[derive(Clone, Copy, Default)]
pub(super) struct Access {
    pub expanded: bool,
    pub intelligence: bool,
}

impl Desktop {
    pub async fn respond(
        &self,
        conversation: &mut PhoneConversation,
        text: String,
        access: Access,
        approval: watch::Sender<bool>,
    ) -> Outcome {
        if text.trim().is_empty() {
            return Outcome::Blocked("Say something or type a request.".into());
        }
        match conversation.classify(&text, &self.model) {
            PhoneIntent::Reply(message) => Outcome::Reply(message),
            PhoneIntent::Discover => self.discover(access),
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
                if let Some(request) = command::parse(&command) {
                    if !request.allowed(access.expanded) {
                        return controls_disabled();
                    }
                    return command::execute(request).await;
                }
                if !access.intelligence {
                    return intelligence_disabled();
                }
                self.submit(command, approval).await
            }
        }
    }

    fn discover(&self, access: Access) -> Outcome {
        let mut examples = Vec::new();
        let mut add = |group, phrase| examples.push(Example { group, phrase });
        add("Voice", "Can you hear me?");
        add("Voice", "Who are you?");
        if access.expanded {
            add("On your Mac", "What’s running?");
            add("On your Mac", "How many displays?");
            add("On your Mac", "What are you doing?");
            add("Sound", "What’s playing?");
            add("Sound", "Mute speakers");
        }
        let can_answer = access.intelligence && self.model.read().unwrap().is_some();
        let settings = self.settings.read().unwrap();
        if browser::check_access("brave", &settings).is_ok() {
            add("Browser", "Open one new tab in Brave");
        }
        if can_answer {
            add("Questions", "What is a mutex?");
        }
        if access.intelligence && !settings.is_excluded("Safari") {
            add("With Mac approval", "Open Safari");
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

    async fn submit(&self, text: String, approval: watch::Sender<bool>) -> Outcome {
        let (result, response) = oneshot::channel();
        let cancel = CancellationToken::new();
        // The server drops this future on revocation, shutdown or expiry. A
        // transient network disconnect alone doesn't cancel or resubmit it.
        let _guard = cancel.clone().drop_guard();
        let task = RemoteTask {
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
    Outcome::Blocked("Enable Remote controls in Settings → Devices on the Mac.".into())
}

fn intelligence_disabled() -> Outcome {
    Outcome::Blocked("Enable Desktop intelligence in Settings → Devices on the Mac.".into())
}
