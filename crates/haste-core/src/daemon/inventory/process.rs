//! Process identity is the image path and start time, never argv or a title.

#[cfg(target_os = "macos")]
#[path = "process_mac.rs"]
mod platform;
#[cfg(windows)]
#[path = "process_win.rs"]
mod platform;

use super::{agent_name, allowed_name};
use std::collections::BTreeMap;

pub(in crate::daemon::inventory) use platform::{boot, stamp};

pub(super) fn image_path(pid: u32) -> Option<String> {
    platform::image(pid)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    pub(super) started_us: u64,
    pub(super) parent: u32,
    pub(super) tty: bool,
}

pub(super) fn executable(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or_default()
}

pub(super) fn stem(path: &str) -> &str {
    let file = executable(path);
    if file.len() > 4 && file[file.len() - 4..].eq_ignore_ascii_case(".exe") {
        &file[..file.len() - 4]
    } else {
        file
    }
}

pub(super) fn allowed_path(path: &str, excluded: &[String]) -> bool {
    let name = stem(path);
    allowed_name(name, excluded)
        && agent_name(name).is_none_or(|alias| allowed_name(alias, excluded))
        && path
            .split(['/', '\\'])
            .filter_map(|part| part.strip_suffix(".app"))
            .all(|bundle| allowed_name(bundle, excluded))
}

pub(super) type Records = BTreeMap<u32, Record>;

pub(super) struct Record {
    pub(super) stamp: Stamp,
    pub(super) path: String,
    // None means the desktop did not identify this process as an application.
    pub(super) app_allowed: Option<bool>,
}

impl Record {
    pub(super) fn matches(&self, live: Option<Stamp>, path: Option<&str>) -> bool {
        live == Some(self.stamp) && path == Some(self.path.as_str())
    }

    pub(super) fn current(&self, pid: u32) -> bool {
        self.matches(stamp(pid), platform::image(pid).as_deref())
    }

    // A protected app must not leak through its children. No attribution is
    // made from parentage: missing or recycled parents only remove evidence.
    pub(super) fn permitted(&self, records: &Records) -> bool {
        self.check_chain(records, |_| false)
    }

    // An opted-in OMP instance proves its identity through the native
    // bridge, not its launcher. All live ancestors must still be permitted.
    #[cfg(windows)]
    pub(super) fn permitted_extension(&self, records: &Records) -> bool {
        self.check_chain(records, platform::exited)
    }

    fn check_chain(&self, records: &Records, missing: impl Fn(u32) -> bool) -> bool {
        let mut record = self;
        loop {
            if !record
                .app_allowed
                .unwrap_or_else(|| !record.path.contains(".app/"))
            {
                return false;
            }
            // launchd on Mac, the Windows session root otherwise.
            if platform::foreign_parent(record.stamp.parent) {
                return true;
            }
            let Some(parent) = records.get(&record.stamp.parent) else {
                return missing(record.stamp.parent);
            };
            if parent.stamp.started_us >= record.stamp.started_us {
                return false;
            }
            record = parent;
        }
    }
}

pub(super) fn records(excluded: &[String]) -> Result<Records, String> {
    platform::records(excluded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_is_only_the_final_path_component() {
        assert_eq!(
            executable("/Applications/Compi.app/Contents/MacOS/Compi"),
            "Compi"
        );
        assert_eq!(executable(r"C:\Program Files\OMP\omp.exe"), "omp.exe");
        assert_eq!(stem(r"C:\Program Files\OMP\omp.exe"), "omp");
        assert_eq!(stem("Compi"), "Compi");
    }
}
