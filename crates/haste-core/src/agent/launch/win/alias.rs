//! A package-scoped App Execution Alias is a Windows entry point, not the
//! installed image. Never execute a regular file substituted in LocalAppData.
use super::{folder, Error, Result, StoreApp, CSIDL_LOCAL_APPDATA};
use std::fs::{File, OpenOptions};
use std::os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle};
use std::path::PathBuf;
use windows::core::HSTRING;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_LOCAL_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    ApplicationActivationManager, IApplicationActivationManager, AO_NOERRORUI,
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, MAXIMUM_REPARSE_DATA_BUFFER_SIZE,
    },
    System::{
        Ioctl::FSCTL_GET_REPARSE_POINT, SystemServices::IO_REPARSE_TAG_APPEXECLINK,
        IO::DeviceIoControl,
    },
};

pub(super) fn find(exe: &str, store: &StoreApp) -> Option<(PathBuf, File)> {
    let apps = folder(CSIDL_LOCAL_APPDATA)?.join(r"Microsoft\WindowsApps");
    let candidates = [apps.join(&store.family).join(exe), apps.join(exe)];
    for alias in candidates {
        let Ok(file) = OpenOptions::new()
            .access_mode(0)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&alias)
        else {
            continue;
        };
        let mut data = [0u16; MAXIMUM_REPARSE_DATA_BUFFER_SIZE as usize / 2];
        let mut bytes = 0;
        // The output is a REPARSE_DATA_BUFFER; read the link itself, not its target.
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_GET_REPARSE_POINT,
                std::ptr::null(),
                0,
                data.as_mut_ptr().cast(),
                MAXIMUM_REPARSE_DATA_BUFFER_SIZE,
                &mut bytes,
                std::ptr::null_mut(),
            )
        };
        if ok != 0
            && bytes % 2 == 0
            && matches_store(&data[..bytes as usize / 2], store)
        {
            return Some((alias, file));
        }
    }
    None
}

pub(super) fn activate(aumid: &str) -> Result<()> {
    let aumid = HSTRING::from(aumid);
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| -> windows::core::Result<()> {
            let manager: IApplicationActivationManager =
                CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
            let _pid = manager.ActivateApplication(&aumid, &HSTRING::new(), AO_NOERRORUI)?;
            Ok(())
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        result.map_err(|e| Error::new(format!("Could not activate Store application: {e}")))
    }
}

fn eq_wide_ignore_ascii_case(wide: &[u16], expected: &str) -> bool {
    String::from_utf16(wide).is_ok_and(|s| s.eq_ignore_ascii_case(expected))
}

fn matches_store(data: &[u16], store: &StoreApp) -> bool {
    // Tag, payload byte length, reserved word, then a versioned UTF-16 list.
    let [lo, hi, length, _, 3, 0, fields @ ..] = data else {
        return false;
    };
    if u32::from(*lo) | (u32::from(*hi) << 16) != IO_REPARSE_TAG_APPEXECLINK
        || usize::from(*length) != (data.len() - 4) * 2
    {
        return false;
    }
    let mut fields = fields.split(|c| *c == 0);
    let Some(family) = fields.next() else {
        return false;
    };
    let Some(app) = fields.next() else {
        return false;
    };
    let Some(target) = fields.next() else {
        return false;
    };
    let target_path = PathBuf::from(std::ffi::OsString::from_wide(target));
    eq_wide_ignore_ascii_case(family, &store.family)
        && eq_wide_ignore_ascii_case(app, &store.aumid)
        && target_path
            .as_os_str()
            .eq_ignore_ascii_case(store.entry_path.as_os_str())
        && fields.next() == Some(&[b'0' as u16][..])
        && fields.next() == Some(&[][..])
        && fields.next().is_none()
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alias_is_bound_to_the_registered_package_and_version() {
        use std::path::Path;
        let family = "SpotifyAB.SpotifyMusic_zpdnekdrzrea0";
        let store = StoreApp {
            family: family.into(),
            aumid: format!("{family}!Spotify"),
            entry_path: Path::new(r"C:\Apps\Spotify_1\SpotifyMigrator.exe").into(),
        };
        let mut data = vec![0x1b, 0x8000, 0, 0, 3, 0];
        data.extend(
            format!("{family}\0{family}!Spotify\0C:\\Apps\\Spotify_1\\SpotifyMigrator.exe\0\u{30}\0")
                .encode_utf16(),
        );
        data[2] = ((data.len() - 4) * 2) as u16;
        assert!(matches_store(&data, &store));
        let other = StoreApp {
            entry_path: Path::new(r"C:\Apps\Spotify_2\SpotifyMigrator.exe").into(),
            ..store.clone()
        };
        assert!(!matches_store(&data, &other));
        assert!(!matches_store(&data[..data.len() - 1], &store));
        data[6] += 1;
        assert!(!matches_store(&data, &store));
    }
}
