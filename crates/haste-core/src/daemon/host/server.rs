use super::*;
use crate::storage::Settings;
use std::sync::{Arc, RwLock};
use tokio::net::windows::named_pipe::NamedPipeServer;

struct Stop {
    id: String,
    revision: String,
    reply: oneshot::Sender<Result<String, String>>,
}

struct Desktop {
    tasks: Vec<Task>,
    stop: mpsc::Sender<Stop>,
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
    item.revision.clone_from(&task.revision);
    if task.waiting {
        item.state = "waiting".into();
        item.detail = "Review on your PC.".into();
    } else {
        item.state = "working".into();
        if task.stopping {
            item.detail = "Stopping…".into();
        } else {
            item.action = Some("stop".into());
            if task.paused {
                item.detail = "Paused".into();
            }
        }
    }
}

pub(in crate::daemon) async fn stop_task(id: String, revision: String) -> Result<String, String> {
    const STALE: &str = "This task changed. Review it again on your PC.";
    let (reply, result) = oneshot::channel();
    {
        let connection = DESKTOP.lock().unwrap();
        let desktop = connection.as_ref().ok_or(STALE)?;
        if !desktop
            .tasks
            .iter()
            .any(|t| t.id == id && t.revision == revision && !t.waiting && !t.stopping)
        {
            return Err(STALE.into());
        }
        desktop
            .stop
            .try_send(Stop {
                id,
                revision,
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
    let mut pipe = pipe::listen()?;
    let (controls, mut status) = crate::remote::start(settings.clone());
    let mut first = auto;
    loop {
        if first {
            timeout(Duration::from_secs(15), pipe.connect())
                .await
                .map_err(offline)?
                .map_err(offline)?;
        } else {
            pipe.connect().await.map_err(offline)?;
        }
        let mut link = Link::new(&mut pipe);
        if pipe::verify_client(link.0.get_ref()).is_ok() {
            match timeout(LIMIT, link.read::<Hello>()).await {
                Ok(Ok(Hello::Shutdown)) => return Ok(()),
                Ok(Ok(Hello::Desktop)) => {
                    first = false;
                    let (stop, requests) = mpsc::channel(1);
                    *DESKTOP.lock().unwrap() = Some(Desktop {
                        tasks: Vec::new(),
                        stop,
                    });
                    let _ = serve(&mut link, &settings, &controls, &mut status, requests).await;
                    *DESKTOP.lock().unwrap() = None;
                    feed::CHANGED.notify_one();
                    let _ = controls.send(Control::CancelPairing);
                    // Drain earlier updates before retiring the desktop's tasks. Phone
                    // work belongs to the host and must not be interrupted here.
                    let (done, drained) = oneshot::channel();
                    OWNER.get().unwrap().send(Message::Detached(done))?;
                    drained.await.map_err(offline)?;
                    if auto
                        && (!status.borrow().enabled
                            || std::env::var_os("HASTE_DEV_RUNNER").is_some())
                    {
                        return Ok(());
                    }
                }
                _ => (),
            }
        }
        pipe.disconnect().map_err(offline)?;
    }
}

async fn serve(
    link: &mut Link<&mut NamedPipeServer>,
    settings: &RwLock<Settings>,
    controls: &mpsc::UnboundedSender<Control>,
    status: &mut watch::Receiver<Status>,
    mut stops: mpsc::Receiver<Stop>,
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
            Some(stop) = stops.recv(), if pending.is_none() => {
                if !stop.reply.is_closed() {
                    pending = Some(stop.reply);
                    link.send(&ToDesktop::Stop(stop.id, stop.revision)).await?;
                }
            }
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
                ToHost::Stopped(result) => {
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
