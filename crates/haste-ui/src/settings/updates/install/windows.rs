use super::*;
use std::io::{BufRead, BufReader, SeekFrom, Write};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

const HELPER: &str =
    "Could not start the Windows update helper. Check PowerShell access and folder permissions.";

fn extract(zip: &mut ZipArchive<File>, path: &Path) -> Result<String, &'static str> {
    let mut entry = zip.by_name("haste.exe").map_err(|_| INVALID)?;
    let mut file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|_| STAGING)?;
    let mut sha = Sha256::new();
    let mut remaining = entry.size();
    let mut buffer = [0; 64 * 1024];
    loop {
        let n = entry.read(&mut buffer).map_err(|_| INVALID)?;
        if n == 0 {
            break;
        }
        remaining = remaining.checked_sub(n as u64).ok_or(INVALID)?;
        file.write_all(&buffer[..n]).map_err(|_| STAGING)?;
        sha.update(&buffer[..n]);
    }
    file.sync_all().map_err(|_| STAGING)?;
    let mut dos = [0; 64];
    file.rewind()
        .and_then(|()| file.read_exact(&mut dos))
        .map_err(|_| INVALID)?;
    if remaining != 0 || &dos[..2] != b"MZ" {
        return Err(INVALID);
    }
    let offset = u32::from_le_bytes(dos[60..].try_into().unwrap());
    let mut header = [0; 6];
    file.seek(SeekFrom::Start(offset as u64))
        .and_then(|_| file.read_exact(&mut header))
        .map_err(|_| INVALID)?;
    if &header != b"PE\0\0\x64\x86" {
        return Err(INVALID);
    }
    let mut digest = String::with_capacity(64);
    for byte in sha.finalize() {
        use std::fmt::Write;
        write!(digest, "{byte:02x}").unwrap();
    }
    Ok(digest)
}

pub(super) fn install(
    live: &Path,
    stage: TempDir,
    mut zip: ZipArchive<File>,
) -> Result<(), String> {
    let staged = stage.path().join("haste.exe");
    let digest = extract(&mut zip, &staged)?;
    let root = std::env::var_os("SystemRoot").ok_or(HELPER)?;
    let shell = PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    // Never interpolate filesystem paths into script source. Retain ownership
    // of staging until PowerShell confirms the signature and parent handle.
    let mut child = Command::new(shell)
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("windows.ps1"),
        ])
        .env_remove("HASTE_UPDATE_ROLLBACK")
        .env("HASTE_UPDATE_PARENT", std::process::id().to_string())
        .env("HASTE_UPDATE_LIVE", live)
        .env("HASTE_UPDATE_STAGED", staged)
        .env("HASTE_UPDATE_SHA256", digest)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| HELPER)?;
    let mut reply = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut reply)
        .map_err(|_| HELPER)?;
    match reply.trim() {
        "ready" => {
            let _ = stage.keep();
            Ok(())
        }
        "publisher" => {
            Err("Windows could not verify the update’s publisher. Use a trusted release.".into())
        }
        _ => Err(HELPER.into()),
    }
}
