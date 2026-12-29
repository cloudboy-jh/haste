use std::mem::size_of;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, FILETIME, MAX_PATH};
use windows_sys::Win32::NetworkManagement::IpHelper::GetNetworkConnectivityHint;
use windows_sys::Win32::Networking::WinSock::{
    NetworkConnectivityLevelHintConstrainedInternetAccess as LIMITED,
    NetworkConnectivityLevelHintInternetAccess as INTERNET,
    NetworkConnectivityLevelHintLocalAccess as LOCAL, NetworkConnectivityLevelHintNone as OFFLINE,
    NL_NETWORK_CONNECTIVITY_HINT,
};
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::SystemInformation::{
    GetSystemWindowsDirectoryW, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows_sys::Win32::System::Threading::GetSystemTimes;

pub(super) fn uptime() -> Option<u64> {
    // SAFETY: no arguments. Tick count includes sleep and hibernation.
    Some(unsafe { GetTickCount64() } / 1000)
}

fn ticks() -> Option<(u64, u64)> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: each output points to its own writable FILETIME.
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let value = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    // Windows includes idle time in kernel time.
    Some((value(idle), value(kernel) + value(user)))
}

pub(super) fn cpu() -> Option<u8> {
    let (idle, total) = ticks()?;
    std::thread::sleep(std::time::Duration::from_millis(120));
    let (new_idle, new_total) = ticks()?;
    let elapsed = new_total.checked_sub(total)?;
    let busy = elapsed.checked_sub(new_idle.checked_sub(idle)?)?;
    (elapsed > 0).then(|| (100.0 * busy as f64 / elapsed as f64).round() as u8)
}

pub(super) fn memory() -> Option<(u64, u64)> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the record is writable and advertises the correct size.
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return None;
    }
    Some((
        status.ullTotalPhys - status.ullAvailPhys,
        status.ullTotalPhys,
    ))
}

pub(super) fn disk() -> Option<(u64, u64)> {
    // Ask for the volume containing Windows, not the current working drive or
    // a drive letter inferred from the environment. No other volumes are read.
    let mut directory = [0u16; MAX_PATH as usize];
    // SAFETY: pass the full buffer length and require a NUL-terminated result.
    let len = unsafe { GetSystemWindowsDirectoryW(directory.as_mut_ptr(), MAX_PATH) };
    if len == 0 || len >= MAX_PATH {
        return None;
    }
    let (mut free, mut total) = (0, 0);
    // SAFETY: the directory lives through the call; both outputs are writable.
    let ok = unsafe { GetDiskFreeSpaceExW(directory.as_ptr(), &mut free, &mut total, null_mut()) };
    (ok != 0).then_some((free, total))
}

pub(super) fn network() -> Option<&'static str> {
    let mut hint = NL_NETWORK_CONNECTIVITY_HINT::default();
    // SAFETY: Windows fills a caller-owned record with its current assessment.
    if unsafe { GetNetworkConnectivityHint(&mut hint) } != ERROR_SUCCESS {
        return None;
    }
    match hint.ConnectivityLevel {
        INTERNET => Some("Network: connected. Windows reports internet access."),
        LIMITED => Some("Network: connected with limited internet access."),
        LOCAL => Some("Network: connected to a local network only."),
        OFFLINE => Some("Network: disconnected."),
        _ => None,
    }
}
