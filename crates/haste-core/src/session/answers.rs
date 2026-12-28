//! Questions never get a task, desktop context, tool registry or History entry.
use super::conversation::{classify, Intent, Local};
use super::*;
use crate::agent::model::{ChatMessage, StreamEvent};
use crate::storage::events::Report;
use crate::trace::Route;
use futures_util::{future::BoxFuture, StreamExt};
use std::future::Future;
use std::sync::Weak;

#[cfg(all(test, target_os = "macos"))]
mod tests;

const INSTRUCTIONS: &str = "You are Haste, a developer's voice companion. Answer the spoken question directly in concise plain text, usually under 100 words. Ask a short clarification if needed. You have no tools, screen access or ability to perform actions in this conversation. Never claim to have performed or verified an action. No status prefixes.";
const MEMORY: Duration = Duration::from_secs(180);
const TURN_LIMIT: usize = 3;

type Provider = Arc<RwLock<Option<Arc<dyn ModelClient>>>>;
type Turn = (String, String);

#[derive(Default)]
struct AnswerMemory {
    provider: Option<Weak<dyn ModelClient>>,
    turns: Vec<Turn>,
    expires: Option<Instant>,
}

impl AnswerMemory {
    fn current(&self, model: Option<&Arc<dyn ModelClient>>) -> bool {
        matches!((&self.provider, model), (Some(previous), Some(model))
            if previous.ptr_eq(&Arc::downgrade(model)))
    }

    fn expire(&mut self, model: Option<&Arc<dyn ModelClient>>) {
        if self
            .expires
            .is_some_and(|at| at <= Instant::now() || !self.current(model))
        {
            *self = Self::default();
        }
    }

    fn classify<'a>(&mut self, text: &'a str, model: &Provider) -> (Intent, &'a str) {
        if self.expires.is_some() {
            self.expire(model.read().unwrap().as_ref());
        }
        let (intent, spoken) = classify(text, !self.turns.is_empty());
        if matches!(intent, Intent::Command) {
            // Never use the last answer as context for a later action or repeat.
            *self = Self::default();
        }
        (intent, spoken)
    }

    fn request(
        &mut self,
        question: String,
        model: &Provider,
        usage: Option<Arc<Mutex<Report>>>,
    ) -> Option<impl Future<Output = Option<Turn>> + Send + 'static> {
        let model = model.read().unwrap().clone();
        // Authorization can separate classification from dispatch. Check against
        // the exact client receiving the messages, not just the one seen earlier.
        self.expire(model.as_ref());
        let model = model?;
        self.provider = Some(Arc::downgrade(&model));
        let mut messages = Vec::with_capacity(2 + self.turns.len() * 2);
        messages.push(ChatMessage::system(INSTRUCTIONS));
        for (q, a) in &self.turns {
            messages.push(ChatMessage::user(q));
            messages.push(ChatMessage::assistant(Some(a.clone()), None));
        }
        messages.push(ChatMessage::user(&question));
        // The caller owns the future. Interrupting either microphone drops the
        // provider stream, and only a completed turn can reach memory.
        Some(async move {
            let text =
                tokio::time::timeout(Duration::from_secs(45), answer(&*model, messages, usage))
                    .await
                    .ok()??;
            Some((question, text))
        })
    }

    fn finish(
        &mut self,
        turn: Option<Turn>,
        model: &Provider,
    ) -> std::result::Result<String, &'static str> {
        if !self.current(model.read().unwrap().as_ref()) {
            *self = Self::default();
            return Err("Your provider changed. Ask again.");
        }
        let (question, text) =
            turn.ok_or("I couldn't get an answer. Check your provider in Intelligence.")?;
        if self.turns.len() == TURN_LIMIT {
            self.turns.remove(0);
        }
        self.turns.push((question, text.clone()));
        self.expires = Some(Instant::now() + MEMORY);
        Ok(text)
    }
}

struct Pending {
    future: BoxFuture<'static, Option<Turn>>,
    request: Request,
    usage: Arc<Mutex<Report>>,
}

#[derive(Default)]
pub(super) struct Answers {
    pending: Option<Pending>,
    memory: AnswerMemory,
}

impl Answers {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) async fn next(&mut self) -> Option<Turn> {
        if let Some(request) = &mut self.pending {
            return request.future.as_mut().await;
        }
        if let Some(deadline) = self.memory.expires {
            tokio::time::sleep_until(deadline.into()).await;
            *self = Self::default();
        }
        std::future::pending().await
    }

    fn end(&mut self, status: Status) {
        if let Some(mut pending) = self.pending.take() {
            drop(pending.future);
            pending.request.trace.report = std::mem::take(&mut *pending.usage.lock().unwrap());
            pending.request.finish(status, Verification::NotApplicable);
        }
    }

    pub(super) fn finish(&mut self, turn: Option<Turn>, deps: &SessionDeps) -> PillState {
        let result = self.memory.finish(turn, &deps.model);
        self.end(if result.is_ok() {
            Status::Completed
        } else {
            Status::Failed
        });
        match result {
            Ok(text) => PillState::Answer { text },
            Err(message) => reply(message),
        }
    }
}

#[cfg(target_os = "macos")]
#[derive(Default)]
pub(crate) struct PhoneConversation {
    memory: AnswerMemory,
    chat_until: Option<Instant>,
}

#[cfg(target_os = "macos")]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PhoneIntent {
    Reply(String),
    Discover,
    Status,
    Question(String),
    Command(String),
}

#[cfg(target_os = "macos")]
impl PhoneConversation {
    pub(crate) fn expires(&self) -> Option<Instant> {
        self.chat_until.or(self.memory.expires)
    }

    pub(crate) fn expire_chat_reply(&mut self) {
        self.chat_until = Some(Instant::now() + MEMORY);
    }

    pub(crate) fn classify(&mut self, text: &str, model: &Provider) -> PhoneIntent {
        self.chat_until = None;
        let (intent, spoken) = self.memory.classify(text, model);
        match intent {
            Intent::Local(Local::Reply(text)) => PhoneIntent::Reply(text),
            Intent::Local(Local::Discover) => PhoneIntent::Discover,
            Intent::Local(Local::Idle) => PhoneIntent::Reply("Okay.".into()),
            Intent::Status => PhoneIntent::Status,
            Intent::Question => PhoneIntent::Question(spoken.into()),
            Intent::Command => PhoneIntent::Command(spoken.into()),
        }
    }

    pub(crate) async fn ask(
        &mut self,
        question: String,
        model: &Provider,
    ) -> std::result::Result<String, String> {
        let request = self.memory.request(question, model, None).ok_or(
            "Sign in to a provider on your Mac in Haste Settings → Intelligence to ask questions.",
        )?;
        self.memory
            .finish(request.await, model)
            .map_err(str::to_owned)
    }
}

async fn answer(
    model: &dyn ModelClient,
    messages: Vec<ChatMessage>,
    usage: Option<Arc<Mutex<Report>>>,
) -> Option<String> {
    let mut call = usage
        .as_ref()
        .map(|report| report.lock().unwrap().start_call());
    let settings = std::cell::OnceCell::new();
    let mut stream = model.chat_stream(messages, Vec::new()).await.ok()?;
    let mut text = String::new();
    while let Some(event) = stream.next().await {
        match event.ok()? {
            StreamEvent::Text(delta) if text.len() + delta.len() <= 16_384 => text.push_str(&delta),
            StreamEvent::Usage(snapshot) => {
                if let (Some(call), Some(report)) = (&mut call, &usage) {
                    call.update(
                        &mut report.lock().unwrap(),
                        snapshot,
                        settings.get_or_init(Settings::load),
                    );
                }
            }
            StreamEvent::Finish(reason) if matches!(reason.as_str(), "stop" | "completed") => {
                let trimmed = text.trim();
                return (!trimmed.is_empty()).then_some(text);
            }
            _ => return None,
        }
    }
    None
}

fn reply(text: &str) -> PillState {
    PillState::Reply { text: text.into() }
}

impl Session {
    pub(super) fn interrupt_answer(&mut self) {
        self.notice = None;
        self.answers.end(Status::Cancelled);
    }

    pub(super) fn respond(&mut self, state: PillState) {
        if matches!(state, PillState::Idle) {
            self.project(None);
        } else if !self.mic.owns_pill() {
            if matches!(state, PillState::Reply { .. }) {
                self.notice = Some(Instant::now() + Duration::from_secs(3));
            }
            self.deps.overlay.set(state);
        }
    }

    // Only reached after dictation, armed steering and approvals have branched off.
    pub(super) fn route_speech(
        &mut self,
        mut text: String,
        mut request: Request,
    ) -> Option<(String, Request)> {
        let (intent, spoken) = self.answers.memory.classify(&text, &self.deps.model);
        if let Some(text) = crate::brain::local_answer(spoken) {
            self.respond(PillState::Reply { text });
            request.route(Route::Conversation);
            request.finish(Status::Completed, Verification::NotApplicable);
            return None;
        }
        if spoken.len() != text.len() {
            text = spoken.to_owned();
        }
        let state = match intent {
            Intent::Local(Local::Reply(text)) => PillState::Reply { text },
            Intent::Local(Local::Discover) => PillState::Discover,
            Intent::Local(Local::Idle) => PillState::Idle,
            Intent::Status => {
                let views = self.tasks.views();
                if views.is_empty() {
                    reply("No tasks running.")
                } else {
                    let lines: Vec<_> = views
                        .into_iter()
                        .map(|task| format!("{}: {}", task.title, task.activity))
                        .collect();
                    PillState::Answer {
                        text: lines.join("\n"),
                    }
                }
            }
            Intent::Question => {
                request.route(Route::Question);
                let usage = Arc::new(Mutex::new(Report::default()));
                if let Some(future) =
                    self.answers
                        .memory
                        .request(text, &self.deps.model, Some(usage.clone()))
                {
                    self.answers.end(Status::Cancelled);
                    self.answers.pending = Some(Pending {
                        future: Box::pin(future),
                        request,
                        usage,
                    });
                    self.respond(PillState::Thinking);
                } else {
                    request.finish(Status::Blocked, Verification::NotRun);
                    self.respond(reply(
                        "Connect a provider in Settings → Intelligence to ask questions.",
                    ));
                }
                return None;
            }
            Intent::Command => {
                self.answers.end(Status::Cancelled);
                return Some((text, request));
            }
        };
        request.route(Route::Conversation);
        self.respond(state);
        request.finish(Status::Completed, Verification::NotApplicable);
        None
    }
}
