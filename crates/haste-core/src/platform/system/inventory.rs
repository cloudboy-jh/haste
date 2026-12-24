use std::fmt::Write;
use std::mem::{size_of, size_of_val};
use std::ptr::{null, null_mut};
use windows::core::{w, PCWSTR};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
    SetupDiGetDeviceRegistryPropertyW, DIGCF_PRESENT, GUID_DEVCLASS_BLUETOOTH,
    GUID_DEVCLASS_CAMERA, GUID_DEVCLASS_KEYBOARD, GUID_DEVCLASS_MOUSE, SPDRP_DEVICEDESC,
    SPDRP_FRIENDLYNAME, SP_DEVINFO_DATA,
};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
};
use windows_sys::Win32::System::Registry::{
    RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::WindowsProgramming::{
    DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOTE, DRIVE_REMOVABLE,
};

pub(super) fn hardware() -> Vec<(String, String)> {
    let mut rows = vec![
        ("System".into(), windows_version()),
        ("CPU".into(), cpu()),
        (
            "RAM".into(),
            memory().unwrap_or_else(|| "Unavailable".into()),
        ),
        ("GPU".into(), graphics()),
    ];
    drives(&mut rows);
    let settings = crate::storage::Settings::load();
    let browser = if settings.browser_access { "on" } else { "off" };
    rows.push(("Speech acceleration".into(), acceleration()));
    rows.push((
        "Automation".into(),
        format!("Windows UI Automation · browser access {browser}"),
    ));
    // Present PnP nodes only. No Bluetooth discovery, pairing or opening devices.
    for (name, class) in [
        ("Bluetooth", GUID_DEVCLASS_BLUETOOTH),
        ("Keyboards", GUID_DEVCLASS_KEYBOARD),
        ("Pointing devices", GUID_DEVCLASS_MOUSE),
        ("Cameras", GUID_DEVCLASS_CAMERA),
    ] {
        rows.push((name.into(), peripherals(&class)));
    }
    rows
}

pub(super) fn label(buffer: &[u16]) -> Option<String> {
    let end = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..end]);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else if trimmed.len() == text.len() {
        Some(text)
    } else {
        Some(trimmed.into())
    }
}

fn registry(key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 256];
    let mut bytes = size_of_val(&buf) as u32;
    // SAFETY: both arguments are static NUL-terminated literals. RegGetValueW
    // receives the byte length, and the type filter only accepts REG_SZ.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    label(&buf)
}

pub(crate) fn windows_version() -> String {
    let key = w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let mut name = registry(key, w!("ProductName")).unwrap_or_else(|| "Windows".into());
    let build = registry(key, w!("CurrentBuildNumber"));
    // Windows 11 retains the Windows 10 product name on many installations.
    if name.starts_with("Windows 10")
        && build.as_deref().and_then(|b| b.parse::<u32>().ok()) >= Some(22000)
    {
        name.replace_range(8..10, "11");
    }
    if let Some(release) = registry(key, w!("DisplayVersion")) {
        let _ = write!(name, " {release}");
    }
    if let Some(build) = build {
        let _ = write!(name, " · build {build}");
    }
    name
}

fn cpu() -> String {
    let mut name = registry(
        w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"),
        w!("ProcessorNameString"),
    )
    .unwrap_or_else(|| std::env::consts::ARCH.into());
    if let Ok(count) = std::thread::available_parallelism() {
        let _ = write!(name, " · {count} threads available");
    }
    name
}

fn acceleration() -> String {
    let mut engines = String::from("CPU");
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    if std::is_x86_feature_detected!("avx2") {
        engines.push_str(" (AVX2)");
    }
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        engines.push_str(" (NEON)");
    }
    // Report build support, not assumed runtime availability. Initializing the
    // inference backend to probe devices would compete with live dictation.
    if cfg!(feature = "vulkan") {
        engines.push_str(" · Vulkan-enabled build");
    }
    engines
}

fn gib(bytes: u64) -> f64 {
    bytes as f64 / (1u64 << 30) as f64
}

fn memory() -> Option<String> {
    // SAFETY: MEMORYSTATUSEX contains only integer fields and requires dwLength.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return None;
    }
    Some(format!(
        "{:.1} GiB available of {:.1} GiB",
        gib(status.ullAvailPhys),
        gib(status.ullTotalPhys)
    ))
}

fn graphics() -> String {
    let mut names = Vec::new();
    // Enumerating DXGI descriptions does not create a rendering device.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return "Unavailable".into();
        };
        for index in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(index) else {
                break;
            };
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            if let Some(mut name) = label(&desc.Description) {
                if desc.DedicatedVideoMemory != 0 {
                    let _ = write!(
                        name,
                        " · {:.1} GiB dedicated",
                        gib(desc.DedicatedVideoMemory as u64)
                    );
                }
                names.push(name);
            }
        }
    }
    if names.is_empty() {
        "No hardware adapter detected".into()
    } else {
        names.join("; ")
    }
}

fn drives(rows: &mut Vec<(String, String)>) {
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        rows.push(("Drives".into(), "Unavailable".into()));
        return;
    }
    for index in 0..26 {
        if mask & (1 << index) == 0 {
            continue;
        }
        let letter = b'A' + index;
        let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
        // Never touch the contents of mapped shares, card readers or optical media.
        // SAFETY: root is NUL-terminated; all non-null outputs point to writable u64s.
        let detail = match unsafe { GetDriveTypeW(root.as_ptr()) } {
            DRIVE_FIXED | DRIVE_RAMDISK => {
                let (mut free, mut total) = (0, 0);
                if unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, null_mut()) }
                    != 0
                {
                    format!("{:.1} GiB free of {:.1} GiB", gib(free), gib(total))
                } else {
                    "Space unavailable".into()
                }
            }
            DRIVE_REMOVABLE => "Removable".into(),
            DRIVE_REMOTE => "Network".into(),
            DRIVE_CDROM => "Optical".into(),
            _ => continue,
        };
        rows.push((format!("Drive {}:", char::from(letter)), detail));
    }
}

fn peripherals(class: &GUID) -> String {
    let mut names = Vec::new();
    // SAFETY: a present-only device list is released below. Both requested
    // properties are strings, and buffer sizes are in bytes, not UTF-16 units.
    unsafe {
        let list = SetupDiGetClassDevsW(class, null(), null_mut(), DIGCF_PRESENT);
        if list == -1 {
            return "Unavailable".into();
        }
        let mut info: SP_DEVINFO_DATA = std::mem::zeroed();
        info.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
        for index in 0.. {
            if SetupDiEnumDeviceInfo(list, index, &mut info) == 0 {
                if GetLastError() != ERROR_NO_MORE_ITEMS {
                    names.push("Unavailable".into());
                }
                break;
            }
            for property in [SPDRP_FRIENDLYNAME, SPDRP_DEVICEDESC] {
                let mut buffer = [0u16; 512];
                if SetupDiGetDeviceRegistryPropertyW(
                    list,
                    &info,
                    property,
                    null_mut(),
                    buffer.as_mut_ptr().cast(),
                    size_of_val(&buffer) as u32,
                    null_mut(),
                ) != 0
                {
                    if let Some(name) = label(&buffer) {
                        names.push(name);
                        break;
                    }
                }
            }
        }
        SetupDiDestroyDeviceInfoList(list);
    }
    names.sort_unstable();
    names.dedup();
    if names.is_empty() {
        "None detected".into()
    } else {
        names.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_names_stop_before_stale_buffer_contents() {
        assert_eq!(label(&[32, 65, 32, 0, 66]).as_deref(), Some("A"));
        assert_eq!(label(&[32, 0, 65]), None);
        assert_eq!(label(&[0xD83C, 0xDFA4]).unwrap().chars().count(), 1);
    }
}
