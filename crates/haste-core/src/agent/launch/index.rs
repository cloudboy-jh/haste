use super::{application, Error, Result};
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StoreApp {
    pub family: String,
    pub aumid: String,
    pub entry_path: PathBuf,
}

#[derive(Clone)]
pub(super) struct App {
    pub path: PathBuf,
    pub display: String,
    // A process snapshot is evidence of identity, not permission to relaunch.
    pub installed: bool,
    pub store: Option<StoreApp>,
}

#[derive(Default)]
pub(super) struct Index {
    // None is a collision, not a miss. A later source must never undo it.
    images: HashMap<String, Option<App>>,
    aliases: HashMap<String, Option<String>>,
}

fn key(name: &str) -> Option<String> {
    if name.len() > 100 || name.chars().any(char::is_control) {
        return None;
    }
    let name = name.trim();
    if !name.starts_with(char::is_alphanumeric)
        || name.ends_with('.')
        || name.contains("..")
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || " ._+-".contains(c))
    {
        return None;
    }
    let lower = name.to_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    for word in stem.split_whitespace() {
        if word.starts_with(['-', '+'])
            || [
                ".cmd", ".bat", ".vbs", ".ps1", ".js", ".lnk", ".url", ".com", ".msi", ".scr",
            ]
            .iter()
            .any(|&suffix| word.ends_with(suffix))
        {
            return None;
        }
    }
    if stem.contains(".exe") || stem.ends_with(['.', ' ']) || protected(stem) {
        return None;
    }
    Some(lower)
}

fn protected(stem: &str) -> bool {
    matches!(
        stem,
        "haste"
            | "haste-cli"
            | "system"
            | "explorer"
            | "taskmgr"
            | "control"
            | "mmc"
            | "regedit"
            | "reg"
            | "regsvr32"
            | "rundll32"
            | "mshta"
            | "msiexec"
            | "shutdown"
            | "runas"
            | "schtasks"
            | "conhost"
            | "cmd"
            | "powershell"
            | "powershell_ise"
            | "pwsh"
            | "wscript"
            | "cscript"
            | "wsl"
            | "bash"
            | "sh"
            | "wt"
            | "windowsterminal"
            | "windows terminal"
            | "python"
            | "pythonw"
            | "py"
            | "node"
            | "java"
            | "javaw"
            | "dotnet"
            | "autohotkey"
            | "consent"
            | "credentialuibroker"
            | "credentialui"
            | "logonui"
            | "winlogon"
            | "smartscreen"
            | "securityhealthhost"
            | "sechealthui"
            | "lsass"
            | "wininit"
            | "svchost"
            | "services"
            | "csrss"
            | "dwm"
            | "sihost"
            | "systemsettings"
            | "applicationframehost"
            | "runtimebroker"
            | "1password"
            | "bitwarden"
            | "lastpass"
            | "keepass"
            | "keepassxc"
            | "dashlane"
            | "proton pass"
            | "setup"
            | "install"
            | "update"
            | "updater"
            | "crashpad_handler"
            | "steamwebhelper"
    ) || stem.starts_with("unins")
        || stem.ends_with("updater")
}

pub(super) fn query_key(name: &str) -> Result<String> {
    key(name).ok_or_else(|| {
        Error::new("Use an unprotected app name, not a path, script or command line.")
    })
}

fn ambiguous() -> Error {
    Error::new(
        "More than one application matches. Use a unique application name or executable basename.",
    )
}

impl Index {
    pub fn add(&mut self, path: PathBuf, label: Option<&str>, installed: bool) -> Option<&mut App> {
        let file = path.file_name()?.to_str()?;
        let exe = key(file).filter(|s| s.ends_with(".exe") && file.trim() == file)?;
        let stem = &file[..file.len() - 4];
        let label = label
            .map(str::trim)
            .filter(|s| key(s).is_some_and(|k| !k.ends_with(".exe")));
        for alias in std::iter::once(stem).chain(label) {
            let Some(alias) = key(alias) else { continue };
            match self.aliases.entry(alias) {
                Entry::Vacant(e) => {
                    e.insert(Some(exe.clone()));
                }
                Entry::Occupied(mut e) if e.get().as_ref() != Some(&exe) => {
                    *e.get_mut() = None;
                }
                _ => {}
            }
        }
        let builtin = application(&exe).map(|(_, display)| display);
        let display = builtin.or(label).unwrap_or(stem).to_owned();
        match self.images.entry(exe) {
            Entry::Vacant(e) => e
                .insert(Some(App {
                    path,
                    display,
                    installed,
                    store: None,
                }))
                .as_mut(),
            Entry::Occupied(mut e) => {
                if let Some(old) = e.get_mut() {
                    if !old.path.as_os_str().eq_ignore_ascii_case(&path) {
                        *e.get_mut() = None;
                    } else {
                        old.installed |= installed;
                        if old.display.eq_ignore_ascii_case(stem) && label.is_some() {
                            old.display = display;
                        }
                    }
                }
                e.into_mut().as_mut()
            }
        }
    }

    pub fn count(&self) -> usize {
        self.images.values().flatten().count()
    }

    pub fn target(&self, exe: &str) -> Result<&App> {
        match self.images.get(exe) {
            Some(Some(app)) => Ok(app),
            Some(None) => Err(ambiguous()),
            None => Err(Error::new(
                "No verified installation or running instance found for this application.",
            )),
        }
    }

    pub(super) fn executable<'a>(&'a self, name: &'a str) -> Result<&'a str> {
        let builtin = application(name);
        Ok(match self.aliases.get(name) {
            Some(None) => return Err(ambiguous()),
            Some(Some(alias)) if builtin.is_some_and(|(exe, _)| exe != alias) => {
                return Err(ambiguous())
            }
            Some(Some(alias)) => alias.as_str(),
            None => builtin.map(|(exe, _)| exe).unwrap_or(name),
        })
    }

    pub fn resolve(&self, name: &str) -> Result<(String, String)> {
        let key = query_key(name)?;
        let exe = self.executable(&key)?;
        // Keep known names usable by the grammar even on a machine without
        // that browser. Only target() authorizes a discovered image at dispatch.
        if let Some((exe, display)) = application(exe).filter(|_| !self.images.contains_key(exe)) {
            return Ok((exe.into(), display.into()));
        }
        Ok((exe.into(), self.target(exe)?.display.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_identity_survives_multiple_sources_and_round_trips() {
        let mut index = Index::default();
        index.add("Apps/Notes.Desktop.exe".into(), None, false);
        index.add("apps/notes.desktop.exe".into(), Some("Field Notes"), true);
        let found = index.resolve("FIELD NOTES").unwrap();
        assert_eq!(found, ("notes.desktop.exe".into(), "Field Notes".into()));
        assert_eq!(index.resolve(&found.0).unwrap(), found);
        assert!(index.target(&found.0).unwrap().installed);
        assert_eq!(index.count(), 1);
    }

    #[test]
    fn no_source_wins_ambiguous_labels_or_duplicate_basenames() {
        let mut index = Index::default();
        index.add("one/Draw.exe".into(), Some("Studio"), true);
        index.add("two/Paint.exe".into(), Some("Studio"), true);
        assert!(index.resolve("Studio").is_err());
        assert_eq!(index.resolve("Draw").unwrap().0, "draw.exe");
        index.add("three/Draw.exe".into(), Some("Sketch"), false);
        index.add("one/Draw.exe".into(), Some("Studio"), true);
        assert!(index.resolve("draw.exe").is_err());
        assert!(index.resolve("Sketch").is_err());
        assert!(index.target("draw.exe").is_err());
        index.add("two/Paint.exe".into(), Some("Chrome"), true);
        assert!(index.resolve("Chrome").is_err());
        assert!(index.target("chrome.exe").is_err());
    }

    #[test]
    fn metadata_cannot_authorize_a_script_command_or_system_target() {
        let mut index = Index::default();
        for file in [
            "cmd.exe",
            "pwsh.exe",
            "consent.exe",
            "1Password.exe",
            "test.cmd",
            "test.ps1.exe",
        ] {
            index.add(file.into(), Some("Notebook"), true);
        }
        assert!(index.resolve("Notebook").is_err());
        for name in [
            "paint.exe --new",
            "paint -new",
            "test.bat",
            "test.exe /c",
            "paint;calc",
            "foo\nbar",
            "C:\\Apps\\Paint.exe",
            "paint && calc",
            "paint | calc",
            "paint..\0",
        ] {
            index.add("Paint.exe".into(), Some(name), true);
            assert!(index.resolve(name).is_err(), "{name:?}");
        }
        assert!(index.resolve("pain").is_err());
    }
}
