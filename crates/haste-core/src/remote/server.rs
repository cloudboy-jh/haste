//! A single owner serializes authorization, revocation and request admission.
//! Handshakes can run concurrently, but no socket task can dispatch a command.
mod activity;
#[cfg(target_os = "macos")]
mod alerts;
#[cfg(target_os = "macos")]
mod profile;
mod store;
mod transport;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
use super::bridge::{Call, Conversation, Desktop};
#[cfg(target_os = "macos")]
use super::command::BraveTabs;
#[cfg(target_os = "macos")]
use super::desktop::Access;
use super::{Control, Device, Outcome, Status};
use crate::daemon::{self, State};
use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
#[cfg(target_os = "macos")]
pub(super) use store::keychain;
use store::{Identity, Store};
use subtle::ConstantTimeEq;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::{sleep_until, Instant};
use transport::{Endpoint, Peer, Request};
use uuid::Uuid;

const PAIRING_WINDOW: Duration = Duration::from_secs(120);
const MAX_HANDSHAKES: usize = 12;
type Result<T, E = &'static str> = std::result::Result<T, E>;

enum Input {
    Command {
        text: String,
        automatic: bool,
    },
    #[cfg(target_os = "macos")]
    Dictate(String),
    DirectWork(activity::Direction),
    #[cfg(target_os = "macos")]
    Speakers {
        volume: Option<u8>,
        muted: Option<bool>,
    },
}

impl Input {
    fn activity(&self, id: Uuid) -> Option<daemon::Request> {
        let kind = match self {
            Self::DirectWork(_) => "direct_work",
            // Windows readings and media controls don't create tasks.
            #[cfg(windows)]
            Self::Command { .. } => return None,
            // Older phones sent explicit dictation inside a command frame.
            #[cfg(target_os = "macos")]
            Self::Command { text, .. } if crate::session::dictated(text).is_some() => return None,
            #[cfg(target_os = "macos")]
            Self::Dictate(_) => return None,
            #[cfg(target_os = "macos")]
            Self::Command { .. } => "command",
            #[cfg(target_os = "macos")]
            Self::Speakers { .. } => "speakers",
        };
        Some(daemon::phone(id, kind))
    }
}

#[cfg(target_os = "macos")]
struct Preparing {
    id: Uuid,
    capture: BoxFuture<'static, Result<Option<Call>, String>>,
}

#[cfg(target_os = "macos")]
struct Prepared {
    id: Uuid,
    expires: Instant,
    target: Call,
}

#[cfg(target_os = "macos")]
struct ProfileRead {
    id: Option<String>,
    task: tokio::task::JoinHandle<Result<Value, String>>,
}

// The phone must be able to direct a task while its original command is
// pending. Each request owns a distinct replay ID, future and receipt.
struct Direct {
    id: Uuid,
    #[cfg(target_os = "macos")]
    follow_up: Option<(String, String)>,
    activity: Option<daemon::Request>,
    execution: BoxFuture<'static, Outcome>,
}

#[cfg(target_os = "macos")]
struct Running {
    id: Uuid,
    activity: Option<daemon::Request>,
    approval: watch::Receiver<bool>,
    plan_updates: Option<activity::Updates>,
    execution: BoxFuture<'static, (Outcome, Conversation)>,
}

pub(super) async fn run(
    controls: mpsc::UnboundedReceiver<Control>,
    state: watch::Sender<Status>,
    #[cfg(target_os = "macos")] desktop: Arc<Desktop>,
    #[cfg(windows)] desktop: Arc<std::sync::RwLock<crate::storage::Settings>>,
) {
    if std::env::var_os("HASTE_PREVIEW").is_some() {
        return;
    }
    match Store::open().and_then(|store| Server::new(store, desktop)) {
        Ok(server) => server.serve(controls, state).await,
        Err(error) => state.send_modify(|s| s.error = Some(error.into())),
    }
}

struct Candidate {
    device: Device,
    mac_confirmed: bool,
    phone_confirmed: bool,
}

fn respond(
    work: String,
    revision: String,
    action: String,
    text: String,
) -> BoxFuture<'static, Result<String, String>> {
    Box::pin(daemon::feed::respond(
        crate::trace::Source::Phone,
        work,
        revision,
        action,
        text,
    ))
}

struct Server {
    store: Store,
    status: Status,
    publish: fn(Identity) -> Result<Endpoint>,
    endpoint: Option<Endpoint>,
    handshakes: JoinSet<Option<(Peer, Request)>>,
    peer: Option<Peer>,
    deadline: Option<Instant>,
    candidate: Option<Candidate>,
    trust: Option<[u8; 32]>,
    activity: Option<activity::Subscription>,
    subscribe_activity: Box<dyn Fn() -> activity::Updates + Send>,
    respond: activity::Respond,
    read_answer: fn(activity::AnswerTarget) -> activity::AnswerRead,
    directing: Option<Direct>,
    last_direction: Option<(Uuid, Outcome)>,
    latest: Option<(Uuid, Outcome)>,
    #[cfg(windows)]
    settings: Arc<std::sync::RwLock<crate::storage::Settings>>,
    #[cfg(target_os = "macos")]
    desktop: Arc<Desktop>,
    #[cfg(target_os = "macos")]
    conversation: Conversation,
    #[cfg(target_os = "macos")]
    tabs: Option<watch::Receiver<BraveTabs>>,
    #[cfg(target_os = "macos")]
    alerts: Option<alerts::Monitor>,
    #[cfg(target_os = "macos")]
    inventory: Option<tokio::task::JoinHandle<Result<Vec<Value>, String>>>,
    #[cfg(target_os = "macos")]
    read_profile: fn() -> Result<Value, String>,
    #[cfg(target_os = "macos")]
    profile: Option<ProfileRead>,
    #[cfg(target_os = "macos")]
    attachments: std::vec::IntoIter<Value>,
    #[cfg(target_os = "macos")]
    next_capture: Instant,
    #[cfg(target_os = "macos")]
    preparing: Option<Preparing>,
    #[cfg(target_os = "macos")]
    prepared: Option<Prepared>,
    #[cfg(target_os = "macos")]
    running: Option<Running>,
}

#[cfg(target_os = "macos")]
impl Server {
    fn new(store: Store, desktop: Arc<Desktop>) -> Result<Self> {
        Ok(Self {
            status: store.load()?,
            store,
            publish: |identity| {
                let simulator =
                    std::env::var_os("HASTE_INSTANCE").map(|_| c"Haste Dev (Simulator)");
                Endpoint::publish(identity, simulator)
            },
            endpoint: None,
            handshakes: JoinSet::new(),
            peer: None,
            deadline: None,
            candidate: None,
            trust: None,
            desktop,
            conversation: Conversation::default(),
            tabs: None,
            activity: None,
            alerts: None,
            subscribe_activity: Box::new(daemon::feed::subscribe),
            respond,
            read_answer: activity::read_answer,
            inventory: None,
            read_profile: profile::read,
            profile: None,
            attachments: Default::default(),
            next_capture: Instant::now(),
            preparing: None,
            prepared: None,
            running: None,
            directing: None,
            last_direction: None,
            latest: None,
        })
    }

    async fn serve(
        mut self,
        mut controls: mpsc::UnboundedReceiver<Control>,
        state: watch::Sender<Status>,
    ) {
        if self.status.enabled && self.endpoint.is_none() {
            self.status.enabled = false;
            if let Err(message) = self.enable(true).await {
                self.status.error = Some(message.into());
            }
        }
        loop {
            if *state.borrow() != self.status {
                state.send_replace(self.status.clone());
            }
            // Controls take precedence over queued network input. An ordinary
            // disconnect drops the peer, not the execution or its result.
            let expires = self.conversation.expires();
            let review_plans = self.alerts.is_some() && self.review_plans();
            let result = tokio::select! {
                biased;
                control = controls.recv() => {
                    let Some(control) = control else { return };
                    self.control(control).await
                }
                _ = async { sleep_until(self.deadline.unwrap()).await }, if self.deadline.is_some() => {
                    self.cancel_pairing();
                    Err("Pairing expired. Start pairing again on the Mac.")
                }
                _ = async { sleep_until(expires.unwrap().into()).await }, if expires.is_some() => {
                    self.conversation = Conversation::default();
                    if matches!(self.latest, Some((_, Outcome::Answer(_) | Outcome::Chat { .. }))) {
                        self.latest = None;
                    }
                    Ok(())
                }
                _ = async { sleep_until(self.prepared.as_ref().unwrap().expires).await }, if self.prepared.is_some() => {
                    self.prepared = None;
                    Ok(())
                }
                capture = async { self.preparing.as_mut().unwrap().capture.as_mut().await }, if self.preparing.is_some() => {
                    let id = self.preparing.take().unwrap().id;
                    let reply = self.finish_preparation(id, capture);
                    if self.peer.as_mut().unwrap().reply(reply).await {
                        Ok(())
                    } else {
                        self.disconnect()
                    }
                }
                outcome = async { self.directing.as_mut().unwrap().execution.as_mut().await }, if self.directing.is_some() => {
                    self.finish_direction(outcome);
                    Ok(())
                }
                (outcome, conversation) = async { self.running.as_mut().unwrap().execution.as_mut().await }, if self.running.is_some() => {
                    self.complete(outcome, conversation);
                    Ok(())
                }
                changed = async { self.tabs.as_mut().unwrap().changed().await }, if self.tabs.is_some() => {
                    let status = if changed.is_ok() {
                        *self.tabs.as_mut().unwrap().borrow_and_update()
                    } else {
                        self.tabs = None;
                        BraveTabs::Offline
                    };
                    let frame = json!({"type":"braveTabs", "braveTabs":status});
                    if self.peer.as_mut().unwrap().reply(frame).await {
                        Ok(())
                    } else {
                        self.disconnect()
                    }
                }
                result = async { (&mut self.profile.as_mut().unwrap().task).await }, if self.profile.is_some() => {
                    let Some(id) = self.profile.take().unwrap().id else { continue };
                    let mut frame = json!({"type":"profile", "id":id});
                    match result {
                        Ok(Ok(data)) => frame["profile"] = data,
                        Ok(Err(message)) => frame["message"] = message.into(),
                        Err(_) => frame["message"] = profile::UNAVAILABLE.into(),
                    }
                    if self.peer.as_mut().unwrap().reply(frame).await {
                        Ok(())
                    } else {
                        self.disconnect()
                    }
                }
                reply = async { self.inventory.as_mut().unwrap().await }, if self.inventory.is_some() => {
                    self.inventory = None;
                    self.attachments = reply
                        .unwrap_or_else(|_| Err("Could not read the Mac.".into()))
                        .unwrap_or_else(|message| vec![json!({"type":"snapshot","message":message})])
                        .into_iter();
                    Ok(())
                }
                // Yield to revocation between attachments, not only after the batch.
                _ = std::future::ready(()), if self.attachments.len() > 0 => {
                    let frame = self.attachments.next().unwrap();
                    if self.peer.as_mut().unwrap().reply(frame).await {
                        Ok(())
                    } else {
                        self.disconnect()
                    }
                }
                request = async { self.peer.as_mut().unwrap().read().await }, if self.peer.is_some() => {
                    match request {
                        Some(request) => self.request(request).await,
                        None => self.disconnect(),
                    }
                }
                event = async { self.activity.as_mut().unwrap().next().await }, if self.activity.is_some() => {
                    self.send_activity(event, &mut controls).await
                }
                result = async { self.alerts.as_mut().unwrap().next(&mut self.store, review_plans).await }, if self.alerts.is_some() => {
                    match result {
                        Ok(()) => Ok(()),
                        Err(message) => {
                            self.end_alerts();
                            Err(message)
                        }
                    }
                }
                hello = self.handshakes.join_next(), if !self.handshakes.is_empty() => {
                    if let Some(Ok(Some((peer, request)))) = hello {
                        self.hello(peer, request).await
                    } else { Ok(()) }
                }
                connection = async { self.endpoint.as_mut().unwrap().accept().await },
                    if self.endpoint.is_some() && self.handshakes.len() < MAX_HANDSHAKES => {
                    self.accept(connection)
                }
            };
            if let Err(error) = result {
                self.status.error = Some(error.into());
            }
        }
    }

    fn finish_preparation(&mut self, id: Uuid, capture: Result<Option<Call>, String>) -> Value {
        let mut reply = json!({"type":"prepared","id":id.to_string()});
        match capture {
            Ok(Some(target)) => {
                self.prepared = Some(Prepared {
                    id,
                    target,
                    expires: Instant::now() + Duration::from_secs(180),
                })
            }
            Ok(None) => {
                // Older phones require a message to distinguish this from a ready field.
                reply["message"] = "No text field selected on your Mac.".into();
                reply["noField"] = true.into();
            }
            Err(message) => reply["message"] = message.into(),
        }
        reply
    }
}

impl Server {
    fn finish_direction(&mut self, outcome: Outcome) {
        let direction = self.directing.take().unwrap();
        #[cfg(target_os = "macos")]
        if let (Outcome::Verified(_), Some((work, revision)), Some(monitor)) =
            (&outcome, direction.follow_up, &mut self.alerts)
        {
            monitor.followed(&work, &revision);
        }
        let state = match outcome {
            Outcome::Verified(_) => State::Completed,
            Outcome::Blocked(_) => State::Blocked,
            _ => State::Unknown,
        };
        self.record(direction.id, direction.activity, state);
        self.last_direction = Some((direction.id, outcome));
    }

    async fn send_activity(
        &mut self,
        event: activity::Event,
        controls: &mut mpsc::UnboundedReceiver<Control>,
    ) -> Result<()> {
        let snapshot = match (event, &self.status.device) {
            (activity::Event::Answer(frame), Some(device))
                if device.activity && device.agent_answers =>
            {
                Peer::encode(frame).ok_or(activity::UNAVAILABLE)
            }
            (activity::Event::Snapshot(true), Some(device)) if device.activity => {
                let plans = self.review_plans();
                self.activity
                    .as_mut()
                    .unwrap()
                    .snapshot(device.direct, plans)
            }
            _ => {
                self.activity = None;
                Err(activity::UNAVAILABLE)
            }
        };
        // Revocation takes precedence even mid-write. Never reuse a partial stream.
        let peer = self.peer.as_mut().unwrap();
        tokio::select! {
            biased;
            control = controls.recv() => {
                let disconnected = self.disconnect();
                let Some(control) = control else { return disconnected };
                self.control(control).await.and(disconnected)
            }
            sent = async {
                match snapshot {
                    Ok(bytes) => peer.send(bytes).await,
                    Err(message) => peer.reply(activity::message(message)).await,
                }
            } => if sent { Ok(()) } else { self.disconnect() },
        }
    }

    fn accept(&mut self, connection: std::io::Result<tokio::net::TcpStream>) -> Result<()> {
        match connection {
            Ok(stream) => {
                let tls = self.endpoint.as_ref().unwrap().tls.clone();
                self.handshakes.spawn(Peer::hello(tls, stream));
                Ok(())
            }
            // A racing IPv4 or IPv6 connection can be abandoned before accept.
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                Ok(())
            }
            Err(e) => {
                eprintln!("Haste: iPhone listener: {e}");
                self.disable().and(Err(
                    "Could not accept iPhone connections. Enable sharing again.",
                ))
            }
        }
    }

    async fn control(&mut self, control: Control) -> Result<()> {
        self.status.error = None;
        match control {
            Control::Enable => self.enable(false).await?,
            Control::Disable => self.disable()?,
            Control::StartPairing => {
                #[cfg(windows)]
                if !self.status.enabled {
                    return Err("Turn on Share this PC before pairing.");
                }
                if self.status.device.is_some() {
                    return Err("Forget the paired iPhone before pairing another.");
                }
                self.enable(false).await?;
                self.cancel_pairing();
                self.handshakes = JoinSet::new();
                self.status.pairing = true;
                self.deadline = Some(Instant::now() + PAIRING_WINDOW);
            }
            Control::CancelPairing => self.cancel_pairing(),
            Control::Confirm(code) => {
                if self.status.code.as_ref() == Some(&code) {
                    if let Some(candidate) = &mut self.candidate {
                        candidate.mac_confirmed = true;
                        self.finish_pairing().await?;
                    }
                }
            }
            Control::Revoke => self.revoke().await?,
            grant => {
                let Some(device) = &mut self.status.device else {
                    return Ok(());
                };
                let mut next = device.clone();
                match grant {
                    #[cfg(windows)]
                    Control::SetUptime(allow) => next.uptime = allow,
                    #[cfg(windows)]
                    Control::SetSystemInfo(allow) => next.system_info = allow,
                    #[cfg(windows)]
                    Control::SetMedia(allow) => next.media = allow,
                    #[cfg(windows)]
                    Control::SetOmpReplies(true) if !next.direct => {
                        return Err("Enable Direct work before OMP replies.");
                    }
                    #[cfg(windows)]
                    Control::SetOmpReplies(allow) => next.omp_replies = allow,
                    #[cfg(target_os = "macos")]
                    Control::SetAccess(grant) => next.expanded = grant,
                    #[cfg(target_os = "macos")]
                    Control::SetIntelligence(grant) => next.intelligence = grant,
                    #[cfg(target_os = "macos")]
                    Control::SetApps(grant) => next.apps = grant,
                    #[cfg(target_os = "macos")]
                    Control::SetDictation(grant) => next.dictation = grant,
                    #[cfg(target_os = "macos")]
                    Control::SetProfile(grant) => next.profile = grant,
                    Control::SetActivity(grant) => {
                        next.activity = grant;
                        next.file_names &= grant;
                        next.agent_answers &= grant;
                        next.direct &= grant;
                        next.review_plans &= grant;
                    }
                    Control::SetFileNames(true) if !next.activity => {
                        return Err("Enable View Activity before sharing file names.");
                    }
                    Control::SetFileNames(grant) => next.file_names = grant,
                    Control::SetAgentAnswers(true) if !next.activity => {
                        return Err("Enable View Activity before sharing agent answers.");
                    }
                    Control::SetAgentAnswers(grant) => next.agent_answers = grant,
                    Control::SetDirect(true) if !next.activity => {
                        return Err("Enable View Activity before Direct work.");
                    }
                    Control::SetDirect(grant) => {
                        next.direct = grant;
                        next.review_plans &= grant;
                    }
                    #[cfg(target_os = "macos")]
                    Control::SetReviewPlans(true) if !next.direct => {
                        return Err("Enable Direct work before Review plans.");
                    }
                    #[cfg(target_os = "macos")]
                    Control::SetReviewPlans(grant) => next.review_plans = grant,
                    #[cfg(target_os = "macos")]
                    Control::EnableReviewPlansWithPrerequisites => {
                        next.activity = true;
                        next.direct = true;
                        next.review_plans = true;
                    }
                    _ => unreachable!(),
                }
                #[cfg(windows)]
                if !next.direct {
                    next.omp_replies = false;
                }
                if next != *device {
                    if let Err(error) = self.store.remember(&next) {
                        // Don't keep serving the previous authority if the Mac
                        // couldn't save a revocation.
                        let _ = self.disable();
                        return Err(error);
                    }
                    *device = next;
                    #[cfg(target_os = "macos")]
                    if !device.activity {
                        self.end_alerts();
                    } else if let Some(monitor) = &mut self.alerts {
                        monitor.set_direct(device.direct);
                    }
                    self.clear_requests();
                    self.disconnect()?;
                }
            }
        }
        Ok(())
    }

    async fn enable(&mut self, restoring: bool) -> Result<()> {
        if self.endpoint.is_none() {
            let identity = self.store.identity(restoring).await?;
            self.status.device = self.store.load()?.device;
            self.trust = if self.status.device.is_some() {
                Some(self.store.trust(restoring).await?)
            } else {
                None
            };
            let endpoint = (self.publish)(identity)?;
            if !restoring {
                self.store.enable(true)?;
            }
            self.endpoint = Some(endpoint);
            self.status.enabled = true;
            #[cfg(target_os = "macos")]
            if self.activity_access() {
                if let Err(message) = self.restore_alerts().await {
                    self.status.error = Some(message.into());
                }
            }
        }
        Ok(())
    }

    fn clear_requests(&mut self) {
        if let Some(direction) = self.directing.take() {
            self.record(direction.id, direction.activity, State::Cancelled);
        }
        self.last_direction = None;
        self.latest = None;
        #[cfg(target_os = "macos")]
        {
            if let Some(running) = self.running.take() {
                self.record(running.id, running.activity, State::Cancelled);
            }
            self.conversation = Conversation::default();
        }
    }

    fn disable(&mut self) -> Result<()> {
        #[cfg(target_os = "macos")]
        self.end_alerts();
        self.endpoint = None;
        self.trust = None;
        self.handshakes = JoinSet::new();
        self.clear_requests();
        self.status.enabled = false;
        self.cancel_pairing();
        let disconnected = self.disconnect();
        self.store.enable(false)?;
        disconnected
    }

    async fn revoke(&mut self) -> Result<()> {
        #[cfg(target_os = "macos")]
        self.end_alerts();
        self.drop_peer_state();
        self.trust = None;
        self.peer = None;
        self.handshakes = JoinSet::new();
        self.clear_requests();
        self.cancel_pairing();
        if let Some(device) = &mut self.status.device {
            device.connected = false;
        }
        if let Err(error) = self.store.forget().await {
            let _ = self.disable();
            return Err(error);
        }
        self.status.device = None;
        Ok(())
    }

    fn cancel_pairing(&mut self) {
        if self.candidate.take().is_some() {
            self.peer = None;
        }
        self.status.pairing = false;
        self.status.code = None;
        self.deadline = None;
    }

    fn disconnect(&mut self) -> Result<()> {
        self.drop_peer_state();
        self.peer = None;
        if self.candidate.is_some() {
            self.cancel_pairing();
            return Err("The iPhone disconnected before pairing finished.");
        }
        if let Some(device) = &mut self.status.device {
            if device.connected {
                device.connected = false;
                device.last_seen = now();
                self.store.seen(device.last_seen)?;
            }
        }
        Ok(())
    }

    async fn hello(&mut self, mut peer: Peer, request: Request) -> Result<()> {
        match request {
            Request::Pair { name, model, nonce } => {
                if !self.status.pairing || self.candidate.is_some() || self.status.device.is_some()
                {
                    peer.reject(
                        "Choose Pair iPhone in Haste → Settings → Devices on your computer.",
                    )
                    .await;
                    return Ok(());
                }
                if !valid_label(&name)
                    || !valid_label(&model)
                    || nonce.len() != 64
                    || !nonce
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                {
                    peer.reject("Invalid iPhone pairing details.").await;
                    return Ok(());
                }
                if peer.reply(json!({"type":"compare"})).await {
                    self.status.code = Some(self.endpoint.as_ref().unwrap().code(&nonce));
                    self.candidate = Some(Candidate {
                        device: Device {
                            name,
                            model,
                            ..Device::default()
                        },
                        mac_confirmed: false,
                        phone_confirmed: false,
                    });
                    self.peer = Some(peer);
                }
            }
            Request::Auth { token } => {
                let digest = Sha256::digest(token.as_bytes());
                if !self
                    .trust
                    .is_some_and(|hash| bool::from(hash.ct_eq(digest.as_slice())))
                {
                    peer.reply(json!({"type":"error", "code":"unauthorized",
                        "message":"This iPhone is no longer paired. Pair again on your computer."}))
                        .await;
                    return Ok(());
                }
                let ready = capabilities(
                    "ready",
                    self.status.device.as_ref().unwrap(),
                    #[cfg(target_os = "macos")]
                    self.review_plans(),
                );
                if peer.reply(ready).await {
                    self.drop_peer_state();
                    self.peer = Some(peer);
                    let device = self.status.device.as_mut().unwrap();
                    device.connected = true;
                    device.last_seen = now();
                    self.store.seen(device.last_seen)?;
                }
            }
            _ => peer.reject("Pair or authenticate first.").await,
        }
        Ok(())
    }

    async fn finish_pairing(&mut self) -> Result<()> {
        let Some(candidate) = &self.candidate else {
            return Ok(());
        };
        if !candidate.mac_confirmed || !candidate.phone_confirmed {
            return Ok(());
        }
        if self.deadline.is_none_or(|end| Instant::now() >= end) {
            self.cancel_pairing();
            return Err("Pairing expired. Start pairing again on your computer.");
        }
        let mut device = self.candidate.take().unwrap().device;
        self.cancel_pairing();
        let mut peer = self.peer.take().unwrap();
        let mut random = [0; 32];
        getrandom::fill(&mut random).map_err(|_| "Could not create a secure pairing.")?;
        use std::fmt::Write;
        let mut token = String::with_capacity(64);
        for byte in random {
            write!(token, "{byte:02x}").unwrap();
        }
        let digest = Sha256::digest(token.as_bytes()).into();
        device.last_seen = now();
        if let Err(error) = self.store.pair(&digest, &device).await {
            peer.reject(error).await;
            return Err(error);
        }
        self.trust = Some(digest);
        let mut paired = capabilities(
            "paired",
            &device,
            #[cfg(target_os = "macos")]
            false,
        );
        paired["token"] = token.into();
        device.connected = peer.reply(paired).await;
        if device.connected {
            self.peer = Some(peer);
        }
        self.status.device = Some(device);
        Ok(())
    }
}

#[cfg(target_os = "macos")]
impl Server {
    fn profile_access(&self) -> bool {
        self.status.device.as_ref().is_some_and(|d| d.profile)
    }

    fn review_plans(&self) -> bool {
        self.status.device.as_ref().is_some_and(|device| {
            device.activity
                && device.direct
                && device.review_plans
                && self.desktop.settings.read().unwrap().approval_policy
                    != crate::storage::ApprovalPolicy::Strict
        })
    }

    fn access(&self) -> Access {
        self.status
            .device
            .as_ref()
            .map_or_else(Access::default, |device| Access {
                expanded: device.expanded,
                intelligence: device.intelligence,
                review_plans: self.review_plans(),
                apps: device.apps,
                dictation: device.dictation,
                brave_tabs: self
                    .tabs
                    .as_ref()
                    .map(|tabs| *tabs.borrow() == BraveTabs::Ready),
            })
    }

    // Older apps reject unexpected frames. Only start after an authenticated
    // subscription, independent of inventory access and command execution.
    fn watch_tabs(&mut self) {
        if self.tabs.is_some() {
            return;
        }
        let (tx, rx) = watch::channel(BraveTabs::Offline);
        self.tabs = Some(rx);
        let desktop = self.desktop.clone();
        tokio::spawn(async move {
            while tx.send(desktop.brave_tabs().await).is_ok() {
                tokio::select! {
                    _ = tx.closed() => break,
                    _ = tokio::time::sleep(Duration::from_secs(5)) => (),
                }
            }
        });
    }

    fn drop_peer_state(&mut self) {
        // A replacement connection cannot inherit a subscription, field or draft.
        self.tabs = None;
        self.activity = None;
        self.preparing = None;
        self.prepared = None;
        self.attachments = Default::default();
        // A started blocking read cannot be aborted. Drain it without sending
        // its result, keeping at most one read in flight across reconnects.
        if let Some(read) = &mut self.profile {
            read.id = None;
            read.task.abort();
        }
        if let Some(capture) = self.inventory.take() {
            capture.abort();
        }
    }
}

impl Server {
    async fn request(&mut self, request: Request) -> Result<()> {
        if let Some(candidate) = &mut self.candidate {
            if matches!(request, Request::Confirm) {
                candidate.phone_confirmed = true;
                return self.finish_pairing().await;
            }
            self.peer
                .as_mut()
                .unwrap()
                .reject("Confirm pairing first.")
                .await;
            return self.disconnect();
        }
        if matches!(request, Request::Forget) {
            let mut peer = self.peer.take().unwrap();
            if let Err(error) = self.revoke().await {
                peer.reject(error).await;
                return Err(error);
            }
            peer.reply(json!({"type":"forgotten"})).await;
            return Ok(());
        }
        let reply = match request {
            #[cfg(target_os = "macos")]
            Request::WatchTabs => {
                self.watch_tabs();
                return Ok(());
            }
            #[cfg(target_os = "macos")]
            Request::Push {
                version,
                token,
                live_ids,
            } => Some(self.register_alerts(version, token, &live_ids).await),
            #[cfg(target_os = "macos")]
            Request::WorkLive {
                version,
                id,
                token,
                work,
                revision,
            } => {
                let result = self.work_live(version, &id, token, work, revision);
                Some(
                    json!({"type":"work_live", "liveVersion":alerts::LIVE_VERSION,
                    "id":id, "enabled":result.is_ok(), "message":result.err()}),
                )
            }
            #[cfg(target_os = "macos")]
            Request::WatchWorkers {
                version,
                work,
                revision,
            } => {
                let message = self.watch_workers(version, &work, &revision).map_or_else(
                    |error| error,
                    |()| "You’ll be notified when these workers finish.",
                );
                Some(
                    json!({"type":"watch_workers", "pushVersion":alerts::VERSION,
                    "work":work, "revision":revision, "message":message}),
                )
            }
            Request::WatchActivity { version } => {
                if version != activity::VERSION {
                    self.activity = None;
                    Some(activity::message(
                        "Unsupported Activity version. Update Haste on both devices.",
                    ))
                } else if !self.status.device.as_ref().is_some_and(|d| d.activity) {
                    Some(activity::message(
                        "Enable View Activity in Haste → Settings → Devices on the connected computer.",
                    ))
                } else {
                    if self.activity.is_none() {
                        self.activity = Some(activity::Subscription::new(
                            (self.subscribe_activity)(),
                            self.status.device.as_ref().is_some_and(|d| d.file_names),
                            #[cfg(windows)]
                            self.status.device.as_ref().is_some_and(|d| d.omp_replies),
                        ));
                    }
                    return Ok(());
                }
            }
            Request::UnwatchActivity {
                version: activity::VERSION,
                id,
            } => {
                self.activity = None;
                // A notification tap needs a stream barrier: an old heartbeat
                // may already have been sent when the tap reached the Mac.
                let Some(id) = id else { return Ok(()) };
                Some(json!({"type":"unwatch_activity","id":id}))
            }
            Request::ReadAnswer { version, target } => {
                let allowed = version == activity::VERSION
                    && self
                        .status
                        .device
                        .as_ref()
                        .is_some_and(|d| d.activity && d.agent_answers);
                match self.activity.as_mut() {
                    Some(stream) if allowed => match stream.read_answer(target, self.read_answer) {
                        Some(frame) => Some(frame),
                        None => return Ok(()),
                    },
                    _ => Some(target.frame(None)),
                }
            }
            Request::DirectWork { id, direction } => {
                self.answer(&id, Some(Input::DirectWork(direction)))
            }
            #[cfg(target_os = "macos")]
            Request::Discard { id } => {
                let id = Uuid::parse_str(&id).map_err(|_| "Invalid dictation ID.")?;
                if self.preparing.as_ref().is_some_and(|p| p.id == id) {
                    self.preparing = None;
                }
                if self.prepared.as_ref().is_some_and(|p| p.id == id) {
                    self.prepared = None;
                }
                return Ok(());
            }
            #[cfg(target_os = "macos")]
            Request::Prepare { id } => {
                let key = Uuid::parse_str(&id).map_err(|_| "Invalid dictation ID.")?;
                self.prepared = None;
                self.preparing = None;
                if !self.access().dictation || self.running.is_some() {
                    let message = if self.running.is_some() {
                        "Wait for the current request to finish."
                    } else {
                        "Enable Dictation in Haste → Settings → Devices → Advanced access on your Mac."
                    };
                    Some(json!({"type":"prepared","id":id,"message":message}))
                } else {
                    let desktop = self.desktop.clone();
                    self.preparing = Some(Preparing {
                        id: key,
                        capture: Box::pin(async move {
                            tokio::time::timeout(Duration::from_secs(5), desktop.prepare())
                                .await
                                .unwrap_or_else(|_| {
                                    Err("The Mac took too long to check the text field.".into())
                                })
                        }),
                    });
                    return Ok(());
                }
            }
            Request::Command {
                id,
                text,
                automatic,
            } => self.answer(&id, Some(Input::Command { text, automatic })),
            #[cfg(target_os = "macos")]
            Request::Dictate { id, text } => self.answer(&id, Some(Input::Dictate(text))),
            #[cfg(target_os = "macos")]
            Request::Speakers { id, volume, muted } => {
                self.answer(&id, Some(Input::Speakers { volume, muted }))
            }
            Request::Lookup { id } => self.answer(&id, None),
            #[cfg(target_os = "macos")]
            Request::Profile { id } => {
                if Uuid::parse_str(&id).is_err() {
                    None
                } else if !self.profile_access() {
                    Some(json!({"type":"profile", "id":id,
                        "message":"Enable Profile in Haste → Settings → Devices → Advanced access on your Mac."}))
                } else if self.profile.is_some() {
                    Some(json!({"type":"profile", "id":id,
                        "message":"Profile is already loading. Try again in a moment."}))
                } else {
                    self.profile = Some(ProfileRead {
                        id: Some(id),
                        task: tokio::task::spawn_blocking(self.read_profile),
                    });
                    return Ok(());
                }
            }
            #[cfg(target_os = "macos")]
            Request::Snapshot {
                icons,
                players,
                read_speakers,
            } if self.access().expanded => {
                if self.inventory.is_none() {
                    let desktop = self.desktop.clone();
                    let earliest = self.next_capture;
                    self.next_capture = Instant::now().max(earliest) + Duration::from_secs(1);
                    self.inventory = Some(tokio::spawn(async move {
                        sleep_until(earliest).await;
                        desktop.snapshot(icons, players, read_speakers).await
                    }));
                }
                return Ok(());
            }
            #[cfg(target_os = "macos")]
            Request::Snapshot { .. } => Some(
                json!({"type":"snapshot","message":"Enable Remote controls in Haste → Settings → Devices on your Mac."}),
            ),
            _ => None,
        };
        let peer = self.peer.as_mut().unwrap();
        let Some(reply) = reply else {
            peer.reject("Invalid request.").await;
            return self.disconnect();
        };
        if !peer.reply(reply).await {
            self.disconnect()?;
        }
        Ok(())
    }
}

impl Server {
    #[cfg(target_os = "macos")]
    fn complete(&mut self, outcome: Outcome, conversation: Conversation) {
        let running = self.running.take().unwrap();
        if let (
            Some(request),
            Outcome::Card(summary, super::Card::Media { .. } | super::Card::Browser),
        ) = (&running.activity, &outcome)
        {
            request.app_result(summary);
        }
        let state = match &outcome {
            Outcome::Reply(_)
            | Outcome::Answer(_)
            | Outcome::Chat { .. }
            | Outcome::Discover(_)
            | Outcome::Verified(_) => State::Completed,
            Outcome::Card(..) => State::Verified,
            Outcome::Blocked(message) if message == crate::session::DECLINED => State::Cancelled,
            Outcome::Blocked(_) => State::Blocked,
            Outcome::Unknown(_) => State::Unknown,
        };
        self.record(running.id, running.activity, state);
        self.conversation = conversation;
        self.latest = Some((running.id, outcome));
    }

    fn record(&mut self, id: Uuid, activity: Option<daemon::Request>, state: State) {
        let Some(activity) = activity else { return };
        // The reservation alone means unknown, including on cancellation or
        // interruption. Never turn a dropped future into a success receipt.
        let verified = match state {
            State::Verified | State::Completed => Some(true),
            State::Blocked => Some(false),
            _ => None,
        };
        if let Some(verified) = verified {
            self.save_receipt(id, verified);
        }
        activity.finish(state);
    }

    fn save_receipt(&mut self, id: Uuid, verified: bool) {
        if let Err(error) = self.store.save_receipt(id, verified) {
            self.status.error = Some(error.into());
        }
    }

    fn preflight(&self, direction: &activity::Direction) -> Result<Vec<[u8; 32]>> {
        if !self
            .status
            .device
            .as_ref()
            .is_some_and(|d| d.activity && d.direct)
        {
            return Err(
                "Enable View Activity and Direct work in Haste → Settings → Devices on the connected computer.",
            );
        }
        self.activity
            .as_ref()
            .ok_or("Open Activity before sending a reply.")?
            .preflight(direction, self.review_plans())
    }

    // A suspended phone may stop watching Activity before its command
    // reaches review. A lookup can locate that plan, never grant consent.
    #[cfg(target_os = "macos")]
    fn plan_reference(&self, active: &Running) -> Option<String> {
        if !self.review_plans() {
            return None;
        }
        let updates = active.plan_updates.as_ref()?;
        updates.has_changed().ok()?;
        let snapshot = updates.borrow();
        let feed = snapshot.as_ref()?.as_ref().ok()?;
        let work = format!("haste:{}", active.id);
        let item = feed
            .items
            .iter()
            .find(|item| item.id == work && activity::is_plan(item))?;
        Some(alerts::reference(self.trust.as_ref()?, &feed.machine, item))
    }

    fn answer(&mut self, raw: &str, input: Option<Input>) -> Option<Value> {
        let id = Uuid::parse_str(raw).ok()?;
        let result = |status: &str, message: &str| {
            Some(json!({"type":"result", "id":raw, "status":status, "message":message}))
        };
        if self.directing.as_ref().is_some_and(|work| work.id == id) {
            return result("pending", "Updating Activity…");
        }
        if let Some((last, outcome)) = self
            .last_direction
            .as_ref()
            .filter(|(key, _)| *key == id)
            .or(self.latest.as_ref())
        {
            if *last == id {
                return match outcome {
                    // Additive fields keep v1 clients able to show the plain response.
                    #[cfg(target_os = "macos")]
                    Outcome::Reply(message) | Outcome::Answer(message) => {
                        let mut frame = result("verified", message)?;
                        frame["kind"] = if matches!(outcome, Outcome::Reply(_)) {
                            "reply"
                        } else {
                            "answer"
                        }
                        .into();
                        Some(frame)
                    }
                    #[cfg(target_os = "macos")]
                    Outcome::Chat { text, aloud } => {
                        let mut frame = result("verified", text)?;
                        frame["kind"] = if *aloud { "chatAloud" } else { "chat" }.into();
                        Some(frame)
                    }
                    #[cfg(target_os = "macos")]
                    Outcome::Discover(examples) => {
                        let mut frame = result("verified", "Try one of these on your Mac.")?;
                        frame["kind"] = "discover".into();
                        frame["examples"] =
                            examples.iter().map(|item| json!(item.phrase)).collect();
                        frame["groups"] = examples.iter().map(|item| json!(item.group)).collect();
                        Some(frame)
                    }
                    #[cfg(target_os = "macos")]
                    Outcome::Card(message, card) => {
                        let mut frame = result("verified", message)?;
                        frame["card"] = json!(card);
                        Some(frame)
                    }
                    Outcome::Verified(message) => result("verified", message),
                    Outcome::Blocked(message) => result("blocked", message),
                    Outcome::Unknown(message) => result("unknown", message),
                };
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(active) = self.running.as_ref().filter(|active| active.id == id) {
            if *active.approval.borrow() {
                let message = if self.review_plans() {
                    "Review this request in Activity."
                } else {
                    "Approve or decline this task on your Mac."
                };
                let mut frame = result("pending", message)?;
                frame["kind"] = "approval".into();
                if let Some(reference) = self.plan_reference(active) {
                    frame["reference"] = reference.into();
                    frame["plan"] = true.into();
                }
                return Some(frame);
            }
            return result("pending", "Working on your Mac…");
        }
        if let Some(input) = input {
            match self.store.reserve(id) {
                Ok(true) => {
                    // Reserve even denied IDs. A later grant cannot turn a
                    // replay into an action. Do not start discovery on demand.
                    let activity = input.activity(id);
                    if let Input::DirectWork(direction) = input {
                        let keys = match self.preflight(&direction) {
                            Ok(keys) if self.directing.is_none() => keys,
                            other => {
                                self.record(id, activity, State::Blocked);
                                return result(
                                    "blocked",
                                    other.err().unwrap_or("Another reply is pending."),
                                );
                            }
                        };
                        if let Some(request) = &activity {
                            request.executing();
                        }
                        #[cfg(target_os = "macos")]
                        let follow_up = self.alerts.as_ref().and_then(|_| direction.follow_up());
                        let execution =
                            daemon::scope(activity.as_ref(), direction.execute(self.respond, keys));
                        self.directing = Some(Direct {
                            id,
                            #[cfg(target_os = "macos")]
                            follow_up,
                            activity,
                            execution: Box::pin(execution),
                        });
                        return result("pending", "Updating Activity…");
                    }
                    #[cfg(windows)]
                    if let Input::Command { text, automatic } = input {
                        let (verified, message) = self.execute(id, &text, automatic);
                        self.save_receipt(id, verified);
                        let response =
                            result(if verified { "verified" } else { "blocked" }, &message);
                        let outcome = if verified {
                            Outcome::Verified(message)
                        } else {
                            Outcome::Blocked(message)
                        };
                        self.latest = Some((id, outcome));
                        return response;
                    }
                    #[cfg(target_os = "macos")]
                    {
                        if self.running.is_some() {
                            self.record(id, activity, State::Blocked);
                            return result("blocked", "Another request is running.");
                        }
                        let (notify, approval) = watch::channel(false);
                        if matches!(self.latest, Some((_, Outcome::Chat { .. }))) {
                            self.latest = None;
                        }
                        let mut conversation = std::mem::take(&mut self.conversation);
                        let desktop = self.desktop.clone();
                        let access = self.access();
                        let plan_updates = if access.review_plans
                            && access.intelligence
                            && matches!(
                                input,
                                Input::Command {
                                    automatic: false,
                                    ..
                                }
                            ) {
                            self.activity.as_ref().map(activity::Subscription::updates)
                        } else {
                            None
                        };
                        let prepared = self.prepared.take();
                        self.preparing = None;
                        if let Some(request) = &activity {
                            request.executing();
                        }
                        let execution = daemon::scope(activity.as_ref(), async move {
                            let run = async {
                                match input {
                                    Input::Command { text, automatic } => {
                                        desktop
                                            .respond(
                                                &mut conversation,
                                                text,
                                                automatic,
                                                access,
                                                notify,
                                            )
                                            .await
                                    }
                                    Input::DirectWork(_) => {
                                        unreachable!("handled independently above")
                                    }
                                    Input::Speakers { volume, muted } => {
                                        desktop.speakers(volume, muted, access).await
                                    }
                                    Input::Dictate(text) => {
                                        conversation = Conversation::default();
                                        match prepared {
                                        Some(field) if access.dictation && field.id == id && Instant::now() < field.expires =>
                                            desktop.insert(field.target, text).await,
                                        _ => Outcome::Blocked("Start dictation again with a text field selected on your Mac.".into()),
                                    }
                                    }
                                }
                            };
                            let outcome = tokio::time::timeout(Duration::from_secs(300), run)
                                .await
                                .unwrap_or_else(|_| {
                                    Outcome::Unknown(
                                        "Request timed out. Check your Mac before trying again."
                                            .into(),
                                    )
                                });
                            (outcome, conversation)
                        });
                        self.running = Some(Running {
                            id,
                            activity,
                            approval,
                            plan_updates,
                            execution: Box::pin(execution),
                        });
                        return result("pending", "Working on your Mac…");
                    }
                }
                Ok(false) => (),
                Err(error) => return result("blocked", error),
            }
        }
        match self.store.receipt(id) {
            Ok(Some(true)) => return result("verified", "The computer completed this request."),
            Ok(Some(false)) => return result("blocked", "The computer blocked this request."),
            Ok(None) => (),
            Err(error) => self.status.error = Some(error.into()),
        }
        result(
            "unknown",
            "The result is unavailable. Check the computer before trying again.",
        )
    }
}

#[cfg(windows)]
fn capabilities(kind: &str, device: &Device) -> Value {
    // `expanded` implies inventory, speakers and layout on v1 phones.
    json!({"type":kind, "platform":"windows", "expanded":false, "intelligence":false, "apps":false,
        "dictation":false, "profileAccess":false, "uptime":device.uptime,
        "systemInfo":device.system_info, "media":device.media, "activityVersion":activity::VERSION,
        "agentAnswers":device.activity && device.agent_answers,
        "activity":device.activity, "direct":device.activity && device.direct, "reviewPlans":false})
}

#[cfg(target_os = "macos")]
fn capabilities(kind: &str, device: &Device, review_plans: bool) -> Value {
    json!({"type":kind, "platform":"macos", "expanded":device.expanded, "intelligence":device.intelligence,
        "apps":device.apps, "dictation":device.dictation, "profileAccess":device.profile,
        "braveTabs":"checking", "activityVersion":activity::VERSION,
        "pushVersion":alerts::VERSION, "liveVersion":alerts::LIVE_VERSION,
        "agentAnswers":device.activity && device.agent_answers,
        "activity":device.activity, "direct":device.activity && device.direct,
        "reviewPlans":review_plans})
}

fn valid_label(label: &str) -> bool {
    !label.trim().is_empty() && label.len() <= 256 && !label.contains(char::is_control)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(all(test, target_os = "macos"))]
mod tests;
