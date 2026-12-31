#![cfg_attr(windows, windows_subsystem = "windows")]

use clap::{Parser, Subcommand};
use haste_core::agent::model::{ModelClient, OpenRouterClient, DEFAULT_OPENROUTER_MODEL};
use haste_core::agent::tools::ToolRegistry;
use haste_core::auth::chatgpt::{ChatGptAuth, ChatGptSession};
use haste_core::auth::keychain;
use haste_core::auth::openrouter;
use haste_core::auth::responses::ChatGptResponsesClient;
use haste_core::context;
use haste_core::error::{Error, Result};
use haste_core::hotkey::{shortcut_label, Hotkeys};
use haste_core::integrations::cdp::CdpHandle;
use haste_core::integrations::compi;
use haste_core::integrations::cua::CuaClient;
use haste_core::overlay::ConsoleOverlay;
use haste_core::safety::DefaultGate;
use haste_core::session::{self, SessionDeps};
use haste_core::storage::{DevArtifacts, HistoryStore, ProviderKind, Settings};
use haste_core::voice::{self, ensure_model_downloaded, model_status, LocalVoiceEngine};
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

mod doctor;
mod trace;

#[derive(Parser)]
#[command(
    name = "haste",
    version,
    about = "Voice control for developers: on-device dictation, local commands and background tasks"
)]
struct Cli {
    /// Machine-readable JSON output
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the background host without the desktop or microphone
    #[cfg(any(windows, target_os = "macos"))]
    Host {
        /// Stop the host after quitting the desktop app
        #[arg(long)]
        stop: bool,
        #[arg(long, hide = true, conflicts_with = "stop")]
        auto: bool,
    },
    #[cfg(windows)]
    #[command(hide = true)]
    OmpBridge,
    /// Register the native messaging host for the specified browser extension.
    ExtensionInstall {
        #[arg(long)]
        id: String,
        #[arg(long)]
        browser: String,
    },
    /// Launch the Rune desktop companion (tray, holographic pill, agent cursor, Settings)
    App {
        /// Open the Settings window immediately on launch
        #[arg(long)]
        settings: bool,
    },
    /// Render headless GPU PNG snapshots of every pill state, agent cursor, Settings tab, and onboarding
    Snap {
        /// Output directory for rendered PNGs
        #[arg(long, default_value = "target/haste-snaps")]
        out: PathBuf,
    },
    /// Run headless with separate dictation and command shortcuts.
    Run {
        /// Override the dictation shortcut
        #[arg(long)]
        hotkey: Option<String>,
        #[arg(long)]
        kill_hotkey: Option<String>,
        #[arg(long)]
        model: Option<String>,
    },
    /// Manage Sign in with ChatGPT and OpenRouter credentials (OS keychain)
    Auth {
        #[command(subcommand)]
        action: AuthCmd,
    },
    /// Manage personal sandbox notifications. Restart Haste after changing the key.
    #[cfg(target_os = "macos")]
    Push {
        #[command(subcommand)]
        action: PushCmd,
    },
    /// Manage Haste Voice (on-device NVIDIA Parakeet)
    Model {
        #[command(subcommand)]
        action: ModelCmd,
    },
    /// Inspect retained request diagnostics without transcripts or results
    Trace {
        #[command(subcommand)]
        action: trace::Action,
    },
    /// Interpret quoted transcripts without a microphone or executing any action
    Replay {
        /// One or more quoted transcripts
        #[arg(required_unless_present = "failed", conflicts_with = "failed")]
        text: Vec<String>,
        /// Reinterpret unsuccessful commands in local History (newest first)
        #[arg(long)]
        failed: bool,
    },
    /// Show permitted running applications, processes, windows, terminals and agents
    #[cfg(target_os = "macos")]
    Machine {
        /// Refresh on change until interrupted
        #[arg(long)]
        watch: bool,
    },
    /// Read the same Activity and idle sessions as the desktop, without directing work.
    #[cfg(any(windows, target_os = "macos"))]
    Work {
        /// Stream changes until interrupted.
        #[arg(long)]
        watch: bool,
    },
    /// Show local desktop and iPhone command receipts, newest first
    #[cfg(target_os = "macos")]
    Activity,
    /// Print the active foreground window (title, process, pid)
    Context,
    /// Check voice model, microphones, Cua Driver MCP, Compi daemon, hotkeys, and auth
    Doctor,
}

#[derive(Subcommand)]
enum AuthCmd {
    /// Sign in with ChatGPT (127.0.0.1 PKCE loopback, Responses API, OS keychain)
    Chatgpt,
    /// Sign in with OpenRouter (PKCE browser flow or --key paste, OS keychain)
    Openrouter {
        #[arg(long)]
        key: Option<String>,
    },
    /// Show current sign-in status
    Status,
    /// Sign out and revoke tokens from the OS keychain
    Signout,
}

#[cfg(target_os = "macos")]
#[derive(Subcommand)]
enum PushCmd {
    /// Save a sandbox APNs signing key in Mac Keychain. Restart Haste to use it.
    Configure {
        /// Path to Apple's .p8 file, not its contents
        #[arg(long)]
        key: PathBuf,
        /// Apple Developer key ID
        #[arg(long)]
        key_id: String,
        /// Apple Developer team ID
        #[arg(long)]
        team_id: String,
    },
    /// Check the local Keychain configuration without contacting Apple
    Status,
    /// Remove the key from Keychain. Restart Haste to stop using the cached key.
    Clear,
}

#[derive(Subcommand)]
enum ModelCmd {
    /// Reuse or download NVIDIA Parakeet Unified English (731 MB Q8_0 GGUF)
    Download,
    /// Validate and use a local GGUF file without copying it
    Locate { path: PathBuf },
    /// Forget a manual selection and rediscover local models
    Automatic,
    /// Show speech model install status and path
    Status,
    /// Show licenses for the bundled voice isolation model and runtime
    Licenses,
}

#[cfg(windows)]
fn attach_parent_console() {
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    const STD_INPUT_HANDLE: u32 = (-10i32) as u32;
    const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
    const STD_ERROR_HANDLE: u32 = (-12i32) as u32;
    const INVALID_HANDLE_VALUE: isize = -1;

    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
        fn GetStdHandle(n_std_handle: u32) -> isize;
        fn SetStdHandle(n_std_handle: u32, h_handle: isize) -> i32;
    }

    let valid = |h: isize| h != 0 && h != INVALID_HANDLE_VALUE;
    unsafe {
        let handles = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
            .map(|kind| (kind, GetStdHandle(kind)));
        if valid(handles[1].1) {
            return;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            for (kind, handle) in handles {
                if valid(handle) {
                    let _ = SetStdHandle(kind, handle);
                }
            }
        }
    }
}

fn main() {
    // Launching with no arguments opens the desktop companion on Windows and
    // macOS; subcommands and flags still route through clap.
    #[cfg(any(target_os = "macos", windows))]
    if std::env::args_os().len() == 1 {
        if let Err(err) = haste_ui::run_desktop_app(Some(haste_ui::settings::Tab::Home)) {
            eprintln!("error: {}", err.message);
            if let Some(fix) = err.fix {
                eprintln!("fix:   {fix}");
            }
            std::process::exit(1);
        }
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s.to_string_lossy().starts_with("chrome-extension://"))
    {
        if let Err(err) = haste_core::integrations::extension::host() {
            eprintln!("{}", err.message);
            std::process::exit(1);
        }
        return;
    }
    #[cfg(windows)]
    attach_parent_console();
    let cli = Cli::parse();
    let result = match cli.cmd {
        Cmd::ExtensionInstall { id, browser } => {
            haste_core::integrations::extension::install(&id, &browser).map(|()| {
                if cli.json {
                    println!("{}", json!({"ok": true, "browser": browser}));
                } else {
                    println!(
                        "Paired Haste Tabs for {browser}. Reload the extension in that profile."
                    );
                }
            })
        }
        // `App` owns the main thread for Rune/winit's native event loop.
        Cmd::App { settings } => {
            haste_ui::run_desktop_app(settings.then_some(haste_ui::settings::Tab::General))
        }
        Cmd::Snap { out } => cmd_snap(cli.json, out),
        #[cfg(target_os = "macos")]
        Cmd::Activity => cmd_activity(cli.json),
        Cmd::Context => cmd_context(cli.json),
        Cmd::Trace { action } => trace::run(cli.json, action),
        Cmd::Replay { text, failed } => cmd_replay(cli.json, text, failed),
        other => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            rt.block_on(async move {
                match other {
                    #[cfg(any(windows, target_os = "macos"))]
                    Cmd::Host { stop, auto } => {
                        if stop {
                            haste_core::daemon::host::shutdown().await?;
                        } else {
                            haste_core::daemon::host::run(auto).await?;
                        }
                        if cli.json {
                            println!("{}", json!({"running": false}));
                        } else {
                            println!("Haste host stopped.");
                        }
                        Ok(())
                    }
                    Cmd::Run {
                        hotkey,
                        kill_hotkey,
                        model,
                    } => cmd_run(cli.json, hotkey, kill_hotkey, model).await,
                    Cmd::Auth { action } => cmd_auth(cli.json, action).await,
                    #[cfg(target_os = "macos")]
                    Cmd::Push { action } => cmd_push(cli.json, action).await,
                    Cmd::Model { action } => cmd_model(cli.json, action).await,
                    Cmd::Doctor => doctor::run(cli.json).await,
                    #[cfg(target_os = "macos")]
                    Cmd::Machine { watch } => cmd_machine(cli.json, watch).await,
                    #[cfg(windows)]
                    Cmd::OmpBridge => haste_core::daemon::omp_bridge().await,
                    #[cfg(any(windows, target_os = "macos"))]
                    Cmd::Work { watch } => cmd_work(cli.json, watch).await,
                    #[cfg(target_os = "macos")]
                    Cmd::Activity => unreachable!(),
                    Cmd::ExtensionInstall { .. }
                    | Cmd::App { .. }
                    | Cmd::Snap { .. }
                    | Cmd::Replay { .. }
                    | Cmd::Trace { .. }
                    | Cmd::Context => unreachable!(),
                }
            })
        }
    };

    if let Err(err) = result {
        eprintln!("error: {}", err.message);
        if let Some(fix) = err.fix {
            eprintln!("fix:   {fix}");
        }
        std::process::exit(1);
    }
}

#[cfg(target_os = "macos")]
async fn cmd_machine(json: bool, watch: bool) -> Result<()> {
    let mut snapshots = haste_core::daemon::subscribe();
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => return Ok(()),
            update = snapshots.changed() => update.map_err(|_| Error::new("Machine observation stopped."))?,
        }
        let snapshot = snapshots.borrow_and_update();
        let machine = snapshot.as_ref().unwrap().as_ref().map_err(Error::new)?;
        if json {
            println!(
                "{}",
                serde_json::to_string(machine).map_err(|e| Error::new(e.to_string()))?
            );
        } else {
            let inventory = &machine.inventory;
            println!("{} apps · {} processes · {} windows · {} terminals · {} agent processes · {} Haste tasks",
                inventory.apps.len(), inventory.processes.len(), inventory.windows.len(),
                inventory.terminals.len(), inventory.agents.len(), machine.tasks.len());
            for app in &inventory.apps {
                println!("{}  {}", app.process.pid, app.name);
            }
        }
        if !watch {
            return Ok(());
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
async fn cmd_work(json: bool, watch: bool) -> Result<()> {
    let mut updates = haste_core::daemon::feed::subscribe();
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => return Ok(()),
            result = updates.changed() => result.map_err(|_| Error::new("Activity stopped."))?,
        }
        let snapshot = updates.borrow_and_update();
        let feed = snapshot.as_ref().unwrap().as_ref().map_err(Error::new)?;
        if json {
            println!(
                "{}",
                serde_json::to_string(feed).map_err(|e| Error::new(e.to_string()))?
            );
        } else {
            println!("{} items · {}", feed.items.len(), feed.sources.join(" · "));
            for item in &feed.items {
                println!(
                    "{} · {} · {} · {}",
                    item.state, item.harness, item.title, item.detail
                );
            }
            for source in &feed.unavailable {
                println!("{source} unavailable");
            }
        }
        if !watch {
            return Ok(());
        }
    }
}

#[cfg(target_os = "macos")]
fn cmd_activity(json: bool) -> Result<()> {
    let activity = haste_core::daemon::activity()?;
    if json {
        println!(
            "{}",
            serde_json::to_string(&activity).map_err(|e| Error::new(e.to_string()))?
        );
    } else {
        println!(
            "{} · {} · {} requests",
            activity.machine,
            if activity.online { "online" } else { "offline" },
            activity.records.len()
        );
        for row in activity.records {
            println!(
                "{}  {}  {} {}  {}",
                row.requested_ms,
                row.source,
                row.kind,
                row.target.as_deref().unwrap_or(""),
                row.state
            );
        }
    }
    Ok(())
}

fn replay_result(text: &str) -> serde_json::Value {
    let start = std::time::Instant::now();
    let mut result = session::replay(text);
    result["elapsed_us"] = json!(start.elapsed().as_micros());
    if result["route"] != "dictation" && !text.to_ascii_lowercase().contains("clipboard") {
        result["transcript"] = json!(text);
    }
    result
}

fn cmd_replay(json_out: bool, text: Vec<String>, failed: bool) -> Result<()> {
    let mut results = Vec::new();
    let mut interpret = |text: &str, previous: Option<(&str, &str)>| {
        let mut result = replay_result(text);
        if let Some((id, status)) = previous {
            result["id"] = json!(id);
            result["previous_status"] = json!(status);
        }
        if json_out {
            results.push(result);
        } else {
            let detail = result.get("actions").or_else(|| result.get("names"));
            let route = result["route"].as_str().unwrap();
            let label = result["transcript"].as_str().unwrap_or(match route {
                "dictation" => "Dictation",
                _ => "Clipboard action",
            });
            let reason = result["reason"].as_str().unwrap_or("");
            let detail = detail.map(|v| v.to_string()).unwrap_or_default();
            println!(
                "{label} → {route} {detail}{reason} ({} µs)",
                result["elapsed_us"]
            );
        }
    };
    if failed {
        for entry in HistoryStore::default_store().list() {
            if matches!(entry.status.as_str(), "error" | "stuck" | "limit")
                && !entry.transcript.trim().is_empty()
                && entry.transcript != "Clipboard action"
            {
                interpret(&entry.transcript, Some((&entry.id, &entry.status)));
            }
        }
    } else {
        if text.iter().any(|s| s.trim().is_empty()) {
            return Err(Error::with_fix(
                "Empty command",
                "provide a quoted transcript",
            ));
        }
        for transcript in text {
            interpret(&transcript, None);
        }
    }
    if json_out {
        println!("{}", json!({"results":results}));
    } else if failed {
        println!("Replayed local History. No actions ran.");
    }
    Ok(())
}

#[test]
fn replay_keeps_dictated_commands_private() {
    let result = replay_result("Dictate open Spotify");
    assert_eq!(result["route"], "dictation");
    assert!(!result.to_string().contains("Spotify"));
    assert_eq!(replay_result("open Spotify")["transcript"], "open Spotify");
}

fn cmd_snap(json_out: bool, out: PathBuf) -> Result<()> {
    let files = haste_ui::headless::render_all_snapshots(&out)?;
    if json_out {
        let paths: Vec<String> = files.iter().map(|p| p.display().to_string()).collect();
        println!("{}", json!({ "ok": true, "files": paths }));
    } else {
        println!(
            "rendered {} snapshot(s) into {}:",
            files.len(),
            out.display()
        );
        for p in &files {
            println!("  {}", p.display());
        }
    }
    Ok(())
}

async fn cmd_auth(json_out: bool, action: AuthCmd) -> Result<()> {
    match action {
        AuthCmd::Chatgpt => {
            let auth = ChatGptAuth::new()?;
            let session = auth.sign_in().await?;
            let models = ChatGptResponsesClient::list_models(&auth)
                .await
                .unwrap_or_default();
            let mut settings = Settings::load();
            settings.provider = Some(ProviderKind::ChatGpt);
            if settings.chatgpt_model.is_none() {
                settings.chatgpt_model = models.first().map(|m| m.slug.clone());
            }
            settings.save()?;
            if json_out {
                println!(
                    "{}",
                    json!({
                        "ok": true,
                        "provider": "chatgpt",
                        "email": session.email,
                        "plan_usage": session.plan_usage_enabled(),
                        "models": models,
                    })
                );
            } else {
                println!(
                    "Using ChatGPT plan ({}) — {} eligible model(s)",
                    session.email.as_deref().unwrap_or("signed in"),
                    models.len()
                );
            }
        }
        AuthCmd::Openrouter { key } => {
            if let Some(k) = key {
                openrouter::save_pasted_key(&k)?;
            } else {
                openrouter::sign_in_pkce().await?;
            }
            let mut settings = Settings::load();
            settings.provider = Some(ProviderKind::OpenRouter);
            settings.save()?;
            if json_out {
                println!("{}", json!({ "ok": true, "provider": "openrouter" }));
            } else {
                println!("OpenRouter key stored in OS keychain");
            }
        }
        AuthCmd::Status => {
            let cg = ChatGptSession::load()?;
            let or = keychain::load_openrouter_key()?.is_some();
            if json_out {
                println!(
                    "{}",
                    json!({
                        "chatgpt_signed_in": cg.as_ref().is_some_and(|s| s.is_signed_in()),
                        "chatgpt_plan_usage": cg.as_ref().is_some_and(|s| s.plan_usage_enabled()),
                        "chatgpt_email": cg.as_ref().and_then(|s| s.email.clone()),
                        "openrouter_configured": or,
                    })
                );
            } else {
                if let Some(s) = cg.filter(|s| s.is_signed_in()) {
                    println!(
                        "ChatGPT:    Using ChatGPT plan ({})",
                        s.email.as_deref().unwrap_or("signed in")
                    );
                } else {
                    println!("ChatGPT:    not signed in");
                }
                println!(
                    "OpenRouter: {}",
                    if or {
                        "key in OS keychain"
                    } else {
                        "not configured"
                    }
                );
            }
        }
        AuthCmd::Signout => {
            let chatgpt = ChatGptAuth::new()?.sign_out().await;
            let openrouter = keychain::clear_openrouter_key();
            chatgpt?;
            openrouter?;
            if json_out {
                println!("{}", json!({ "ok": true }));
            } else {
                println!("Signed out and cleared keychain entries");
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
async fn cmd_push(json_out: bool, action: PushCmd) -> Result<()> {
    use haste_core::remote::push;

    let (configured, restart) = match action {
        PushCmd::Configure {
            key,
            key_id,
            team_id,
        } => {
            push::configure(&key, &key_id, &team_id)
                .await
                .map_err(Error::new)?;
            (true, true)
        }
        PushCmd::Status => (push::configured().await.map_err(Error::new)?, false),
        PushCmd::Clear => {
            push::clear().await.map_err(Error::new)?;
            (false, true)
        }
    };
    if json_out {
        println!(
            "{}",
            json!({"environment":"sandbox","configured":configured,"restart_required":restart})
        );
    } else {
        let status = if configured {
            "configured in Mac Keychain"
        } else {
            "not configured"
        };
        println!("Sandbox APNs: {status}");
        if restart {
            println!("Restart Haste to apply this change.");
        }
    }
    Ok(())
}

async fn cmd_model(json_out: bool, action: ModelCmd) -> Result<()> {
    match action {
        ModelCmd::Licenses => {
            let notices = concat!(
                "Scicom Voice Isolator CPU (agent/int8), Apache-2.0\n",
                "https://huggingface.co/Scicom-intl/voice-isolator-cpu/tree/e5799ee4a33539658cc349a6d1b063694e382e87/agent/int8\n",
                include_str!("../../../assets/voice-isolation/LICENSE"),
                "\nONNX Runtime\n",
                include_str!("../../../assets/voice-isolation/ort-license"),
            );
            if json_out {
                println!("{}", json!({ "licenses": notices }));
            } else {
                println!("{notices}");
            }
        }
        ModelCmd::Download => {
            let path = ensure_model_downloaded(|dl, total| {
                if !json_out {
                    if let Some(t) = total {
                        eprint!(
                            "\rdownloading Parakeet Unified English: {:.1} / {:.1} MB",
                            dl as f64 / 1_048_576.0,
                            t as f64 / 1_048_576.0
                        );
                    }
                }
            })
            .await?;
            if !json_out {
                eprintln!();
            }
            if json_out {
                println!(
                    "{}",
                    json!({ "ok": true, "path": path.display().to_string() })
                );
            } else {
                println!("Haste Voice ready at {}", path.display());
            }
        }
        action => {
            let st = match action {
                ModelCmd::Locate { path } => voice::locate_model(&path)?,
                ModelCmd::Automatic => voice::use_automatic_model()?,
                ModelCmd::Status => model_status(),
                ModelCmd::Download | ModelCmd::Licenses => unreachable!(),
            };
            if json_out {
                let mut value = json!(st);
                value["engine"] = json!(voice::ENGINE_NAME);
                value["engine_version"] = json!(voice::ENGINE_VERSION);
                println!("{value}");
            } else {
                let state = if st.installed { "ready" } else { "unavailable" };
                println!(
                    "Haste Voice {}: {state} · {} · {} ({})",
                    voice::ENGINE_VERSION,
                    st.name,
                    st.source,
                    st.path
                );
            }
        }
    }
    Ok(())
}

async fn cmd_run(
    json_out: bool,
    hotkey: Option<String>,
    kill_hotkey: Option<String>,
    model_override: Option<String>,
) -> Result<()> {
    let mut settings = Settings::load();
    if let Some(key) = hotkey {
        settings.talk_hotkey = key;
    }
    if let Some(key) = kill_hotkey {
        settings.kill_hotkey = key;
    }

    let model_client = build_model_client(&settings, model_override)?;
    let model_id = model_client
        .as_ref()
        .map_or("local commands", |m| m.model_id());

    let artifacts = Arc::new(Mutex::new(DevArtifacts::default()));
    let mut registry = match CuaClient::connect().await {
        Ok(cua) => ToolRegistry::from_cua(cua),
        Err(_) => ToolRegistry::empty(),
    };
    let cdp = CdpHandle::new(settings.cdp_port, artifacts.clone());
    for t in cdp.tools() {
        registry.add_local(t);
    }
    for t in compi::compi_tools() {
        registry.add_local(t);
    }
    let tools = Arc::new(registry);

    let gate = Arc::new(DefaultGate::from_settings(&settings));
    let overlay = Arc::new(ConsoleOverlay::new(json_out));
    let voice = Arc::new(LocalVoiceEngine::new(settings.microphone.clone()));
    if model_status().installed {
        voice.warm_up().await?;
    }
    let history = Arc::new(HistoryStore::default_store());

    let (hotkeys, rx) = Hotkeys::spawn_configured(&settings)?;
    if json_out {
        println!(
            "{}",
            json!({
                "event": "started",
                "talk": settings.talk_hotkey,
                "command": settings.command_hotkey,
                "kill": settings.kill_hotkey,
                "model": model_id,
                "tools": tools.specs().len(),
                "stt_installed": model_status().installed,
            })
        );
    } else {
        let gesture = if settings.tap_to_talk { "tap" } else { "hold" };
        println!(
            "haste: {gesture} {} to dictate, {} for commands anywhere (kill: {}), model {model_id}, {} tools",
            shortcut_label(&settings.talk_hotkey),
            shortcut_label(&settings.command_hotkey),
            shortcut_label(&settings.kill_hotkey),
            tools.specs().len()
        );
        println!("haste: select a text box before finishing dictation. Escape cancels recording.");
        println!("haste: Haste Voice (NVIDIA Parakeet, on device); Ctrl+C to quit");
    }

    let deps = SessionDeps {
        voice,
        overlay,
        model: Arc::new(RwLock::new(model_client)),
        tools,
        gate,
        settings: Arc::new(RwLock::new(settings)),
        artifacts,
        history,
        dictations: Arc::new(HistoryStore::dictations()),
    };
    #[cfg(target_os = "macos")]
    haste_core::daemon::start(deps.settings.clone())?;
    let result = session::run(deps, rx, None).await;
    drop(hotkeys);
    result
}

fn build_model_client(
    settings: &Settings,
    override_id: Option<String>,
) -> Result<Option<Arc<dyn ModelClient>>> {
    if settings.provider != Some(ProviderKind::OpenRouter) {
        if let Ok(Some(sess)) = ChatGptSession::load() {
            if sess.is_signed_in() {
                let auth = ChatGptAuth::new()?;
                let slug = override_id
                    .or_else(|| settings.chatgpt_model.clone())
                    .unwrap_or_else(|| "gpt-6.1-sol".to_string());
                return Ok(Some(Arc::new(ChatGptResponsesClient::new(auth, slug)?)));
            }
        }
    }
    let Some(key) = keychain::load_openrouter_key()? else {
        return Ok(None);
    };
    let model_id = override_id
        .or_else(|| std::env::var("HASTE_MODEL").ok())
        .unwrap_or_else(|| {
            if settings.openrouter_model.trim().is_empty() {
                DEFAULT_OPENROUTER_MODEL.to_string()
            } else {
                settings.openrouter_model.clone()
            }
        });
    Ok(Some(Arc::new(OpenRouterClient::new(
        key,
        model_id,
        settings.limits.max_output_tokens,
    )?)))
}

fn cmd_context(json_out: bool) -> Result<()> {
    let ctx = context::capture()?;
    if json_out {
        let text = serde_json::to_string_pretty(&ctx)
            .map_err(|e| Error::new(format!("could not encode context: {e}")))?;
        println!("{text}");
    } else {
        println!("{}", ctx.summary());
    }
    Ok(())
}
