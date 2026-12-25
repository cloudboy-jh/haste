//! libproc only: no argument vectors, process titles, environment or working directories.

use super::{agent_name, allowed_name};
use crate::platform::macos;
use std::collections::BTreeMap;
use std::ffi::CStr;
use std::mem::{size_of, size_of_val, MaybeUninit};
use uuid::Uuid;

pub(super) fn boot() -> Result<Uuid, String> {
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    pub(super) started_us: u64,
    pub(super) parent: u32,
    pub(super) tty: bool,
}

pub(super) fn stamp(pid: u32) -> Option<Stamp> {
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

pub(super) fn executable(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

pub(super) fn allowed_path(path: &str, excluded: &[String]) -> bool {
    let name = executable(path);
    allowed_name(name, excluded)
        && agent_name(name).is_none_or(|alias| allowed_name(alias, excluded))
        && path
            .split('/')
            .filter_map(|part| part.strip_suffix(".app"))
            .all(|bundle| allowed_name(bundle, excluded))
}

pub(super) type Records = BTreeMap<u32, Record>;

pub(super) struct Record {
    pub(super) stamp: Stamp,
    pub(super) path: String,
    // None means NSWorkspace did not identify this process as an application.
    pub(super) app_allowed: Option<bool>,
}

impl Record {
    pub(super) fn matches(&self, live: Option<Stamp>, path: Option<&str>) -> bool {
        live == Some(self.stamp) && path == Some(self.path.as_str())
    }

    pub(super) fn current(&self, pid: u32) -> bool {
        self.matches(stamp(pid), macos::executable_path(pid).as_deref())
    }

    // A protected app must not leak through its children. No attribution is
    // made from parentage: missing or recycled parents only remove evidence.
    pub(super) fn permitted(&self, records: &Records) -> bool {
        let mut record = self;
        loop {
            if !record
                .app_allowed
                .unwrap_or_else(|| !record.path.contains(".app/"))
            {
                return false;
            }
            if record.stamp.parent == 1 {
                return true; // launchd
            }
            let Some(parent) = records.get(&record.stamp.parent) else {
                return false;
            };
            if parent.stamp.started_us >= record.stamp.started_us {
                return false;
            }
            record = parent;
        }
    }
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
        let Some(path) = macos::executable_path(pid) else {
            continue;
        };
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
