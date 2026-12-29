//! Local readings only. A missing counter stays absent; it is not zero.

use super::super::System;
use crate::daemon::inventory::Inventory;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, FILETIME};
use windows_sys::Win32::NetworkManagement::IpHelper::GetNetworkConnectivityHint;
use windows_sys::Win32::Networking::WinSock::{
    NetworkConnectivityLevelHintConstrainedInternetAccess as LIMITED,
    NetworkConnectivityLevelHintInternetAccess as INTERNET,
    NetworkConnectivityLevelHintLocalAccess as LOCAL, NetworkConnectivityLevelHintNone as OFFLINE,
    NL_NETWORK_CONNECTIVITY_HINT,
};
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows_sys::Win32::System::SystemInformation::{
    GetSystemWindowsDirectoryW, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows_sys::Win32::System::Threading::GetSystemTimes;

fn percent(n: u64, total: u64) -> Option<u8> {
    (total != 0).then(|| ((n as f64 / total as f64 * 100.).round() as u8).min(100))
}

fn reg_sz(subkey: &str, value: &str) -> Option<String> {
    let key: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
    let name: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    let mut bytes = [0u16; 256];
    let mut size = (bytes.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            bytes.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS || size < 2 {
        return None;
    }
    let chars = (size as usize / 2).saturating_sub(1);
    let text = String::from_utf16_lossy(&bytes[..chars]);
    let text = text.trim();
    (!text.is_empty() && !text.chars().any(char::is_control)).then(|| text.to_owned())
}

pub fn identity() -> (String, String) {
    let name = reg_sz(
        r"SYSTEM\CurrentControlSet\Control\ComputerName\ComputerName",
        "ComputerName",
    )
    .unwrap_or_else(|| "This PC".into());
    let mut details = vec!["Windows".to_string()];
    if let Some(chip) = reg_sz(
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    ) {
        details.push(chip);
    }
    if let Some((_, total)) = memory() {
        details.push(format!("{} GB", total >> 30));
    }
    (name, details.join(" · "))
}

fn memory() -> Option<(u64, u64)> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 || status.ullTotalPhys == 0 {
        return None;
    }
    Some((
        status.ullTotalPhys - status.ullAvailPhys,
        status.ullTotalPhys,
    ))
}

fn ticks() -> Option<(u64, u64)> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let value = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Some((value(idle), value(kernel) + value(user)))
}

fn cpu() -> Option<u8> {
    let (idle, total) = ticks()?;
    std::thread::sleep(std::time::Duration::from_millis(120));
    let (new_idle, new_total) = ticks()?;
    let elapsed = new_total.checked_sub(total)?;
    let busy = elapsed.checked_sub(new_idle.checked_sub(idle)?)?;
    percent(busy, elapsed)
}

fn disk() -> Option<(u64, u64)> {
    let mut directory = [0u16; 260];
    let len = unsafe { GetSystemWindowsDirectoryW(directory.as_mut_ptr(), 260) };
    if len == 0 || len >= 260 {
        return None;
    }
    let (mut free, mut total) = (0, 0);
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            directory.as_ptr(),
            &mut free,
            &mut total,
            std::ptr::null_mut(),
        )
    };
    (ok != 0 && total > 0).then_some((free, total))
}

fn connectivity() -> Option<&'static str> {
    let mut hint = NL_NETWORK_CONNECTIVITY_HINT::default();
    if unsafe { GetNetworkConnectivityHint(&mut hint) } != ERROR_SUCCESS {
        return None;
    }
    match hint.ConnectivityLevel {
        INTERNET => Some("Internet"),
        LIMITED => Some("Limited internet"),
        LOCAL => Some("Local network only"),
        OFFLINE => Some("Disconnected"),
        _ => None,
    }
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
    if let Some(state) = connectivity() {
        system.network.push(state.into());
    }
    system
}
