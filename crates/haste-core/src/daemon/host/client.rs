use super::*;
use crate::session::live;
use std::process::{Command, Stdio};
#[cfg(target_os = "macos")]
use std::sync::{Arc, RwLock};
#[cfg(windows)]
use tokio::net::windows::named_pipe::NamedPipeClient as Stream;
#[cfg(target_os = "macos")]
use tokio::net::UnixStream as Stream;
use tokio::time::{sleep, Instant};

enum Request {
    Journal(Message),
    Control(Control),
}

pub(in crate::daemon) struct Client {
    connection: Mutex<Option<mpsc::Sender<Request>>>,
    feed: watch::Sender<feed::Update>,
    #[cfg(target_os = "macos")]
    desktop: bridge::Client,
}

pub struct Controls(&'static Client);

impl Controls {
    pub fn send(&self, control: Control) -> Result<()> {
        self.0.enqueue(Request::Control(control))
    }
}

impl Client {
    fn enqueue(&self, request: Request) -> Result<()> {
        self.connection
            .lock()
            .unwrap()
            .as_ref()
            .ok_or_else(|| Error::new(OFFLINE))?
            .try_send(request)
            .map_err(offline)
    }

    pub(in crate::daemon) fn send(&self, message: Message) -> Result<()> {
        self.enqueue(Request::Journal(message))
    }

    pub(in crate::daemon) fn subscribe(&self) -> watch::Receiver<feed::Update> {
        let mut rx = self.feed.subscribe();
        if rx.borrow().is_some() {
            rx.mark_changed();
        }
        feed::CHANGED.notify_one();
        rx
    }
}

/// Start only the bridge, not a listener. Synchronous Activity callers can wait
/// for a receipt without tying up the executor that must deliver it.
pub fn attach(
    #[cfg(target_os = "macos")] tasks: watch::Receiver<Vec<crate::remote::TaskInfo>>,
    #[cfg(target_os = "macos")] commands: mpsc::UnboundedSender<crate::session::SessionCommand>,
    #[cfg(target_os = "macos")] model: Arc<
        RwLock<Option<Arc<dyn crate::agent::model::ModelClient>>>,
    >,
    #[cfg(target_os = "macos")] settings: Arc<RwLock<crate::storage::Settings>>,
) -> (Controls, watch::Receiver<Status>) {
    let client = Client {
        connection: Mutex::new(None),
        feed: watch::channel(None).0,
        #[cfg(target_os = "macos")]
        desktop: bridge::Client::new(tasks, commands, model, settings),
    };
    let Owner::Desktop(client) = OWNER.get_or_init(|| Owner::Desktop(client)) else {
        unreachable!("the background host cannot attach to itself")
    };
    let (status, rx) = watch::channel(Status::default());
    std::thread::Builder::new()
        .name("haste-host-client".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("host client runtime");
            rt.block_on(reconnect(client, status));
        })
        .expect("host client thread");
    (Controls(client), rx)
}

async fn reconnect(client: &Client, status: watch::Sender<Status>) {
    let mut delay = Duration::from_millis(200);
    loop {
        let error = match connect().await {
            Ok(pipe) => {
                delay = Duration::from_millis(200);
                // A new subscriber must not see the previous connection's error
                // while the authenticated host prepares its first snapshot.
                client.feed.send_replace(None);
                let (tx, rx) = mpsc::channel(256);
                *client.connection.lock().unwrap() = Some(tx);
                let result = tokio::select! {
                    result = session(pipe, client, &status, rx) => result,
                    _ = status.closed() => {
                        *client.connection.lock().unwrap() = None;
                        return;
                    }
                };
                *client.connection.lock().unwrap() = None;
                match result {
                    Ok(()) => return,
                    Err(e) => e,
                }
            }
            Err(e) => e,
        };
        client.feed.send_replace(Some(Err(error.message.clone())));
        status.send_replace(Status {
            error: Some(error.message),
            ..Status::default()
        });
        tokio::select! {
            _ = status.closed() => return,
            _ = sleep(delay) => (),
        }
        delay = (delay * 2).min(LIMIT);
    }
}

pub(super) async fn open() -> Result<Option<Stream>> {
    #[cfg(windows)]
    {
        pipe::connect()
    }
    #[cfg(target_os = "macos")]
    {
        pipe::connect().await
    }
}

async fn connect() -> Result<Stream> {
    std::fs::create_dir_all(crate::storage::data_dir()).map_err(offline)?;
    if let Some(pipe) = open().await? {
        return Ok(pipe);
    }
    // Spawn only for a missing endpoint, never on a busy or unverified one.
    let mut command = Command::new(std::env::current_exe().map_err(offline)?);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .args(["host", "--auto"])
        .env_remove("OPENROUTER_API_KEY")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(offline)?;
    let end = Instant::now() + LIMIT;
    loop {
        sleep(Duration::from_millis(50)).await;
        if let Some(pipe) = open().await? {
            return Ok(pipe);
        }
        if child.try_wait().map_err(offline)?.is_some() || Instant::now() >= end {
            return Err(Error::new(
                "Could not start the Haste host. Check for another instance.",
            ));
        }
    }
}

enum Reply {
    Claim(oneshot::Sender<Result<bool>>),
    Write(std::sync::mpsc::Sender<Result<()>>),
}

async fn control(id: &str, revision: &str, action: &str, text: &str) -> ToHost {
    let result = if crate::platform::workspace::interactive() {
        timeout(LIMIT, live::respond(id, revision, action, text))
            .await
            .unwrap_or_else(|_| Err(UNKNOWN.into()))
    } else {
        Err("Unlock the computer to control work.".into())
    };
    ToHost::TaskResult(result)
}

async fn session(
    pipe: Stream,
    client: &Client,
    status: &watch::Sender<Status>,
    mut rx: mpsc::Receiver<Request>,
) -> Result<()> {
    let mut link = Link::new(pipe);
    #[cfg(target_os = "macos")]
    let mut worker = client.desktop.worker();
    link.send(&Hello::Desktop).await?;
    link.send(&ToHost::Refresh).await?;
    let mut pending: Option<Reply> = None;
    let mut deadline = Instant::now() + LIMIT;
    let mut watching = false;
    feed::CHANGED.notify_one();
    loop {
        let frame = tokio::select! {
            _ = tokio::time::sleep_until(deadline), if pending.is_some() => return Err(Error::new(OFFLINE)),
            Some(request) = rx.recv(), if pending.is_none() => match request {
                Request::Control(c) => ToHost::Control(c),
                Request::Journal(msg) => {
                    deadline = Instant::now() + LIMIT;
                    match msg {
                        Message::Update(ticket, at, change) => ToHost::Update(ticket.0.to_string(), at, change),
                        Message::Claim(key, reply) => { pending = Some(Reply::Claim(reply)); ToHost::Claim(key) }
                        Message::Dismiss(keys, reply) => { pending = Some(Reply::Write(reply)); ToHost::Dismiss(keys) }
                        Message::Forget(id, reply) => { pending = Some(Reply::Write(reply)); ToHost::Forget(id) }
                        Message::Prune => ToHost::Refresh,
                        Message::Detached(_) => unreachable!("host-only journal message"),
                    }
                }
            },
            _ = feed::CHANGED.notified() => {
                if !watching && !client.feed.is_closed() {
                    link.send(&ToHost::Watch(true)).await?;
                    watching = true;
                }
                ToHost::Tasks(live::host_tasks())
            }
            _ = client.feed.closed(), if watching => {
                watching = false;
                client.feed.send_replace(None);
                ToHost::Watch(false)
            }
            Some(frame) = async {
                #[cfg(target_os = "macos")]
                { worker.responses.recv().await.map(ToHost::Response) }
                #[cfg(windows)]
                { std::future::pending::<Option<ToHost>>().await }
            } => frame,
            frame = link.read::<ToDesktop>() => match frame? {
                ToDesktop::Status(s) => { status.send_replace(s); continue; }
                ToDesktop::Activity(mut snapshot, labels) => {
                    if watching {
                        if let Some(Ok(feed)) = &mut snapshot {
                            for (index, files, more) in labels {
                                if let Some(e) = feed.items.get_mut(index).and_then(|i| i.evidence.as_mut()) {
                                    e.files = files;
                                    e.more_files = more;
                                }
                            }
                        }
                        client.feed.send_replace(snapshot);
                    }
                    continue;
                }
                #[cfg(target_os = "macos")]
                ToDesktop::Request(request) => {
                    worker.dispatch(request);
                    continue;
                }
                #[cfg(target_os = "macos")]
                ToDesktop::TaskControl(id, revision, action, text) => control(&id, &revision, &action, &text).await,
                #[cfg(windows)]
                ToDesktop::Stop(id, revision) => control(&id, &revision, "stop", "stop").await,
                ToDesktop::Receipt(result) => {
                    let result = result.map_err(Error::new);
                    match pending.take().ok_or_else(|| Error::new(OFFLINE))? {
                        Reply::Claim(reply) => { let _ = reply.send(result); }
                        Reply::Write(reply) => { let _ = reply.send(result.map(|_| ())); }
                    }
                    continue;
                }
            }
        };
        link.send(&frame).await?;
    }
}
