use super::{registration, security::Identity, Error, Result};
use std::io::{self, Read, Write};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout, Instant};
use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;

pub(super) use registration::install;

const REQUEST_LIMIT: usize = 64 * 1024;
const RESPONSE_LIMIT: usize = 1024 * 1024;
const CLIENT_IO: Duration = Duration::from_secs(1);
const NATIVE_IO: Duration = Duration::from_secs(7);

fn frame(len: u32, limit: usize) -> io::Result<Vec<u8>> {
    if len == 0 || len as usize > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(vec![0; len as usize])
}

fn native_reader(mut input: impl Read, replies: mpsc::Sender<Vec<u8>>) -> io::Result<()> {
    loop {
        let mut len = [0; 4];
        input.read_exact(&mut len)?;
        let mut reply = frame(u32::from_le_bytes(len), RESPONSE_LIMIT)?;
        input.read_exact(&mut reply)?;
        if replies.blocking_send(reply).is_err() {
            return Ok(());
        }
    }
}

fn send_native(request: &[u8]) -> io::Result<()> {
    let mut output = io::stdout().lock();
    output.write_all(&(request.len() as u32).to_le_bytes())?;
    output.write_all(request)?;
    output.flush()
}

async fn read_request(pipe: &mut NamedPipeServer, browser: &str) -> io::Result<Vec<u8>> {
    let mut request = frame(pipe.read_u32_le().await?, REQUEST_LIMIT)?;
    pipe.read_exact(&mut request).await?;
    let message: serde_json::Value = serde_json::from_slice(&request)?;
    let id = message["id"].as_str().unwrap_or_default();
    if id.len() != 32
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
        || message["args"]["browser"] != browser
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(request)
}

async fn serve(identity: Identity, name: &str, browser: &str) -> Result<()> {
    let mut pipe = identity.listen(name)?;
    let (sender, mut replies) = mpsc::channel(1);
    // Blocking stdin is owned by a single reader for the lifetime of this
    // native host process. EOF tears down even a completely idle server.
    std::thread::Builder::new()
        .name("haste-native-reader".into())
        .spawn(move || {
            let _ = native_reader(io::stdin().lock(), sender);
        })
        .map_err(|e| Error::new(format!("could not start tab bridge input: {e}")))?;
    loop {
        tokio::select! {
            biased;
            _ = replies.recv() => return Ok(()),
            connection = pipe.connect() => connection.map_err(|e| Error::new(format!("tab bridge connect: {e}")))?,
        }
        if let Ok(Ok(request)) = timeout(CLIENT_IO, read_request(&mut pipe, browser)).await {
            send_native(&request).map_err(|_| Error::new("native tab port disconnected"))?;
            // Only one command may be in flight. On timeout, terminate the
            // port so a late response can never belong to the next client.
            let Some(reply) = timeout(NATIVE_IO, replies.recv())
                .await
                .map_err(|_| Error::new("native tab request timed out"))?
            else {
                return Ok(());
            };
            let _ = timeout(CLIENT_IO, async {
                pipe.write_u32_le(reply.len() as u32).await?;
                pipe.write_all(&reply).await?;
                // DisconnectNamedPipe discards unread data. Wait for the
                // client to consume the frame and drop its handle first.
                pipe.read_u8().await
            })
            .await;
        }
        pipe.disconnect()
            .map_err(|e| Error::new(format!("tab bridge disconnect: {e}")))?;
    }
}

pub(super) fn host() -> Result<()> {
    let browser = registration::launching_browser()?;
    let id = registration::paired(browser)?;
    let expected = format!("chrome-extension://{id}/");
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(&expected)) {
        return Err(Error::new("unregistered extension origin"));
    }
    let identity = Identity::current()?;
    let name = identity.pipe_name(browser, &id);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::new(format!("could not start the tab bridge: {e}")))?
        .block_on(serve(identity, &name, browser))
}

pub(super) async fn exchange(browser: &str, request: &[u8]) -> Result<Vec<u8>> {
    if request.len() > REQUEST_LIMIT {
        return Err(Error::new("tab request too large"));
    }
    let id = registration::paired(browser)?;
    let identity = Identity::current()?;
    let name = identity.pipe_name(browser, &id);
    let until = Instant::now() + Duration::from_millis(500);
    let mut pipe = loop {
        match ClientOptions::new().open(&name) {
            Ok(pipe) => break pipe,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && Instant::now() < until => {
                sleep(Duration::from_millis(10)).await;
            }
            Err(_) => return Err(Error::with_fix(format!("unavailable: Haste tab bridge not connected in {browser}"),
                "Enable or reload Haste Tabs in the intended profile. Only one profile per browser can be connected.")),
        }
    };
    identity.verify(&pipe)?;
    // No retry from the first attempted write onward, even on a broken pipe.
    timeout(NATIVE_IO + CLIENT_IO, async {
        pipe.write_u32_le(request.len() as u32).await?;
        pipe.write_all(request).await?;
        let mut response = frame(pipe.read_u32_le().await?, RESPONSE_LIMIT)?;
        pipe.read_exact(&mut response).await?;
        Ok::<_, io::Error>(response)
    })
    .await
    .map_err(|_| Error::new("tab bridge timed out; result unknown, not retrying"))?
    .map_err(|_| Error::new("tab bridge disconnected; result unknown, not retrying"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_native_frames_are_not_delivered() {
        for payload in [
            &[0, 0, 0, 0][..],
            &[255, 255, 255, 255],
            &[2, 0, 0, 0, b'{'],
        ] {
            let (tx, mut rx) = mpsc::channel(1);
            assert!(native_reader(payload, tx).is_err());
            assert!(rx.try_recv().is_err());
        }
    }
}
