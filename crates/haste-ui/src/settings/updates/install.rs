use super::release::Package;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
#[cfg(any(target_os = "macos", windows))]
use tempfile::TempDir;
use zip::ZipArchive;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

const UNSUPPORTED: &str = "Install the Apple Silicon or Windows x64 release to update Haste.";
const LOCATION: &str =
    "Move the release out of the build, disk image or translocation folder and reopen it.";
const INVALID: &str = "Invalid Haste archive. Nothing was installed. Check for a new release.";
const STAGING: &str = "Cannot stage Haste. Check free space and use a writable application folder.";
const MAC_EXE: &str = "Haste.app/Contents/MacOS/haste";
const MAX_UNPACKED: u64 = 512 * 1024 * 1024;

fn install_path(exe: &Path, mac: bool) -> Option<&Path> {
    if !exe.is_absolute()
        || exe.components().any(|c| {
            matches!(
                c.as_os_str().to_str(),
                Some("target" | "haste-dev" | "AppTranslocation" | "..")
            )
        })
    {
        return None;
    }
    if mac && exe.ends_with(MAC_EXE) && !exe.starts_with("/Volumes") {
        exe.ancestors().nth(3)
    } else if !mac && exe.ends_with("haste.exe") {
        Some(exe)
    } else {
        None
    }
}

pub(super) fn target() -> Result<PathBuf, &'static str> {
    if !cfg!(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64")
    )) {
        return Err(UNSUPPORTED);
    }
    let exe = std::env::current_exe().map_err(|_| LOCATION)?;
    let path = install_path(&exe, cfg!(target_os = "macos")).ok_or(LOCATION)?;
    if path.symlink_metadata().map_err(|_| LOCATION)?.is_symlink() {
        return Err(LOCATION);
    }
    Ok(path.to_owned())
}

// ditto preserves AppleDouble metadata and signing resources. Accept only the
// package layout produced by tools/package-macos.sh, including its sidecars.
fn mac_entry(name: &str) -> bool {
    const DIRS: &[&str] = &[
        "Haste.app/",
        "Haste.app/Contents/",
        "Haste.app/Contents/MacOS/",
        "Haste.app/Contents/Resources/",
        "Haste.app/Contents/_CodeSignature/",
    ];
    const FILES: &[&str] = &[
        MAC_EXE,
        "Haste.app/Contents/Info.plist",
        "Haste.app/Contents/Resources/AppIcon.icns",
        "Haste.app/Contents/_CodeSignature/CodeResources",
    ];
    if let Some(sidecar) = name.strip_prefix("__MACOSX/") {
        if sidecar.is_empty() || DIRS.contains(&sidecar) {
            return true;
        }
        let (dir, file) = sidecar.rsplit_once('/').unwrap_or(("", sidecar));
        return file.strip_prefix("._").is_some_and(|base| {
            DIRS.iter().chain(FILES).any(|item| {
                let item = item.trim_end_matches('/');
                item.rsplit_once('/').unwrap_or(("", item)) == (dir, base)
            })
        });
    }
    DIRS.contains(&name) || FILES.contains(&name)
}

fn validate<R: Read + Seek>(zip: &mut ZipArchive<R>, mac: bool) -> Result<(), &'static str> {
    if zip.len() > 32
        || zip.offset() != 0
        || zip.has_duplicate_names()
        || zip.has_overlapping_entries().map_err(|_| INVALID)?
    {
        return Err(INVALID);
    }
    zip.validate_header_consistency().map_err(|_| INVALID)?;
    let mut remaining = MAX_UNPACKED;
    let mut found_exe = false;
    for i in 0..zip.len() {
        let entry = zip.by_index_data(i).map_err(|_| INVALID)?;
        let name = std::str::from_utf8(entry.name_raw()).map_err(|_| INVALID)?;
        let allowed = if mac {
            mac_entry(name)
        } else {
            name == "haste.exe"
        };
        let kind = entry.unix_mode().unwrap_or(0) & 0o170000;
        if !allowed
            || entry.name().map_err(|_| INVALID)? != name
            || entry.is_symlink()
            || entry.encrypted()
            || !matches!(kind, 0 | 0o040000 | 0o100000)
            || entry.is_dir() != name.ends_with('/')
        {
            return Err(INVALID);
        }
        remaining = remaining.checked_sub(entry.size()).ok_or(INVALID)?;
        if name == if mac { MAC_EXE } else { "haste.exe" } {
            found_exe = entry.is_file() && entry.size() > 0;
        }
    }
    found_exe.then_some(()).ok_or(INVALID)
}

fn verified(mut package: Package) -> Result<ZipArchive<File>, String> {
    // Re-read the actual file just before installation, not just the HTTP bytes.
    package.file.rewind().map_err(|_| INVALID)?;
    let mut buffer = [0; 64 * 1024];
    let mut sha = Sha256::new();
    loop {
        let n = package.file.read(&mut buffer).map_err(|_| INVALID)?;
        if n == 0 {
            break;
        }
        sha.update(&buffer[..n]);
    }
    if <[u8; 32]>::from(sha.finalize()) != package.expected {
        return Err(INVALID.into());
    }
    let mut zip = ZipArchive::new(package.file).map_err(|_| INVALID)?;
    validate(&mut zip, cfg!(target_os = "macos"))?;
    Ok(zip)
}

pub(super) fn replace(package: Package) -> Result<(), String> {
    let live = target()?;
    #[cfg(target_os = "macos")]
    let tag = package.tag.clone();
    let zip = verified(package)?;
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let stage = builder
        .prefix(".haste-update-")
        .tempdir_in(live.parent().ok_or(LOCATION)?)
        .map_err(|_| STAGING)?;
    #[cfg(target_os = "macos")]
    return macos::install(&live, stage, zip, &tag);
    #[cfg(windows)]
    return windows::install(&live, stage, zip);
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (stage, zip);
        Err(UNSUPPORTED.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn archive(paths: &[&str], symlink: bool) -> ZipArchive<Cursor<Vec<u8>>> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default();
        for &path in paths {
            if symlink {
                zip.add_symlink(path, "../../outside", opts).unwrap();
            } else {
                zip.start_file(path, opts).unwrap();
                zip.write_all(b"content").unwrap();
            }
        }
        ZipArchive::new(zip.finish().unwrap()).unwrap()
    }

    #[test]
    fn rejects_extra_roots_traversal_links_and_wrong_os() {
        assert!(validate(&mut archive(&["haste.exe"], false), false).is_ok());
        assert!(validate(
            &mut archive(&[MAC_EXE, "__MACOSX/._Haste.app"], false),
            true
        )
        .is_ok());
        for path in [
            "../haste.exe",
            "C:\\haste.exe",
            "haste.exe:secret",
            "/haste.exe",
            MAC_EXE,
        ] {
            assert!(validate(&mut archive(&["haste.exe", path], false), false).is_err());
        }
        for path in [
            "Haste.app/../outside",
            "Haste.app/Contents/MacOS/second",
            "__MACOSX/../._Haste.app",
        ] {
            assert!(validate(&mut archive(&[MAC_EXE, path], false), true).is_err());
        }
        assert!(validate(&mut archive(&[MAC_EXE], true), true).is_err());
        assert!(validate(&mut archive(&["haste.exe"], true), false).is_err());
    }

    #[test]
    fn changed_file_cannot_be_installed_even_if_still_a_valid_zip() {
        let name = if cfg!(target_os = "macos") {
            MAC_EXE
        } else {
            "haste.exe"
        };
        let contents = archive(&[name], false).into_inner().into_inner();
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&contents).unwrap();
        let expected = Sha256::digest(&contents).into();
        let package = Package {
            file: file.try_clone().unwrap(),
            tag: "v1.0.0".into(),
            expected,
        };
        assert!(verified(package).is_ok());
        let package = Package {
            file,
            tag: "v1.0.0".into(),
            expected: [0; 32],
        };
        assert!(verified(package).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn only_installed_bundles_and_binaries_are_replaceable() {
        assert_eq!(
            install_path(
                Path::new("/Applications/Haste.app/Contents/MacOS/haste"),
                true
            ),
            Some(Path::new("/Applications/Haste.app"))
        );
        for path in [
            "/tmp/haste",
            "/tmp/target/Haste.app/Contents/MacOS/haste",
            "/tmp/Other.app/Contents/MacOS/haste",
            "/tmp/AppTranslocation/abc/Haste.app/Contents/MacOS/haste",
        ] {
            assert!(install_path(Path::new(path), true).is_none());
        }
        assert!(install_path(Path::new("/repo/target/release/haste.exe"), false).is_none());
    }
}
