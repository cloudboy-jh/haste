//! Background actions available to Haste's planner and direct commands.

use crate::actions::launch;
use crate::agent::model::ToolSpec;
use crate::error::{Error, Result};
use crate::integrations::cua::CuaClient;
use crate::storage::{DevArtifacts, Settings};
use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub trait LocalTool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    fn call(&self, arguments: Value) -> BoxFuture<'_, Result<String>>;
}

pub struct ToolRegistry {
    cua: Option<Arc<CuaClient>>,
    cua_specs: Arc<[ToolSpec]>,
    local: HashMap<String, Arc<dyn LocalTool>>,
    order: Vec<String>,
}

impl ToolRegistry {
    pub fn from_cua(cua: Arc<CuaClient>) -> Self {
        let cua_specs = cua.tool_specs();
        let order = cua_specs.iter().map(|s| s.name.clone()).collect();
        Self {
            cua: Some(cua),
            cua_specs: cua_specs.into(),
            local: HashMap::new(),
            order,
        }
    }

    pub fn empty() -> Self {
        Self {
            cua: None,
            cua_specs: Arc::default(),
            local: HashMap::new(),
            order: Vec::new(),
        }
    }

    pub fn for_task(&self, artifacts: Arc<Mutex<DevArtifacts>>) -> Arc<Self> {
        let mut task = Self {
            cua: self.cua.as_ref().map(|c| c.fork()),
            cua_specs: self.cua_specs.clone(),
            local: self.local.clone(),
            order: self.order.clone(),
        };
        if task.local.contains_key("cdp_navigate") {
            let session =
                crate::integrations::cdp::CdpHandle::new(Settings::load().cdp_port, artifacts);
            for tool in session.tools() {
                task.local.insert(tool.spec().name, tool);
            }
        }
        Arc::new(task)
    }

    pub fn add_local(&mut self, tool: Arc<dyn LocalTool>) {
        let name = tool.spec().name;
        self.order.push(name.clone());
        self.local.insert(name, tool);
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        let apps = ToolSpec {
            name: "list_apps".into(),
            description: "List permitted running apps by name and process ID (pid).".into(),
            parameters: json!({"type":"object","properties":{},"additionalProperties":false}),
        };
        let launch = ToolSpec {
            name: "launch_app".into(),
            description: "Find an installed app by name or executable basename and verify it is running in the background. No paths or arguments.".into(),
            parameters: json!({"type":"object","properties":{"name":{"type":"string"}},"required":["name"],"additionalProperties":false}),
        };
        let browser = ToolSpec {
            name: "browser_tabs".into(),
            description: "Manage tabs in an existing authorized browser without foregrounding it. Index is one-based. Supply count once; close with direction last targets the rightmost count tabs. localhost only looks up existing tabs. Check completed before proceeding.".into(),
            parameters: json!({"type":"object","properties":{
                "browser":{"enum":["brave","chrome"]},
                "op":{"enum":["create","list","close","switch","navigate","reload","back","forward","reopen","localhost"]},
                "count":{"type":"integer","minimum":1,"maximum":20},
                "index":{"type":"integer","minimum":1},"url":{"type":"string"},
                "monitor":{"enum":["left","right","other","this","primary"]},
                "direction":{"enum":["next","previous","last"]},"window_id":{"type":"integer"}
            },"required":["browser","op"],"additionalProperties":false}),
        };
        let native = ToolSpec {
            name: "native_action".into(),
            description: "Inspect or operate a background window by PID, window ID and exact accessible label. No system input.".into(),
            parameters: json!({"type":"object","properties":{
                "pid":{"type":"integer","minimum":1},"window_id":{"type":"integer","minimum":1},
                "op":{"enum":["inspect","invoke","select","toggle","set_value","minimize","move","shortcut"]},
                "monitor":{"type":"string","description":"Destination for move: this, other, left, right, primary or display N."},
                "label":{"type":"string"},"value":{"type":"string"},"keys":{"type":"string"}
            },"required":["pid","window_id","op"],"additionalProperties":false}),
        };
        self.order
            .iter()
            .filter(|name| *name != "cdp_inspect")
            .filter_map(|name| {
                if let Some(tool) = self.local.get(name) {
                    Some(tool.spec())
                } else {
                    self.cua_specs.iter().find(|s| &s.name == name).cloned()
                }
            })
            .chain([apps, launch, browser, native])
            .collect()
    }

    pub fn has(&self, name: &str) -> bool {
        matches!(
            name,
            "list_apps"
                | "launch_app"
                | "browser_tabs"
                | "native_action"
                | "clipboard_read"
                | "clipboard_write"
        ) || self.local.contains_key(name)
            || self.cua.as_ref().map(|c| c.has_tool(name)).unwrap_or(false)
    }

    pub async fn run(&self, name: &str, arguments: Value) -> Result<String> {
        match name {
            "list_apps" => {
                return tokio::task::spawn_blocking(list_apps)
                    .await
                    .map_err(|_| Error::new("unavailable: Could not read running apps."))?;
            }
            "browser_tabs" => return tabs(arguments).await,
            "native_action" => return self.native(&arguments).await,
            "clipboard_read" => return read_clipboard(),
            "clipboard_write" => {
                let text = arguments["text"]
                    .as_str()
                    .ok_or_else(|| Error::new("Missing clipboard text."))?;
                crate::clipboard::copy_text(text)?;
                if read_clipboard()? != text {
                    return Err(Error::new(
                        "unverified: the clipboard changed during the write.",
                    ));
                }
                return Ok("Copied.".into());
            }
            _ => {}
        }
        if name == "launch_app" {
            if arguments.get("project").is_some() {
                return Err(Error::new(
                    "Blocked: opening a project in VS Code can take focus.",
                ));
            }
            let exe = arguments["name"]
                .as_str()
                .ok_or_else(|| Error::new("Missing app name."))?;
            return launch::open(exe).await;
        }
        if let Some(tool) = self.local.get(name) {
            return tool.call(arguments).await;
        }
        if let Some(cua) = &self.cua {
            if cua.has_tool(name) {
                return cua.call(name, arguments).await;
            }
        }
        Err(Error::new(format!("unknown tool `{name}`")))
    }

    async fn native(&self, args: &Value) -> Result<String> {
        let start = std::time::Instant::now();
        let result = crate::platform::native::execute(args).await;
        let Err(error) = &result else { return result };
        if !error.message.starts_with("unavailable:")
            || !matches!(args["op"].as_str(), Some("inspect" | "invoke"))
        {
            return result;
        }
        crate::control::attempt(
            "uia",
            1,
            0,
            start.elapsed().as_millis() as u64,
            "unavailable",
        );
        let start = std::time::Instant::now();
        let result = match &self.cua {
            Some(driver) => driver.native_fallback(args).await,
            None => Err(Error::new(
                "unavailable: no background driver is connected.",
            )),
        };
        let code = result
            .as_ref()
            .err()
            .map_or("ok", |e| crate::control::code(&e.message));
        crate::control::attempt(
            "cua",
            1,
            result.is_ok() as u32,
            start.elapsed().as_millis() as u64,
            code,
        );
        result.map_err(|e| {
            Error::new(format!(
                "{}: UI Automation: {}; driver: {}",
                code, error.message, e.message
            ))
        })
    }

    /// Release anything the driver was holding. Best effort, idempotent.
    pub async fn cleanup(&self) {
        if let Some(cua) = &self.cua {
            cua.cleanup().await;
        }
    }

    pub fn cua(&self) -> Option<&Arc<CuaClient>> {
        self.cua.as_ref()
    }
}

// Discovery needs one identity per process, unlike the spoken, name-only report.
#[cfg(target_os = "macos")]
fn list_apps() -> Result<String> {
    let apps = crate::daemon::inventory::permitted_apps()
        .map_err(|reason| Error::new(format!("unavailable: {reason}")))?;
    Ok(app_listing(apps))
}

#[cfg(windows)]
fn list_apps() -> Result<String> {
    // The Win32 snapshot already omits protected and excluded processes.
    let mut windows = crate::platform::workspace::windows();
    windows.sort_unstable_by_key(|window| window.pid);
    windows.dedup_by_key(|window| window.pid);
    Ok(app_listing(
        windows
            .into_iter()
            .map(|window| (window.pid, window.process_name)),
    ))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn list_apps() -> Result<String> {
    Err(Error::new(
        "unsupported: App discovery requires macOS or Windows.",
    ))
}

#[cfg(any(windows, target_os = "macos", test))]
fn app_listing(apps: impl Iterator<Item = (u32, String)>) -> String {
    let mut listing = json!({});
    listing["apps"] = apps
        .map(|(pid, name)| {
            let mut row = json!({"pid":pid});
            row["name"] = name.into();
            row
        })
        .collect();
    listing.to_string()
}

fn read_clipboard() -> Result<String> {
    arboard::Clipboard::new()
        .and_then(|mut cb| cb.get_text())
        .map_err(|_| Error::new("No readable text on the clipboard."))
}

async fn tabs(mut args: Value) -> Result<String> {
    let pinned = args.as_object_mut().and_then(|a| a.remove("_via"));
    let browser = args["browser"]
        .as_str()
        .ok_or_else(|| Error::new("Choose a browser."))?;
    #[cfg(all(target_os = "macos", not(test)))]
    {
        if pinned.is_none() {
            if let Some(result) = crate::integrations::browser::native_action(&args).await {
                return result;
            }
        }
        // Existing-profile CDP pairing is Windows-only. Don't suggest a
        // second connection when an operation needs the optional extension.
        if pinned.as_ref().is_none_or(|via| via == "extension") {
            return crate::integrations::extension::execute(&args).await;
        }
    }
    let extension_first = !cfg!(test)
        && crate::storage::events::preferred(browser, "browser_tabs").as_deref()
            == Some("extension");
    let mut prior = None;
    for extension in [extension_first, !extension_first] {
        if pinned
            .as_ref()
            .is_some_and(|via| via != if extension { "extension" } else { "cdp" })
        {
            continue;
        }
        let result = if extension {
            if cfg!(test) {
                break;
            }
            crate::integrations::extension::execute(&args).await
        } else {
            crate::integrations::browser::execute(&args).await
        };
        match result {
            Ok(text) => {
                let receipt: Value = serde_json::from_str(&text)
                    .map_err(|_| Error::new("uncertain: unreadable browser receipt."))?;
                let count = args["count"].as_u64().unwrap_or(1);
                if receipt["completed"].as_u64() != Some(count)
                    || receipt["requested"].as_u64() != Some(count)
                {
                    return Err(Error::new(format!(
                        "partial: verified {} of {count}. Do not replay.",
                        receipt["completed"]
                    )));
                }
                return Ok(text);
            }
            Err(e) if e.message.starts_with("unavailable:") => {
                let via = if extension { "Extension" } else { "CDP" };
                let reason = format!(
                    "{via}: {}",
                    e.message.trim_start_matches("unavailable:").trim()
                );
                prior = Some(match prior {
                    None => reason,
                    Some(first) => format!("{first} {reason}"),
                });
            }
            Err(e) if !e.message.starts_with("blocked:") => {
                return Err(Error::new(format!("uncertain: {}", e.message)))
            }
            Err(e) => return Err(e),
        }
    }
    Err(Error::new(format!(
        "unavailable: {}",
        prior.unwrap_or_default()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_apps_without_a_driver_keeps_distinct_processes_for_the_same_app() {
        let registry = ToolRegistry::empty();
        assert!(registry.has("list_apps"));
        assert!(registry.specs().iter().any(|spec| spec.name == "list_apps"));

        let text = app_listing([(17, "Editor".into()), (23, "Editor".into())].into_iter());
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"apps":[{"pid":17,"name":"Editor"},{"pid":23,"name":"Editor"}]})
        );
    }
}
