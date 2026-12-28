use super::super::System;
use crate::daemon::inventory::Inventory;
use std::mem::{offset_of, size_of, size_of_val, MaybeUninit};
use std::process::Command;

fn output(path: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(path)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| {
            String::from_utf8(out.stdout)
                .ok()
                .map(|s| s.trim().to_owned())
        })
        .flatten()
        .filter(|s| !s.is_empty())
}

pub fn identity() -> (String, String) {
    let name =
        output("/usr/sbin/scutil", &["--get", "ComputerName"]).unwrap_or_else(|| "This Mac".into());
    let mut details = vec!["macOS".to_string()];
    if let Some(chip) = output("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"]) {
        details.push(chip);
    }
    if let Some(bytes) = memory_bytes() {
        details.push(format!("{} GB", bytes >> 30));
    }
    (name, details.join(" · "))
}

fn memory_bytes() -> Option<u64> {
    let mut bytes = 0u64;
    let mut len = size_of_val(&bytes);
    // SAFETY: hw.memsize is a uint64_t. No replacement value is supplied.
    let status = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&mut bytes as *mut u64).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0 && len == size_of_val(&bytes) && bytes > 0).then_some(bytes)
}

fn percent(n: u64, total: u64) -> Option<u8> {
    (total != 0).then(|| ((n as f64 / total as f64 * 100.).round() as u8).min(100))
}

unsafe extern "C" {
    fn mach_host_self() -> u32;
    fn mach_port_deallocate(task: u32, name: u32) -> i32;
    static mach_task_self_: u32;
}

fn with_host<T>(read: impl FnOnce(u32) -> Option<T>) -> Option<T> {
    // SAFETY: release the acquired send right even when the snapshot fails.
    unsafe {
        let host = mach_host_self();
        let value = read(host);
        mach_port_deallocate(mach_task_self_, host);
        value
    }
}

/// Physical bytes in use and total. Exclude file caches and purgeable pages.
pub(crate) fn memory() -> Option<(u64, u64)> {
    unsafe extern "C" {
        fn host_page_size(host: u32, size: *mut usize) -> i32;
    }
    // Request the revision with compressor counters, not newer, OS-specific tails.
    const REV1: u32 = (offset_of!(libc::vm_statistics64, swapped_count) / size_of::<i32>()) as u32;
    let used = with_host(|host| {
        let mut count = REV1;
        let mut page_size = 0;
        // SAFETY: the record contains only integers. The count is in integer_t
        // units and covers all the fields we read. Use the host's VM page size.
        let mut stats: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
        let out = (&mut stats as *mut libc::vm_statistics64).cast();
        if unsafe { libc::host_statistics64(host, libc::HOST_VM_INFO64, out, &mut count) } != 0
            || count < REV1
            || unsafe { host_page_size(host, &mut page_size) } != 0
        {
            return None;
        }
        let pages = u64::from(
            stats
                .internal_page_count
                .saturating_sub(stats.purgeable_count),
        ) + u64::from(stats.wire_count)
            + u64::from(stats.compressor_page_count);
        Some(pages * page_size as u64)
    })?;
    Some((used, memory_bytes()?))
}

fn ticks() -> Option<[u32; 4]> {
    with_host(|host| {
        // Darwin can return cached HOST_CPU_LOAD_INFO on successive requests.
        // Per-processor counters give each short sample a fresh start and end.
        let (mut cores, mut count) = (0, 0);
        let mut info = std::ptr::null_mut();
        // SAFETY: Mach returns an owned mapping of `count` integers. Read exactly
        // that many, then release the mapping, including on a shape mismatch.
        unsafe {
            if libc::host_processor_info(
                host,
                libc::PROCESSOR_CPU_LOAD_INFO,
                &mut cores,
                &mut info,
                &mut count,
            ) != 0
                || info.is_null()
            {
                return None;
            }
            let words = std::slice::from_raw_parts(info.cast::<u32>(), count as usize);
            let mut values = [0u32; 4];
            for core in words.chunks_exact(values.len()) {
                for (total, ticks) in values.iter_mut().zip(core) {
                    *total = total.wrapping_add(*ticks);
                }
            }
            libc::vm_deallocate(mach_task_self_, info as usize, size_of_val(words));
            (count as usize == cores as usize * values.len()).then_some(values)
        }
    })
}

fn utilization(first: [u32; 4], now: [u32; 4]) -> Option<u8> {
    let delta: [u64; 4] = std::array::from_fn(|i| u64::from(now[i].wrapping_sub(first[i])));
    let total = delta.iter().sum::<u64>();
    percent(total - delta[libc::CPU_STATE_IDLE as usize], total)
}

pub(crate) fn cpu() -> Option<u8> {
    let first = ticks()?;
    std::thread::sleep(std::time::Duration::from_millis(120));
    utilization(first, ticks()?)
}

/// Free bytes available to this user and total bytes on the startup volume.
pub(crate) fn disk() -> Option<(u64, u64)> {
    let mut stat = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: statfs initializes the record on success.
    let stat = unsafe {
        if libc::statfs(c"/".as_ptr(), stat.as_mut_ptr()) != 0 {
            return None;
        }
        stat.assume_init()
    };
    let block = u64::from(stat.f_bsize);
    let total = stat.f_blocks * block;
    (total > 0).then_some((stat.f_bavail * block, total))
}

pub fn local_system(inv: &Inventory) -> System {
    let mut system = System {
        cpu: cpu(),
        memory: memory().and_then(|(used, total)| percent(used, total)),
        disk: disk().and_then(|(free, total)| percent(total.saturating_sub(free), total)),
        ..Default::default()
    };
    system.processes = inv
        .processes
        .iter()
        .map(|p| format!("{} · PID {}", p.executable, p.id.pid))
        .collect();
    if let Some(list) = output("/bin/launchctl", &["list"]) {
        for line in list.lines() {
            let mut cols = line.split_whitespace();
            let Some(pid) = cols.next().and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            let Some(label) = cols.nth(1) else { continue };
            if !label.starts_with("application.")
                && inv
                    .processes
                    .binary_search_by_key(&pid, |p| p.id.pid)
                    .is_ok()
            {
                system.services.push(label.into());
            }
        }
        system.services.sort_unstable();
    }
    if let Some(list) = output("/sbin/ifconfig", &["-lu"]) {
        system.network = list
            .split_whitespace()
            .map(|n| format!("{n} · Up"))
            .collect();
    }
    system
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_counts_busy_time_across_a_tick_wrap_but_requires_elapsed_ticks() {
        let start = [u32::MAX - 1, 2, 50, 0];
        assert_eq!(utilization(start, [1, 3, 56, 0]), Some(40));
        assert_eq!(utilization(start, start), None);
    }
}
