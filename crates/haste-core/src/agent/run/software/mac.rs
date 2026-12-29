use super::backend::output;
use super::workflow::{blocked, Folder, Request, Result};
use serde::Deserialize;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use tokio::process::Command;

const UNAVAILABLE: &str = "I need an existing Homebrew installation on this Mac. I won't install a package manager or ask for administrator access.";
const LOCATION: &str = "Choose a writable folder in your account without links or an existing copy of the app or download.";
const FETCH: &str = "Homebrew couldn't fetch a verified cask from its official catalog. Check the connection and Homebrew installation.";
const INSTALL: &str = "Homebrew couldn't complete the user install. Check for an existing copy, free space or a requirement for administrator access.";
const VERIFY: &str = "The package signature, identity or version could not be verified. Check the destination before retrying.";

fn home() -> Result<PathBuf> {
    let path = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| blocked(LOCATION))?;
    if !path.is_absolute()
        || path.parent().is_none()
        || path.canonicalize().ok().as_ref() != Some(&path)
    {
        return Err(blocked(LOCATION));
    }
    Ok(path)
}

fn directory(folder: &Folder, create: bool) -> Result<PathBuf> {
    let mut path = home()?;
    for (depth, name) in folder.0.iter().enumerate() {
        path.push(name);
        if create && depth == 0 && name == "Applications" && !path.exists() {
            std::fs::create_dir(&path).map_err(|_| blocked(LOCATION))?;
        }
        let metadata = path.symlink_metadata().map_err(|_| blocked(LOCATION))?;
        // SAFETY: geteuid has no preconditions.
        if !metadata.is_dir() || metadata.uid() != unsafe { libc::geteuid() } {
            return Err(blocked(LOCATION));
        }
    }
    Ok(path)
}

pub(super) fn list(folder: &Folder) -> Result<Vec<String>> {
    let dir = std::fs::read_dir(directory(folder, false)?).map_err(|_| blocked(LOCATION))?;
    Ok(dir
        .take(1024)
        .flatten()
        .filter_map(|entry| {
            entry
                .file_type()
                .ok()?
                .is_dir()
                .then(|| entry.file_name().into_string().ok())?
        })
        .collect())
}

#[derive(Deserialize)]
struct Info {
    casks: Vec<Cask>,
}

#[derive(Deserialize)]
struct Cask {
    token: String,
    tap: String,
    version: String,
    sha256: String,
}

pub(super) struct Brew(&'static str);

impl Brew {
    pub fn detect() -> Result<Self> {
        // SAFETY: geteuid has no preconditions. Do not run a root-owned task.
        if unsafe { libc::geteuid() } == 0 || !Path::new("/usr/bin/sandbox-exec").is_file() {
            return Err(blocked(UNAVAILABLE));
        }
        ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
            .into_iter()
            .find(|path| Path::new(path).is_file())
            .map(Self)
            .ok_or_else(|| blocked(UNAVAILABLE))
    }

    fn command(&self) -> Result<Command> {
        // No inherited tap overrides, cask flags, Ruby hooks or askpass helpers.
        // Block sudo even when a terminal previously cached authorization.
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        cmd.args(["-p", r#"(version 1) (allow default) (deny process-exec (literal "/usr/bin/sudo") (literal "/usr/bin/su") (literal "/usr/sbin/installer"))"#, self.0])
            .env_clear().env("HOME", home()?)
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("HOMEBREW_NO_AUTO_UPDATE", "1")
            .env("HOMEBREW_NO_INSTALL_CLEANUP", "1")
            .env("HOMEBREW_NO_ANALYTICS", "1")
            .env("NONINTERACTIVE", "1")
            .env("LANG", "en_US.UTF-8");
        Ok(cmd)
    }

    pub async fn apply(&self, req: &Request, folder: &Folder) -> Result<String> {
        let token = req.app.cask;
        let id = format!("homebrew/cask/{token}");
        if req.install {
            let dir = directory(folder, true)?;
            let app = dir.join(format!("{}.app", req.app.name));
            if app.symlink_metadata().is_ok() {
                return Err(blocked(LOCATION));
            }
            let mut brew = self.command()?;
            let mut appdir = std::ffi::OsString::from("--appdir=");
            appdir.push(&dir);
            brew.args(["install", "--cask", "--no-binaries", "--require-sha"])
                .arg(appdir)
                .arg(id);
            output(brew, &[], INSTALL).await?;
            if directory(folder, false)? != dir || !app.symlink_metadata().is_ok_and(|m| m.is_dir())
            {
                return Err(blocked(VERIFY));
            }
            let mut check = Command::new("/usr/bin/codesign");
            check
                .args(["--verify", "--strict"])
                .arg(format!(
                    "-R=anchor apple generic and identifier \"{}\"",
                    req.app.bundle
                ))
                .arg(&app);
            output(check, &[], VERIFY).await?;
            let mut version = Command::new("/usr/bin/plutil");
            version
                .args(["-extract", "CFBundleShortVersionString", "raw"])
                .arg(app.join("Contents/Info.plist"));
            let bytes = output(version, &[], VERIFY).await?;
            return Ok(String::from_utf8_lossy(&bytes).trim().into());
        }
        // Resolve the checksum independently of the cache path. A stale,
        // modified or replaced cache entry must never be marked verified.
        let mut info = self.command()?;
        info.args(["info", "--json=v2", "--cask", &id]);
        let bytes = output(info, &[], FETCH).await?;
        let info: Info = serde_json::from_slice(&bytes).map_err(|_| blocked(FETCH))?;
        let cask = info
            .casks
            .into_iter()
            .find(|c| c.tap == "homebrew/cask" && c.token == token && c.sha256.len() == 64)
            .ok_or_else(|| blocked(FETCH))?;
        let mut fetch = self.command()?;
        fetch.args(["fetch", "--cask", &id]);
        output(fetch, &[], FETCH).await?;
        let mut cache = self.command()?;
        cache.args(["--cache", "--cask", &id]);
        let bytes = output(cache, &[], FETCH).await?;
        let file = Path::new(
            std::str::from_utf8(&bytes)
                .map_err(|_| blocked(FETCH))?
                .trim(),
        )
        .canonicalize()
        .map_err(|_| blocked(FETCH))?;
        let suffix = file
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| matches!(*s, "dmg" | "zip"))
            .ok_or_else(|| blocked(FETCH))?;
        if !file.starts_with(home()?.join("Library/Caches/Homebrew")) || !file.is_file() {
            return Err(blocked(FETCH));
        }
        let mut sum = Command::new("/usr/bin/shasum");
        sum.args(["-a", "256"]).arg(&file);
        let digest = output(sum, &[], VERIFY).await?;
        if digest.get(..64) != Some(cask.sha256.as_bytes()) {
            return Err(blocked(VERIFY));
        }
        let dest = directory(folder, true)?.join(format!("{}.{suffix}", req.app.name));
        // clonefile creates exclusively, preserving quarantine without tying
        // the user's copy to the Homebrew cache or copying a large archive.
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let path = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(|_| blocked(LOCATION));
        let from = path(&file)?;
        let to = path(&dest)?;
        // SAFETY: both nul-terminated paths remain alive through the call.
        if unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) } != 0 {
            return Err(blocked(LOCATION));
        }
        Ok(cask.version.split(',').next().unwrap_or_default().into())
    }
}
