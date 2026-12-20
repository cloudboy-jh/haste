use super::*;
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const SIGNATURE: &str =
    "Haste’s signature or publisher could not be verified. Use a trusted release.";
const GATEKEEPER: &str = "macOS did not approve this update. Check for a signed, notarized release. Your current Haste was not replaced.";

fn succeeds(command: &mut Command) -> bool {
    command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn team(app: &Path) -> Result<String, &'static str> {
    let output = Command::new("/usr/bin/codesign")
        .args(["-dv", "--verbose=4"])
        .arg(app)
        .output()
        .map_err(|_| SIGNATURE)?;
    if !output.status.success() {
        return Err(SIGNATURE);
    }
    let text = String::from_utf8_lossy(&output.stderr);
    text.lines()
        .find_map(|line| line.strip_prefix("TeamIdentifier="))
        .map(str::to_owned)
        .ok_or(SIGNATURE)
}

fn approve(live: &Path, app: &Path, tag: &str) -> Result<(), &'static str> {
    // A direct HTTPS download doesn't inherit Finder's quarantine marker.
    // Mark the new bundle before assessment; never strip it or re-sign code.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| GATEKEEPER)?;
    let quarantine = format!("0083;{:x};Haste;", now.as_secs());
    if !succeeds(
        Command::new("/usr/bin/xattr")
            .args(["-w", "com.apple.quarantine", &quarantine])
            .arg(app),
    ) {
        return Err(GATEKEEPER);
    }
    let mut header = [0; 8];
    File::open(app.join("Contents/MacOS/haste"))
        .and_then(|mut f| f.read_exact(&mut header))
        .map_err(|_| INVALID)?;
    if header != [0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0, 0, 1] {
        return Err(INVALID);
    }
    for (key, expected) in [
        ("CFBundleExecutable", "haste"),
        (
            "CFBundleShortVersionString",
            tag.strip_prefix('v').ok_or(INVALID)?,
        ),
    ] {
        let field = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(app.join("Contents/Info.plist"))
            .output()
            .map_err(|_| INVALID)?;
        if !field.status.success() || field.stdout.trim_ascii() != expected.as_bytes() {
            return Err(INVALID);
        }
    }
    if !succeeds(
        Command::new("/usr/bin/codesign")
            .args([
                "--verify",
                "--deep",
                "--strict",
                "-R=identifier \"dev.haste.app\"",
            ])
            .arg(app),
    ) {
        return Err(SIGNATURE);
    }
    let previous = team(live)?;
    if previous != "not set" && previous != team(app)? {
        return Err(SIGNATURE);
    }
    if !succeeds(
        Command::new("/usr/sbin/spctl")
            .args(["--assess", "--type", "execute"])
            .arg(app),
    ) {
        return Err(GATEKEEPER);
    }
    Ok(())
}

fn swap(a: &Path, b: &Path) -> Result<(), &'static str> {
    let a = CString::new(a.as_os_str().as_bytes()).map_err(|_| LOCATION)?;
    let b = CString::new(b.as_os_str().as_bytes()).map_err(|_| LOCATION)?;
    // SAFETY: both names are NUL-terminated and valid through this call.
    // RENAME_SWAP never exposes a missing bundle or a mixture of versions.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(
            "Cannot replace Haste.app. Use a writable Applications folder on a local APFS disk.",
        );
    }
    Ok(())
}

pub(super) fn install(
    live: &Path,
    stage: TempDir,
    zip: ZipArchive<File>,
    tag: &str,
) -> Result<(), String> {
    let original = fs::symlink_metadata(live).map_err(|_| LOCATION)?;
    let mut file = zip.into_inner();
    file.rewind().map_err(|_| INVALID)?;
    if !succeeds(
        Command::new("/usr/bin/ditto")
            .args(["-x", "-k", "--qtn", "-"])
            .arg(stage.path())
            .stdin(file),
    ) {
        return Err(STAGING.into());
    }
    let app = stage.path().join("Haste.app");
    approve(live, &app, tag)?;
    let current = fs::symlink_metadata(live).map_err(|_| LOCATION)?;
    if !current.is_dir() || (current.dev(), current.ino()) != (original.dev(), original.ino()) {
        return Err("Haste.app moved during installation. Reopen it and check again.".into());
    }
    swap(live, &app)?;
    // Launch Services (not the bare executable) enforces Gatekeeper and -g
    // leaves the foreground application alone. Wait to quit until it accepts.
    if !succeeds(
        Command::new("/usr/bin/open")
            .args(["-g", "-n", "--env"])
            .arg(format!("HASTE_UPDATE_PARENT={}", std::process::id()))
            .arg(live),
    ) {
        if swap(live, &app).is_err() {
            let backup = stage.keep().join("Haste.app");
            return Err(format!(
                "Restart failed. Restore your original app from {}.",
                backup.display()
            ));
        }
        return Err("macOS could not reopen Haste. The previous version was restored. Check Privacy & Security.".into());
    }
    Ok(())
}
