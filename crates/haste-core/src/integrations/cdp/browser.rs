use crate::error::{Error, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[cfg(windows)]
pub(super) use crate::actions::launch::installed_browser;

fn client() -> Result<Client> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|e| Error::new(format!("CDP HTTP client: {e}")))
}

#[derive(Deserialize, Serialize)]
struct Target {
    #[serde(rename = "type", skip_serializing)]
    kind: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
}

pub(super) async fn tabs(port: u16) -> Result<String> {
    let mut targets: Vec<Target> = client()?
        .get(format!("http://127.0.0.1:{port}/json/list"))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| Error::new(format!("Cannot list CDP tabs on port {port}: {e}")))?
        .json()
        .await
        .map_err(|e| Error::new(format!("Invalid CDP target list: {e}")))?;
    targets.retain(|t| t.kind == "page");
    serde_json::to_string(&targets).map_err(|e| Error::new(e.to_string()))
}

pub(super) async fn endpoint(port: u16) -> Result<String> {
    #[derive(Deserialize)]
    struct Version {
        #[serde(rename = "webSocketDebuggerUrl")]
        url: String,
    }
    let client = client()?;
    let url = format!("http://127.0.0.1:{port}/json/version");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    let mut launched = false;
    let response = loop {
        match client
            .get(&url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
        {
            Ok(response) => break response,
            Err(e) if e.is_connect() && tokio::time::Instant::now() < deadline => {
                if !launched {
                    launch(port)?;
                    launched = true;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            Err(e) => {
                return Err(Error::new(format!(
                    "Cannot reach browser CDP on port {port}: {e}"
                )))
            }
        }
    };
    let version: Version = response
        .json()
        .await
        .map_err(|e| Error::new(format!("Invalid CDP version response: {e}")))?;
    if !version
        .url
        .starts_with(&format!("ws://127.0.0.1:{port}/devtools/browser/"))
    {
        return Err(Error::new(
            "CDP browser endpoint must be on the configured loopback port",
        ));
    }
    Ok(version.url)
}

#[cfg(not(windows))]
pub(super) fn installed_browser() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    let paths = [
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
    ];
    #[cfg(not(target_os = "macos"))]
    let paths = [
        "/usr/bin/brave-browser",
        "/usr/bin/brave-browser-stable",
        "/usr/bin/brave",
        "/usr/bin/google-chrome",
        "/usr/bin/microsoft-edge",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
    ];
    paths
        .into_iter()
        .map(std::path::PathBuf::from)
        .find(|p| p.is_file())
}

fn launch(port: u16) -> Result<()> {
    // Tests own their disposable process. Never fall back to the real profile.
    if cfg!(test) {
        return Err(Error::new("No test browser is listening"));
    }
    let bin = installed_browser()
        .ok_or_else(|| Error::new("Install Brave, Chrome or Edge to use CDP"))?;
    let profile = crate::storage::browser_profile_dir().join(port.to_string());
    std::fs::create_dir_all(&profile)
        .map_err(|e| Error::new(format!("Cannot create isolated browser profile: {e}")))?;
    #[cfg(windows)]
    return crate::actions::launch::spawn_isolated_browser(&bin, &profile, port);
    #[cfg(not(windows))]
    {
        // Without a native non-activating window launcher, stay headless.
        use std::process::{Command, Stdio};
        Command::new(&bin)
            .arg(format!("--remote-debugging-port={port}"))
            .arg(format!("--user-data-dir={}", profile.display()))
            .args([
                "--headless=new",
                "--no-first-run",
                "--no-default-browser-check",
                "about:blank",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::new(format!("Could not launch {}: {e}", bin.display())))?;
        Ok(())
    }
}
