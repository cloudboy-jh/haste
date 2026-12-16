//! `cargo dev`: fast isolated development loop for Haste, modeled on Compi's
//! `compi-dev`.
//!
//! - Builds with `--profile preview` (`opt-level = 2` on deps, fast relink on
//!   Haste's own crates).
//! - Stages a runnable copy into `<target>/haste-dev/bin/` so a running
//!   Windows `.exe` never blocks Cargo's linker.
//! - Isolates settings, history, models and keychain under
//!   `<target>/haste-dev/data/` (`HASTE_DATA_DIR` + `HASTE_INSTANCE`).
//! - Watches `crates/`, `assets/` and `Cargo.toml`, rebuilds incrementally on
//!   save, and swaps the live process on success (keeping the old one running
//!   if a compile fails).

use clap::Parser;
use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, UNIX_EPOCH};

const WATCHED_ROOTS: &[&str] = &["crates", "assets", "Cargo.toml"];
const POLL_MS: u64 = 150;
const QUIET_MS: u64 = 250;

#[derive(Parser)]
#[command(name = "haste-dev", about = "Watch, build (preview profile), and run an isolated Haste dev instance")]
struct Args {
    /// Stop any running Haste dev instance for this checkout and exit
    #[arg(long)]
    stop: bool,
    /// Build and stage once without launching or watching (smoke check)
    #[arg(long)]
    build_only: bool,
    /// Open the Settings window immediately on launch
    #[arg(long)]
    settings: bool,
    /// Extra arguments forwarded to `haste`
    #[arg(last = true)]
    extra: Vec<String>,
}

struct Layout {
    workspace: PathBuf,
    target: PathBuf,
    bin_dir: PathBuf,
    data_dir: PathBuf,
    instance: String,
    pid_file: PathBuf,
    instance_file: PathBuf,
}

impl Layout {
    fn discover() -> io::Result<Self> {
        let workspace = std::env::current_dir()?;
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| workspace.join("target"));
        let root = target.join("haste-dev");
        let bin_dir = root.join("bin");
        let data_dir = root.join("data");
        let canonical = fs::canonicalize(&workspace).unwrap_or_else(|_| workspace.clone());
        let instance = instance_name(&canonical);
        let pid_file = root.join("preview.pid");
        let instance_file = root.join("instance");
        Ok(Self {
            workspace,
            target,
            bin_dir,
            data_dir,
            instance,
            pid_file,
            instance_file,
        })
    }

    fn ensure_dirs(&self) -> io::Result<()> {
        fs::create_dir_all(&self.bin_dir)?;
        fs::create_dir_all(&self.data_dir)?;
        fs::write(&self.instance_file, format!("{}\n", self.instance))?;
        Ok(())
    }

    fn built_exe(&self) -> PathBuf {
        self.target
            .join("preview")
            .join(exe_name("haste"))
    }

    fn staged_exe(&self) -> PathBuf {
        self.bin_dir.join(exe_name("haste"))
    }

    fn next_exe(&self) -> PathBuf {
        self.bin_dir.join(exe_name("haste.next"))
    }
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

fn main() {
    let args = Args::parse();
    if let Err(err) = run(args) {
        eprintln!("haste-dev: {err}");
        std::process::exit(1);
    }
}

fn run(args: Args) -> io::Result<()> {
    let layout = Layout::discover()?;
    layout.ensure_dirs()?;

    if args.stop {
        if stop_recorded_pid(&layout.pid_file) {
            println!("haste-dev [{}]: stopped running dev instance", layout.instance);
        } else {
            println!("haste-dev [{}]: no dev instance running", layout.instance);
        }
        return Ok(());
    }

    // Stop any stray dev instance from this checkout first.
    stop_recorded_pid(&layout.pid_file);

    println!(
        "haste-dev [{}]: data={} (isolated from installed Haste)",
        layout.instance,
        layout.data_dir.display()
    );

    if !build_preview(&layout) {
        return Err(io::Error::other("initial preview build failed"));
    }
    stage_binary(&layout)?;

    if args.build_only {
        println!(
            "haste-dev [{}]: staged {}",
            layout.instance,
            layout.staged_exe().display()
        );
        return Ok(());
    }

    let mut child = Some(spawn_preview(&layout, args.settings, &args.extra)?);
    println!("haste-dev: watching crates/ & assets/ — [r] restart, [s] settings, [q] quit");

    let (cmd_tx, cmd_rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines().map_while(Result::ok) {
            if cmd_tx.send(line.trim().to_ascii_lowercase()).is_err() {
                break;
            }
        }
    });

    let mut last_snapshot = scan_tree(&layout.workspace);
    let mut dirty_since: Option<Instant> = None;

    loop {
        std::thread::sleep(Duration::from_millis(POLL_MS));

        // Interactive terminal commands
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd.as_str() {
                "q" | "quit" | "exit" => {
                    stop_child(&mut child, &layout.pid_file);
                    return Ok(());
                }
                "r" | "restart" => {
                    println!("haste-dev: restarting preview…");
                    stop_child(&mut child, &layout.pid_file);
                    child = Some(spawn_preview(&layout, args.settings, &args.extra)?);
                }
                "s" | "settings" => {
                    println!("haste-dev: reopening with Settings window…");
                    stop_child(&mut child, &layout.pid_file);
                    child = Some(spawn_preview(&layout, true, &args.extra)?);
                }
                "" => {
                    if child.as_mut().and_then(|c| c.try_wait().ok().flatten()).is_some() {
                        child = Some(spawn_preview(&layout, args.settings, &args.extra)?);
                    }
                }
                _ => {}
            }
        }

        // Poll watched sources
        let current = scan_tree(&layout.workspace);
        if current != last_snapshot {
            last_snapshot = current;
            dirty_since = Some(Instant::now());
        }

        if let Some(since) = dirty_since {
            if since.elapsed() >= Duration::from_millis(QUIET_MS) {
                dirty_since = None;
                let t0 = Instant::now();
                println!("haste-dev: change detected, rebuilding preview…");
                if build_preview(&layout) {
                    stop_child(&mut child, &layout.pid_file);
                    if let Err(e) = stage_binary(&layout) {
                        eprintln!("haste-dev: stage failed: {e}");
                        continue;
                    }
                    println!(
                        "haste-dev: built in {:.1}s, relaunching…",
                        t0.elapsed().as_secs_f32()
                    );
                    child = Some(spawn_preview(&layout, args.settings, &args.extra)?);
                } else {
                    eprintln!("haste-dev: build failed; keeping previous preview running");
                }
            }
        }
    }
}

fn build_preview(layout: &Layout) -> bool {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(&layout.workspace)
        .args(["build", "--profile", "preview", "-p", "haste-cli", "--bin", "haste"]);
    prepend_vs_tools(&mut cmd);
    cmd.status().map(|s| s.success()).unwrap_or(false)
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

fn stage_binary(layout: &Layout) -> io::Result<()> {
    let src = layout.built_exe();
    let next = layout.next_exe();
    let dest = layout.staged_exe();
    fs::copy(&src, &next)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match fs::rename(&next, &dest) {
            Ok(()) => return Ok(()),
            Err(e) if Instant::now() < deadline => {
                let _ = e;
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(e) => return Err(e),
        }
    }
}

fn spawn_preview(layout: &Layout, open_settings: bool, extra: &[String]) -> io::Result<Child> {
    let mut cmd = Command::new(layout.staged_exe());
    cmd.current_dir(&layout.workspace)
        .env("HASTE_DATA_DIR", &layout.data_dir)
        .env("HASTE_INSTANCE", &layout.instance)
        .stdin(Stdio::null());
    if extra.is_empty() {
        cmd.arg("app");
        if open_settings {
            cmd.arg("--settings");
        }
    } else {
        cmd.args(extra);
    }
    let child = cmd.spawn()?;
    let _ = fs::write(&layout.pid_file, format!("{}\n", child.id()));
    Ok(child)
}

fn stop_child(child: &mut Option<Child>, pid_file: &Path) {
    if let Some(mut c) = child.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    stop_recorded_pid(pid_file);
}

fn stop_recorded_pid(pid_file: &Path) -> bool {
    let Ok(text) = fs::read_to_string(pid_file) else {
        return false;
    };
    let _ = fs::remove_file(pid_file);
    let Ok(pid) = text.trim().parse::<u32>() else {
        return false;
    };
    kill_pid(pid)
}

fn kill_pid(pid: u32) -> bool {
    #[cfg(windows)]
    {
        Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

/// Lightweight mtime + length tree signature (no notify crate needed).
fn scan_tree(root: &Path) -> HashMap<PathBuf, (u64, u64)> {
    let mut map = HashMap::new();
    for rel in WATCHED_ROOTS {
        let path = root.join(rel);
        walk(&path, &mut map);
    }
    map
}

fn walk(path: &Path, out: &mut HashMap<PathBuf, (u64, u64)>) {
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    if meta.is_file() {
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            if matches!(ext, "md" | "swp" | "tmp" | "bak") {
                return;
            }
        }
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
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
