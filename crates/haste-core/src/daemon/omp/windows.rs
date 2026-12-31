//! The extension spawns this copy of Haste on private stdio. Only another
//! verified copy in the same Windows logon can reach the profile's pipe.
use super::{inventory, ProcessId, MAX_ANSWER_LINE, OFFLINE, STALE};
use crate::daemon::pipe;
use crate::error::{Error, Result};
use crate::integrations::extension::security::Identity;
use std::io::{BufRead, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{NamedPipeClient, NamedPipeServer};
use tokio::time::timeout;
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{
    FindClose, FindFirstFileW, FindNextFileW, WIN32_FIND_DATAW,
};
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;

const MAX: u64 = 32 * 1024;

// Pipe names are discovery hints only. Avoid taking an inventory of the
// desktop on each refresh when no terminal has opted in.
pub(super) fn owners() -> Result<Vec<ProcessId>, String> {
    let (_, name) = pipe::endpoint().map_err(|_| OFFLINE)?;
    let prefix = format!("{name}-omp-");
    let pattern: Vec<_> = prefix.encode_utf16().chain([b'*' as u16, 0]).collect();
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: pattern is NUL terminated and data is writable through FindClose.
    let handle = unsafe { FindFirstFileW(pattern.as_ptr(), &mut data) };
    if handle == INVALID_HANDLE_VALUE {
        return Ok(Vec::new());
    }
    let mut pids = Vec::new();
    let leaf = prefix.rsplit('\\').next().unwrap();
    loop {
        let n = data
            .cFileName
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(data.cFileName.len());
        if let Some(pid) = String::from_utf16_lossy(&data.cFileName[..n])
            .strip_prefix(leaf)
            .and_then(|s| s.parse::<u32>().ok())
        {
            pids.push(pid);
        }
        if unsafe { FindNextFileW(handle, &mut data) } == 0 {
            break;
        }
    }
    unsafe { FindClose(handle) };
    if pids.is_empty() {
        return Ok(Vec::new());
    }
    let mut allowed = inventory::omp_processes()?;
    allowed.retain(|process| pids.contains(&process.pid));
    Ok(allowed)
}

pub(super) async fn connect(process: ProcessId) -> Result<NamedPipeClient, String> {
    let (identity, name) = pipe::endpoint().map_err(|_| OFFLINE)?;
    let client = pipe::connect_to(&identity, &format!("{name}-omp-{}", process.pid))
        .map_err(|_| OFFLINE)?
        .ok_or(OFFLINE)?;
    let mut bridge = 0;
    // SAFETY: the client handle is open and the PID output is writable.
    if unsafe { GetNamedPipeServerProcessId(client.as_raw_handle(), &mut bridge) } == 0
        || inventory::omp_parent(bridge) != Some((process.pid, process.started_us))
    {
        return Err(STALE.into());
    }
    Ok(client)
}

fn offline(_: impl std::fmt::Display) -> Error {
    Error::new(OFFLINE)
}

/// One request in flight. Lose stdio or time out after forwarding and the
/// bridge closes: a late response can never satisfy the next request.
pub async fn bridge() -> Result<()> {
    let (pid, _) = inventory::omp_parent(std::process::id())
        .ok_or_else(|| Error::new("Start the Haste extension from OMP."))?;
    let (identity, name) = pipe::endpoint()?;
    let mut server = identity.listen(&format!("{name}-omp-{pid}"))?;
    let (tx, mut replies) = tokio::sync::mpsc::channel(1);
    std::thread::Builder::new()
        .name("haste-omp-input".into())
        .spawn(move || {
            let mut input = std::io::stdin().lock();
            loop {
                let mut line = Vec::new();
                if input
                    .by_ref()
                    .take(MAX_ANSWER_LINE)
                    .read_until(b'\n', &mut line)
                    .is_err()
                    || line.last() != Some(&b'\n')
                    || tx.blocking_send(line).is_err()
                {
                    return;
                }
            }
        })
        .map_err(offline)?;
    println!("ready");
    loop {
        tokio::select! {
            _ = replies.recv() => return Ok(()),
            connected = server.connect() => connected.map_err(offline)?,
        }
        if Identity::verify_client(&server).is_ok() {
            if let Ok(Ok(request)) = timeout(Duration::from_secs(2), request(&mut server)).await {
                std::io::stdout()
                    .lock()
                    .write_all(&request)
                    .map_err(offline)?;
                let response = timeout(Duration::from_secs(3), replies.recv())
                    .await
                    .map_err(offline)?
                    .ok_or_else(|| Error::new(OFFLINE))?;
                // DisconnectNamedPipe discards unread bytes. Let the reader close
                // its side after the LF before reusing this pipe instance.
                let _ = timeout(Duration::from_secs(2), async {
                    server.write_all(&response).await?;
                    server.read_u8().await
                })
                .await;
            }
        }
        server.disconnect().map_err(offline)?;
    }
}

async fn request(server: &mut NamedPipeServer) -> Result<Vec<u8>> {
    let mut line = Vec::new();
    BufReader::new(server.take(MAX))
        .read_until(b'\n', &mut line)
        .await
        .map_err(offline)?;
    if line.last() != Some(&b'\n') {
        return Err(Error::new(OFFLINE));
    }
    Ok(line)
}
