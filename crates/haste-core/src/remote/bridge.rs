//! Only the attached desktop can operate on apps, fields or the signed-in model.
//! A call owns its desktop resources until cancelled or consumed by a subsequent
//! call on the same connection. No AX references or conversation history cross IPC.
use super::command::{self, BraveTabs};
use super::desktop::{self, Access};
use super::{dictation, snapshot, ModelClient, Outcome, SessionCommand, Settings, TaskInfo};
use crate::daemon;
use crate::session::PhoneConversation;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

const CLOSED: &str = "Open Haste on your Mac to use desktop controls.";

#[derive(Serialize, Deserialize)]
pub(crate) struct Request {
    id: u64,
    operation: Option<Operation>,
}

#[derive(Serialize, Deserialize)]
enum Operation {
    Command(String, bool, Access, Option<String>, Option<u64>),
    Speakers(Option<u8>, Option<bool>, Access, Option<String>),
    Prepare,
    Insert(u64, String),
    Snapshot(Option<Vec<u32>>, HashMap<String, String>, bool),
    Tabs,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Response(u64, Reply);

#[derive(Serialize, Deserialize)]
enum Reply {
    Outcome(Outcome, Option<Duration>),
    Prepared(Result<bool, String>),
    Snapshot(Result<Vec<Value>, String>),
    Tabs(BraveTabs),
    Approval(bool),
}

type Return = mpsc::UnboundedSender<Reply>;
type Event = (Request, Option<Return>);
type Port = mpsc::UnboundedSender<Event>;

pub(crate) struct Desktop {
    pub(super) settings: Arc<RwLock<Settings>>,
    port: Mutex<Option<Port>>,
}

pub(crate) struct Connection {
    incoming: mpsc::UnboundedReceiver<Event>,
    pending: HashMap<u64, Return>,
}

impl Connection {
    pub(crate) async fn next(&mut self) -> Option<Request> {
        let (request, reply) = self.incoming.recv().await?;
        if let Some(reply) = reply {
            self.pending.insert(request.id, reply);
        } else {
            self.pending.remove(&request.id);
        }
        Some(request)
    }

    pub(crate) fn deliver(&mut self, Response(id, reply): Response) {
        if let Some(tx) = self.pending.get(&id) {
            let _ = tx.send(reply);
        }
    }
}

pub(super) struct Call {
    id: u64,
    port: Port,
    replies: mpsc::UnboundedReceiver<Reply>,
}

impl Drop for Call {
    fn drop(&mut self) {
        let _ = self.port.send((
            Request {
                id: self.id,
                operation: None,
            },
            None,
        ));
    }
}

#[derive(Default)]
pub(super) struct Conversation(Option<(Call, Instant)>);

impl Conversation {
    pub(super) fn expires(&self) -> Option<Instant> {
        self.0.as_ref().map(|(_, expires)| *expires)
    }
}

impl Desktop {
    pub(crate) fn new(settings: Arc<RwLock<Settings>>) -> Arc<Self> {
        Arc::new(Self {
            settings,
            port: Mutex::new(None),
        })
    }

    pub(crate) fn connect(&self) -> Connection {
        let (port, incoming) = mpsc::unbounded_channel();
        *self.port.lock().unwrap() = Some(port);
        Connection {
            incoming,
            pending: HashMap::new(),
        }
    }

    fn call(&self, operation: Operation) -> Option<Call> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let port = self.port.lock().unwrap().clone()?;
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (tx, replies) = mpsc::unbounded_channel();
        port.send((
            Request {
                id,
                operation: Some(operation),
            },
            Some(tx),
        ))
        .ok()?;
        Some(Call { id, port, replies })
    }

    pub(super) async fn brave_tabs(&self) -> BraveTabs {
        if let Some(mut call) = self.call(Operation::Tabs) {
            if let Some(Reply::Tabs(status)) = call.replies.recv().await {
                return status;
            }
        }
        BraveTabs::Offline
    }

    pub(super) async fn snapshot(
        &self,
        icons: Option<Vec<u32>>,
        players: HashMap<String, String>,
        speakers: bool,
    ) -> Result<Vec<Value>, String> {
        let mut call = self
            .call(Operation::Snapshot(icons, players, speakers))
            .ok_or(CLOSED)?;
        match call.replies.recv().await {
            Some(Reply::Snapshot(result)) => result,
            _ => Err(CLOSED.into()),
        }
    }

    pub(super) async fn prepare(&self) -> Result<Option<Call>, String> {
        let mut call = self.call(Operation::Prepare).ok_or(CLOSED)?;
        match call.replies.recv().await {
            Some(Reply::Prepared(result)) => Ok(result?.then_some(call)),
            _ => Err(CLOSED.into()),
        }
    }

    pub(super) async fn insert(&self, field: Call, text: String) -> Outcome {
        if field.port.is_closed() {
            return Outcome::Blocked("Start dictation again on your Mac.".into());
        }
        let call = self.call(Operation::Insert(field.id, text));
        drop(field);
        Self::finish(call, None, None).await
    }

    pub(super) async fn speakers(
        &self,
        volume: Option<u8>,
        muted: Option<bool>,
        access: Access,
    ) -> Outcome {
        let call = self.call(Operation::Speakers(
            volume,
            muted,
            access,
            daemon::current_id(),
        ));
        Self::finish(call, None, None).await
    }

    pub(super) async fn respond(
        &self,
        memory: &mut Conversation,
        text: String,
        automatic: bool,
        access: Access,
        approval: watch::Sender<bool>,
    ) -> Outcome {
        let previous = memory.0.as_ref().map(|(call, _)| call.id);
        let call = self.call(Operation::Command(
            text,
            automatic,
            access,
            daemon::current_id(),
            previous,
        ));
        memory.0 = None;
        Self::finish(call, Some(memory), Some(approval)).await
    }

    async fn finish(
        call: Option<Call>,
        memory: Option<&mut Conversation>,
        approval: Option<watch::Sender<bool>>,
    ) -> Outcome {
        let Some(mut call) = call else {
            return Outcome::Blocked(CLOSED.into());
        };
        loop {
            match call.replies.recv().await {
                Some(Reply::Approval(value)) => {
                    if let Some(tx) = &approval {
                        tx.send_replace(value);
                    }
                }
                Some(Reply::Outcome(outcome, ttl)) => {
                    if let (Some(memory), Some(ttl)) = (memory, ttl) {
                        memory.0 = Some((call, Instant::now() + ttl));
                    }
                    return outcome;
                }
                _ => {
                    return Outcome::Unknown(
                        "Haste disconnected. Check your Mac before trying again.".into(),
                    )
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn test() -> (Arc<Self>, mpsc::UnboundedReceiver<SessionCommand>) {
        let (local, commands) = desktop::Desktop::test();
        let desktop = Self::new(local.settings.clone());
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let mut connection = desktop.connect();
            let mut worker = Worker::new(Arc::new(local), rt);
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        request = connection.next() => match request {
                            Some(request) => worker.dispatch(request),
                            None => return,
                        },
                        Some(response) = worker.responses.recv() => connection.deliver(response),
                    }
                }
            });
        }
        (desktop, commands)
    }
}

// Desktop side. Dropping the connection cancels every outstanding execution,
// including approval waits, and releases the one-use dictation destination.
enum Resource {
    Memory(PhoneConversation),
    Field(dictation::Target),
}

struct Job {
    task: JoinHandle<()>,
    resource: oneshot::Receiver<Resource>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(crate) struct Worker {
    desktop: Arc<desktop::Desktop>,
    runtime: tokio::runtime::Handle,
    jobs: HashMap<u64, Job>,
    send: mpsc::UnboundedSender<Response>,
    pub(crate) responses: mpsc::UnboundedReceiver<Response>,
}

#[derive(Clone)]
pub(crate) struct Client(Arc<desktop::Desktop>, tokio::runtime::Handle);

impl Client {
    pub(crate) fn new(
        tasks: watch::Receiver<Vec<TaskInfo>>,
        commands: mpsc::UnboundedSender<SessionCommand>,
        model: Arc<RwLock<Option<Arc<dyn ModelClient>>>>,
        settings: Arc<RwLock<Settings>>,
    ) -> Self {
        Self(
            Arc::new(desktop::Desktop {
                tasks,
                commands,
                model,
                settings,
            }),
            tokio::runtime::Handle::current(),
        )
    }

    pub(crate) fn worker(&self) -> Worker {
        Worker::new(self.0.clone(), self.1.clone())
    }
}

impl Worker {
    fn new(desktop: Arc<desktop::Desktop>, runtime: tokio::runtime::Handle) -> Self {
        let (send, responses) = mpsc::unbounded_channel();
        Self {
            desktop,
            runtime,
            jobs: HashMap::new(),
            send,
            responses,
        }
    }

    pub(crate) fn dispatch(&mut self, Request { id, operation }: Request) {
        let Some(operation) = operation else {
            self.jobs.remove(&id);
            return;
        };
        // Take the prior resource synchronously before the following release frame.
        let resource = match &operation {
            Operation::Command(_, _, _, _, Some(key)) | Operation::Insert(key, _) => self
                .jobs
                .get_mut(key)
                .and_then(|job| job.resource.try_recv().ok()),
            _ => None,
        };
        let (retain, retained) = oneshot::channel();
        let desktop = self.desktop.clone();
        let send = self.send.clone();
        let task = self.runtime.spawn(async move {
            let reply = match operation {
                Operation::Tabs => Reply::Tabs(desktop.brave_tabs().await),
                Operation::Snapshot(icons, players, speakers) => {
                    let tasks = desktop.tasks.borrow().clone();
                    Reply::Snapshot(tokio::task::spawn_blocking(move || snapshot::frames(tasks, icons, players, speakers)).await.unwrap_or_else(|_| Err("Could not read the Mac.".into())))
                }
                Operation::Prepare => Reply::Prepared(dictation::prepare().await.map(|target| {
                    target.is_some_and(|target| retain.send(Resource::Field(target)).is_ok())
                })),
                Operation::Insert(_, text) => {
                    let outcome = match resource {
                        Some(Resource::Field(target)) => dictation::insert(target, text).await,
                        _ => Outcome::Blocked("Start dictation again with a text field selected on your Mac.".into()),
                    };
                    Reply::Outcome(outcome, None)
                }
                Operation::Speakers(volume, muted, access, ticket) => {
                    let outcome = match command::Request::speakers(volume, muted) {
                        Some(request) if request.allowed(access) => daemon::with_ticket(ticket, command::execute(request)).await,
                        Some(_) => Outcome::Blocked("Enable Remote controls on your Mac.".into()),
                        None => Outcome::Blocked("Invalid speaker adjustment.".into()),
                    };
                    Reply::Outcome(outcome, None)
                }
                Operation::Command(text, automatic, access, ticket, _) => {
                    let mut memory = match resource {
                        Some(Resource::Memory(memory)) => memory,
                        _ => PhoneConversation::default(),
                    };
                    let (approval, mut updates) = watch::channel(false);
                    let outcome = {
                        let run = daemon::with_ticket(ticket, desktop.respond(&mut memory, text, automatic, access, approval));
                        tokio::pin!(run);
                        loop {
                            tokio::select! {
                                outcome = &mut run => break outcome,
                                changed = updates.changed() => {
                                    if changed.is_err() { break run.await; }
                                    let _ = send.send(Response(id, Reply::Approval(*updates.borrow_and_update())));
                                }
                            }
                        }
                    };
                    let ttl = memory.expires().map(|at| at.saturating_duration_since(Instant::now()));
                    if ttl.is_some() { let _ = retain.send(Resource::Memory(memory)); }
                    Reply::Outcome(outcome, ttl)
                }
            };
            let _ = send.send(Response(id, reply));
        });
        self.jobs.insert(
            id,
            Job {
                task,
                resource: retained,
            },
        );
    }
}
