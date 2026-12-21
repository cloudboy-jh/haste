//! The taskbar follows Windows mode, which can differ from app mode.
use super::DesktopLink;
use crate::settings::SettingsState;
use std::{ptr, time::Duration};
use windows_sys::Win32::System::Registry::{
    RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};

fn value<const N: usize>(root: HKEY, path: &str, key: &str, kind: u32) -> Option<[u8; N]> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut bytes = [0; N];
    let mut len = N as u32;
    // The strings are terminated and the output buffer is len bytes long.
    let rc = unsafe {
        RegGetValueW(
            root,
            wide(path).as_ptr(),
            wide(key).as_ptr(),
            kind,
            ptr::null_mut(),
            bytes.as_mut_ptr().cast(),
            &mut len,
        )
    };
    (rc == 0).then_some(bytes)
}

pub(super) fn dark_taskbar() -> bool {
    value(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        "SystemUsesLightTheme",
        RRF_RT_REG_DWORD,
    )
    .is_none_or(|v| u32::from_le_bytes(v) == 0)
}

fn denied() -> bool {
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].into_iter().any(|root| {
        value::<32>(root, r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone", "Value", RRF_RT_REG_SZ)
            .is_some_and(|v| v.starts_with(b"D\0e\0n\0y\0\0\0"))
    })
}

pub(crate) fn open_microphone_settings() {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let uri: Vec<_> = "ms-settings:privacy-microphone\0".encode_utf16().collect();
    // Only an explicit Review click opens this fixed system URI.
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            ptr::null(),
            uri.as_ptr(),
            ptr::null(),
            ptr::null(),
            1,
        )
    };
    if result as isize <= 32 {
        eprintln!("Haste: open Settings > Privacy & security > Microphone to allow desktop apps");
    }
}

pub(super) async fn watch(app: rune::AppHandle<SettingsState>) {
    let mut last = None;
    loop {
        let current = (dark_taskbar(), denied());
        if last != Some(current) {
            last = Some(current);
            app.update(move |s, _| {
                if let Some(DesktopLink {
                    tray,
                    dark,
                    microphone_denied,
                    ..
                }) = &mut s.desktop
                {
                    *microphone_denied = current.1;
                    if *dark != current.0 {
                        *dark = current.0;
                        if let Some(tray) = tray {
                            if let Err(error) = tray.set_icon(crate::icons::tray_icon(*dark)) {
                                eprintln!("Haste: could not update tray icon: {error:?}");
                            }
                        }
                    }
                    s.sync_tray();
                }
            });
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}
