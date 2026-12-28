use super::*;
use crate::{daemon::inventory, machines::ssh::Host};

pub(super) type Result<T, E = RunOutcome> = std::result::Result<T, E>;

pub(super) fn blocked(note: &str) -> RunOutcome {
    RunOutcome::Stuck { note: note.into() }
}

pub(super) struct App {
    pub name: &'static str,
    aliases: &'static [&'static str],
    publisher: &'static str,
    pub cask: &'static str,
    pub bundle: &'static str,
    // Blender's Windows MSI is machine-only. Use the Foundation's signed
    // portable release rather than asking for elevation or repacking the MSI.
    pub winget: Option<&'static str>,
    pub flatpak: &'static str,
}

const CATALOG: &[App] = &[
    App {
        name: "Blender",
        aliases: &[],
        publisher: "Blender Foundation",
        cask: "blender",
        bundle: "org.blenderfoundation.blender",
        winget: None,
        flatpak: "org.blender.Blender",
    },
    App {
        name: "Firefox",
        aliases: &["mozilla firefox"],
        publisher: "Mozilla",
        cask: "firefox",
        bundle: "org.mozilla.firefox",
        winget: Some("Mozilla.Firefox"),
        flatpak: "org.mozilla.firefox",
    },
    App {
        name: "Visual Studio Code",
        aliases: &["vs code", "vscode"],
        publisher: "Microsoft",
        cask: "visual-studio-code",
        bundle: "com.microsoft.VSCode",
        winget: Some("Microsoft.VisualStudioCode"),
        flatpak: "com.visualstudio.code",
    },
];

pub(super) struct Request {
    pub app: &'static App,
    pub host: Option<Host>,
    pub install: bool,
}

const USAGE: &str = "Choose Blender, Firefox or Visual Studio Code. Try “Install Blender on BruisedPear” or “Download Firefox”. Pick a folder during review, not in the request.";
const CHANGED: &str = "The machine or privacy settings changed. Review them before trying again.";

pub(super) fn request(text: &str, settings: &Settings) -> Result<Request> {
    if text.len() > 512 || text.chars().any(char::is_control) {
        return Err(blocked(USAGE));
    }
    let lower = text.to_ascii_lowercase();
    let text = imperative(&lower);
    let (install, slot) = if let Some(slot) = text.strip_prefix("install ") {
        (true, slot)
    } else if let Some(slot) = text.strip_prefix("download ") {
        (false, slot)
    } else {
        return Err(blocked(USAGE));
    };
    let (name, machine) = slot
        .split_once(" on ")
        .map_or((slot, None), |(a, m)| (a, Some(m)));
    let app = CATALOG
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(name) || a.aliases.contains(&name))
        .ok_or_else(|| blocked(USAGE))?;
    let host = match machine {
        None | Some("my mac" | "this mac" | "mac") => None,
        Some(machine) => {
            let key = machine.replace(' ', "");
            let mut hosts = settings
                .machine_hosts
                .iter()
                .filter(|(name, _)| name.eq_ignore_ascii_case(&key));
            let missing = || {
                blocked("Name one configured SSH alias from Machines. I won't guess a machine or install locally instead.")
            };
            let (alias, &windows) = hosts.next().ok_or_else(missing)?;
            if hosts.next().is_some() || alias.len() > 64 {
                return Err(missing());
            }
            Some(Host::new(alias, windows).map_err(|_| missing())?)
        }
    };
    let req = Request { app, host, install };
    req.permitted(&settings.excluded_apps)?;
    Ok(req)
}

#[derive(Default)]
pub(super) struct Folder(pub Vec<String>);

impl Folder {
    fn safe(name: &str) -> bool {
        // Every component is a button selection. Avoid paths, control labels,
        // invisible characters, shell syntax and Windows stream names.
        !name.is_empty()
            && name.len() <= 48
            && name.trim() == name
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b" -_".contains(&c))
    }

    fn open(&mut self, name: &str) -> Result<()> {
        if !Self::safe(name) || self.0.len() >= 6 {
            return Err(blocked("That folder isn't available for this operation."));
        }
        self.0.push(name.into());
        Ok(())
    }

    fn children(&self, names: Vec<String>) -> Vec<String> {
        if self.0.len() >= 6 {
            return Vec::new();
        }
        let mut names = names;
        names.retain(|name| Self::safe(name));
        names.sort_unstable();
        names.dedup();
        names.truncate(100);
        names
    }
}

impl Request {
    fn permitted(&self, excluded: &[String]) -> Result<()> {
        let app = self.app;
        let names = [
            app.name,
            app.bundle,
            app.cask,
            app.flatpak,
            app.winget.unwrap_or(app.name),
        ];
        let tools: &[&str] = match &self.host {
            None => &["Homebrew", "brew"],
            Some(host) if !host.windows => &["SSH", "python3", "Flatpak", "Flathub"],
            Some(_) if app.winget.is_some() => &["SSH", "PowerShell", "winget"],
            Some(_) => &["SSH", "PowerShell"],
        };
        if names
            .iter()
            .chain(app.aliases)
            .chain(tools)
            .any(|n| !inventory::allowed_name(n, excluded))
        {
            return Err(blocked(
                "The app or its installer is excluded. Nothing was installed.",
            ));
        }
        Ok(())
    }

    fn current(&self, settings: &Settings) -> Result<()> {
        let live = inventory::settings().map_err(|_| blocked(CHANGED))?;
        self.validate_policy(settings, &live)
    }

    fn validate_policy(&self, settings: &Settings, live: &Settings) -> Result<()> {
        if live.excluded_apps != settings.excluded_apps
            || live.machine_hosts != settings.machine_hosts
        {
            return Err(blocked(CHANGED));
        }
        if let Some(host) = &self.host {
            if live.machine_hosts.get(&host.alias) != Some(&host.windows) {
                return Err(blocked(CHANGED));
            }
        }
        Ok(())
    }

    fn machine(&self) -> String {
        match &self.host {
            None => "This Mac (macOS)".into(),
            Some(h) => format!(
                "{} ({})",
                h.alias,
                if h.windows { "Windows" } else { "Linux" }
            ),
        }
    }

    fn source(&self) -> String {
        match &self.host {
            None => format!("Homebrew · homebrew/cask/{}", self.app.cask),
            Some(h) if !h.windows => format!(
                "Flathub · {} (stable; packaging may be community maintained)",
                self.app.flatpak
            ),
            Some(_) => match self.app.winget {
                Some(id) => format!("WinGet · {id} · accept package and source terms"),
                None => "download.blender.org · 4.5 LTS x64 ZIP · SHA-256 and signature".into(),
            },
        }
    }

    fn confirmation(&self, folder: &Folder) -> String {
        let mut destination = folder.0.join(" / ");
        if destination.is_empty() {
            destination = "User Flatpak store (fixed location)".into();
        } else if !self.install && self.host.is_some() && self.app.winget.is_some() {
            destination.push_str(&format!(" / {} installer.exe", self.app.name));
        } else if self.install {
            destination.push_str(" / ");
            destination.push_str(self.app.name);
            if self.host.is_none() {
                destination.push_str(".app");
            }
        }
        let permission = match &self.host {
            Some(_) => "One-time write on this read-only SSH connection. No elevation. Disconnecting may not stop an installer already running.",
            None => "Allow Homebrew to write its cache and Caskroom and the selected user folder. No elevation.",
        };
        format!(
            "{} {} on {}?\nDeveloper: {}\nSource: {}\nDestination: {}\n{}",
            self.verb(),
            self.app.name,
            self.machine(),
            self.app.publisher,
            self.source(),
            destination,
            permission
        )
    }

    fn verb(&self) -> &'static str {
        if self.install {
            "Install"
        } else {
            "Download"
        }
    }

    async fn folder(&self, run: &mut AgentRun, backend: &backend::Backend) -> Result<Folder> {
        if self.host.as_ref().is_some_and(|h| !h.windows) {
            // Flatpak owns its per-user repository. Do not redirect it by
            // copying repositories, keys or system installation settings.
            return Ok(Folder::default());
        }
        let primary = if self.host.is_some() {
            "Programs"
        } else {
            "Applications"
        };
        let roots = if self.install {
            [primary, "Downloads", "Documents", "Desktop"]
        } else {
            ["Downloads", "Documents", "Desktop", primary]
        };
        let mut path = Folder::default();
        loop {
            if path.0.is_empty() {
                let prompt = format!(
                    "{} {} on {}. Choose a folder in your user account.",
                    self.verb(),
                    self.app.name,
                    self.machine()
                );
                let mut options = roots.map(String::from).to_vec();
                options.extend(["Browse subfolders on Mac".into(), "Cancel".into()]);
                match run.choose(prompt, options, true).await {
                    Some(index @ 0..=3) => {
                        path.open(roots[index])?;
                        return Ok(path);
                    }
                    Some(4) => {
                        let mut options = roots.map(String::from).to_vec();
                        options.push("Cancel".into());
                        let index = run
                            .choose(
                                format!("Browse folders on {}", self.machine()),
                                options,
                                false,
                            )
                            .await
                            .ok_or(RunOutcome::Cancelled)?;
                        path.open(roots.get(index).ok_or(RunOutcome::Cancelled)?)?;
                    }
                    _ => return Err(RunOutcome::Cancelled),
                }
            }
            self.current(&run.settings)?;
            let children = path.children(backend.list(self, &path).await?);
            self.current(&run.settings)?;
            let mut page = 0;
            loop {
                let mut options = vec!["Use this folder".into(), "Back".into(), "Cancel".into()];
                options.extend(
                    children
                        .iter()
                        .skip(page)
                        .take(4)
                        .map(|n| format!("Open {n}")),
                );
                if children.len() > 4 {
                    options.push(if page + 4 < children.len() {
                        "More folders".into()
                    } else {
                        "First page".into()
                    });
                }
                let prompt = format!("{} · {}", self.machine(), path.0.join(" / "));
                match run.choose(prompt, options, false).await {
                    Some(0) => return Ok(path),
                    Some(1) => {
                        path.0.pop();
                        break;
                    }
                    Some(index) if index >= 3 => {
                        if let Some(child) = children.get(page + index - 3).filter(|_| index < 7) {
                            path.open(child)?;
                            break;
                        }
                        page = if page + 4 < children.len() {
                            page + 4
                        } else {
                            0
                        };
                    }
                    _ => return Err(RunOutcome::Cancelled),
                }
            }
        }
    }

    fn share_write(&self, folder: &Folder) -> bool {
        self.host.is_none() && folder.0.len() == 1
    }

    pub async fn execute(&self, run: &mut AgentRun) -> Result<String> {
        self.current(&run.settings)?;
        if self.host.is_some() {
            let prompt = format!("Check {} over SSH for {}? Read its OS, account identity and software tools. Writing still requires separate approval on the Mac.", self.machine(), self.app.name);
            let choice = run
                .choose(prompt, vec!["Cancel".into(), "Check machine".into()], true)
                .await;
            require_consent(choice)?;
            self.current(&run.settings)?;
        }
        run.progress("Checking the machine and trusted software source…");
        let backend = backend::Backend::probe(self).await?;
        self.current(&run.settings)?;
        let folder = self.folder(run, &backend).await?;
        self.current(&run.settings)?;
        let choice = run
            .choose(
                self.confirmation(&folder),
                vec!["Cancel".into(), format!("{} once", self.verb())],
                self.share_write(&folder),
            )
            .await;
        require_consent(choice)?;
        run.wait_running().await;
        if run.cancel.is_cancelled() {
            return Err(RunOutcome::Cancelled);
        }
        self.current(&run.settings)?;
        run.progress(if self.install {
            "Installing and checking the installed version…"
        } else {
            "Downloading and verifying the package…"
        });
        run.started();
        let apply = backend.apply(self, &folder);
        tokio::pin!(apply);
        let version = loop {
            tokio::select! {
                result = &mut apply => break result?,
                _ = tokio::time::sleep(Duration::from_secs(1)) => self.current(&run.settings)?,
            }
        };
        self.current(&run.settings)?;
        if !valid_version(&version) {
            return Err(blocked("The software version could not be verified. Check the destination before retrying."));
        }
        Ok(format!(
            "{} {} {} and verified on {}.",
            if self.install {
                "Installed"
            } else {
                "Downloaded"
            },
            self.app.name,
            version,
            self.machine()
        ))
    }
}

fn require_consent(choice: Option<usize>) -> Result<()> {
    if choice == Some(1) {
        Ok(())
    } else {
        Err(RunOutcome::Cancelled)
    }
}

fn valid_version(version: &str) -> bool {
    version.len() <= 32
        && version.contains('.')
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        let mut settings = Settings::default();
        settings.machine_hosts.insert("BruisedPear".into(), true);
        settings.machine_hosts.insert("Studio".into(), false);
        settings
    }

    #[test]
    fn voice_aliases_bind_only_to_configured_hosts_and_review_the_actual_source() {
        let s = settings();
        let r = request("Please install Blender on bruised pear.", &s).unwrap();
        let folder = Folder(vec!["Programs".into()]);
        let review = r.confirmation(&folder);
        assert!(review.contains("BruisedPear (Windows)"));
        assert!(review.contains("Blender Foundation"));
        assert!(review.contains("download.blender.org"));
        assert!(review.contains("Programs / Blender"));
        assert!(!r.share_write(&folder));

        let linux = request("Install VS Code on Studio", &s).unwrap();
        assert!(linux.source().contains("com.visualstudio.code"));
        assert!(!linux.share_write(&Folder::default()));
        let local = request("Download Firefox", &s).unwrap();
        assert!(local.source().contains("homebrew/cask/firefox"));
        assert!(local.share_write(&Folder(vec!["Downloads".into()])));
        assert!(!local.share_write(&Folder(vec!["Downloads".into(), "Private".into()])));
    }

    #[test]
    fn no_fallback_to_local_or_unreviewed_code() {
        let mut s = settings();
        for text in [
            "Install Blender on WrongHost",
            "Install Blender on --proxycommand",
            "Install Blender on BruisedPear; whoami",
            "Install Blender on BruisedPear\nInstall Firefox",
            "Install Blender into /tmp",
            "Install https://example.org/download.sh",
            "Install Blender and open it",
            "Download Blender on Studio/../../Desktop",
        ] {
            assert!(request(text, &s).is_err(), "{text}");
        }
        s.machine_hosts.insert("BRUISEDPEAR".into(), false);
        assert!(request("Install Blender on BruisedPear", &s).is_err());
    }

    #[test]
    fn revocation_or_change_invalidates_earlier_review() {
        let before = settings();
        let r = request("Install Blender on BruisedPear", &before).unwrap();
        let mut now = before.clone();
        now.machine_hosts.remove("BruisedPear");
        assert!(r.validate_policy(&before, &now).is_err());
        now.machine_hosts.insert("BruisedPear".into(), false);
        assert!(r.validate_policy(&before, &now).is_err());
        let mut now = before.clone();
        now.excluded_apps.push("Blender.exe".into());
        assert!(r.validate_policy(&before, &now).is_err());
        assert!(request("Install Blender on BruisedPear", &now).is_err());
        now.excluded_apps.push("org.mozilla.firefox".into());
        assert!(request("Install Firefox", &now).is_err());
    }

    #[test]
    fn only_positive_confirmation_allows_a_write() {
        for answer in [None, Some(0), Some(2)] {
            assert!(matches!(
                require_consent(answer),
                Err(RunOutcome::Cancelled)
            ));
        }
        assert!(require_consent(Some(1)).is_ok());
    }

    #[test]
    fn do_not_expose_untrusted_output_as_paths_or_versions() {
        let mut folder = Folder::default();
        let names = [
            "../outside",
            "a\nb",
            "a:b",
            "a\\b",
            "bad'",
            " Safe",
            ".ssh",
            "\u{202e}folder",
            "Projects",
            "My Folder",
            "Projects",
        ];
        assert_eq!(
            folder.children(names.map(String::from).to_vec()),
            ["My Folder", "Projects"]
        );
        for _ in 0..6 {
            folder.open("Projects").unwrap();
        }
        assert!(folder.open("too deep").is_err());
        assert!(valid_version("4.5.3.0"));
        for value in ["", "Done", "12", "2.3.", "1.2\nsecret", "/Users/owner"] {
            assert!(!valid_version(value));
        }
    }
}
