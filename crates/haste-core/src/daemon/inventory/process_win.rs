//! Toolhelp plus the image path. No command line, environment, or window title.

use super::{allowed_path, Record, Records, Stamp};
use std::ffi::OsString;
use std::mem::size_of;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::OnceLock;
use uuid::Uuid;
use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_NO_MORE_FILES, FILETIME, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

pub(in crate::daemon::inventory) fn boot() -> Result<Uuid, String> {
    static BOOT: OnceLock<Uuid> = OnceLock::new();
    if let Some(id) = BOOT.get() {
        return Ok(*id);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "Could not identify this PC boot session.".to_owned())?
        .as_secs();
    let uptime = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() } / 1000;
    if now <= uptime {
        return Err("Could not identify this PC boot session.".into());
    }
    // One-second identity, cached for this process.
    let boot = now - uptime;
    let id = Uuid::from_u64_pair(boot, 0x5749_4E42_4F4F_5401);
    let _ = BOOT.set(id);
    Ok(id)
}

fn session(pid: u32) -> Option<u32> {
    let mut id = 0;
    (unsafe { ProcessIdToSessionId(pid, &mut id) } != 0).then_some(id)
}

fn open(pid: u32) -> Option<OwnedHandle> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    Some(unsafe { OwnedHandle::from_raw_handle(handle) })
}

// Windows retains an exited launcher's PID in the child. Distinguish that
// case from a live process omitted by exclusions or denied process access.
pub(super) fn exited(pid: u32) -> bool {
    open(pid).is_none()
        && unsafe { GetLastError() } == windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER
}

pub(super) fn foreign_parent(pid: u32) -> bool {
    if pid <= 4 {
        return true;
    }
    let Some(parent) = session(pid) else {
        return false;
    };
    session(unsafe { GetCurrentProcessId() }).is_some_and(|mine| parent != mine)
}

pub(super) fn image(pid: u32) -> Option<String> {
    let handle = open(pid)?;
    let mut buffer = vec![0u16; 32768];
    let mut n = buffer.len() as u32;
    if unsafe {
        QueryFullProcessImageNameW(handle.as_raw_handle(), 0, buffer.as_mut_ptr(), &mut n)
    } == 0
    {
        return None;
    }
    let path = OsString::from_wide(&buffer[..n as usize]);
    path.to_str()
        .filter(|path| !path.is_empty() && !path.chars().any(char::is_control))
        .map(str::to_owned)
}

fn started_us(handle: &OwnedHandle) -> Option<u64> {
    let mut created = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &mut created,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return None;
    }
    let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    let unix = ticks.checked_sub(11_644_473_600_000_0000)?;
    Some(unix / 10)
}

fn parent(handle: &OwnedHandle) -> Option<u32> {
    #[repr(C)]
    struct Basic {
        exit_status: isize,
        peb: *mut std::ffi::c_void,
        affinity: usize,
        base_priority: i32,
        pid: usize,
        parent: usize,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(
            process: isize,
            class: u32,
            info: *mut std::ffi::c_void,
            len: u32,
            ret: *mut u32,
        ) -> i32;
    }
    let mut info = Basic {
        exit_status: 0,
        peb: std::ptr::null_mut(),
        affinity: 0,
        base_priority: 0,
        pid: 0,
        parent: 0,
    };
    let mut ret = 0;
    let status = unsafe {
        NtQueryInformationProcess(
            handle.as_raw_handle() as isize,
            0,
            (&mut info as *mut Basic).cast(),
            size_of::<Basic>() as u32,
            &mut ret,
        )
    };
    (status == 0 && info.parent <= u64::from(u32::MAX) as usize).then_some(info.parent as u32)
}

pub(in crate::daemon::inventory) fn stamp(pid: u32) -> Option<Stamp> {
    let handle = open(pid)?;
    let started_us = started_us(&handle)?;
    let parent = parent(&handle)?;
    Some(Stamp {
        started_us,
        parent,
        tty: false,
    })
}

pub(super) fn records(excluded: &[String]) -> Result<Records, String> {
    let current = session(unsafe { GetCurrentProcessId() })
        .ok_or_else(|| "Could not verify the current Windows session.".to_owned())?;
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err("Could not enumerate this user's processes.".into());
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut records = Records::new();
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while more != 0 {
        let pid = entry.th32ProcessID;
        if pid > 4 && pid != std::process::id() && session(pid) == Some(current) {
            if let (Some(stamp), Some(path)) = (stamp(pid), image(pid)) {
                if allowed_path(&path, excluded) {
                    records.insert(
                        pid,
                        Record {
                            stamp,
                            path,
                            app_allowed: None,
                        },
                    );
                }
            }
        }
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    if unsafe { GetLastError() } != ERROR_NO_MORE_FILES {
        return Err("Could not enumerate this user's processes.".into());
    }
    Ok(records)
}
