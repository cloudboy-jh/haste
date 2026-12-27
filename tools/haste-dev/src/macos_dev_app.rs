//! Stable ad-hoc app bundle for `cargo dev` on macOS.
//!
//! TCC attributes Accessibility to the app bundle responsible for a process.
//! When the dev runner spawns the staged binary directly from a shell, that
//! responsible app is the user's terminal/agent (which is rebuilt or shared,
//! and is not Haste). This bundle's launcher is compiled and signed once and
//! never changes when Haste is rebuilt; it spawns the staged binary as a child.
//! Granting **Haste Dev** Accessibility therefore covers every dev rebuild.
//!
//! Launch goes through `/usr/bin/open` so LaunchServices makes Haste Dev
//! responsible for itself. Control commands use a FIFO (stdin) and logs are
//! tailed from files.

use crate::{Args, Layout};
use std::ffi::CString;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const LAUNCHER_C: &str = r#"#include <errno.h>
#include <limits.h>
#include <mach-o/dyld.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>

static volatile pid_t child_pid = 0;
static void forward_signal(int sig) { pid_t p = child_pid; if (p > 0) kill(p, sig); }
static void write_text(const char *path, const char *text) {
  if (!path || !*path) return;
  FILE *f = fopen(path, "w");
  if (!f) return;
  fputs(text, f);
  fclose(f);
}
int main(int argc, char **argv) {
  const char *bin = getenv("HASTE_DEV_BIN");
  const char *workspace = getenv("HASTE_DEV_WORKSPACE");
  // Quit & Reopen starts this bundle without open's --env or stdin.
  // Keep the signed launcher responsible for the replacement watcher and app.
  int reopen = !bin || !*bin;
  if (reopen) {
    char path[PATH_MAX];
    uint32_t size = sizeof path;
    if (_NSGetExecutablePath(path, &size) != 0) return 127;
    char *slash = strrchr(path, '/');
    if (!slash) return 127;
    *slash = 0;
    if (chdir(path) || chdir("../../..")) return 127;
  }
  struct sigaction sa;
  memset(&sa, 0, sizeof sa);
  sa.sa_handler = forward_signal;
  sigemptyset(&sa.sa_mask);
  sigaction(SIGTERM, &sa, 0);
  sigaction(SIGINT, &sa, 0);
  sigaction(SIGHUP, &sa, 0);
  char pidbuf[32];
  snprintf(pidbuf, sizeof pidbuf, "%d\n", (int)getpid());
  write_text(getenv("HASTE_DEV_LAUNCHER_PID_FILE"), pidbuf);
  if (!reopen && workspace && *workspace) { if (chdir(workspace) != 0) { } }
  pid_t pid = fork();
  if (pid < 0) return 126;
  if (pid == 0) {
    if (reopen) {
      execl("bin/reopen", "haste-dev", "--reopen", "--settings", (char *)NULL);
      _exit(127);
    }
    char **args = calloc((size_t)argc + 1, sizeof(char *));
    if (!args) _exit(126);
    args[0] = (char *)bin;
    for (int i = 1; i < argc; i++) args[i] = argv[i];
    args[argc] = 0;
    execv(bin, args);
    _exit(127);
  }
  child_pid = pid;
  int status = 0;
  while (waitpid(pid, &status, 0) < 0) {
    if (errno != EINTR) break;
  }
  int code = 1;
  if (WIFEXITED(status)) code = WEXITSTATUS(status);
  else if (WIFSIGNALED(status)) code = 128 + WTERMSIG(status);
  char codebuf[32];
  snprintf(codebuf, sizeof codebuf, "%d\n", code);
  write_text(getenv("HASTE_DEV_EXIT_FILE"), codebuf);
  return code;
}
"#;

pub(super) const PLIST_PATH: &str = "tools/haste-dev/Info.plist";

fn fnv(parts: &[&[u8]]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in *part {
            hash ^= *byte as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

// `security find-identity` prints `1) <SHA-1> "Apple Development: Name (ID)"`.
// Two certificates are ambiguous, so the developer chooses with the env var.
fn only_development_identity(listing: &str) -> Option<&str> {
    let mut found = listing
        .lines()
        .filter(|line| line.contains("\"Apple Development: "))
        .filter_map(|line| line.split_whitespace().nth(1));
    found.next().filter(|_| found.next().is_none())
}

// The login Keychain checks the executable doing the read, not the launcher.
// An ad-hoc signature changes on every build, which discards “Always Allow”
// and prompts again. A development certificate keeps one identity.
pub(super) fn sign_companion(path: &Path, instance: &str) -> io::Result<()> {
    if let Some(identity) = std::env::var_os("HASTE_DEV_SIGN_IDENTITY") {
        return sign(path, instance, &identity);
    }
    let listing = Command::new("/usr/bin/security")
        .args(["find-identity", "-v", "-p", "codesigning"])
        .stdin(std::process::Stdio::null())
        .output()?;
    let listing = String::from_utf8_lossy(&listing.stdout);
    let Some(identity) = only_development_identity(&listing) else {
        eprintln!(
            "haste-dev: no single Apple Development certificate found; Keychain may ask again after each build"
        );
        return Ok(());
    };
    if let Err(error) = sign(path, instance, identity.as_ref()) {
        eprintln!("haste-dev: {error}; Keychain may ask again after this build");
    }
    Ok(())
}

fn sign(path: &Path, instance: &str, identity: &std::ffi::OsStr) -> io::Result<()> {
    let status = Command::new("/usr/bin/codesign")
        .args(["--force", "--timestamp=none", "--identifier"])
        .arg(format!("dev.haste.app.{instance}"))
        .arg("--sign")
        .arg(identity)
        .arg(path)
        .stdin(std::process::Stdio::null())
        .status()?;
    if !status.success() {
        return Err(io::Error::other("could not sign the Haste Dev companion"));
    }
    Ok(())
}

fn bundle_path(layout: &Layout) -> PathBuf {
    layout.root.join("Haste Dev.app")
}

// Keep the watcher outside the signed bundle. Cargo replaces it in place.
// Save only the tool search path: GUI launches don't inherit the shell's PATH.
pub(super) fn prepare_reopen(layout: &Layout, preview: bool) -> io::Result<()> {
    let link = layout.bin_dir.join("reopen");
    if preview {
        // A UI-only preview must never come back as a live microphone session.
        if let Err(err) = fs::remove_file(link) {
            if err.kind() != io::ErrorKind::NotFound {
                return Err(err);
            }
        }
        return Ok(());
    }
    let path = std::env::var_os("PATH").ok_or_else(|| io::Error::other("missing PATH"))?;
    fs::write(layout.bin_dir.join("dev-path"), path.as_bytes())?;
    let runner = std::env::current_exe()?;
    if fs::read_link(&link).ok().as_ref() != Some(&runner) {
        let incoming = layout.bin_dir.join("reopen.next");
        let _ = fs::remove_file(&incoming);
        std::os::unix::fs::symlink(runner, &incoming)?;
        fs::rename(incoming, link)?;
    }
    Ok(())
}

pub(super) fn ensure_bundle(layout: &Layout) -> io::Result<PathBuf> {
    let bundle = bundle_path(layout);
    // The watcher outlives builds of the companion. Read its responsible
    // app's privacy declarations on each launch, not at watcher compile time.
    let manifest = fs::read(layout.workspace.join(PLIST_PATH))?;
    // Only a launcher/plist change re-signs Haste Dev.app. Haste binary or
    // icon updates must never change the bundle signature: TCC keys the dev
    // Accessibility grant to it, and re-signing would drop the grant.
    let version = format!("{:016x}", fnv(&[LAUNCHER_C.as_bytes(), &manifest]));
    let version_file = layout.root.join("dev-app.version");
    let launcher = bundle.join("Contents/MacOS/launcher");
    let plist = bundle.join("Contents/Info.plist");
    let icon_dst = bundle.join("Contents/Resources/AppIcon.icns");
    if launcher.is_file() && icon_dst.is_file() && plist.is_file() && fs::read(&plist)? == manifest
    {
        if !version_file.is_file() {
            // Adopt only a current bundle; older plists lack required privacy keys.
            fs::write(&version_file, &version)?;
            let _ = fs::remove_file(layout.root.join("dev-app.stamp"));
            return Ok(bundle);
        }
        if fs::read_to_string(&version_file).ok().as_deref() == Some(version.as_str()) {
            return Ok(bundle);
        }
    }
    fs::create_dir_all(bundle.join("Contents/MacOS"))?;
    fs::create_dir_all(bundle.join("Contents/Resources"))?;
    let source = layout.root.join("dev-launcher.c");
    fs::write(&source, LAUNCHER_C)?;
    let status = Command::new("/usr/bin/clang")
        .args(["-O2", "-Wall", "-Werror", "-o"])
        .arg(&launcher)
        .arg(&source)
        .stdin(std::process::Stdio::null())
        .status()
        .map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("could not run clang for Haste Dev.app: {e}"),
            )
        })?;
    if !status.success() {
        return Err(io::Error::other("could not compile Haste Dev.app launcher"));
    }
    fs::write(&plist, manifest)?;
    fs::copy(layout.workspace.join("assets/app-icon/dev.icns"), icon_dst)?;
    let status = Command::new("/usr/bin/codesign")
        .args(["--force", "--deep", "--sign", "-"])
        .arg(&bundle)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    if !status.success() {
        return Err(io::Error::other("could not codesign Haste Dev.app"));
    }
    fs::write(&version_file, version)?;
    Ok(bundle)
}

fn mkfifo(path: &Path) -> io::Result<()> {
    let _ = fs::remove_file(path);
    let c = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "FIFO path contains NUL"))?;
    let result = unsafe { libc::mkfifo(c.as_ptr(), 0o600) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn alive(pid: u32) -> bool {
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    rc == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

fn read_new(path: &Path, offset: &mut u64, out: &mut Vec<u8>) {
    let Ok(mut file) = fs::File::open(path) else {
        return;
    };
    if file.seek(SeekFrom::Start(*offset)).is_err() {
        return;
    }
    let mut chunk = [0u8; 4096];
    while let Ok(n) = file.read(&mut chunk) {
        if n == 0 {
            break;
        }
        *offset += n as u64;
        out.extend_from_slice(&chunk[..n]);
    }
}

fn tail(path: PathBuf, stop: Arc<AtomicBool>, stderr: bool) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut offset = 0u64;
        let mut out = Vec::new();
        loop {
            read_new(&path, &mut offset, &mut out);
            if !out.is_empty() {
                if stderr {
                    let mut sink = io::stderr().lock();
                    let _ = sink.write_all(&out);
                    let _ = sink.flush();
                } else {
                    let mut sink = io::stdout().lock();
                    let _ = sink.write_all(&out);
                    let _ = sink.flush();
                }
                out.clear();
            }
            if stop.load(Ordering::Relaxed) {
                read_new(&path, &mut offset, &mut out);
                if !out.is_empty() {
                    if stderr {
                        let mut sink = io::stderr().lock();
                        let _ = sink.write_all(&out);
                        let _ = sink.flush();
                    } else {
                        let mut sink = io::stdout().lock();
                        let _ = sink.write_all(&out);
                        let _ = sink.flush();
                    }
                }
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
    })
}

pub(crate) struct BundleApp {
    control: Option<fs::File>,
    pid: u32,
    pid_file: PathBuf,
    exit_file: PathBuf,
    log_stop: Arc<AtomicBool>,
    logs: Vec<JoinHandle<()>>,
    finished: bool,
}

impl BundleApp {
    pub(crate) fn pid(&self) -> u32 {
        self.pid
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        let Some(file) = self.control.as_mut() else {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "app control pipe closed",
            ));
        };
        file.write_all(bytes)?;
        file.flush()
    }

    pub(crate) fn poll(&mut self) -> io::Result<Option<i32>> {
        if self.finished {
            return Ok(None);
        }
        if alive(self.pid) {
            return Ok(None);
        }
        let code = fs::read_to_string(&self.exit_file)
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(0);
        self.cleanup();
        self.finished = true;
        Ok(Some(code))
    }

    pub(crate) fn stop(&mut self) {
        self.control.take();
        let deadline = Instant::now() + Duration::from_secs(1);
        while alive(self.pid) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        if alive(self.pid) {
            unsafe { libc::kill(self.pid as libc::pid_t, libc::SIGTERM) };
            let deadline = Instant::now() + Duration::from_millis(500);
            while alive(self.pid) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(20));
            }
            if alive(self.pid) {
                unsafe { libc::kill(self.pid as libc::pid_t, libc::SIGKILL) };
            }
        }
        self.cleanup();
        self.finished = true;
    }

    fn cleanup(&mut self) {
        self.control.take();
        let _ = fs::remove_file(&self.pid_file);
        self.log_stop.store(true, Ordering::Relaxed);
        for handle in self.logs.drain(..) {
            let _ = handle.join();
        }
    }
}

impl Drop for BundleApp {
    fn drop(&mut self) {
        if !self.finished {
            self.stop();
        }
    }
}

pub(crate) fn launch(layout: &Layout, args: &Args, background: bool) -> io::Result<BundleApp> {
    let bundle = ensure_bundle(layout)?;
    let run_dir = layout.root.join("run");
    fs::create_dir_all(&run_dir)?;
    let control_path = run_dir.join("control.fifo");
    let stdout_log = run_dir.join("stdout.log");
    let stderr_log = run_dir.join("stderr.log");
    let pid_file = run_dir.join("launcher.pid");
    let exit_file = run_dir.join("launcher.exit");
    for stale in [&pid_file, &exit_file, &stdout_log, &stderr_log] {
        let _ = fs::remove_file(stale);
    }
    mkfifo(&control_path)?;
    let control = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&control_path)?;

    let mut cmd = Command::new("/usr/bin/open");
    cmd.arg("-n")
        .env_remove("HASTE_PREVIEW")
        .env_remove("HASTE_DEV_AUTH_INSTANCE")
        .env_remove("HASTE_DEV_AUTH_DIR");
    if background || args.settings == Some(false) {
        cmd.arg("-g");
    }
    let mut envs: Vec<(String, String)> = vec![
        (
            "HASTE_DATA_DIR".into(),
            layout.data_dir.display().to_string(),
        ),
        ("HASTE_INSTANCE".into(), layout.instance.clone()),
        ("HASTE_DEV_RUNNER".into(), "1".into()),
        (
            "HASTE_DEV_BIN".into(),
            layout.staged_exe().display().to_string(),
        ),
        (
            "HASTE_DEV_WORKSPACE".into(),
            layout.workspace.display().to_string(),
        ),
        (
            "HASTE_DEV_LAUNCHER_PID_FILE".into(),
            pid_file.display().to_string(),
        ),
        (
            "HASTE_DEV_EXIT_FILE".into(),
            exit_file.display().to_string(),
        ),
    ];
    if args.preview {
        envs.push(("HASTE_PREVIEW".into(), "1".into()));
    }
    if let Some(auth) = &layout.auth {
        envs.push(("HASTE_DEV_AUTH_INSTANCE".into(), auth.instance.clone()));
        envs.push(("HASTE_DEV_AUTH_DIR".into(), auth.dir.display().to_string()));
    }
    for key in ["PATH", "HOME", "TMPDIR", "USER"] {
        if let Some(value) = std::env::var_os(key) {
            envs.push((key.into(), value.to_string_lossy().into_owned()));
        }
    }
    for (key, value) in envs {
        cmd.arg("--env").arg(format!("{key}={value}"));
    }
    cmd.arg("--stdin")
        .arg(&control_path)
        .arg("--stdout")
        .arg(&stdout_log)
        .arg("--stderr")
        .arg(&stderr_log)
        .arg("-a")
        .arg(&bundle);
    if let Some(settings) = args.settings {
        cmd.arg("--args").arg("app");
        if settings {
            cmd.arg("--settings");
        }
    }
    cmd.stdin(std::process::Stdio::null());
    let output = cmd.output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "could not launch Haste Dev.app: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let pid = loop {
        if let Ok(text) = fs::read_to_string(&pid_file) {
            if let Ok(pid) = text.trim().parse::<u32>() {
                if pid > 0 {
                    break pid;
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Haste Dev.app did not start",
            ));
        }
        thread::sleep(Duration::from_millis(20));
    };
    let log_stop = Arc::new(AtomicBool::new(false));
    let logs = vec![
        tail(stdout_log, Arc::clone(&log_stop), false),
        tail(stderr_log, Arc::clone(&log_stop), true),
    ];
    Ok(BundleApp {
        control: Some(control),
        pid,
        pid_file,
        exit_file,
        log_stop,
        logs,
        finished: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_only_with_an_unambiguous_development_certificate() {
        let one = "  1) AAAA \"Apple Development: Dev (T1)\"\n  2) CCCC \"Developer ID Application: Dev (T1)\"\n     2 valid identities found\n";
        assert_eq!(only_development_identity(one), Some("AAAA"));
        let two = format!("{one}  3) BBBB \"Apple Development: Other (T2)\"\n");
        assert_eq!(only_development_identity(&two), None);
        assert_eq!(
            only_development_identity("     0 valid identities found\n"),
            None
        );
    }
}
