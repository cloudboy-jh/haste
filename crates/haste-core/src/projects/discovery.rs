use super::{remote, Error, Index, Result};
use std::collections::HashSet;
use std::env;
use std::fs::{self, Metadata, OpenOptions};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const PROJECT_FOLDERS: &[&str] = &[
    "Proj",
    "Projects",
    "Code",
    "Dev",
    "GitHub",
    "Repos",
    "src",
    "Workspace",
];
const MAX_CONFIG_BYTES: u64 = 64 * 1024;
const MAX_ENTRIES: usize = 768;

pub(super) fn discover(cwd: Option<&Path>, roots: &[String]) -> Index {
    let mut scan = configured_scan(cwd, roots);
    if cfg!(windows) {
        scan.developer_folders();
    }
    scan.index
}

fn configured_scan(cwd: Option<&Path>, roots: &[String]) -> Scan {
    let mut scan = Scan::default();
    if let Some(cwd) = cwd.filter(|cwd| safe_directory(cwd)) {
        for dir in cwd.ancestors().take(8).take_while(|p| !broad(p)) {
            if scan.repository(dir) {
                if let Some(parent) = dir.parent().filter(|p| project_folder(p)) {
                    scan.collection(parent);
                }
                break;
            }
            if project_folder(dir) {
                scan.collection(dir);
                break;
            }
        }
    }
    for raw in roots {
        if let Ok(root) = validate_root(raw) {
            scan.collection(Path::new(&root));
        }
    }
    scan
}

/// Accept a local repository or a directory containing repositories. Do not use
/// canonicalize here: that would follow links, potentially to a network share.
pub fn validate_root(raw: &str) -> Result<String> {
    let path = Path::new(raw.trim()).components().collect::<PathBuf>();
    if broad(&path) || !safe_directory(&path) {
        return Err(Error::new("Choose an existing local project folder, not a drive, personal folder, network path or link."));
    }
    Ok(path.to_string_lossy().into_owned())
}

fn project_folder(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| PROJECT_FOLDERS.iter().any(|s| name.eq_ignore_ascii_case(s)))
}

fn broad(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return true;
    };
    if path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|parent| {
            parent.eq_ignore_ascii_case("Users") || parent.eq_ignore_ascii_case("home")
        })
    {
        return true;
    }
    [
        "Users",
        "home",
        "Public",
        "OneDrive",
        "Desktop",
        "Documents",
        "Downloads",
        "Pictures",
        "Music",
        "Videos",
        "AppData",
        "Windows",
        "Program Files",
        "Program Files (x86)",
        "ProgramData",
    ]
    .iter()
    .any(|s| name.eq_ignore_ascii_case(s))
        || [
            "USERPROFILE",
            "HOME",
            "OneDrive",
            "OneDriveConsumer",
            "OneDriveCommercial",
        ]
        .iter()
        .filter_map(env::var_os)
        .any(|home| path.as_os_str().eq_ignore_ascii_case(home))
}

#[derive(Default)]
struct Scan {
    index: Index,
    visited: HashSet<PathBuf>,
    entries: usize,
}

impl Scan {
    fn developer_folders(&mut self) {
        let mut bases = HashSet::new();
        for home in [
            "USERPROFILE",
            "OneDrive",
            "OneDriveConsumer",
            "OneDriveCommercial",
        ]
        .into_iter()
        .filter_map(env::var_os)
        .map(PathBuf::from)
        {
            if self.entries >= MAX_ENTRIES || !bases.insert(home.clone()) || !safe_directory(&home)
            {
                continue;
            }
            for base in [
                home.clone(),
                home.join("Desktop"),
                home.join("Documents"),
                home.join("source"),
            ] {
                if base != home && !directory(&base) {
                    continue;
                }
                for name in PROJECT_FOLDERS {
                    let path = base.join(name);
                    if directory(&path) {
                        self.collection(&path);
                    }
                }
            }
        }
    }

    // Only immediate children; the cap counts non-repositories and failed reads too.
    fn collection(&mut self, path: &Path) {
        if self.entries >= MAX_ENTRIES
            || broad(path)
            || !self.visited.insert(path.to_owned())
            || self.repository(path)
        {
            return;
        }
        let Ok(children) = fs::read_dir(path) else {
            return;
        };
        for child in children.take((MAX_ENTRIES - self.entries).min(256)) {
            self.entries += 1;
            let Ok(child) = child else { continue };
            let path = child.path();
            if directory(&path) {
                self.repository(&path);
            }
        }
    }

    // A .git file can redirect outside the project. Treat it as a boundary, never
    // as a path to follow, and never fall through to another repo further up.
    fn repository(&mut self, path: &Path) -> bool {
        let git = path.join(".git");
        let Ok(meta) = fs::symlink_metadata(&git) else {
            return false;
        };
        if meta.is_dir() && safe_entry(&git, &meta) {
            if let Some(page) = read_config(&git.join("config"))
                .as_deref()
                .and_then(remote::from_config)
            {
                self.index
                    .repository(path.file_name().and_then(|n| n.to_str()), page);
            }
        }
        true
    }
}

fn read_config(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_CONFIG_BYTES || !safe_entry(path, &meta) {
        return None;
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut config = String::new();
    let bytes = options
        .open(path)
        .ok()?
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_string(&mut config)
        .ok()?;
    (bytes as u64 <= MAX_CONFIG_BYTES).then_some(config)
}

fn directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && safe_entry(path, &meta))
}

fn safe_directory(path: &Path) -> bool {
    if !path.is_absolute() || path.as_os_str().len() > 1024 {
        return false;
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return false;
        };
        let Prefix::Disk(drive) = prefix.kind() else {
            return false;
        };
        let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
        const DRIVE_FIXED: u32 = 3;
        if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
            return false;
        }
    }
    // symlink_metadata checks only the final component. Check each parent before
    // touching its child, including for user-supplied roots and the current cwd.
    let mut prefix = PathBuf::new();
    for component in path.components() {
        prefix.push(component);
        match component {
            Component::ParentDir => return false,
            Component::Normal(name) => {
                if name
                    .as_encoded_bytes()
                    .iter()
                    .any(|&c| matches!(c, b':' | b'*' | b'?'))
                    || !directory(&prefix)
                {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

#[cfg(not(windows))]
fn safe_entry(_: &Path, meta: &Metadata) -> bool {
    !meta.is_symlink()
}

#[cfg(windows)]
fn safe_entry(path: &Path, meta: &Metadata) -> bool {
    use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindFirstFileW, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, WIN32_FIND_DATAW,
    };
    let attrs = meta.file_attributes();
    if attrs
        & (FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
            | FILE_ATTRIBUTE_RECALL_ON_OPEN)
        != 0
    {
        return false;
    }
    if attrs & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        return true;
    }
    // Redirected Desktops often contain locally resident OneDrive cloud tags.
    // Permit only those tags, never junctions, symbolic links or other redirects.
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let handle = unsafe { FindFirstFileW(wide.as_ptr(), &mut data) };
    if handle == INVALID_HANDLE_VALUE {
        return false;
    }
    unsafe { FindClose(handle) };
    data.dwReserved0 & 0xffff_0fff == 0x9000_001a
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_siblings_from_nested_cwd_but_never_follows_indirections_or_descends_twice() {
        let path = env::temp_dir().join(format!("haste-projects-{}", getrandom::u64().unwrap()));
        fs::create_dir(&path).unwrap();
        // macOS temp dirs live under /var, whose prefix is a symlink; project
        // validation intentionally rejects symlinked ancestors.
        #[cfg(target_os = "macos")]
        let path = fs::canonicalize(&path).unwrap();
        let fixture = Fixture(path);
        let projects = fixture.0.join("Proj");
        let extra = fixture.0.join("extra");
        for (dir, slug) in [
            (projects.join("Haste"), "haste"),
            (projects.join("Companion"), "compi"),
            (extra.join("custom"), "custom"),
            (extra.join("folder/nested"), "hidden"),
            (fixture.0.join("outside"), "outside"),
        ] {
            let git = dir.join(".git");
            fs::create_dir_all(&git).unwrap();
            fs::write(
                git.join("config"),
                format!("[remote \"origin\"]\n url = git@github.com:sample/{slug}.git\n"),
            )
            .unwrap();
        }
        fs::create_dir(extra.join("pointer")).unwrap();
        fs::write(
            extra.join("pointer/.git"),
            format!("gitdir: {}", fixture.0.join("outside/.git").display()),
        )
        .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(fixture.0.join("outside"), extra.join("link")).unwrap();
        let cwd = projects.join("Haste/crates/core");
        fs::create_dir_all(&cwd).unwrap();
        let scan = configured_scan(Some(&cwd), &[extra.to_string_lossy().into_owned()]);
        let index = scan.index;
        for name in ["haste", "compi", "companion", "custom"] {
            assert!(index.lookup(name, name).is_ok(), "{name}");
        }
        for name in ["hidden", "outside", "pointer", "link"] {
            assert!(index.lookup(name, name).is_err(), "{name}");
        }
        assert!(validate_root(&extra.join("../outside").to_string_lossy()).is_err());
    }
}
