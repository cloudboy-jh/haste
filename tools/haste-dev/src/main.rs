//! `cargo dev`: isolated, hot-restarting Haste desktop companion.
//!
//! - Builds with `--profile preview` (`opt-level = 2` on deps, fast relink on
//!   Haste's own crates).
//! - Stages a runnable copy into `<target>/haste-dev/bin/` so a running
//!   Windows `.exe` never blocks Cargo's linker.
//! - Isolates local data under `<target>/haste-dev/`. Live worktrees share
//!   only the dev ChatGPT session, scoped to the main checkout.
//! - On macOS, launches through a stable ad-hoc `Haste Dev.app` bundle so TCC
//!   attributes Accessibility to Haste Dev and the grant survives rebuilds.
//! - Keeps the current app running until the replacement builds and work drains.

#[cfg(target_os = "macos")]
mod macos_dev_app;

use clap::Parser;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const WATCHED_ROOTS: &[&str] = &[
    "crates",
    "assets",
    "Cargo.toml",
    "Cargo.lock",
    ".cargo/config.toml",
    #[cfg(target_os = "macos")]
    macos_dev_app::PLIST_PATH,
];
const POLL: Duration = Duration::from_millis(100);
const QUIET: Duration = Duration::from_millis(250);
const HELP: &str = "The default companion uses live shortcuts, microphone, accounts and tools.
Rebuilds wait for active work. Quit from the tray or use cargo dev --stop.

Only with cargo dev --preview (press Enter after each command):
  p  next pill state    c  cursor demo    s  Settings    o  onboarding
  t  toggle tray        x  close window   home  Home
  r  restart            q  quit           h  help";

#[derive(Parser)]
#[command(
    name = "haste-dev",
    about = "Watch, build and run the full Haste companion in an isolated dev instance",
    after_help = HELP
)]
struct Args {
    /// Show manual UI demos without accounts, shortcuts, recording or tools
    #[arg(long, conflicts_with = "extra")]
    preview: bool,
    /// The signed launcher is already running after macOS Quit & Reopen.
    #[cfg(target_os = "macos")]
    #[arg(long, hide = true, conflicts_with_all = ["preview", "stop", "build_only", "extra"])]
    reopen: bool,
    /// Stop any running Haste dev instance for this checkout and exit
    #[arg(long)]
    stop: bool,
    /// Build and stage once without launching or watching (smoke check)
    #[arg(long)]
    build_only: bool,
    /// Open Settings instead of Home (use --settings=false to start in the tray)
    #[arg(long, action = clap::ArgAction::Set, num_args = 0..=1, require_equals = true,
          default_missing_value = "true")]
    settings: Option<bool>,
    /// Run an isolated Haste CLI command once instead of watching the desktop
    #[arg(last = true, conflicts_with_all = ["stop", "build_only"])]
    extra: Vec<OsString>,
}

struct Layout {
    workspace: PathBuf,
    target: PathBuf,
    root: PathBuf,
    bin_dir: PathBuf,
    data_dir: PathBuf,
    instance: String,
    auth: Option<DevAuth>,
    pid_file: PathBuf,
    stop_file: PathBuf,
}

impl Layout {
    fn discover(args: &Args) -> io::Result<Self> {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("tools/haste-dev is in the workspace")
            .to_path_buf();
        let target = match std::env::var_os("CARGO_TARGET_DIR") {
            Some(path) => std::env::current_dir()?.join(path),
            None => workspace.join("target"),
        };
        let root = target.join("haste-dev");
        let bin_dir = root.join("bin");
        let data_dir = root.join(if args.preview { "preview-data" } else { "data" });
        // storage::data_dir expects a UTF-8 environment value. Never let an
        // unrepresentable dev path make the child fall back to production.
        if data_dir.to_str().is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "dev data path is not UTF-8",
            ));
        }
        let canonical = fs::canonicalize(&workspace).unwrap_or_else(|_| workspace.clone());
        let instance = instance_name(&canonical);
        let auth = if args.preview || args.stop || args.build_only {
            None
        } else {
            Some(DevAuth::discover(&canonical, &instance)?)
        };
        let pid_file = root.join("preview.pid");
        let stop_file = root.join("stop");
        Ok(Self {
            workspace,
            target,
            root,
            bin_dir,
            data_dir,
            instance,
            auth,
            pid_file,
            stop_file,
        })
    }

    fn ensure_dirs(&self) -> io::Result<()> {
        fs::create_dir_all(&self.bin_dir)?;
        fs::create_dir_all(&self.data_dir)?;
        Ok(())
    }

    // Never kill a PID from disk: after a crash the OS may have reassigned it.
    // The lock's owner can stop exactly its own child, including during a rebuild.
    fn claim(&self, stop: bool, reopening: bool) -> io::Result<(fs::File, bool)> {
        let owner = fs::File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.bin_dir.join("runner.lock"))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut requested = false;
        loop {
            match owner.try_lock() {
                Ok(()) => break,
                Err(fs::TryLockError::Error(e)) => return Err(e),
                // LaunchServices can start the new launcher before the old
                // watcher has reaped its child. Never evict a live instance.
                Err(fs::TryLockError::WouldBlock) if reopening && Instant::now() < deadline => {
                    std::thread::sleep(POLL);
                }
                Err(fs::TryLockError::WouldBlock) if !stop => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "a dev instance is already running; use cargo dev --stop to quit it",
                    ));
                }
                Err(fs::TryLockError::WouldBlock) if !requested => {
                    fs::write(&self.stop_file, [])?;
                    requested = true;
                }
                Err(fs::TryLockError::WouldBlock) if Instant::now() >= deadline => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "another dev runner did not stop",
                    ));
                }
                Err(fs::TryLockError::WouldBlock) => std::thread::sleep(POLL),
            }
        }
        if self.stop_file.try_exists()? {
            fs::remove_file(&self.stop_file)?;
        }
        let _ = fs::remove_file(&self.pid_file);
        Ok((owner, requested))
    }

    fn built_exe(&self) -> PathBuf {
        self.target.join("preview").join(exe_name("haste"))
    }

    fn staged_exe(&self) -> PathBuf {
        self.bin_dir.join(exe_name("haste"))
    }

    fn next_exe(&self) -> PathBuf {
        self.bin_dir.join(exe_name("haste.next"))
    }
}

struct DevAuth {
    instance: String,
    dir: PathBuf,
}

impl DevAuth {
    fn discover(workspace: &Path, local_instance: &str) -> io::Result<Self> {
        let instance = main_checkout(workspace)
            .as_deref()
            .map(instance_name)
            .unwrap_or_else(|| local_instance.to_owned());

        #[cfg(windows)]
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        #[cfg(target_os = "macos")]
        let base = std::env::home_dir().map(|home| home.join("Library/Application Support"));
        #[cfg(not(any(windows, target_os = "macos")))]
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| std::env::home_dir().map(|home| home.join(".local/share")));

        let base = base
            .filter(|path| path.is_absolute() && path.to_str().is_some())
            .ok_or_else(|| io::Error::other("no absolute user data path for dev credentials"))?;
        let dir = base.join("haste-dev").join(&instance);
        Ok(Self { instance, dir })
    }
}

fn main_checkout(workspace: &Path) -> Option<PathBuf> {
    // A linked worktree has a .git file. Don't adopt an enclosing repository
    // when running from an unpacked source tree, or a caller's Git environment.
    if !workspace.join(".git").is_file() {
        return None;
    }
    let output = Command::new("git")
        .current_dir(workspace)
        .env_remove("GIT_DIR")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_WORK_TREE")
        .args(["worktree", "list", "--porcelain", "-z"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    fs::canonicalize(first_worktree(&output.stdout)?).ok()
}

fn first_worktree(list: &[u8]) -> Option<&Path> {
    // Git lists the main checkout first. NUL delimiters disable path quoting.
    let first = list.split(|&byte| byte == 0).next()?;
    let main = std::str::from_utf8(first.strip_prefix(b"worktree ")?).ok()?;
    Some(Path::new(main))
}

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

fn instance_name(path: &Path) -> String {
    let mut s = path.to_string_lossy().to_string();
    if cfg!(windows) {
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            s = stripped.to_string();
        }
        s = s.to_ascii_lowercase();
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in s.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("haste-dev-{:06x}", hash & 0xff_ffff)
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("haste-dev: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> io::Result<ExitCode> {
    #[cfg(target_os = "macos")]
    let reopening = args.reopen;
    #[cfg(target_os = "macos")]
    if reopening {
        // The launcher starts us in <target>/haste-dev. Restore the build
        // environment before any threads start, including for custom targets.
        use std::os::unix::ffi::OsStringExt;
        let target = fs::canonicalize("..")?;
        let path = fs::read("bin/dev-path")?;
        std::env::set_var("CARGO_TARGET_DIR", target);
        std::env::set_var("PATH", OsString::from_vec(path));
    }
    #[cfg(not(target_os = "macos"))]
    let reopening = false;
    let layout = Layout::discover(&args)?;
    layout.ensure_dirs()?;
    let (_owner, stopped) = layout.claim(args.stop, reopening)?;
    if args.stop {
        let message = if stopped { "stopped" } else { "not running" };
        eprintln!("haste-dev [{}]: {message}", layout.instance);
        return Ok(ExitCode::SUCCESS);
    }

    let interactive = args.extra.is_empty() && !args.build_only;
    if interactive {
        eprintln!(
            "haste-dev [{}]: watching crates/ and assets/, data: {}",
            layout.instance,
            layout.data_dir.display()
        );
        if args.preview {
            eprintln!("{HELP}");
        } else {
            eprintln!("haste-dev: live companion; quit from the tray or use cargo dev --stop");
        }
    }
    let commands = (interactive && args.preview).then(read_commands);
    let mut pending = String::new();
    // Snapshot before spawning Cargo, so edits made during *any* build count.
    let mut snapshot = interactive.then(|| scan_tree(&layout.workspace));
    let mut dirty_since = None;
    let mut staged = reopening;
    let mut replacing = false;
    let mut runner = Runner {
        layout: &layout,
        args: &args,
        build: None,
        app: None,
    };
    if reopening {
        // Use the last successful build even if a source edit no longer builds.
        runner.launch()?;
    } else {
        runner.build = Some(build_preview(&layout)?);
    }

    loop {
        if layout.stop_file.try_exists()? {
            return Ok(ExitCode::SUCCESS);
        }
        if let Some(code) = runner.app_exit_code()? {
            let _ = fs::remove_file(&layout.pid_file);
            if !interactive {
                return Ok(ExitCode::from(code.clamp(0, 255) as u8));
            }
            if replacing {
                replacing = false;
                if let Err(err) = runner.install() {
                    eprintln!("haste-dev: install failed: {err}; keeping previous build");
                }
                runner.launch_background()?;
            } else if args.preview {
                eprintln!("haste-dev: preview exited (code {code}); press r to reopen");
            } else if code == 0 {
                return Ok(ExitCode::SUCCESS);
            } else {
                eprintln!("haste-dev: companion exited (code {code}); watching for changes");
            }
        }
        if let Some(rx) = &commands {
            for cmd in rx.try_iter() {
                match cmd.as_str() {
                    "q" | "quit" | "exit" => return Ok(ExitCode::SUCCESS),
                    "r" | "restart" if staged => runner.restart()?,
                    "r" | "restart" if runner.build.is_none() => {
                        runner.build = Some(build_preview(&layout)?);
                    }
                    "p" | "pill" => pending.push_str("p\n"),
                    "c" | "cursor" => pending.push_str("c\n"),
                    "s" | "settings" => pending.push_str("s\n"),
                    "t" | "tray" => pending.push_str("t\n"),
                    "x" | "close" => pending.push_str("x\n"),
                    "home" => pending.push_str("home\n"),
                    "o" | "onboarding" => pending.push_str("o\n"),
                    "r" | "restart" | "" => {}
                    _ => eprintln!("{HELP}"),
                }
            }
        }

        if let Some(previous) = &mut snapshot {
            let current = scan_tree(&layout.workspace);
            if current != *previous {
                *previous = current;
                dirty_since = Some(Instant::now());
            }
        }
        if let Some(status) = exited(&mut runner.build)? {
            if !status.success() {
                if !interactive {
                    return Ok(ExitCode::FAILURE);
                }
                eprintln!("haste-dev: build failed; watching for changes");
            } else if dirty_since.is_none() {
                // Replace even a queued build atomically: a failed copy must
                // not leave the runner about to launch a partial executable.
                let incoming = layout.bin_dir.join("haste.incoming");
                let stage = fs::copy(layout.built_exe(), &incoming).and_then(|_| {
                    #[cfg(target_os = "macos")]
                    if !args.preview {
                        macos_dev_app::sign_companion(&incoming, &layout.instance)?;
                    }
                    fs::rename(&incoming, layout.next_exe())
                });
                match stage {
                    Ok(()) if runner.app.is_some() && !args.preview => {
                        if !replacing {
                            match runner.request_reload() {
                                Ok(()) => {
                                    replacing = true;
                                    eprintln!("haste-dev: build ready; restarting when idle");
                                }
                                Err(err) => eprintln!(
                                    "haste-dev: reload failed: {err}; keeping current app"
                                ),
                            }
                        }
                    }
                    Ok(()) => {
                        runner.stop_app();
                        runner.install()?;
                        #[cfg(target_os = "macos")]
                        if args.extra.is_empty() && !staged {
                            macos_dev_app::prepare_reopen(&layout, args.preview)?;
                        }
                        if args.build_only {
                            #[cfg(target_os = "macos")]
                            macos_dev_app::ensure_bundle(&layout)?;
                            eprintln!("haste-dev: staged {}", layout.staged_exe().display());
                            return Ok(ExitCode::SUCCESS);
                        }
                        staged = true;
                        runner.launch()?;
                    }
                    Err(e) if staged => {
                        eprintln!("haste-dev: stage failed: {e}; keeping previous build");
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        if runner.build.is_none() && dirty_since.is_some_and(|t| t.elapsed() >= QUIET) {
            dirty_since = None;
            eprintln!("haste-dev: rebuilding...");
            runner.build = Some(build_preview(&layout)?);
        }
        if staged && !pending.is_empty() {
            if runner.app.is_none() {
                runner.launch()?;
            }
            if let Err(err) = runner.write_app(pending.as_bytes()) {
                eprintln!("haste-dev: command failed: {err}; press r to restart");
            }
            pending.clear();
        }
        std::thread::sleep(POLL);
    }
}

fn read_commands() -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line.trim().to_ascii_lowercase()).is_err() {
                break;
            }
        }
    });
    rx
}

fn exited(job: &mut Option<Child>) -> io::Result<Option<ExitStatus>> {
    let Some(child) = job else { return Ok(None) };
    let status = child.try_wait()?;
    if status.is_some() {
        *job = None;
    }
    Ok(status)
}

fn build_preview(layout: &Layout) -> io::Result<Child> {
    let mut cmd = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cmd.current_dir(&layout.workspace)
        .args([
            "build",
            "--profile",
            "preview",
            "-p",
            "haste-cli",
            "--bin",
            "haste",
        ])
        .arg("--target-dir")
        .arg(&layout.target)
        .stdin(Stdio::null());
    // Explorer uses the executable's embedded icon, not the running window's.
    #[cfg(windows)]
    cmd.env("HASTE_DEV_RUNNER", "1");
    prepend_vs_tools(&mut cmd);
    cmd.spawn()
}

/// On Windows, VS BuildTools bundles CMake and Ninja outside the default shell
/// PATH; prepend them so native crates (e.g., `transcribe-cpp`) build cleanly.
fn prepend_vs_tools(cmd: &mut Command) {
    #[cfg(windows)]
    {
        let cmake_bin = r"C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin";
        let cmake_exe = PathBuf::from(cmake_bin).join("cmake.exe");
        if std::env::var_os("CMAKE").is_none() && cmake_exe.is_file() {
            cmd.env("CMAKE", &cmake_exe);
        }
        let extra = [
            cmake_bin,
            r"C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja",
        ];
        let existing: Vec<PathBuf> = extra
            .iter()
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .collect();
        if !existing.is_empty() {
            let mut paths = existing;
            if let Some(cur) = std::env::var_os("PATH") {
                paths.extend(std::env::split_paths(&cur));
            }
            if let Ok(joined) = std::env::join_paths(paths) {
                cmd.env("PATH", joined);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

enum AppProcess {
    Child(Child),
    #[cfg(target_os = "macos")]
    Bundle(macos_dev_app::BundleApp),
}

struct Runner<'a> {
    layout: &'a Layout,
    args: &'a Args,
    build: Option<Child>,
    app: Option<AppProcess>,
}

impl Runner<'_> {
    fn install(&self) -> io::Result<()> {
        let next = self.layout.next_exe();
        let dest = self.layout.staged_exe();
        // Windows may still hold the executable briefly after process exit.
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match fs::rename(&next, &dest) {
                Err(e)
                    if cfg!(windows)
                        && e.kind() == io::ErrorKind::PermissionDenied
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(50));
                }
                result => return result,
            }
        }
    }

    fn request_reload(&mut self) -> io::Result<()> {
        match self.write_app(b"reload\n") {
            // An app already exiting will be reaped by the watcher.
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
            result => result,
        }
    }

    fn write_app(&mut self, bytes: &[u8]) -> io::Result<()> {
        match self.app.as_mut() {
            Some(AppProcess::Child(child)) => {
                let pipe = child
                    .stdin
                    .as_mut()
                    .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "app stdin closed"))?;
                pipe.write_all(bytes)
            }
            #[cfg(target_os = "macos")]
            Some(AppProcess::Bundle(app)) => app.write(bytes),
            None => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "app is not running",
            )),
        }
    }

    fn app_exit_code(&mut self) -> io::Result<Option<i32>> {
        let Some(app) = self.app.as_mut() else {
            return Ok(None);
        };
        let code = match app {
            AppProcess::Child(child) => child.try_wait()?.map(|status| status.code().unwrap_or(1)),
            #[cfg(target_os = "macos")]
            AppProcess::Bundle(bundle) => bundle.poll()?,
        };
        if code.is_some() {
            self.app = None;
        }
        Ok(code)
    }

    fn launch(&mut self) -> io::Result<()> {
        self.launch_with(false)
    }

    fn launch_background(&mut self) -> io::Result<()> {
        self.launch_with(true)
    }

    fn launch_with(&mut self, background: bool) -> io::Result<()> {
        #[cfg(target_os = "macos")]
        if self.args.extra.is_empty() && !self.args.reopen {
            let app = macos_dev_app::launch(self.layout, self.args, background)?;
            let pid = app.pid();
            self.app = Some(AppProcess::Bundle(app));
            if self.args.preview {
                eprintln!("haste-dev: preview ready (h for help)");
            } else {
                eprintln!("haste-dev: launched live companion");
            }
            fs::write(&self.layout.pid_file, format!("{pid}\n"))?;
            return Ok(());
        }
        let mut cmd = Command::new(self.layout.staged_exe());
        #[cfg(target_os = "macos")]
        if self.args.reopen {
            // Already inside the responsible app. Use the watcher's direct
            // stdin pipe instead of opening a second copy of Haste Dev.app.
            let run = self.layout.root.join("run");
            fs::create_dir_all(&run)?;
            cmd.stdout(fs::File::create(run.join("stdout.log"))?)
                .stderr(fs::File::create(run.join("stderr.log"))?);
        }
        cmd.current_dir(&self.layout.workspace)
            .env("HASTE_DATA_DIR", &self.layout.data_dir)
            .env("HASTE_INSTANCE", &self.layout.instance)
            .env_remove("HASTE_PREVIEW")
            .env_remove("HASTE_DEV_RUNNER")
            .env_remove("HASTE_DEV_AUTH_INSTANCE")
            .env_remove("HASTE_DEV_AUTH_DIR")
            .env_remove("OPENROUTER_API_KEY");
        if let Some(auth) = &self.layout.auth {
            cmd.env("HASTE_DEV_AUTH_INSTANCE", &auth.instance)
                .env("HASTE_DEV_AUTH_DIR", &auth.dir);
        }
        if self.args.extra.is_empty() {
            cmd.env("HASTE_DEV_RUNNER", "1").stdin(Stdio::piped());
            if self.args.preview {
                cmd.env("HASTE_PREVIEW", "1");
            }
            if self.args.settings.is_some() || !cfg!(windows) {
                cmd.arg("app");
                if self.args.settings.unwrap_or(true) {
                    cmd.arg("--settings");
                }
            }
        } else {
            cmd.args(&self.args.extra);
        }
        let child = cmd.spawn()?;
        let pid = child.id();
        self.app = Some(AppProcess::Child(child));
        if self.args.preview {
            eprintln!("haste-dev: preview ready (h for help)");
        } else if self.args.extra.is_empty() {
            eprintln!("haste-dev: launched live companion");
        }
        fs::write(&self.layout.pid_file, format!("{pid}\n"))
    }

    fn restart(&mut self) -> io::Result<()> {
        self.stop_app();
        self.launch()
    }

    fn stop_app(&mut self) {
        let Some(app) = self.app.take() else {
            return;
        };
        let _ = fs::remove_file(&self.layout.pid_file);
        match app {
            AppProcess::Child(mut child) => {
                // Closing the pipe requests a normal Rune shutdown, including tray cleanup.
                if child.stdin.take().is_some() {
                    let deadline = Instant::now() + Duration::from_secs(1);
                    while Instant::now() < deadline {
                        if let Ok(Some(_)) = child.try_wait() {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
            }
            #[cfg(target_os = "macos")]
            AppProcess::Bundle(mut bundle) => bundle.stop(),
        }
    }
}

impl Drop for Runner<'_> {
    fn drop(&mut self) {
        if let Some(build) = &mut self.build {
            let _ = build.kill();
            let _ = build.wait();
        }
        self.stop_app();
    }
}

/// Lightweight mtime + length tree signature (no notify crate needed).
fn scan_tree(root: &Path) -> HashMap<PathBuf, (SystemTime, u64)> {
    let mut map = HashMap::new();
    for rel in WATCHED_ROOTS {
        let path = root.join(rel);
        walk(&path, &mut map);
    }
    map
}

fn walk(path: &Path, out: &mut HashMap<PathBuf, (SystemTime, u64)>) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_file() {
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            if matches!(ext, "md" | "swp" | "tmp" | "bak") {
                return;
            }
        }
        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
        out.insert(path.to_path_buf(), (mtime, meta.len()));
        return;
    }
    if meta.is_dir() {
        if path.file_name().and_then(|n| n.to_str()) == Some("target") {
            return;
        }
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            walk(&entry.path(), out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_worktrees_use_the_main_checkout_even_with_spaces_and_non_utf8_metadata() {
        let list = b"worktree /src/main repo\0HEAD abc\0branch refs/heads/main\0\0\
                     worktree /src/feature\0HEAD def\0locked reason\xff\0\0";
        assert_eq!(first_worktree(list), Some(Path::new("/src/main repo")));
        assert_eq!(first_worktree(b""), None);
    }
}
