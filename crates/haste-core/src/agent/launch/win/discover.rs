//! Read registrations as data. Do not resolve Shell links, invoke installers,
//! load icons, request app activation or pass through shortcut arguments.
use super::{app_path, folder, installed, local_path, process, wide, Index, StoreApp};
use std::ffi::OsString;
use std::fs;
use std::mem::size_of_val;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::ptr::{null, null_mut};
use windows::core::{h, Interface, HSTRING, PCWSTR};
use windows::Data::Xml::Dom::{XmlDocument, XmlLoadSettings};
use windows::Management::Deployment::PackageManager;
use windows::Win32::System::Com::{
    CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink, SLGP_RAWPATH};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY, RRF_RT_REG_EXPAND_SZ,
    RRF_RT_REG_SZ,
};
use windows_sys::Win32::UI::Shell::{CSIDL_COMMON_PROGRAMS, CSIDL_PROGRAMS, CSIDL_WINDOWS};

pub(super) fn scan() -> Index {
    let mut scan = Scan {
        index: Index::default(),
        windows: folder(CSIDL_WINDOWS),
    };
    for &(exe, _, _) in super::super::APPS {
        if exe != "notepad.exe" {
            if let Some(path) = installed(exe) {
                scan.add(path, None);
            }
        }
    }
    scan.registry();
    // The scanner is always spawned on a new OS thread. Drop all apartment
    // objects before balancing initialization on this same thread.
    if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok() {
        let mut buffer = vec![0u16; 32768];
        for root in [CSIDL_PROGRAMS, CSIDL_COMMON_PROGRAMS]
            .into_iter()
            .filter_map(folder)
        {
            if fixed_drive(&root) {
                scan.shortcuts(&root, &mut buffer);
            }
        }
        scan.store();
        unsafe { RoUninitialize() };
    }
    if scan.index.target("notepad.exe").is_err() {
        if let Some(path) = installed("notepad.exe") {
            if path.is_file() {
                scan.index.add(path, Some("Notepad"), true);
            }
        }
    }
    // Processes can provide useful names even without a visible window.
    // They never confer launch authority on a previously unknown executable.
    let _ = process::images(None, |_, path| {
        if scan.allowed(&path) {
            scan.index.add(path, None, false);
        }
    });
    scan.index
}

pub(super) fn fixed_drive(path: &Path) -> bool {
    if !local_path(path) {
        return false;
    }
    let drive = [
        path.as_os_str().as_encoded_bytes()[0] as u16,
        b':' as u16,
        b'\\' as u16,
        0,
    ];
    unsafe { GetDriveTypeW(drive.as_ptr()) == 3 } // DRIVE_FIXED
}

struct Scan {
    index: Index,
    windows: Option<PathBuf>,
}

impl Scan {
    fn allowed(&self, path: &Path) -> bool {
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            && fixed_drive(path)
            && self.windows.as_ref().is_some_and(|dir| {
                let mut parts = path.components();
                !dir.components().all(|part| {
                    parts
                        .next()
                        .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(part.as_os_str()))
                })
            })
    }

    fn add(&mut self, path: PathBuf, label: Option<&str>) {
        if self.allowed(&path) && path.is_file() {
            self.index.add(path, label, true);
        }
    }

    fn shortcuts(&mut self, dir: &Path, buf: &mut [u16]) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                continue;
            }
            let path = entry.path();
            if meta.is_dir() {
                self.shortcuts(&path, buf);
            } else if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            {
                if let Some(target) = shortcut(&path, buf) {
                    self.add(target, path.file_stem().and_then(|s| s.to_str()));
                }
            }
        }
    }

    fn registry(&mut self) {
        let mut buffer = vec![0u16; 32768];
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
                if let Some(paths) = Key::open(
                    hive,
                    r"Software\Microsoft\Windows\CurrentVersion\App Paths",
                    view,
                ) {
                    paths.children(|name, key| {
                        if let Some(path) =
                            key.value("", &mut buffer).and_then(|v| app_path(&v, name))
                        {
                            self.add(path, None);
                        }
                    });
                }
                if let Some(apps) = Key::open(
                    hive,
                    r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
                    view,
                ) {
                    apps.children(|_, key| {
                        let Some(label) = key.value("DisplayName", &mut buffer) else {
                            return;
                        };
                        if let Some(path) = key
                            .value("DisplayIcon", &mut buffer)
                            .and_then(|icon| icon_path(&icon))
                        {
                            self.add(path, Some(&label));
                        } else if let Some(dir) = key.value("InstallLocation", &mut buffer) {
                            // No directory scan or guesses about launchers: require
                            // an exact name match, never parse UninstallString.
                            if !label.contains(['/', '\\', ':']) {
                                self.add(
                                    Path::new(&dir).join(format!("{label}.exe")),
                                    Some(&label),
                                );
                            }
                        }
                    });
                }
            }
        }
    }

    fn store(&mut self) {
        let Ok(packages) =
            PackageManager::new().and_then(|m| m.FindPackagesByUserSecurityId(&HSTRING::new()))
        else {
            return;
        };
        for package in packages {
            if package.IsFramework().unwrap_or(true) || package.IsResourcePackage().unwrap_or(true)
            {
                continue;
            }
            let Ok(entries) = package.GetAppListEntries() else {
                continue;
            };
            if entries.Size().unwrap_or_default() == 0 {
                continue;
            }
            let Ok(root) = package.InstalledPath() else {
                continue;
            };
            let root = PathBuf::from(root.to_string());
            if !fixed_drive(&root) {
                continue;
            }
            let Some(manifest) = manifest(&root) else {
                continue;
            };
            let Ok(apps) = manifest.GetElementsByTagName(h!("Application")) else {
                continue;
            };
            for entry in &entries {
                let Ok(id) = entry.AppUserModelId() else {
                    continue;
                };
                let aumid = id.to_string();
                let Some((family, id)) = aumid.rsplit_once('!') else {
                    continue;
                };
                let Ok(label) = entry.DisplayInfo().and_then(|d| d.DisplayName()) else {
                    continue;
                };
                // An AUMID alone is not an executable. Bind it to the exact
                // application in this package's installed manifest.
                for i in 0..apps.Length().unwrap_or_default() {
                    let Ok(attrs) = apps.Item(i).and_then(|node| node.Attributes()) else {
                        continue;
                    };
                    let attr = |key: &HSTRING| {
                        attrs
                            .GetNamedItem(key)
                            .and_then(|a| a.InnerText())
                            .map(|s| s.to_string())
                            .ok()
                    };
                    if attr(h!("Id")).as_deref() != Some(id) {
                        continue;
                    }
                    if let Some(exe) = attr(h!("Executable")) {
                        if Path::new(&exe)
                            .components()
                            .all(|c| matches!(c, Component::Normal(_)))
                        {
                            let entry_path = root.join(&exe);
                            let image = store_image(family, id, &exe);
                            let path = root.join(image);
                            if self.allowed(&path) && path.is_file() {
                                if let Some(app) =
                                    self.index.add(path, Some(&label.to_string()), true)
                                {
                                    app.store = Some(StoreApp {
                                        family: family.to_owned(),
                                        aumid: aumid.clone(),
                                        entry_path,
                                    });
                                }
                            }
                        }
                    }
                    break;
                }
            }
        }
    }
}

pub(super) const SPOTIFY_FAMILY: &str = "SpotifyAB.SpotifyMusic_zpdnekdrzrea0";

// Observe the player, not the short-lived Store activation helper.
fn store_image<'a>(family: &str, id: &str, image: &'a str) -> &'a str {
    match (family, id, image) {
        (SPOTIFY_FAMILY, "Spotify", "SpotifyMigrator.exe") => "Spotify.exe",
        _ => image,
    }
}

fn manifest(root: &Path) -> Option<XmlDocument> {
    let xml = fs::read_to_string(root.join("AppxManifest.xml")).ok()?;
    let settings = XmlLoadSettings::new().ok()?;
    settings.SetProhibitDtd(true).ok()?;
    settings.SetResolveExternals(false).ok()?;
    let doc = XmlDocument::new().ok()?;
    doc.LoadXmlWithSettings(
        &HSTRING::from(xml.trim_start_matches('\u{feff}')),
        &settings,
    )
    .ok()?;
    Some(doc)
}

fn shortcut(path: &Path, buf: &mut [u16]) -> Option<PathBuf> {
    // Load the known ShellLink class, not a class specified by the file.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(PCWSTR(wide(path).as_ptr()), STGM_READ).ok()?;
        buf[0] = 0;
        link.GetArguments(buf).ok()?;
        if buf[0] != 0 {
            return None;
        }
        link.GetPath(buf, null_mut(), SLGP_RAWPATH.0 as u32).ok()?;
    }
    let end = buf.iter().position(|&c| c == 0)?;
    Some(OsString::from_wide(&buf[..end]).into())
}

fn icon_path(value: &str) -> Option<PathBuf> {
    let path = match value.rsplit_once(',') {
        Some((path, index)) if index.trim().parse::<i32>().is_ok() => path.trim(),
        _ => value.trim(),
    };
    let path = path
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(path);
    let path = Path::new(path);
    (local_path(path) && path.extension()?.eq_ignore_ascii_case("exe")).then(|| path.to_owned())
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    fn open(parent: HKEY, name: &str, view: u32) -> Option<Self> {
        let mut key = null_mut();
        let status =
            unsafe { RegOpenKeyExW(parent, wide(name).as_ptr(), 0, KEY_READ | view, &mut key) };
        (status == 0).then(|| Self(key))
    }

    fn children(&self, mut visit: impl FnMut(&str, &Key)) {
        let mut buf = [0u16; 256];
        for i in 0.. {
            let mut n = buf.len() as u32;
            if unsafe {
                RegEnumKeyExW(
                    self.0,
                    i,
                    buf.as_mut_ptr(),
                    &mut n,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            } != 0
            {
                break;
            }
            let Ok(name) = String::from_utf16(&buf[..n as usize]) else {
                continue;
            };
            if let Some(child) = Key::open(self.0, &name, 0) {
                visit(&name, &child);
            }
        }
    }

    fn value(&self, name: &str, buf: &mut [u16]) -> Option<String> {
        let mut bytes = size_of_val(buf) as u32;
        if unsafe {
            RegGetValueW(
                self.0,
                null(),
                wide(name).as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        } != 0
        {
            return None;
        }
        String::from_utf16(buf[..bytes as usize / 2].strip_suffix(&[0])?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_player_is_not_its_migration_helper_or_an_unrelated_alias() {
        let family = "SpotifyAB.SpotifyMusic_zpdnekdrzrea0";
        let helper = "SpotifyMigrator.exe";
        assert_eq!(store_image(family, "Spotify", helper), "Spotify.exe");
        assert_eq!(store_image("Other", "Spotify", helper), helper);
        assert_eq!(store_image(family, "SpotifyCli", helper), helper);
    }

    #[test]
    fn display_icon_is_a_resource_not_a_command() {
        assert_eq!(
            icon_path(r#""D:\Apps, Inc\Photo.exe",-4"#),
            Some(PathBuf::from(r"D:\Apps, Inc\Photo.exe"))
        );
        for icon in [
            r"D:\App.exe /silent",
            r"D:\App.dll,1",
            r"D:\app.exe:evil.exe",
            r"D:\..\App.exe",
            r#""D:\App.exe" "D:\Other.exe""#,
        ] {
            assert!(icon_path(icon).is_none(), "{icon}");
        }
    }
}
