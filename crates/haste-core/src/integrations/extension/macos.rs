//! macOS Haste Tabs bridge: Chrome/Brave native-messaging manifests plus a
//! per-user Unix socket that forwards frames between the extension and Haste.
//!
//! The native host process is launched by either browser and hosts the socket;
//! Haste connects as a client. Only the same user may connect, and the native
//! host verifies its ancestor is Brave or Chrome before forwarding anything.

use super::{valid_browser, valid_id, Error, Result, PROTOCOL};
use std::collections::BTreeMap;
use std::ffi::c_int;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout, Instant};

const REQUEST_LIMIT: usize = 64 * 1024;
const RESPONSE_LIMIT: usize = 1024 * 1024;
const CLIENT_IO: Duration = Duration::from_secs(1);
const NATIVE_IO: Duration = Duration::from_secs(7);

#[link(name = "System")]
extern "C" {
    fn getpeereid(fd: c_int, euid: *mut libc::uid_t, egid: *mut libc::gid_t) -> c_int;
}

fn current_uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn config_root() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| Error::new("could not locate the current user's home folder"))
}

fn app_support(browser: &str) -> Result<PathBuf> {
    let home = config_root()?;
    Ok(match browser {
        "brave" => home.join("Library/Application Support/BraveSoftware/Brave-Browser"),
        "chrome" => home.join("Library/Application Support/Google/Chrome"),
        _ => return Err(Error::new("Choose Brave or Chrome.")),
    })
}

fn staged_data(exe: &std::path::Path) -> Option<PathBuf> {
    let bin = exe.parent()?;
    bin.ends_with("haste-dev/bin")
        .then(|| bin.with_file_name("data"))
}

fn pairing_file() -> PathBuf {
    // Brave starts the native host directly from its manifest, without
    // cargo dev's environment. Resolve the staged binary's own checkout.
    let data = if std::env::var_os("HASTE_DATA_DIR").is_none() {
        std::env::current_exe()
            .ok()
            .and_then(|exe| staged_data(&exe))
    } else {
        None
    };
    data.unwrap_or_else(crate::storage::data_dir)
        .join("tabs_pairing.json")
}

fn pairings() -> Result<BTreeMap<String, String>> {
    let path = pairing_file();
    match std::fs::read(&path) {
        Ok(bytes) => {
            let map: BTreeMap<String, String> = serde_json::from_slice(&bytes)
                .map_err(|_| Error::new("invalid Haste tab bridge registration"))?;
            for id in map.values() {
                if !valid_id(id) {
                    return Err(Error::new("invalid Haste tab bridge registration"));
                }
            }
            Ok(map)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(_) => Err(Error::new(
            "could not read the Haste tab bridge registration",
        )),
    }
}

fn write_pairings(map: &BTreeMap<String, String>) -> Result<()> {
    let path = pairing_file();
    let dir = path
        .parent()
        .ok_or_else(|| Error::new("could not locate the Haste data folder"))?;
    std::fs::create_dir_all(dir)
        .map_err(|e| Error::new(format!("could not create the Haste data folder: {e}")))?;
    let nonce = getrandom::u64().map_err(|_| Error::new("could not stage pairing"))?;
    let tmp = dir.join(format!("tabs_pairing.{nonce}.tmp"));
    let text = serde_json::to_vec_pretty(map)
        .map_err(|_| Error::new("could not encode the tab bridge registration"))?;
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, &path))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            Error::new(format!("could not save the tab bridge registration: {e}"))
        })
}

pub(super) fn read_id(browser: &str) -> Result<Option<String>> {
    if !valid_browser(browser) {
        return Err(Error::new("Choose Brave or Chrome."));
    }
    Ok(pairings()?.get(browser).cloned())
}

pub(super) fn paired(browser: &str) -> Result<String> {
    read_id(browser)?.ok_or_else(|| Error::new(format!(
        "unavailable: Set up Haste Tabs for {browser} in Settings → Devices → Browser → Advanced → Background tabs."
    )))
}

pub(super) fn install(id: &str, browser: &str) -> Result<()> {
    if !valid_id(id) || !valid_browser(browser) {
        return Err(Error::new(
            "expected a 32-letter extension ID (a-p) and brave or chrome",
        ));
    }
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|_| Error::new("could not locate the Haste executable"))?;
    if !exe.is_absolute() {
        return Err(Error::new(
            "the tab bridge requires an absolute executable path",
        ));
    }
    let mut map = pairings()?;
    map.insert(browser.to_string(), id.to_string());
    let mut allowed = Vec::new();
    for value in map.values() {
        let origin = format!("chrome-extension://{value}/");
        if !allowed.contains(&origin) {
            allowed.push(origin);
        }
    }
    let manifest = serde_json::json!({
        "name": "com.haste.tabs",
        "description": "Haste tab bridge",
        "type": "stdio",
        "path": exe.to_str().ok_or_else(|| Error::new("the Haste executable path is not Unicode"))?,
        "allowed_origins": allowed,
    });
    let text = manifest.to_string();
    let nonce = getrandom::u64().map_err(|_| Error::new("could not stage the host manifest"))?;
    for target in ["chrome", "brave"] {
        let dir = app_support(target)?.join("NativeMessagingHosts");
        std::fs::create_dir_all(&dir)
            .map_err(|_| Error::new("could not create the browser NativeMessagingHosts folder"))?;
        let file = dir.join("com.haste.tabs.json");
        let pending = dir.join(format!("com.haste.tabs.{nonce}.tmp"));
        std::fs::write(&pending, &text)
            .and_then(|_| std::fs::rename(&pending, &file))
            .map_err(|e| {
                let _ = std::fs::remove_file(&pending);
                Error::new(format!(
                    "could not write the native messaging manifest: {e}"
                ))
            })?;
    }
    write_pairings(&map)
}

fn tabs_dir() -> Result<PathBuf> {
    let dir = PathBuf::from(format!("/tmp/haste-tabs-{}", current_uid()));
    let mut builder = std::fs::DirBuilder::new();
    builder.mode(0o700);
    match builder.create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => {
            return Err(Error::new(format!(
                "could not create the tab bridge folder: {e}"
            )))
        }
    }
    let metadata = std::fs::symlink_metadata(&dir)
        .map_err(|e| Error::new(format!("could not inspect the tab bridge folder: {e}")))?;
    if !metadata.is_dir() || metadata.uid() != current_uid() {
        return Err(Error::new(
            "the tab bridge folder is not private to this user",
        ));
    }
    if metadata.mode() & 0o077 != 0 {
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

fn socket_prefix(browser: &str, id: &str) -> Result<String> {
    if !valid_browser(browser) || !valid_id(id) {
        return Err(Error::new("invalid Haste tab bridge pairing"));
    }
    let prefix = if browser == "brave" { 'b' } else { 'c' };
    Ok(format!("{prefix}-{id}.sock"))
}

fn parent_pid(pid: u32) -> Option<u32> {
    let output = std::process::Command::new("/bin/ps")
        .args(["-o", "ppid=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|parent| *parent > 0 && *parent != pid)
}

/// Identify Brave or Chrome from the native host's process ancestry.
pub(super) fn launching_browser() -> Result<&'static str> {
    let denied = || Error::new("native host must be started by Brave or Chrome");
    let mut pid = std::process::id();
    for _ in 0..4 {
        let parent = parent_pid(pid).ok_or_else(denied)?;
        pid = parent;
        let Some(path) = crate::platform::macos::executable_path(pid) else {
            continue;
        };
        let lower = path.to_ascii_lowercase();
        if lower.contains("/brave browser.app/") || lower.ends_with("/brave browser") {
            return Ok("brave");
        }
        if lower.contains("/google chrome.app/") || lower.ends_with("/google chrome") {
            return Ok("chrome");
        }
    }
    Err(denied())
}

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

fn client_is_same_user(stream: &UnixStream) -> bool {
    let mut uid: libc::uid_t = u32::MAX;
    let mut gid: libc::gid_t = u32::MAX;
    let ok = unsafe { getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) == 0 };
    ok && uid == current_uid()
}

async fn read_request(stream: &mut UnixStream, browser: &str) -> io::Result<Vec<u8>> {
    let len = stream.read_u32_le().await?;
    let mut request = frame(len, REQUEST_LIMIT)?;
    stream.read_exact(&mut request).await?;
    let message: serde_json::Value = serde_json::from_slice(&request)?;
    let id = message["id"].as_str().unwrap_or_default();
    if id.len() != 32
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
        || message["protocol"] != PROTOCOL
        || message["command"]["browser"] != browser
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(request)
}

async fn serve(listener: UnixListener, browser: &str, extension_id: &str) -> Result<()> {
    let (sender, mut replies) = mpsc::channel(1);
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
            accepted = listener.accept() => {
                let (mut stream, _) = accepted.map_err(|e| Error::new(format!("tab bridge accept: {e}")))?;
                if !client_is_same_user(&stream) {
                    continue;
                }
                let Ok(Ok(request)) = timeout(CLIENT_IO, read_request(&mut stream, browser)).await else {
                    continue;
                };
                if read_id(browser)?.as_deref() != Some(extension_id) {
                    return Err(Error::new("The Haste Tabs pairing changed."));
                }
                // A queued client may already have timed out or revoked
                // access while another action held the native port.
                if !matches!(stream.try_read(&mut [0]), Err(e) if e.kind() == io::ErrorKind::WouldBlock) {
                    continue;
                }
                send_native(&request).map_err(|_| Error::new("native tab port disconnected"))?;
                // One command at a time. On timeout end the port so a late
                // reply can never be attributed to the next request.
                let reply = tokio::select! {
                    biased;
                    // Dropping the client cancels the in-flight tab action.
                    _ = stream.read_u8() => return Ok(()),
                    result = timeout(NATIVE_IO, replies.recv()) => match result {
                        Ok(Some(reply)) => reply,
                        _ => return Ok(()),
                    }
                };
                let _ = timeout(CLIENT_IO, async {
                    stream.write_u32_le(reply.len() as u32).await?;
                    stream.write_all(&reply).await?;
                    stream.flush().await
                }).await;
            }
        }
    }
}

pub(super) fn host() -> Result<()> {
    let browser = launching_browser()?;
    let id = paired(browser)?;
    let expected = format!("chrome-extension://{id}/");
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(&expected)) {
        return Err(Error::new("unregistered extension origin"));
    }
    // Two profiles can load the same unpacked extension ID. Never unlink
    // another live host's socket or let the last profile silently win.
    let prefix = socket_prefix(browser, &id)?;
    let path = tabs_dir()?.join(format!("{prefix}.{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::new(format!("could not start the tab bridge: {e}")))?
        .block_on(async {
            let listener = UnixListener::bind(&path)
                .map_err(|e| Error::new(format!("could not bind the tab bridge socket: {e}")))?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| Error::new(format!("could not protect the tab bridge socket: {e}")))?;
            serve(listener, browser, &id).await
        });
    let _ = std::fs::remove_file(&path);
    result
}

// Probe connections only; no command bytes leave until the profile is unique.
// Include the original unsuffixed socket during upgrades.
async fn profile(dir: &std::path::Path, prefix: &str) -> Result<Option<UnixStream>> {
    let unavailable = |_| Error::new("unavailable: cannot identify the Haste Tabs profile");
    let mut selected = None;
    for entry in std::fs::read_dir(dir).map_err(unavailable)? {
        let entry = entry.map_err(unavailable)?;
        let name = entry.file_name();
        let Some(suffix) = name.to_str().and_then(|name| name.strip_prefix(prefix)) else {
            continue;
        };
        if !suffix.is_empty()
            && !suffix
                .strip_prefix('.')
                .is_some_and(|pid| pid.parse::<u32>().is_ok())
        {
            continue;
        }
        match UnixStream::connect(entry.path()).await {
            Ok(stream) if selected.is_none() => selected = Some(stream),
            Ok(_) => {
                return Err(Error::new(
                    "blocked: enable Haste Tabs in only one browser profile.",
                ))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                // Stale socket left behind by a terminated native host.
                if !suffix.is_empty() {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
            Err(e) => return Err(unavailable(e)),
        }
    }
    Ok(selected)
}

pub(super) async fn exchange(browser: &str, request: &[u8]) -> Result<Vec<u8>> {
    if request.len() > REQUEST_LIMIT {
        return Err(Error::new("tab request too large"));
    }
    let id = paired(browser)?;
    let prefix = socket_prefix(browser, &id)?;
    let dir = tabs_dir()?;
    let until = Instant::now() + Duration::from_millis(500);
    let mut stream = loop {
        match profile(&dir, &prefix).await? {
            Some(stream) => break stream,
            None if Instant::now() < until => sleep(Duration::from_millis(10)).await,
            None => {
                return Err(Error::with_fix(
                    format!("unavailable: reload Haste Tabs in your paired {browser} profile"),
                    "Only one profile per browser can be connected.",
                ));
            }
        }
    };
    timeout(NATIVE_IO + CLIENT_IO, async {
        stream.write_u32_le(request.len() as u32).await?;
        stream.write_all(request).await?;
        stream.flush().await?;
        let mut response = frame(stream.read_u32_le().await?, RESPONSE_LIMIT)?;
        stream.read_exact(&mut response).await?;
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
    fn browser_launched_host_reads_only_its_staged_checkout() {
        assert_eq!(
            staged_data(std::path::Path::new("/checkout/target/haste-dev/bin/haste")),
            Some(PathBuf::from("/checkout/target/haste-dev/data"))
        );
        assert_eq!(
            staged_data(std::path::Path::new(
                "/Applications/Haste.app/Contents/MacOS/haste"
            )),
            None
        );
    }

    #[tokio::test]
    async fn simultaneous_profiles_receive_no_request_bytes() {
        let dir = PathBuf::from(format!("/tmp/haste-test-{:x}", getrandom::u64().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        let a = UnixListener::bind(dir.join("brave.sock.1")).unwrap();
        let b = UnixListener::bind(dir.join("brave.sock.2")).unwrap();
        assert!(profile(&dir, "brave.sock").await.is_err());
        for listener in [a, b] {
            let (mut client, _) = timeout(CLIENT_IO, listener.accept())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                client.read_u8().await.unwrap_err().kind(),
                io::ErrorKind::UnexpectedEof
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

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
