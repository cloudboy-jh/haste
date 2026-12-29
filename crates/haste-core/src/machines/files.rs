//! Bounded filename search. Never read file contents or follow links.
#[cfg(unix)]
use std::ffi::CStr;
#[cfg(unix)]
use std::os::unix::{
    ffi::OsStrExt,
    fs::OpenOptionsExt,
    io::{AsRawFd, IntoRawFd},
};
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;

pub struct Hit {
    pub path: PathBuf,
    pub relative: PathBuf,
    pub folder: bool,
    pub modified: u64,
}

#[derive(Default)]
pub struct Results {
    pub hits: Vec<Hit>,
    pub partial: bool,
}

pub fn search(query: &str) -> Result<Results, String> {
    super::permitted(|settings| {
        if settings.project_roots.is_empty() {
            return Err("Add a project folder in Settings first.".into());
        }
        Ok(scan(&settings.project_roots, query))
    })
}

#[cfg(unix)]
struct Directory(*mut libc::DIR);
#[cfg(unix)]
impl Drop for Directory {
    fn drop(&mut self) {
        // SAFETY: fdopendir transferred one open descriptor to this owner.
        unsafe {
            libc::closedir(self.0);
        }
    }
}

#[cfg(unix)]
fn scan(roots: &[String], query: &str) -> Results {
    let mut out = Results::default();
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return out;
    }
    let mut queue = std::collections::VecDeque::new();
    for raw in roots {
        if let Ok(root) = crate::projects::validate_root(raw) {
            let dir = PathBuf::from(root);
            queue.push_back((dir.clone(), dir));
        } else {
            out.partial = true;
        }
    }
    let mut budget = 50_000;
    let mut seen = std::collections::HashSet::new();
    'dirs: while let Some((root, path)) = queue.pop_front() {
        if !seen.insert(path.clone()) {
            continue;
        }
        // Darwin O_NOFOLLOW_ANY protects every path component even if renamed during the scan.
        let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY)
            .open(&path)
        else {
            out.partial = true;
            continue;
        };
        let fd = file.as_raw_fd();
        // SAFETY: file owns a valid directory fd. Transfer ownership only on success.
        let ptr = unsafe { libc::fdopendir(fd) };
        if ptr.is_null() {
            out.partial = true;
            continue;
        }
        let _ = file.into_raw_fd();
        let dir = Directory(ptr);
        loop {
            // SAFETY: consume d_name before calling readdir again; the directory stays open.
            let entry = unsafe { libc::readdir(dir.0) };
            if entry.is_null() {
                break;
            }
            if budget == 0 || out.hits.len() >= 100 {
                out.partial = true;
                break 'dirs;
            }
            budget -= 1;
            let raw = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            let Ok(name) = raw.to_str() else { continue };
            if name.starts_with('.')
                || name.chars().any(char::is_control)
                || matches!(
                    name.as_str(),
                    "node_modules" | "target" | "DerivedData" | "vendor"
                )
            {
                continue;
            }
            let folder = unsafe { (*entry).d_type == libc::DT_DIR };
            if !folder && unsafe { (*entry).d_type != libc::DT_REG } {
                continue;
            }
            let hit = name.to_lowercase().contains(&needle);
            if !hit && !folder {
                continue;
            }
            let child = path.join(Path::new(std::ffi::OsStr::from_bytes(raw.to_bytes())));
            if folder {
                queue.push_back((root.clone(), child.clone()));
            }
            if hit {
                let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
                // SAFETY: both fd and raw are live. Read metadata only, relative to that same descriptor.
                if unsafe {
                    libc::fstatat(
                        fd,
                        raw.as_ptr(),
                        stat.as_mut_ptr(),
                        libc::AT_SYMLINK_NOFOLLOW,
                    )
                } != 0
                {
                    continue;
                }
                let stat = unsafe { stat.assume_init() };
                if !matches!(stat.st_mode & libc::S_IFMT, libc::S_IFREG | libc::S_IFDIR) {
                    continue;
                }
                let relative = child
                    .strip_prefix(root.parent().unwrap_or(&root))
                    .unwrap_or(&child)
                    .to_owned();
                out.hits.push(Hit {
                    path: child,
                    relative,
                    folder,
                    modified: stat.st_mtime.max(0) as u64,
                });
            }
        }
    }
    out.hits.sort_unstable_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    out
}

#[cfg(windows)]
fn scan(roots: &[String], query: &str) -> Results {
    let mut out = Results::default();
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return out;
    }
    let mut queue = std::collections::VecDeque::new();
    for raw in roots {
        if let Ok(root) = crate::projects::validate_root(raw) {
            let dir = PathBuf::from(root);
            queue.push_back((dir.clone(), dir));
        } else {
            out.partial = true;
        }
    }
    let mut budget = 50_000;
    let mut seen = std::collections::HashSet::new();
    'dirs: while let Some((root, path)) = queue.pop_front() {
        if !seen.insert(path.clone()) {
            continue;
        }
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => meta,
            _ => {
                out.partial = true;
                continue;
            }
        };
        if meta.file_type().is_symlink() {
            out.partial = true;
            continue;
        }
        let entries = match std::fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(_) => {
                out.partial = true;
                continue;
            }
        };
        for entry in entries {
            if budget == 0 || out.hits.len() >= 100 {
                out.partial = true;
                break 'dirs;
            }
            budget -= 1;
            let Ok(entry) = entry else {
                out.partial = true;
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.')
                || name.chars().any(char::is_control)
                || matches!(
                    name.as_str(),
                    "node_modules" | "target" | "DerivedData" | "vendor"
                )
            {
                continue;
            }
            let Ok(child_meta) = entry.path().symlink_metadata() else {
                continue;
            };
            if child_meta.file_type().is_symlink() {
                continue;
            }
            let folder = child_meta.is_dir();
            if !folder && !child_meta.is_file() {
                continue;
            }
            let child = entry.path();
            if folder {
                queue.push_back((root.clone(), child.clone()));
            }
            if name.to_lowercase().contains(&needle) {
                let modified = child_meta
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|time| time.as_secs())
                    .unwrap_or(0);
                let relative = child
                    .strip_prefix(root.parent().unwrap_or(&root))
                    .unwrap_or(&child)
                    .to_owned();
                out.hits.push(Hit {
                    path: child,
                    relative,
                    folder,
                    modified,
                });
            }
        }
    }
    out.hits.sort_unstable_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    out
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn project_search_skips_hidden_files_and_links_outside_the_root() {
        let tmp = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("haste-search-{}", std::process::id()));
        let project = tmp.join("project");
        std::fs::create_dir_all(project.join("src")).unwrap();
        std::fs::write(tmp.join("other-release"), []).unwrap();
        std::fs::write(project.join("src/Release.rs"), []).unwrap();
        std::fs::write(project.join(".release"), []).unwrap();
        std::os::unix::fs::symlink(&tmp, project.join("release-link")).unwrap();
        let roots = [project.display().to_string()];
        let found = super::scan(&roots, "release");
        std::fs::remove_dir_all(tmp).unwrap();
        assert_eq!(
            found
                .hits
                .iter()
                .map(|h| h.relative.as_path())
                .collect::<Vec<_>>(),
            [std::path::Path::new("project/src/Release.rs")]
        );
    }

    #[cfg(windows)]
    #[test]
    fn project_search_skips_hidden_files_without_reading_contents() {
        let tmp = std::env::temp_dir().join(format!("haste-search-{}", std::process::id()));
        let project = tmp.join("project");
        std::fs::create_dir_all(project.join("src")).unwrap();
        std::fs::write(project.join("src/Release.rs"), "secret contents").unwrap();
        std::fs::write(project.join(".release"), []).unwrap();
        let roots = [project.display().to_string()];
        let found = super::scan(&roots, "release");
        std::fs::remove_dir_all(tmp).unwrap();
        assert_eq!(
            found
                .hits
                .iter()
                .map(|h| h.relative.as_path())
                .collect::<Vec<_>>(),
            [std::path::Path::new("project\\src\\Release.rs")]
        );
    }
}
