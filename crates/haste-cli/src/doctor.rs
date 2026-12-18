//! `haste doctor`: checks standalone voice (microphones + Parakeet model),
//! Cua Driver MCP, Compi daemon IPC, hotkey availability, and OS keychain auth.

use haste_core::agent::cua::{driver_version, resolve_driver, CuaClient};
use haste_core::auth::chatgpt::ChatGptSession;
use haste_core::auth::keychain;
use haste_core::compi::CompiClient;
use haste_core::error::{Error, Result};
use haste_core::hotkey::{parse_chord, Hotkeys};
use haste_core::storage::Settings;
use haste_core::voice::{
    list_microphones, model_status, selected_microphone, ENGINE_NAME, ENGINE_VERSION,
};
use serde_json::{json, Value};

struct Check {
    label: &'static str,
    ok: bool,
    line: String,
    value: Value,
}

pub async fn run(json_output: bool) -> Result<()> {
    let settings = Settings::load();
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut checks = vec![
        check_voice(&settings),
        check_cua().await,
        check_compi().await,
        check_hotkeys(&settings),
        check_auth(),
    ];
    #[cfg(target_os = "macos")]
    checks.insert(0, check_permissions());

    let ok = checks.iter().all(|c| c.ok);
    if json_output {
        let mut report = serde_json::Map::new();
        for check in &checks {
            report.insert(check.label.to_string(), check.value.clone());
        }
        report.insert("ok".to_string(), json!(ok));
        let text = serde_json::to_string_pretty(&Value::Object(report))
            .map_err(|e| Error::new(format!("could not encode report: {e}")))?;
        println!("{text}");
    } else {
        for check in &checks {
            if check.ok {
                println!("{:9} ok — {}", format!("{}:", check.label), check.line);
            } else {
                println!("{:9} NO — {}", format!("{}:", check.label), check.line);
            }
        }
    }

    if ok {
        Ok(())
    } else {
        Err(Error::with_fix(
            "doctor found items needing attention",
            "fix the items marked NO, then re-run `haste doctor`",
        ))
    }
}

#[cfg(target_os = "macos")]
fn check_permissions() -> Check {
    let rows = haste_core::macos::permissions();
    let ok = haste_core::macos::accessibility_trusted();
    let line = rows
        .iter()
        .map(|(name, granted, setting)| {
            format!("{name}: {} ({setting})", if *granted { "ok" } else { "missing" })
        })
        .collect::<Vec<_>>()
        .join(" · ");
    Check {
        label: "permissions",
        ok,
        line,
        value: json!({
            "accessibility": haste_core::macos::accessibility_trusted(),
            "input_monitoring": haste_core::macos::input_monitoring_trusted(),
            "screen_recording": haste_core::macos::screen_recording_trusted(),
        }),
    }
}

fn check_voice(settings: &Settings) -> Check {
    let mics = list_microphones();
    let st = model_status();
    let mic = selected_microphone(settings.microphone.as_deref(), settings.avoid_bluetooth);
    let ok = mic.is_ok() && st.installed;
    let input = match &mic {
        Ok(name) => name.clone(),
        Err(e) => format!(
            "{} · {}",
            e.message,
            e.fix.as_deref().unwrap_or("check the input in Dictation")
        ),
    };
    let line = format!(
        "{ENGINE_NAME} {ENGINE_VERSION} · {} mic(s) · {input} · {} · {}",
        mics.len(),
        st.name,
        if st.installed {
            format!(
                "{} ({} MiB)",
                st.source,
                st.size_bytes.unwrap_or(0) / (1024 * 1024)
            )
        } else {
            format!(
                "{} (use `haste model locate <path>` or `haste model download`)",
                st.source
            )
        }
    );
    Check {
        label: "voice",
        ok,
        line,
        value: json!({
            "engine": ENGINE_NAME,
            "engine_version": ENGINE_VERSION,
            "selected_input_available": mic.is_ok(),
            "input": input,
            "avoid_bluetooth": settings.avoid_bluetooth,
            "microphones": mics,
            "model": st,
        }),
    }
}

async fn check_cua() -> Check {
    let mut check = Check {
        label: "cua",
        ok: false,
        line: String::new(),
        value: Value::Null,
    };
    let program = match resolve_driver() {
        Ok(program) => program,
        Err(e) => {
            check.line = e.message.clone();
            check.value = json!({"error": e.message});
            return check;
        }
    };
    let program_text = program.display().to_string();
    let version = driver_version(&program).await.ok();
    match CuaClient::connect().await {
        Ok(client) => {
            let tools = client.tools().len();
            check.ok = tools > 0;
            check.line = format!(
                "{program_text} ({}), {tools} curated background tools live over mcp",
                version.as_deref().unwrap_or("version unknown")
            );
            check.value = json!({
                "program": program_text,
                "version": version,
                "tools": tools,
            });
        }
        Err(e) => {
            check.line = format!("{program_text}: {}", e.message);
            check.value = json!({
                "program": program_text,
                "version": version,
                "error": e.message,
            });
        }
    }
    check
}

async fn check_compi() -> Check {
    match CompiClient::connect().await {
        Ok(mut client) => {
            let endpoint = client.endpoint().to_string();
            let threads = client.list_threads().await.map(|t| t.len()).unwrap_or(0);
            Check {
                label: "compi",
                ok: true,
                line: format!("connected ({endpoint}), {threads} thread(s)"),
                value: json!({
                    "connected": true,
                    "endpoint": endpoint,
                    "threads": threads,
                }),
            }
        }
        Err(e) => Check {
            label: "compi",
            // Compi is optional (running target surface), report clearly without failing hard.
            ok: true,
            line: format!(
                "not running ({}) — optional until you send to Compi",
                e.message
            ),
            value: json!({ "connected": false, "note": e.message }),
        },
    }
}

fn check_hotkeys(settings: &Settings) -> Check {
    let mut check = Check {
        label: "hotkeys",
        ok: false,
        line: String::new(),
        value: Value::Null,
    };
    let (talk, kill) = match (
        parse_chord(&settings.talk_hotkey),
        parse_chord(&settings.kill_hotkey),
    ) {
        (Ok(talk), Ok(kill)) => (talk, kill),
        _ => {
            check.line = "could not parse configured chords".to_string();
            check.value = json!({"error": check.line});
            return check;
        }
    };
    match Hotkeys::spawn(&talk, &kill) {
        Ok((hotkeys, _rx)) => {
            drop(hotkeys);
            check.ok = true;
            check.line = format!("{} and {} are free", talk.label(), kill.label());
            check.value = json!({"talk": talk.label(), "kill": kill.label(), "available": true});
        }
        Err(e) => {
            check.line = e.message.clone();
            check.value = json!({"talk": talk.label(), "kill": kill.label(), "error": e.message});
        }
    }
    check
}

fn check_auth() -> Check {
    let cg = ChatGptSession::load().ok().flatten();
    let cg_ok = cg.as_ref().is_some_and(|s| s.is_signed_in());
    let or_ok = keychain::load_openrouter_key().ok().flatten().is_some();
    let ok = cg_ok || or_ok;
    let line = if cg_ok {
        format!(
            "Using ChatGPT plan ({})",
            cg.as_ref()
                .and_then(|s| s.email.as_deref())
                .unwrap_or("signed in")
        )
    } else if or_ok {
        "OpenRouter key configured in OS keychain / env".to_string()
    } else {
        "not signed in — run `haste auth chatgpt` or `haste auth openrouter`".to_string()
    };
    Check {
        label: "auth",
        ok,
        line,
        value: json!({
            "chatgpt_signed_in": cg_ok,
            "openrouter_configured": or_ok,
        }),
    }
}
