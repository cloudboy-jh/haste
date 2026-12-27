use super::System;
use crate::daemon::inventory::Inventory;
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
    output("/usr/sbin/sysctl", &["-n", "hw.memsize"])?
        .parse()
        .ok()
}

fn percent(n: u64, total: u64) -> Option<u8> {
    (total != 0).then(|| ((n as f64 / total as f64 * 100.).round() as u8).min(100))
}

fn memory() -> Option<u8> {
    let stats = output("/usr/bin/vm_stat", &[])?;
    let pages = |label: &str| {
        stats
            .lines()
            .find_map(|s| s.strip_prefix(label))?
            .trim()
            .trim_end_matches('.')
            .parse::<u64>()
            .ok()
    };
    let used = pages("Anonymous pages:")?
        + pages("Pages wired down:")?
        + pages("Pages occupied by compressor:")?;
    // SAFETY: sysconf has no pointer arguments.
    let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok()?;
    percent(used * page, memory_bytes()?)
}

fn ticks() -> Option<[u32; 4]> {
    unsafe extern "C" {
        fn mach_host_self() -> u32;
        fn host_statistics(host: u32, flavor: i32, out: *mut i32, count: *mut u32) -> i32;
        fn mach_port_deallocate(task: u32, name: u32) -> i32;
        static mach_task_self_: u32;
    }
    let mut values = [0u32; 4];
    let mut count = 4;
    // SAFETY: HOST_CPU_LOAD_INFO (3) writes four natural_t counters. Release the acquired send right.
    unsafe {
        let host = mach_host_self();
        let status = host_statistics(host, 3, values.as_mut_ptr().cast(), &mut count);
        mach_port_deallocate(mach_task_self_, host);
        (status == 0 && count == 4).then_some(values)
    }
}

fn disk() -> Option<u8> {
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: the output buffer is initialized on success by statvfs.
    let stat = unsafe {
        if libc::statvfs(c"/".as_ptr(), stat.as_mut_ptr()) != 0 {
            return None;
        }
        stat.assume_init()
    };
    percent(
        stat.f_blocks.saturating_sub(stat.f_bavail) as u64,
        stat.f_blocks as u64,
    )
}

pub fn local_system(inv: &Inventory) -> System {
    let first = ticks();
    let mut system = System {
        memory: memory(),
        disk: disk(),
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
    if let Some(first) = first {
        std::thread::sleep(std::time::Duration::from_millis(120));
        if let Some(now) = ticks() {
            let delta: [u64; 4] = std::array::from_fn(|i| u64::from(now[i].wrapping_sub(first[i])));
            let total = delta.iter().sum::<u64>();
            system.cpu = percent(total - delta[2], total);
        }
    }
    system
}
