use super::{valid_id, Error, Result};
use std::ffi::{OsStr, OsString};
use std::mem::{size_of, size_of_val};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, PathBuf, Prefix};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, INVALID_HANDLE_VALUE, MAX_PATH};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::UI::Shell::{SHGetFolderPathW, CSIDL_LOCAL_APPDATA};

const PAIRING: &str = r"Software\Haste\Tabs";
const CHROME: &str = r"Software\Google\Chrome\NativeMessagingHosts\com.haste.tabs";
const BRAVE: &str = r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.haste.tabs";

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}

pub(super) fn read_id(browser: &str) -> Result<Option<String>> {
    let mut buf = [0u16; 33];
    let mut bytes = size_of_val(&buf) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(PAIRING).as_ptr(),
            wide(browser).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    let id = String::from_utf16_lossy(&buf[..32]);
    if status != 0 || bytes as usize != size_of_val(&buf) || buf[32] != 0 || !valid_id(&id) {
        return Err(Error::new("invalid Haste tab bridge registration"));
    }
    Ok(Some(id))
}

pub(super) fn paired(browser: &str) -> Result<String> {
    read_id(browser)?.ok_or_else(|| Error::with_fix(
        format!("unavailable: pair Haste Tabs for {browser} in Settings"),
        format!("Load Haste Tabs unpacked, then run haste extension-install --id <id> --browser {browser} and reload the extension.")))
}

fn write_value(key: &str, name: &str, value: impl AsRef<OsStr>) -> Result<()> {
    let data = wide(value);
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            REG_SZ,
            data.as_ptr().cast(),
            size_of_val(data.as_slice()) as u32,
        )
    };
    if status != 0 {
        return Err(Error::new(format!(
            "could not register the Haste native host for this user (Windows {status})"
        )));
    }
    Ok(())
}

fn local_dir() -> Result<PathBuf> {
    let mut path = [0u16; MAX_PATH as usize];
    let hr = unsafe {
        SHGetFolderPathW(
            null_mut(),
            CSIDL_LOCAL_APPDATA as i32,
            null_mut(),
            0,
            path.as_mut_ptr(),
        )
    };
    let end = path.iter().position(|&v| v == 0).unwrap_or_default();
    if hr != 0 || end == 0 {
        return Err(Error::new("could not locate per-user Local AppData"));
    }
    Ok(PathBuf::from(OsString::from_wide(&path[..end]))
        .join("Haste")
        .join("NativeMessagingHosts"))
}

pub(super) fn install(id: &str, browser: &str) -> Result<()> {
    let dir = local_dir()?;
    let exe =
        std::env::current_exe().map_err(|_| Error::new("could not locate the Haste executable"))?;
    for path in [&dir, &exe] {
        if !path.is_absolute()
            || !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        {
            return Err(Error::new("the tab bridge requires local paths"));
        }
    }
    let origin = |id: &str| format!("chrome-extension://{id}/");
    let mut allowed = vec![origin(id)];
    let other = if browser == "brave" {
        "chrome"
    } else {
        "brave"
    };
    if let Some(second) = read_id(other)?.filter(|second| second != id) {
        allowed.push(origin(&second));
    }
    let manifest = serde_json::json!({
        "name": "com.haste.tabs", "description": "Haste tab bridge", "type": "stdio",
        "path": exe.to_str().ok_or_else(|| Error::new("the Haste executable path is not Unicode"))?,
        "allowed_origins": allowed,
    });
    let file = dir.join("com.haste.tabs.json");
    let nonce = getrandom::u64().map_err(|_| Error::new("could not stage the host manifest"))?;
    let pending = dir.join(format!("com.haste.tabs.{nonce}.tmp"));
    std::fs::create_dir_all(&dir)
        .and_then(|_| std::fs::write(&pending, manifest.to_string()))
        .and_then(|_| std::fs::rename(&pending, &file))
        .map_err(|e| {
            let _ = std::fs::remove_file(&pending);
            Error::new(format!(
                "could not write the native messaging manifest: {e}"
            ))
        })?;
    // Brave versions that use Chromium's host registry share this entry. The
    // host independently checks both the parent browser and its specific ID.
    write_value(CHROME, "", &file)?;
    if browser == "brave" {
        write_value(BRAVE, "", &file)?;
    }
    write_value(PAIRING, browser, id)
}

// Browser identification must not come from the extension's user agent. Some
// Chromium builds launch native console hosts through an intermediate cmd.exe.
pub(super) fn launching_browser() -> Result<&'static str> {
    let denied = || Error::new("native host must be started by Brave or Chrome");
    // SAFETY: snapshot is owned for the entire walk and entry has the required
    // size field initialized on each pass.
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if handle == INVALID_HANDLE_VALUE {
            return Err(denied());
        }
        let snapshot = OwnedHandle::from_raw_handle(handle);
        let process = |pid| {
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
            while ok != 0 {
                if entry.th32ProcessID == pid {
                    return Some(entry);
                }
                ok = Process32NextW(snapshot.as_raw_handle(), &mut entry);
            }
            None
        };
        let mut pid = process(std::process::id())
            .ok_or_else(denied)?
            .th32ParentProcessID;
        for depth in 0..2 {
            let parent = process(pid).ok_or_else(denied)?;
            let end = parent
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .ok_or_else(denied)?;
            let name = OsString::from_wide(&parent.szExeFile[..end]).to_ascii_lowercase();
            let browser = if name == "brave.exe" {
                Some("brave")
            } else if name == "chrome.exe" {
                Some("chrome")
            } else {
                None
            };
            if let Some(browser) = browser {
                crate::integrations::browser::verify_browser_process(browser, pid)
                    .map_err(|_| denied())?;
                return Ok(browser);
            }
            if depth != 0 || name != "cmd.exe" {
                break;
            }
            pid = parent.th32ParentProcessID;
        }
    }
    Err(denied())
}
