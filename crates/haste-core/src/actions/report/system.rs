//! One local reading per question. Only CPU usage waits for a second sample.
use crate::error::{Error, Result};

#[cfg(target_os = "macos")]
#[path = "system/mac.rs"]
mod native;
#[cfg(windows)]
#[path = "system/windows.rs"]
mod native;

#[cfg(not(any(target_os = "macos", windows)))]
pub(super) fn unavailable() -> Result<String> {
    Err(Error::new("System readings require macOS or Windows."))
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(super) use self::{
    unavailable as cpu, unavailable as memory, unavailable as network, unavailable as storage,
    unavailable as uptime,
};

#[cfg(any(target_os = "macos", windows))]
pub(super) fn uptime() -> Result<String> {
    let seconds = native::uptime().ok_or_else(|| Error::new("Could not read system uptime."))?;
    Ok(elapsed(seconds))
}

#[cfg(any(target_os = "macos", windows, test))]
fn elapsed(seconds: u64) -> String {
    use std::fmt::Write;
    let mut answer = String::from("Uptime: ");
    let mut separator = "";
    for (n, unit) in [
        (seconds / 86400, "day"),
        (seconds / 3600 % 24, "hour"),
        (seconds / 60 % 60, "minute"),
    ] {
        if n != 0 {
            let plural = if n == 1 { "" } else { "s" };
            write!(answer, "{separator}{n} {unit}{plural}").unwrap();
            separator = ", ";
        }
    }
    if seconds < 60 {
        answer.push_str("less than a minute");
    }
    answer.push('.');
    answer
}

#[cfg(any(target_os = "macos", windows))]
pub(super) fn cpu() -> Result<String> {
    let busy = native::cpu().ok_or_else(|| Error::new("Could not measure CPU usage."))?;
    Ok(format!("CPU usage: {busy}%."))
}

#[cfg(any(target_os = "macos", windows))]
fn gib(bytes: u64) -> f64 {
    bytes as f64 / (1u64 << 30) as f64
}

#[cfg(any(target_os = "macos", windows))]
pub(super) fn memory() -> Result<String> {
    let (used, total) = native::memory().ok_or_else(|| Error::new("Could not read RAM usage."))?;
    let percent = 100.0 * used as f64 / total as f64;
    Ok(format!(
        "RAM: {:.1} GiB used of {:.1} GiB ({percent:.0}%).",
        gib(used),
        gib(total)
    ))
}

#[cfg(any(target_os = "macos", windows))]
pub(super) fn storage() -> Result<String> {
    let (free, total) = native::disk().ok_or_else(|| Error::new("Could not read disk space."))?;
    Ok(format!(
        "Startup disk: {:.1} GiB free of {:.1} GiB.",
        gib(free),
        gib(total)
    ))
}

#[cfg(any(target_os = "macos", windows))]
pub(super) fn network() -> Result<String> {
    native::network()
        .map(str::to_owned)
        .ok_or_else(|| Error::new("Could not read network status."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_rolls_over_to_days_without_zero_units() {
        assert_eq!(elapsed(59), "Uptime: less than a minute.");
        assert_eq!(elapsed(60), "Uptime: 1 minute.");
        assert_eq!(elapsed(86_400 + 120), "Uptime: 1 day, 2 minutes.");
        assert_eq!(elapsed(49 * 3600), "Uptime: 2 days, 1 hour.");
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "read-only comparison with the live Mac’s boot time and hardware"]
    fn macos_system_readings() {
        use std::mem::size_of_val;
        use std::time::{SystemTime, UNIX_EPOCH};

        // Compare against the wall-clock boot timestamp, including time asleep.
        let now = || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs()
        };
        let before = now();
        let seconds = native::uptime().unwrap();
        let mut boot = libc::timeval {
            tv_sec: 0,
            tv_usec: 0,
        };
        let mut len = size_of_val(&boot);
        // SAFETY: kern.boottime returns a timeval and we provide its full size.
        let status = unsafe {
            libc::sysctlbyname(
                c"kern.boottime".as_ptr(),
                (&mut boot as *mut libc::timeval).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(status, 0);
        assert_eq!(len, size_of_val(&boot));
        assert!((before - 1..=now()).contains(&(boot.tv_sec as u64 + seconds)));
        // A second request immediately after the first must still have a
        // nonzero sampling interval, even while Machines is also observing.
        for _ in 0..3 {
            assert!(matches!(native::cpu(), Some(0..=100)));
        }
        for reading in [uptime(), cpu(), memory(), storage(), network()] {
            eprintln!("{}", reading.unwrap());
        }
    }
}
