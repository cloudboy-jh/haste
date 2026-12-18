//! Questions never get a task, desktop context, tool registry or History entry.
use super::conversation::{classify, Intent};
use super::*;
use crate::agent::model::{ChatMessage, StreamEvent};
use futures_util::{future::BoxFuture, StreamExt};
use std::sync::Weak;

const INSTRUCTIONS: &str = "You are Haste, a developer's voice companion. Answer the spoken question directly in concise plain text, usually under 100 words. Ask a short clarification if needed. You have no tools, screen access or ability to perform actions in this conversation. Never claim to have performed or verified an action. No status prefixes.";
const MEMORY: Duration = Duration::from_secs(180);
const TURN_LIMIT: usize = 3;

#[derive(Default)]
pub(super) struct Answers {
    pending: Option<BoxFuture<'static, Option<(String, String)>>>,
    provider: Option<Weak<dyn ModelClient>>,
    turns: Vec<(String, String)>,
    expires: Option<Instant>,
}

impl Answers {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    fn current(&self, deps: &SessionDeps) -> bool {
        let model = deps.model.read().unwrap();
        matches!((&self.provider, &*model), (Some(previous), Some(model))
            if previous.ptr_eq(&Arc::downgrade(model)))
    }

    fn ask(&mut self, model: Arc<dyn ModelClient>, question: String) {
        self.provider = Some(Arc::downgrade(&model));
        let mut messages = Vec::with_capacity(2 + self.turns.len() * 2);
        messages.push(ChatMessage::system(INSTRUCTIONS));
        for (q, a) in &self.turns {
            messages.push(ChatMessage::user(q));
            messages.push(ChatMessage::assistant(Some(a.clone()), None));
        }
        messages.push(ChatMessage::user(&question));
        // The actor polls this future directly. Dropping it on interruption also
        // drops the provider stream, so a late answer cannot overwrite new input.
        self.pending = Some(Box::pin(async move {
            let text = tokio::time::timeout(Duration::from_secs(45), answer(&*model, messages))
                .await
                .ok()??;
            Some((question, text))
        }));
    }

    pub(super) async fn next(&mut self) -> Option<(String, String)> {
        if let Some(request) = &mut self.pending {
            return request.await;
        }
        if let Some(deadline) = self.expires {
            tokio::time::sleep_until(deadline.into()).await;
            *self = Self::default();
        }
        std::future::pending().await
    }

    pub(super) fn finish(&mut self, turn: Option<(String, String)>, deps: &SessionDeps) -> PillState {
        self.pending = None;
        if !self.current(deps) {
            *self = Self::default();
            return reply("Your provider changed. Ask again.");
        }
        let Some((question, text)) = turn else {
            return reply("I couldn't get an answer. Check your provider in Intelligence.");
        };
        if self.turns.len() == TURN_LIMIT {
            self.turns.remove(0);
        }
        self.turns.push((question, text.clone()));
        self.expires = Some(Instant::now() + MEMORY);
        PillState::Answer { text }
    }
}

async fn answer(model: &dyn ModelClient, messages: Vec<ChatMessage>) -> Option<String> {
    let mut stream = model.chat_stream(messages, Vec::new()).await.ok()?;
    let mut text = String::new();
    while let Some(event) = stream.next().await {
        match event.ok()? {
            StreamEvent::Text(delta) if text.len() + delta.len() <= 16_384 => text.push_str(&delta),
            StreamEvent::Usage(_) => {}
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
        self.answers.pending = None;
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
    pub(super) fn route_speech(&mut self, mut text: String) -> Option<String> {
        if self
            .answers
            .expires
            .is_some_and(|at| at <= Instant::now() || !self.answers.current(&self.deps))
        {
            self.answers = Answers::default();
        }
        let (intent, spoken) = classify(&text, !self.answers.turns.is_empty());
        if spoken.len() != text.len() {
            text = spoken.to_owned();
        }
        let state = match intent {
            Intent::Local(state) => state,
            Intent::Status => {
                let views = self.tasks.views();
                if views.is_empty() {
                    reply("No tasks running.")
                } else {
                    let lines: Vec<_> = views
                        .into_iter()
                        .map(|task| format!("{}: {}", task.title, task.activity))
                        .collect();
                    PillState::Answer { text: lines.join("\n") }
                }
            }
            Intent::Question => {
                let model = self.deps.model.read().unwrap().clone();
                if let Some(model) = model {
                    self.answers.ask(model, text);
                    PillState::Thinking
                } else {
                    reply("Connect a provider in Settings → Intelligence to ask questions.")
                }
            }
            Intent::Command => {
                // Never use the last answer as context for a later action or repeat.
                self.answers = Answers::default();
                return Some(text);
            }
        };
        self.respond(state);
        None
    }
}
