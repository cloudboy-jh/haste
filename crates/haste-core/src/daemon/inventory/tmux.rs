//! Read only the current user's existing default server. Never search PATH,
//! start a server, attach, or request names, titles, commands or pane text.

use super::process::{executable, Records};
use super::ProcessId;
use std::fs;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const FORMAT: &str =
    "#{pid} #{session_id} #{window_id} #{pane_id} #{session_attached} #{pane_pid} #{pane_dead}";

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Pane {
    pub(super) server: u32,
    pub(super) session: u32,
    pub(super) window: u32,
    pub(super) pane: u32,
    pub(super) attached: bool,
    pub(super) child: u32,
}

fn parse(row: &str) -> Option<Pane> {
    let mut fields = row.split(' ');
    let pane = Pane {
        server: fields.next()?.parse().ok()?,
        session: fields.next()?.strip_prefix('$')?.parse().ok()?,
        window: fields.next()?.strip_prefix('@')?.parse().ok()?,
        pane: fields.next()?.strip_prefix('%')?.parse().ok()?,
        attached: fields.next()?.parse::<u32>().ok()? != 0,
        child: fields.next()?.parse().ok()?,
    };
    (fields.next()? == "0" && fields.next().is_none()).then_some(pane)
}

fn endpoint(verified: impl Fn(&Path) -> bool) -> Option<(PathBuf, PathBuf)> {
    let uid = unsafe { libc::geteuid() };
    let directory = PathBuf::from(format!("/private/tmp/tmux-{uid}"));
    let dir = fs::symlink_metadata(&directory).ok()?;
    if !dir.is_dir() || dir.uid() != uid || dir.mode() & 0o077 != 0 {
        return None;
    }
    let socket = directory.join("default");
    let node = fs::symlink_metadata(&socket).ok()?;
    if !node.file_type().is_socket() || node.uid() != uid {
        return None;
    }
    let binary = [
        "/opt/homebrew/bin/tmux",
        "/usr/local/bin/tmux",
        "/opt/local/bin/tmux",
    ]
    .into_iter()
    .filter_map(|bin| fs::canonicalize(bin).ok())
    .find(|path| {
        fs::metadata(path).is_ok_and(|file| {
            file.is_file() && (file.uid() == uid || file.uid() == 0) && file.mode() & 0o022 == 0
        }) && verified(path)
    })?;
    Some((binary, socket))
}

fn client(binary: &Path, socket: &Path) -> Command {
    let mut command = Command::new(binary);
    command
        .env_clear()
        .current_dir("/")
        .args(["-N", "-S"])
        .arg(socket);
    command
}

pub(crate) fn tmux_client(server: ProcessId) -> Option<Command> {
    let path = crate::platform::macos::executable_path(server.pid)?;
    let (binary, socket) = endpoint(|bin| bin == Path::new(&path))?;
    (super::boot().ok()? == server.boot
        && super::process_start_us(server.pid)? == server.started_us)
        .then(|| client(&binary, &socket))
}

// A wedged socket, oversized response or unsupported client loses only this
// optional source. Drain the pipe while the child runs, never wait on a full pipe.
pub(crate) fn bounded_output(
    command: &mut Command,
    limit: u64,
    timeout: Duration,
) -> Option<Vec<u8>> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let result = read(&mut child, limit, timeout);
    if result.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn read(child: &mut Child, limit: u64, timeout: Duration) -> Option<Vec<u8>> {
    let pipe = child.stdout.take()?;
    let fd = pipe.as_raw_fd();
    if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } == -1 {
        return None;
    }
    let mut stream = pipe.take(limit + 1);
    let mut bytes = Vec::new();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match stream.read_to_end(&mut bytes) {
            Ok(_) if bytes.len() as u64 > limit => return None,
            Ok(_) => {
                if let Some(status) = child.try_wait().ok()? {
                    return status.success().then_some(bytes);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(_) => return None,
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    None
}

pub(super) fn panes(records: &Records) -> Vec<Pane> {
    if !records
        .values()
        .any(|r| executable(&r.path) == "tmux" && r.permitted(records))
    {
        return Vec::new();
    }
    let Some((binary, socket)) = endpoint(|path| {
        records
            .iter()
            .any(|(&pid, r)| Path::new(&r.path) == path && r.permitted(records) && r.current(pid))
    }) else {
        return Vec::new();
    };
    let Some(bytes) = bounded_output(
        client(&binary, &socket).args(["list-panes", "-a", "-F", FORMAT]),
        64 * 1024,
        Duration::from_millis(300),
    ) else {
        return Vec::new();
    };
    let Ok(output) = std::str::from_utf8(&bytes) else {
        return Vec::new();
    };
    let mut panes: Vec<_> = output
        .lines()
        .filter_map(parse)
        .filter(|pane| {
            records
                .get(&pane.server)
                .is_some_and(|r| Path::new(&r.path) == binary)
                && records
                    .get(&pane.child)
                    .is_some_and(|r| r.stamp.parent == pane.server)
        })
        .collect();
    panes.sort_unstable();
    panes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_panes_keep_native_ids_and_dead_or_incomplete_rows_are_ignored() {
        let pane = parse("47 $0 @1 %2 0 84 0").unwrap();
        assert_eq!(
            (pane.server, pane.session, pane.window, pane.pane),
            (47, 0, 1, 2)
        );
        assert!(!pane.attached);
        assert!(parse("47 $0 @1 %2 0 84 1").is_none());
        assert!(parse("47 $0 @1 %2 1 84").is_none());
        assert!(parse("47 $0 @1 %2 1 84 0 title").is_none());
    }
}
