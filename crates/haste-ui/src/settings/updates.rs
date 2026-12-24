//! Each network action and the final replacement require separate Settings clicks.
mod install;
mod release;

use super::*;
use release::{Package, Release};
use rune::AppHandle;
use std::env;

const VERSION: &str = env!("CARGO_PKG_VERSION");

// Launch Services can start the new process while the old one is still
// unwinding Rune. Let the old process release the global shortcuts first.
#[cfg(target_os = "macos")]
pub(crate) fn wait_for_previous_app() {
    let Some(pid) = env::var("HASTE_UPDATE_PARENT")
        .ok()
        .and_then(|value| value.parse::<libc::pid_t>().ok())
        .filter(|&pid| pid > 1)
    else {
        return;
    };
    for _ in 0..200 {
        // SAFETY: signal 0 only checks process existence; it sends no signal.
        if unsafe { libc::kill(pid, 0) } != 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

pub(super) enum State {
    Disabled(&'static str),
    Idle,
    Checking,
    Current,
    Available(Release),
    Downloading(u8),
    Verified(Package),
    Installing,
    Failed(String),
}

impl State {
    pub(super) fn initial() -> Self {
        if cfg!(debug_assertions)
            || [
                "HASTE_PREVIEW",
                "HASTE_DEV_RUNNER",
                "HASTE_INSTANCE",
                "HASTE_DATA_DIR",
            ]
            .iter()
            .any(|key| env::var_os(key).is_some())
        {
            return Self::Disabled("Updates are available in the installed release, not in development or preview builds.");
        }
        if let Err(message) = install::target() {
            return Self::Disabled(message);
        }
        #[cfg(windows)]
        if env::var_os("HASTE_UPDATE_ROLLBACK").is_some() {
            return Self::Failed("Windows could not replace or reopen Haste. Close other Haste processes, check folder permissions and retry.".into());
        }
        Self::Idle
    }
}

// Keep the pinned release and file handle opaque outside this module. Moving
// them out of the displayed state also prevents repeated or stale clicks.
pub struct UpdateAction(Job);

enum Job {
    Check,
    Download(Release),
    Install(Package),
}

impl UpdateAction {
    pub(crate) fn run(self, app: AppHandle<SettingsState>) {
        tokio::spawn(async move {
            let result = match self.0 {
                Job::Check => release::check().await.map(|release| match release {
                    Some(release) => State::Available(release),
                    None => State::Current,
                }),
                Job::Download(release) => release
                    .download(|progress| {
                        app.update(move |s, _| s.update = State::Downloading(progress));
                    })
                    .await
                    .map(State::Verified),
                Job::Install(package) => {
                    match tokio::task::spawn_blocking(move || install::replace(package)).await {
                        Ok(Ok(())) => return app.quit(),
                        Ok(Err(message)) => Err(message),
                        Err(_) => Err(
                            "Installation interrupted. Reopen Haste and check for updates.".into(),
                        ),
                    }
                }
            };
            app.update(move |s, _| s.update = result.unwrap_or_else(State::Failed));
        });
    }
}

fn check(s: &mut SettingsState) {
    if !s.preview && matches!(s.update, State::Idle | State::Current | State::Failed(_)) {
        s.update = State::Checking;
        s.emit(UiAction::Update(UpdateAction(Job::Check)));
    }
}

fn download(s: &mut SettingsState) {
    if s.preview || !matches!(s.update, State::Available(_)) {
        return;
    }
    if let State::Available(release) = std::mem::replace(&mut s.update, State::Downloading(0)) {
        s.emit(UiAction::Update(UpdateAction(Job::Download(release))));
    }
}

fn install(s: &mut SettingsState) {
    if s.preview || !matches!(s.update, State::Verified(_)) {
        return;
    }
    if let State::Verified(package) = std::mem::replace(&mut s.update, State::Installing) {
        s.emit(UiAction::Update(UpdateAction(Job::Install(package))));
    }
}

pub(super) fn section(s: &SettingsState, p: Paint) -> El {
    let detail;
    let (message, action) = match &s.update {
        State::Disabled(reason) => (*reason, el()),
        State::Idle => (
            "Stable releases from GitHub. Updates are manual.",
            p.button("Check for updates", check),
        ),
        State::Checking => ("Checking GitHub for a stable release…", el()),
        State::Current => ("You’re up to date.", p.button("Check again", check)),
        State::Available(release) => {
            detail = format!(
                "{} available ({:.1} MB).",
                release.tag,
                release.size() as f64 / 1e6
            );
            (&*detail, p.button("Download & verify", download))
        }
        State::Downloading(percent) => {
            detail = format!("Downloading and checking SHA-256… {percent}%");
            (&*detail, el())
        }
        State::Verified(package) => {
            detail = format!("{} verified. Restarting stops active tasks.", package.tag);
            let buttons = row()
                .gap(8.0)
                .child(p.button("Discard", |s| {
                    if matches!(s.update, State::Verified(_)) {
                        s.update = State::Idle;
                    }
                }))
                .child(p.button("Install & restart", install));
            (&*detail, buttons)
        }
        State::Installing => ("Checking the application and restarting Haste…", el()),
        State::Failed(error) => (error.as_str(), p.button("Check again", check)),
    };
    p.section(
        "Updates",
        p.surface("updates").child(
            p.item(
                &icons::CUBE,
                app_label!("", " v", env!("CARGO_PKG_VERSION")),
                message,
                action,
            )
            .role("status"),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn preview_and_repeated_clicks_cannot_install_or_skip_verification() {
        let (tx, rx) = mpsc::channel();
        let mut s = SettingsState::new(
            Settings::default(),
            Vec::new(),
            UiActions {
                dispatch: Arc::new(move |action| tx.send(action).unwrap()),
            },
        );
        s.update = State::Idle;
        s.preview = true;
        check(&mut s);
        assert!(rx.try_recv().is_err());
        s.preview = false;
        check(&mut s);
        check(&mut s);
        download(&mut s);
        install(&mut s);
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Update(UpdateAction(Job::Check)))
        ));
        assert!(rx.try_recv().is_err());

        s.update = State::Verified(Package {
            tag: "v1.0.0".into(),
            file: tempfile::tempfile().unwrap(),
            expected: [0; 32],
        });
        check(&mut s);
        download(&mut s);
        assert!(rx.try_recv().is_err());
        install(&mut s);
        install(&mut s);
        assert!(matches!(
            rx.try_recv(),
            Ok(UiAction::Update(UpdateAction(Job::Install(_))))
        ));
        assert!(rx.try_recv().is_err());
    }
}
