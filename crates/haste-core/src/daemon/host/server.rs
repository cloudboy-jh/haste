use super::*;
use crate::storage::Settings;
use std::sync::{Arc, RwLock};

struct TaskControl {
    id: String,
    revision: String,
    #[cfg(target_os = "macos")]
    action: String,
    #[cfg(target_os = "macos")]
    text: String,
    reply: oneshot::Sender<Result<String, String>>,
}

struct Desktop {
    tasks: Vec<Task>,
    control: mpsc::Sender<TaskControl>,
}

static DESKTOP: Mutex<Option<Desktop>> = Mutex::new(None);

pub(in crate::daemon) fn project(item: &mut feed::Item) {
    let connection = DESKTOP.lock().unwrap();
    let Some(task) = connection
        .as_ref()
        .and_then(|d| d.tasks.iter().find(|t| t.id == item.id))
    else {
        return;
    };
    task.project(item);
}

#[cfg(target_os = "macos")]
pub(crate) fn shared_choice(item: &feed::Item) -> Option<feed::Item> {
    DESKTOP
        .lock()
        .unwrap()
        .as_ref()?
        .tasks
        .iter()
        .find(|t| t.id == item.id)?
        .shared_choice(item)
}

pub(in crate::daemon) async fn control_task(
    id: String,
    revision: String,
    action: String,
    text: String,
) -> Result<String, String> {
    const STALE: &str = "This task changed. Review it again in Activity.";
    let (reply, result) = oneshot::channel();
    {
        let connection = DESKTOP.lock().unwrap();
        let desktop = connection.as_ref().ok_or(STALE)?;
        if !desktop
            .tasks
            .iter()
            .any(|t| t.id == id && t.allows(&revision, &action, &text))
        {
            return Err(STALE.into());
        }
        desktop
            .control
            .try_send(TaskControl {
                id,
                revision,
                #[cfg(target_os = "macos")]
                action,
                #[cfg(target_os = "macos")]
                text,
                reply,
            })
            .map_err(|_| STALE)?;
    }
    result.await.map_err(|_| UNKNOWN)?
}

pub async fn run(auto: bool) -> Result<()> {
    if std::env::var_os("HASTE_PREVIEW").is_some() {
        return Err(Error::new("Preview cannot start the background host."));
    }
    let settings = Arc::new(RwLock::new(Settings::load()));
    super::super::start(settings.clone())?;
    #[cfg(windows)]
    let mut pipe = pipe::listen()?;
    #[cfg(target_os = "macos")]
    let listener = pipe::listen()?;
    #[cfg(target_os = "macos")]
    let desktop = bridge::Desktop::new(settings.clone());
    let (controls, mut status) = crate::remote::start(
        #[cfg(windows)]
        settings.clone(),
        #[cfg(target_os = "macos")]
        desktop.clone(),
    );
    let mut first = auto;
    loop {
        #[cfg(windows)]
        let mut link = {
            if first {
                timeout(Duration::from_secs(15), pipe.connect())
                    .await
                    .map_err(offline)?
                    .map_err(offline)?;
            } else {
                pipe.connect().await.map_err(offline)?;
            }
            if pipe::verify_client(&pipe).is_err() {
                pipe.disconnect().map_err(offline)?;
                continue;
            }
            Link::new(&mut pipe)
        };
        #[cfg(target_os = "macos")]
        let mut link = {
            let socket = if first {
                timeout(Duration::from_secs(15), listener.accept())
                    .await
                    .map_err(offline)??
            } else {
                loop {
                    if listener.replaced() {
                        return Ok(());
                    }
                    tokio::select! {
                        socket = listener.accept() => break socket?,
                        _ = tokio::time::sleep(Duration::from_secs(15)) => (),
                    }
                }
            };
            Link::new(socket)
        };
        match timeout(LIMIT, link.read::<Hello>()).await {
            Ok(Ok(Hello::Shutdown)) => {
                #[cfg(target_os = "macos")]
                link.send(&()).await?;
                return Ok(());
            }
            Ok(Ok(Hello::Desktop)) => {
                first = false;
                let (control, requests) = mpsc::channel(1);
                *DESKTOP.lock().unwrap() = Some(Desktop {
                    tasks: Vec::new(),
                    control,
                });
                let session = serve(
                    &mut link,
                    &settings,
                    &controls,
                    &mut status,
                    requests,
                    #[cfg(target_os = "macos")]
                    desktop.connect(),
                );
                #[cfg(windows)]
                let _ = session.await;
                #[cfg(target_os = "macos")]
                {
                    tokio::pin!(session);
                    loop {
                        tokio::select! {
                            _ = &mut session => break,
                            // Only one desktop. Never leave a second attach or stop
                            // queued to run after the current session disconnects.
                            extra = listener.accept() => drop(extra?),
                        }
                    }
                }
                *DESKTOP.lock().unwrap() = None;
                feed::CHANGED.notify_one();
                let _ = controls.send(Control::CancelPairing);
                let (done, drained) = oneshot::channel();
                OWNER.get().unwrap().send(Message::Detached(done))?;
                drained.await.map_err(offline)?;
                if auto
                    && (!status.borrow().enabled || std::env::var_os("HASTE_DEV_RUNNER").is_some())
                {
                    return Ok(());
                }
            }
            _ => (),
        }
        #[cfg(windows)]
        pipe.disconnect().map_err(offline)?;
    }
}

async fn serve<T: AsyncRead + AsyncWrite + Unpin>(
    link: &mut Link<T>,
    settings: &RwLock<Settings>,
    controls: &mpsc::UnboundedSender<Control>,
    status: &mut watch::Receiver<Status>,
    mut requests: mpsc::Receiver<TaskControl>,
    #[cfg(target_os = "macos")] mut desktop: bridge::Connection,
) -> Result<()> {
    let owner = OWNER.get().unwrap();
    let mut watching: Option<watch::Receiver<feed::Update>> = None;
    let mut pending = None;
    status.mark_changed();
    let mut remote_open = true;
    loop {
        tokio::select! {
            changed = status.changed(), if remote_open => {
                remote_open = changed.is_ok();
                let snapshot = status.borrow_and_update().clone();
                link.send(&ToDesktop::Status(snapshot)).await?;
            }
            update = async { watching.as_mut().unwrap().changed().await }, if watching.is_some() => {
                update.map_err(offline)?;
                let frame = activity(&watching.as_mut().unwrap().borrow_and_update());
                link.send(&frame).await?;
            }
            Some(task) = requests.recv(), if pending.is_none() => {
                if !task.reply.is_closed() {
                    pending = Some(task.reply);
                    #[cfg(target_os = "macos")]
                    let frame = ToDesktop::TaskControl(task.id, task.revision, task.action, task.text);
                    #[cfg(windows)]
                    let frame = ToDesktop::Stop(task.id, task.revision);
                    link.send(&frame).await?;
                }
            }
            Some(frame) = async {
                #[cfg(target_os = "macos")]
                { desktop.next().await.map(ToDesktop::Request) }
                #[cfg(windows)]
                { std::future::pending::<Option<ToDesktop>>().await }
            } => link.send(&frame).await?,
            request = link.read::<ToHost>() => match request? {
                ToHost::Control(control) => controls.send(control).map_err(offline)?,
                ToHost::Watch(enabled) => watching = enabled.then(feed::subscribe),
                ToHost::Tasks(tasks) => {
                    let mut connection = DESKTOP.lock().unwrap();
                    let desktop = connection.as_mut().unwrap();
                    if desktop.tasks != tasks {
                        desktop.tasks = tasks;
                        feed::CHANGED.notify_one();
                    }
                }
                #[cfg(target_os = "macos")]
                ToHost::Response(reply) => desktop.deliver(reply),
                ToHost::TaskResult(result) => {
                    if let Some(reply) = pending.take() { let _ = reply.send(result); }
                }
                ToHost::Refresh => {
                    let fresh = super::super::inventory::read_settings(std::fs::read(Settings::path())).map_err(Error::new)?;
                    *settings.write().unwrap() = fresh;
                    owner.send(Message::Prune)?;
                    feed::CHANGED.notify_one();
                }
                ToHost::Update(id, at, change) => {
                    owner.send(Message::Update(Ticket(id.into()), at, change))?;
                }
                ToHost::Claim(key) => {
                    let (tx, rx) = oneshot::channel();
                    owner.try_send(Message::Claim(key, tx))?;
                    let result = rx.await.map_err(offline)?.map_err(|e| e.message);
                    link.send(&ToDesktop::Receipt(result)).await?;
                }
                ToHost::Dismiss(keys) => {
                    let result = tokio::task::spawn_blocking(move || feed::dismiss(keys)).await.map_err(offline)?;
                    link.send(&ToDesktop::Receipt(result.map(|_| true))).await?;
                }
                ToHost::Forget(id) => {
                    let result = tokio::task::spawn_blocking(move || super::super::forget(id)).await.map_err(offline)?;
                    link.send(&ToDesktop::Receipt(result.map(|_| true).map_err(|e| e.message))).await?;
                }
            }
        }
    }
}

fn activity(snapshot: &feed::Update) -> ToDesktop {
    let mut labels = Vec::new();
    let update = snapshot.as_ref().map(|r| {
        r.as_ref()
            .map(|feed| {
                let mut items = feed.items.clone();
                for (i, item) in items.iter_mut().enumerate() {
                    if let Some(e) = &mut item.evidence {
                        if !e.files.is_empty() || e.more_files {
                            labels.push((i, std::mem::take(&mut e.files), e.more_files));
                        }
                    }
                }
                feed::Feed {
                    items,
                    history: Vec::new(),
                    machine: feed.machine.clone(),
                    sources: feed.sources.clone(),
                    unavailable: feed.unavailable.clone(),
                }
            })
            .map_err(Clone::clone)
    });
    ToDesktop::Activity(update, labels)
}

#[cfg(target_os = "macos")]
pub async fn shutdown() -> Result<()> {
    if !crate::storage::data_dir().exists() {
        return Ok(());
    }
    let Some(socket) = pipe::connect().await? else {
        return Ok(());
    };
    let mut link = Link::new(socket);
    link.send(&Hello::Shutdown).await?;
    timeout(LIMIT, link.read::<()>())
        .await
        .map_err(offline)?
        .map_err(|_| Error::new("Quit Haste before stopping the background host."))?;
    if timeout(LIMIT, link.0.next())
        .await
        .map_err(offline)?
        .is_some()
    {
        return Err(Error::new("The Haste host did not exit."));
    }
    Ok(())
}

#[cfg(windows)]
/// A connected desktop occupies the only pipe instance. Never kill by image
/// name or PID; wait on the verified process handle before replacing the exe.
pub async fn shutdown() -> Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    if !crate::storage::data_dir().exists() {
        return Ok(());
    }
    let Some(client) = pipe::connect()? else {
        return Ok(());
    };
    let mut pid = 0;
    // SAFETY: the connected client stays open until the process handle is pinned.
    if unsafe { GetNamedPipeServerProcessId(client.as_raw_handle(), &mut pid) } == 0 {
        return Err(Error::new("Could not identify the Haste host."));
    }
    let process = crate::integrations::browser::verify_bridge_process(pid)?;
    let mut link = Link::new(client);
    link.send(&Hello::Shutdown).await?;
    // SAFETY: this owned handle has SYNCHRONIZE access and is held through the wait.
    if unsafe { WaitForSingleObject(process.as_raw_handle(), 5000) } != WAIT_OBJECT_0 {
        return Err(Error::new("The Haste host did not exit."));
    }
    Ok(())
}
