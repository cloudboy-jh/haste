use super::{application, Error, Result};
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone)]
pub(super) struct App {
    pub path: PathBuf,
    pub display: String,
    // A process snapshot is evidence of identity, not permission to relaunch.
    pub installed: bool,
}

#[derive(Default)]
pub(super) struct Index {
    // None is a collision, not a miss. A later source must never undo it.
    images: HashMap<String, Option<App>>,
    aliases: HashMap<String, Option<String>>,
    joined: HashMap<String, Option<String>>,
    sounds: HashMap<String, Option<String>>,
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
    key(name).filter(|_| name.trim() == name).ok_or_else(|| {
        Error::new("Use an unprotected app name, not a path, script or command line.")
    })
}

fn ambiguous() -> Error {
    Error::new(
        "ambiguous: more than one application matches. Say the exact app name or executable basename.",
    )
}

// Joining spoken words is not permission to drop punctuation, digits or words.
fn join(name: &str) -> Option<String> {
    name.chars()
        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .then(|| name.chars().filter(|c| c.is_alphanumeric()).collect())
}

// Only the final long "ee" spelling varies. Never use prefix, edit-distance
// or consonant-only matching for a mutation target.
fn sound(name: &str) -> Option<&str> {
    if !name.bytes().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    ["ie", "ee", "i", "y"]
        .into_iter()
        .find_map(|suffix| name.strip_suffix(suffix))
        .filter(|stem| stem.len() >= 4)
}

fn record(map: &mut HashMap<String, Option<String>>, alias: String, exe: &str) {
    match map.entry(alias) {
        Entry::Vacant(e) => {
            e.insert(Some(exe.to_owned()));
        }
        Entry::Occupied(mut e) if e.get().as_deref() != Some(exe) => {
            *e.get_mut() = None;
        }
        _ => {}
    }
}

impl Index {
    fn alias(&mut self, name: &str, exe: &str) {
        let Some(alias) = key(name) else { return };
        if alias == "copy" && exe == "compi.exe" {
            return;
        }
        if let Some(joined) = join(&alias) {
            if let Some(stem) = sound(&joined) {
                record(&mut self.sounds, stem.to_owned(), exe);
            }
            record(&mut self.joined, joined, exe);
        }
        record(&mut self.aliases, alias, exe);
    }

    #[cfg(any(windows, test))]
    pub fn add(&mut self, path: PathBuf, label: Option<&str>, installed: bool) {
        let Some(file) = path.file_name().and_then(|s| s.to_str()) else {
            return;
        };
        let Some(exe) = key(file).filter(|s| s.ends_with(".exe") && file.trim() == file) else {
            return;
        };
        let stem = &file[..file.len() - 4];
        let label = label
            .map(str::trim)
            .filter(|s| key(s).is_some_and(|k| !k.ends_with(".exe")));
        self.alias(stem, &exe);
        if let Some(label) = label {
            self.alias(label, &exe);
        }
        let builtin = application(&exe).map(|(_, display)| display);
        let display = builtin.or(label).unwrap_or(stem);
        match self.images.entry(exe) {
            Entry::Vacant(e) => {
                let display = display.to_owned();
                e.insert(Some(App {
                    path,
                    display,
                    installed,
                }));
            }
            Entry::Occupied(mut e) => {
                if let Some(old) = e.get_mut() {
                    if !old.path.as_os_str().eq_ignore_ascii_case(&path) {
                        *e.get_mut() = None;
                    } else {
                        old.installed |= installed;
                        if old.display.eq_ignore_ascii_case(stem) && label.is_some() {
                            display.clone_into(&mut old.display);
                        }
                    }
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn add_bundle(&mut self, path: PathBuf, installed: bool) {
        let Some(label) = path.file_stem().and_then(|s| s.to_str()) else {
            return;
        };
        if key(label).is_none() || label.trim() != label {
            return;
        }
        // Gate and launch use one stable basename even for aliases. Window
        // actions use the canonical process name, not this synthetic suffix.
        let process = crate::platform::macos::canonical_app_name(label);
        let Some(exe) = key(&format!("{process}.exe")) else {
            return;
        };
        self.alias(label, &exe);
        if !label.eq_ignore_ascii_case(&process) {
            self.alias(&process, &exe);
        }
        match self.images.entry(exe) {
            Entry::Vacant(e) => {
                let display = label.to_owned();
                e.insert(Some(App {
                    path,
                    display,
                    installed,
                }));
            }
            Entry::Occupied(mut e) => {
                if let Some(old) = e.get_mut() {
                    if old.path != path {
                        *e.get_mut() = None;
                    } else {
                        old.installed |= installed;
                    }
                }
            }
        }
    }

    pub fn count(&self) -> usize {
        self.images.values().flatten().count()
    }

    pub fn target(&self, exe: &str) -> Result<&App> {
        match self.images.get(exe) {
            Some(Some(app)) => Ok(app),
            #[cfg(target_os = "macos")]
            Some(None) if exe == "safari.exe" => Err(Error::new(
                "ambiguous: I found different copies of Safari. Quit or rename the extra copy and try again.",
            )),
            Some(None) => Err(ambiguous()),
            #[cfg(target_os = "macos")]
            None if exe == "safari.exe" => Err(Error::new(
                "unavailable: I couldn't find Apple's Safari. Check Safari in Applications and try again.",
            )),
            None => Err(Error::new(
                "No verified installation or running instance found for this application.",
            )),
        }
    }

    fn executable<'a>(&'a self, name: &'a str, window: bool) -> Result<&'a str> {
        let builtin = application(name).map(|(exe, _)| exe);
        // Speech recognition often hears "Compi" as one of these words.
        let misheard =
            window && matches!(name, "copy" | "compete") && self.images.contains_key("compi.exe");
        let expected = builtin.or(misheard.then_some("compi.exe"));
        if let Some(alias) = self.aliases.get(name) {
            let exe = alias.as_deref().ok_or_else(ambiguous)?;
            if expected.is_some_and(|other| other != exe) {
                return Err(ambiguous());
            }
            return Ok(exe);
        }
        if let Some(exe) = expected {
            return Ok(exe);
        }
        if let Some(joined) = join(name) {
            if let Some(alias) = self
                .joined
                .get(&joined)
                .or_else(|| sound(&joined).and_then(|stem| self.sounds.get(stem)))
            {
                return alias.as_deref().ok_or_else(ambiguous);
            }
        }
        Ok(name)
    }

    pub(super) fn resolve_target(&self, name: &str, window: bool) -> Result<String> {
        let key = query_key(name)?;
        let exe = self.executable(&key, window)?;
        self.target(exe)?;
        Ok(exe.to_owned())
    }

    pub fn resolve(&self, name: &str) -> Result<(String, String)> {
        let key = query_key(name)?;
        let exe = self.executable(&key, false)?;
        // Keep known names usable by the grammar even on a machine without
        // that browser. Only target() authorizes a discovered image at dispatch.
        #[cfg(not(target_os = "macos"))]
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
    fn speech_corrections_are_unique_and_scoped_to_app_names() {
        let mut index = Index::default();
        index.add("Compi.exe".into(), Some("Copy"), true);
        index.add("FieldNotes.exe".into(), None, true);
        assert_eq!(
            index.resolve_target("field notes", false).unwrap(),
            "fieldnotes.exe"
        );
        assert_eq!(index.resolve_target("Compy", false).unwrap(), "compi.exe");
        assert_eq!(index.resolve_target("copy", true).unwrap(), "compi.exe");
        assert_eq!(index.resolve_target("compete", true).unwrap(), "compi.exe");
        for name in [
            "copy",
            "compete",
            "copi",
            "comp",
            "campy",
            "compy.exe",
            "open compy",
            "compy -x",
        ] {
            assert!(index.resolve_target(name, false).is_err(), "{name}");
        }
        index.add("Compie.exe".into(), None, true);
        assert!(index.resolve_target("compy", true).is_err());
        assert_eq!(index.resolve_target("compi", true).unwrap(), "compi.exe");
        index.add("Copy.exe".into(), None, true);
        assert!(index.resolve_target("copy", true).is_err());
        assert_eq!(index.resolve_target("copy", false).unwrap(), "copy.exe");
    }

    #[test]
    fn spelling_variants_do_not_pick_the_first_installation() {
        let mut index = Index::default();
        index.add("One.exe".into(), Some("Field Notes"), true);
        index.add("Two.exe".into(), Some("Field-Notes"), true);
        assert!(index.resolve_target("fieldnotes", false).is_err());
        assert_eq!(
            index.resolve_target("field notes", false).unwrap(),
            "one.exe"
        );
        assert_eq!(
            index.resolve_target("field-notes", true).unwrap(),
            "two.exe"
        );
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
