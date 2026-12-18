//! A project is a configured local folder, never a transcript, repo URL or cwd.
use super::{Error, Result};
use std::path::PathBuf;

pub(in crate::agent) struct Project {
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) path: PathBuf,
    #[cfg(windows)]
    _directory: std::fs::File,
}

fn configured(roots: &[String]) -> Result<PathBuf> {
    let [root] = roots else {
        return Err(Error::new(if roots.is_empty() {
            "Add your local Git project folder in Settings before opening it in VS Code."
        } else {
            "Multiple project folders are configured. Choose one project in Settings."
        }));
    };
    let path = PathBuf::from(crate::projects::validate_root(root)?);
    // A configured root may instead be a collection. Never open the parent
    // directory or guess one of its children. A worktree's .git file is fine;
    // do not follow or read its contents.
    if !std::fs::symlink_metadata(path.join(".git")).is_ok_and(|m| m.is_dir() || m.is_file()) {
        return Err(Error::new(
            "Choose the Git project itself in Settings, not a folder of projects.",
        ));
    }
    Ok(path)
}

impl Project {
    pub(in crate::agent) fn bind(roots: &[String]) -> Result<Self> {
        let path = configured(roots)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
                FILE_SHARE_WRITE,
            };
            // Deny rename/delete through approval and startup. Revalidate the
            // configured path again immediately before handing it to Code.
            let directory = std::fs::OpenOptions::new()
                .access_mode(0)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)
                .map_err(|_| Error::new("Cannot verify the configured project folder."))?;
            Ok(Self {
                path,
                _directory: directory,
            })
        }
        #[cfg(target_os = "macos")]
        {
            // Revalidate the configured path again immediately before handing
            // it to VS Code.
            let directory = std::fs::File::open(&path)
                .map_err(|_| Error::new("Cannot verify the configured project folder."))?;
            if !directory
                .metadata()
                .is_ok_and(|metadata| metadata.is_dir())
            {
                return Err(Error::new("Cannot verify the configured project folder."));
            }
            Ok(Self { path })
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = path;
            Err(Error::new("Opening projects in VS Code is not available on this platform."))
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(super) fn revalidate(&self, roots: &[String]) -> Result<()> {
        if configured(roots)? != self.path {
            return Err(Error::new(
                "The configured project changed during approval. Nothing was opened.",
            ));
        }
        Ok(())
    }
}

#[cfg(any(windows, target_os = "macos", test))]
pub(super) fn code_title_matches(title: &str, folder: &str) -> bool {
    // The default title is [file – ]folder – Visual Studio Code. Don't
    // accept a filename, partial folder name or an unrelated editor window.
    [" - ", " – ", " — "].iter().any(|separator| {
        let Some((prefix, "Visual Studio Code")) = title.rsplit_once(separator) else {
            return false;
        };
        prefix.eq_ignore_ascii_case(folder)
            || prefix
                .rsplit_once(separator)
                .is_some_and(|(_, name)| name.eq_ignore_ascii_case(folder))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_explicit_single_project_can_be_opened() {
        let folder =
            std::env::temp_dir().join(format!("haste-editor-{}", getrandom::u64().unwrap()));
        std::fs::create_dir(&folder).unwrap();
        // macOS temp dirs live under /var, whose prefix is a symlink; project
        // validation intentionally rejects symlinked ancestors.
        #[cfg(target_os = "macos")]
        let folder = std::fs::canonicalize(&folder).unwrap();
        let root = folder.to_str().unwrap().to_owned();
        assert!(configured(&[]).is_err());
        assert!(configured(std::slice::from_ref(&root)).is_err());
        std::fs::create_dir(folder.join(".git")).unwrap();
        assert_eq!(configured(std::slice::from_ref(&root)).unwrap(), folder);
        assert!(configured(&[root.clone(), "another-project".into()]).is_err());
        #[cfg(windows)]
        {
            let bound = Project::bind(std::slice::from_ref(&root)).unwrap();
            assert!(bound.revalidate(&[]).is_err());
            assert!(bound.revalidate(std::slice::from_ref(&root)).is_ok());
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn verification_requires_the_workspace_not_just_a_matching_filename() {
        assert!(code_title_matches(
            "lib.rs - Haste - Visual Studio Code",
            "haste"
        ));
        assert!(code_title_matches("Haste – Visual Studio Code", "Haste"));
        for title in [
            "Haste - other - Visual Studio Code",
            "haste-old - Visual Studio Code",
            "Haste - Notepad",
        ] {
            assert!(!code_title_matches(title, "Haste"));
        }
    }
}
