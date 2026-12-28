//! libproc only: no argument vectors, process titles, environment or working directories.

use super::{allowed_path, Record, Records, Stamp};
use crate::platform::macos;
use std::ffi::CStr;
use std::mem::{size_of, size_of_val, MaybeUninit};
use uuid::Uuid;

pub(in crate::daemon::inventory) fn boot() -> Result<Uuid, String> {
    let mut bytes = [0u8; 37];
    let mut len = bytes.len();
    let status = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            bytes.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    let error = "Could not identify this Mac boot session.";
    if status != 0 {
        return Err(error.into());
    }
    let value = CStr::from_bytes_until_nul(&bytes).map_err(|_| error)?;
    Uuid::try_parse_ascii(value.to_bytes()).map_err(|_| error.into())
}

pub(super) fn image(pid: u32) -> Option<String> {
    macos::executable_path(pid)
}

pub(super) fn foreign_parent(pid: u32) -> bool {
    pid == 1
}

pub(in crate::daemon::inventory) fn stamp(pid: u32) -> Option<Stamp> {
    let mut info = MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = size_of_val(&info) as i32;
    let info = unsafe {
        let read = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        );
        if read != size {
            return None;
        }
        info.assume_init()
    };
    let uid = unsafe { libc::geteuid() };
    if info.pbi_pid != pid
        || info.pbi_uid != uid
        || info.pbi_ruid != uid
        || info.pbi_status == libc::SZOMB
        || info.pbi_start_tvsec == 0
    {
        return None;
    }
    Some(Stamp {
        started_us: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
        parent: info.pbi_ppid,
        tty: !matches!(info.e_tdev, 0 | u32::MAX),
    })
}

pub(super) fn records(excluded: &[String]) -> Result<Records, String> {
    const PROC_UID_ONLY: u32 = 4;
    let mut pids = [0i32; 4096];
    let size = size_of_val(&pids) as i32;
    let bytes = unsafe {
        libc::proc_listpids(
            PROC_UID_ONLY,
            libc::geteuid(),
            pids.as_mut_ptr().cast(),
            size,
        )
    };
    if bytes <= 0 || bytes >= size {
        return Err("Could not enumerate this user's Mac processes.".into());
    }
    let mut records = Records::new();
    for &pid in &pids[..bytes as usize / size_of::<i32>()] {
        if pid <= 1 || pid as u32 == std::process::id() {
            continue;
        }
        let pid = pid as u32;
        let Some(stamp) = stamp(pid) else { continue };
        let Some(path) = image(pid) else { continue };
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
    Ok(records)
}
