//! Persisted settings, run history, and dev artifacts.
//!
//! Every file lives under `data_dir()`, which honors `HASTE_DATA_DIR` so
//! `cargo dev` runs completely isolated from an installed Haste.

pub mod events;

use crate::agent::run::RunConfig;
use crate::error::{Error, Result};
use crate::safety::default_dev_surfaces;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Directory holding `settings.json`, `history.jsonl`, downloaded speech
/// models, and the isolated browser profile.
pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("HASTE_DATA_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("haste");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join("Library/Application Support/haste");
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            return PathBuf::from(xdg).join("haste");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".local/share/haste");
        }
    }
    PathBuf::from(".haste-data")
}

/// Keychain service name. Isolated per dev checkout when `HASTE_INSTANCE` is
/// set so `cargo dev` never overwrites installed Haste tokens.
pub fn keychain_service() -> String {
    if let Ok(instance) = std::env::var("HASTE_INSTANCE") {
        let trimmed = instance.trim();
        if !trimmed.is_empty() {
            return format!("haste.{trimmed}");
        }
    }
    "haste".to_string()
}

pub fn models_dir() -> PathBuf {
    data_dir().join("models")
}

pub fn screenshots_dir() -> PathBuf {
    data_dir().join("screenshots")
}

pub fn browser_profile_dir() -> PathBuf {
    data_dir().join("browser-profile")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    ChatGpt,
    OpenRouter,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalPolicy {
    #[default]
    #[serde(alias = "standard")]
    Autonomous,
    Balanced,
    #[serde(alias = "always_ask")]
    Strict,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListeningStyle {
    #[serde(rename = "holofilm")]
    Matrix,
    #[default]
    Both,
    Transcript,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PillConfig {
    /// Custom offset from bottom-center when the user drags the pill.
    pub custom_x: Option<f32>,
    pub custom_y: Option<f32>,
    /// Physical desktop origin of the display the offset belongs to.
    pub custom_display: Option<(i32, i32)>,
    /// When pinned, the pill stays visible while idle and accepts
    /// non-activating clicks.
    pub pinned: bool,
    pub holographic: bool,
    pub listening: ListeningStyle,
    pub show_cursor: bool,
    pub reduce_motion: bool,
}

impl Default for PillConfig {
    fn default() -> Self {
        Self {
            custom_x: None,
            custom_y: None,
            custom_display: None,
            pinned: false,
            holographic: true,
            listening: ListeningStyle::default(),
            show_cursor: true,
            reduce_motion: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LimitsConfig {
    pub max_turns: u32,
    pub max_wall_secs: u64,
    pub max_output_tokens: u64,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        let d = RunConfig::default();
        Self {
            max_turns: d.max_turns,
            max_wall_secs: d.max_wall.as_secs(),
            max_output_tokens: d.max_output_tokens,
        }
    }
}

impl LimitsConfig {
    pub fn to_run_config(&self) -> RunConfig {
        RunConfig {
            max_turns: self.max_turns.max(1),
            max_wall: Duration::from_secs(self.max_wall_secs.max(10)),
            max_output_tokens: self.max_output_tokens.max(1024),
            ..RunConfig::default()
        }
    }
}

pub fn default_excluded_apps() -> Vec<String> {
    [
        "1password",
        "1password.exe",
        "bitwarden",
        "bitwarden.exe",
        "keepass",
        "keepass.exe",
        "keepassxc",
        "keepassxc.exe",
        "keychain access",
        "credentialuibroker.exe",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(default)]
    pub version: u32,
    pub talk_hotkey: String,
    pub command_hotkey: String,
    pub kill_hotkey: String,
    pub tap_to_talk: bool,
    pub launch_at_startup: bool,
    pub theme: Theme,
    pub pill: PillConfig,
    pub microphone: Option<String>,
    pub speech_model: String,
    pub provider: Option<ProviderKind>,
    pub chatgpt_model: Option<String>,
    pub openrouter_model: String,
    pub limits: LimitsConfig,
    pub approval_policy: ApprovalPolicy,
    pub app_allowlist: Vec<String>,
    pub excluded_apps: Vec<String>,
    pub first_run_complete: bool,
    pub chatgpt_plan_notice_shown: bool,
    pub cdp_port: u16,
    pub paste_hotkey: String,
    pub avoid_bluetooth: bool,
    pub voice_isolation: bool,
    pub speech_device: String,
    pub dictation_mode: String,
    pub vocabulary: Vec<String>,
    pub statistics: bool,
    pub learning: bool,
    pub retention_days: u32,
    /// Bounded, opaque receipt keys. Never store session names or text here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dismissed_activity: Vec<[u8; 32]>,
    pub local_model: String,
    pub browser: String,
    pub browser_access: bool,
    pub max_tasks: u32,
    pub input_price: f64,
    pub output_price: f64,
    pub sound: crate::sound::SoundSettings,
    pub project_roots: Vec<String>,
    /// SSH config aliases only. Credentials and host keys stay with OpenSSH.
    #[cfg(target_os = "macos")]
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub machine_hosts: std::collections::BTreeMap<String, bool>,
    pub repo_aliases: std::collections::BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 4,
            talk_hotkey: "leftalt".to_string(),
            command_hotkey: if cfg!(target_os = "macos") {
                "alt+cmd"
            } else if cfg!(windows) {
                "alt+win"
            } else {
                "ctrl+shift+space"
            }
            .into(),
            kill_hotkey: "ctrl+alt+k".to_string(),
            tap_to_talk: false,
            launch_at_startup: false,
            theme: Theme::default(),
            pill: PillConfig::default(),
            microphone: None,
            speech_model: "parakeet-unified-en".to_string(),
            provider: None,
            chatgpt_model: None,
            openrouter_model: crate::agent::model::DEFAULT_OPENROUTER_MODEL.to_string(),
            limits: LimitsConfig::default(),
            approval_policy: ApprovalPolicy::default(),
            app_allowlist: default_dev_surfaces(),
            excluded_apps: default_excluded_apps(),
            first_run_complete: false,
            chatgpt_plan_notice_shown: false,
            cdp_port: 9222,
            paste_hotkey: "ctrl+alt+shift+v".into(),
            avoid_bluetooth: true,
            voice_isolation: true,
            speech_device: "auto".into(),
            dictation_mode: "smart".into(),
            vocabulary: vec![],
            statistics: true,
            learning: true,
            retention_days: 30,
            dismissed_activity: Vec::new(),
            local_model: String::new(),
            browser: "brave".into(),
            browser_access: false,
            max_tasks: 4,
            input_price: 0.0,
            output_price: 0.0,
            sound: Default::default(),
            project_roots: Vec::new(),
            #[cfg(target_os = "macos")]
            machine_hosts: Default::default(),
            repo_aliases: Default::default(),
        }
    }
}

fn migrate_command_shortcut(settings: &mut Settings) {
    use crate::hotkey::parse_chord;
    let existing = [
        &settings.talk_hotkey,
        &settings.paste_hotkey,
        &settings.kill_hotkey,
    ]
    .map(|key| parse_chord(key).ok());
    let available = |key: &str| {
        crate::hotkey::parse_command_chord(key)
            .is_ok_and(|key| !existing.iter().flatten().any(|other| key.same_key(other)))
    };
    if !available(&settings.command_hotkey) {
        // At most two other bindings remain after the collision.
        if let Some(key) = ["ctrl+alt+shift+space", "ctrl+shift+f8", "ctrl+shift+f9"]
            .into_iter()
            .find(|key| available(key))
        {
            settings.command_hotkey = key.into();
        }
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        data_dir().join("settings.json")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let mut settings: Self = serde_json::from_str(&raw).unwrap_or_default();
        if settings.version == 0 && settings.talk_hotkey == "ctrl+alt+space" {
            settings.talk_hotkey = "leftalt".into();
        }
        // The Mac modifier pair was not a valid binding in older versions.
        // Elsewhere an existing shortcut may already use the new default.
        if !cfg!(target_os = "macos") && settings.version < 3 {
            migrate_command_shortcut(&mut settings);
        }
        #[cfg(windows)]
        if settings.version < 4
            && settings
                .command_hotkey
                .eq_ignore_ascii_case("ctrl+shift+space")
        {
            settings.command_hotkey = "alt+win".into();
        }
        settings.version = settings.version.max(4);
        settings
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                Error::with_fix(
                    format!("could not create {}: {e}", parent.display()),
                    "check write permissions on the Haste data directory",
                )
            })?;
        }
        let body = serde_json::to_string_pretty(self)
            .map_err(|e| Error::new(format!("could not encode settings: {e}")))?;
        // A concurrent capture must never see a truncated configuration and
        // inadvertently fall back to the default exclusions or microphone.
        let pending = path.with_extension(format!("{}.tmp", HistoryEntry::new_id()));
        std::fs::write(&pending, body)
            .and_then(|_| std::fs::rename(&pending, path))
            .map_err(|e| {
                let _ = std::fs::remove_file(&pending);
                Error::with_fix(
                    format!("could not write {}: {e}", path.display()),
                    "check write permissions on the Haste data directory",
                )
            })
    }

    pub fn is_excluded(&self, process_name: &str) -> bool {
        crate::safety::listed(&self.excluded_apps, process_name)
    }

    pub fn is_allowlisted(&self, process_name: &str) -> bool {
        crate::safety::listed(&self.app_allowlist, process_name)
    }
}

/// Dev artifacts gathered during a task, ready for clipboard export, Compi, or
/// the History detail pane.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DevArtifacts {
    pub console_errors: Vec<String>,
    pub network_logs: Vec<String>,
    pub screenshots: Vec<PathBuf>,
    pub repro_steps: Vec<String>,
    pub report: crate::storage::events::Report,
}

impl DevArtifacts {
    pub fn is_empty(&self) -> bool {
        self.console_errors.is_empty()
            && self.network_logs.is_empty()
            && self.screenshots.is_empty()
            && self.repro_steps.is_empty()
            && self.report.attempts.is_empty()
            && self.report.model_calls == 0
    }

    /// Render a compact Markdown bundle suitable for clipboard paste or a
    /// Compi session prompt.
    pub fn to_markdown(&self, transcript: &str, summary: &str) -> String {
        let mut out = String::new();
        out.push_str(&format!("**Haste task:** {transcript}\n"));
        if !summary.trim().is_empty() {
            out.push_str(&format!("**Result:** {}\n", summary.trim()));
        }
        let report = &self.report;
        if !report.attempts.is_empty() || report.model_calls > 0 {
            use std::fmt::Write;
            let _ = writeln!(
                out,
                "\n### Execution\n{} model calls · {} input / {} output tokens",
                report.model_calls, report.input_tokens, report.output_tokens
            );
            if let Some(cost) = report.cost {
                let _ = writeln!(out, "Estimated cost: ${cost:.6}");
            }
            for a in &report.attempts {
                let _ = writeln!(
                    out,
                    "- {} via {}: {}/{} · {} ms · {}",
                    a.action, a.strategy, a.completed, a.requested, a.ms, a.code
                );
                if let Some(reason) = a.explanation() {
                    let _ = writeln!(out, "  {reason}");
                }
            }
        }
        if !self.repro_steps.is_empty() {
            out.push_str("\n### Steps\n");
            for (i, step) in self.repro_steps.iter().enumerate() {
                out.push_str(&format!("{}. {step}\n", i + 1));
            }
        }
        if !self.console_errors.is_empty() {
            out.push_str("\n### Console errors\n```\n");
            for line in &self.console_errors {
                out.push_str(line);
                out.push('\n');
            }
            out.push_str("```\n");
        }
        if !self.network_logs.is_empty() {
            out.push_str("\n### Network logs\n```\n");
            for line in &self.network_logs {
                out.push_str(line);
                out.push('\n');
            }
            out.push_str("```\n");
        }
        if !self.screenshots.is_empty() {
            out.push_str("\n### Screenshots\n");
            for path in &self.screenshots {
                out.push_str(&format!("- `{}`\n", path.display()));
            }
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: String,
    pub timestamp_unix_ms: u64,
    pub transcript: String,
    pub target_window: String,
    pub model: String,
    pub status: String,
    pub summary: String,
    pub duration_ms: u64,
    /// From the send gesture (including tap grace and STT) to first tool dispatch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_action_ms: Option<u64>,
    #[serde(default)]
    pub steps: Vec<String>,
    #[serde(default)]
    pub artifacts: DevArtifacts,
}

impl HistoryEntry {
    pub fn new_id() -> String {
        let ms = now_unix_ms();
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        format!(
            "run-{ms}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )
    }
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Dictated words, kept only on this computer and never sent to a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictationEntry {
    pub id: String,
    pub timestamp_unix_ms: u64,
    pub text: String,
    pub app: String,
    pub duration_ms: u64,
    /// False when the words never reached the app. They can still be copied.
    pub inserted: bool,
}

pub trait Record: Serialize + serde::de::DeserializeOwned {
    fn id(&self) -> &str;
}

impl Record for HistoryEntry {
    fn id(&self) -> &str {
        &self.id
    }
}

impl Record for DictationEntry {
    fn id(&self) -> &str {
        &self.id
    }
}

const KEEP: usize = 500;

/// Append-only JSONL store. Lists and rewrites keep the most recent 500 entries.
pub struct HistoryStore<T = HistoryEntry> {
    path: PathBuf,
    record: std::marker::PhantomData<fn() -> T>,
}

pub type DictationStore = HistoryStore<DictationEntry>;

static HISTORY_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl HistoryStore {
    pub fn default_store() -> Self {
        Self::at(data_dir().join("history.jsonl"))
    }

    pub fn dictations() -> DictationStore {
        DictationStore::at(data_dir().join("dictations.jsonl"))
    }
}

impl<T: Record> HistoryStore<T> {
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            record: std::marker::PhantomData,
        }
    }

    pub fn append(&self, entry: &T) -> Result<()> {
        let _writer = HISTORY_WRITE.lock().unwrap();
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error::new(format!("could not create {}: {e}", parent.display())))?;
        }
        let mut line = serde_json::to_string(entry)
            .map_err(|e| Error::new(format!("could not encode history entry: {e}")))?;
        line.push('\n');
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|e| Error::new(format!("could not open {}: {e}", self.path.display())))?;
        file.write_all(line.as_bytes())
            .map_err(|e| Error::new(format!("could not write {}: {e}", self.path.display())))
    }

    /// Returns entries newest first.
    pub fn list(&self) -> Vec<T> {
        let Ok(raw) = std::fs::read_to_string(&self.path) else {
            return Vec::new();
        };
        raw.lines()
            .rev()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| serde_json::from_str(l).ok())
            .take(KEEP)
            .collect()
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let _writer = HISTORY_WRITE.lock().unwrap();
        let mut entries = self.list();
        entries.retain(|e| e.id() != id);
        entries.reverse();
        self.write_all(&entries)
    }

    pub fn clear(&self) -> Result<()> {
        let _writer = HISTORY_WRITE.lock().unwrap();
        self.write_all(&[])
    }

    fn write_all(&self, entries: &[T]) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error::new(format!("could not create {}: {e}", parent.display())))?;
        }
        let mut out = String::new();
        for entry in entries {
            if let Ok(line) = serde_json::to_string(entry) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        std::fs::write(&self.path, out)
            .map_err(|e| Error::new(format!("could not write {}: {e}", self.path.display())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_app_matching() {
        let dir = std::env::temp_dir().join(format!("haste-test-{}", now_unix_ms()));
        let path = dir.join("settings.json");
        let mut s = Settings::default();
        s.pill.pinned = true;
        s.pill.custom_x = Some(120.0);
        s.theme = Theme::Light;
        s.pill.custom_display = Some((-3440, 0));
        s.pill.reduce_motion = true;
        s.talk_hotkey = "ctrl+alt+space".into();
        s.tap_to_talk = true;
        s.save_to(&path).unwrap();

        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.pill, s.pill);
        assert_eq!(loaded.theme, Theme::Light);
        assert_eq!(loaded.talk_hotkey, "ctrl+alt+space");
        assert!(loaded.tap_to_talk);
        assert!(loaded.is_allowlisted("Chrome.exe"));
        assert!(loaded.is_excluded("1Password.exe"));
        assert!(!loaded.is_excluded("chrome.exe"));
        std::fs::write(
            &path,
            r#"{"talk_hotkey":"ctrl+alt+space","pill":{"cursor_hare":true}}"#,
        )
        .unwrap();
        assert_eq!(Settings::load_from(&path).talk_hotkey, "leftalt");
        std::fs::write(&path, r#"{"talk_hotkey":"f9"}"#).unwrap();
        assert_eq!(Settings::load_from(&path).talk_hotkey, "f9");
        assert_eq!(Settings::load_from(&path).theme, Theme::System);
        std::fs::write(&path, r#"{"approval_policy":"always_ask"}"#).unwrap();
        assert_eq!(
            Settings::load_from(&path).approval_policy,
            ApprovalPolicy::Strict
        );
        std::fs::write(
            &path,
            r#"{"approval_policy":"standard","talk_hotkey":"f9"}"#,
        )
        .unwrap();
        let migrated = Settings::load_from(&path);
        assert_eq!(migrated.approval_policy, ApprovalPolicy::Autonomous);
        assert_eq!(migrated.talk_hotkey, "f9");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn adding_command_does_not_disable_existing_shortcuts_on_upgrade() {
        let mut settings = Settings {
            talk_hotkey: "Shift+Control+Space".into(),
            paste_hotkey: "ctrl+shift+alt+space".into(),
            kill_hotkey: "ctrl+shift+f8".into(),
            command_hotkey: "ctrl+shift+space".into(),
            ..Settings::default()
        };
        migrate_command_shortcut(&mut settings);
        assert_eq!(settings.talk_hotkey, "Shift+Control+Space");
        assert_eq!(settings.paste_hotkey, "ctrl+shift+alt+space");
        assert_eq!(settings.kill_hotkey, "ctrl+shift+f8");
        crate::hotkey::validate_configured(&settings).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn upgrade_replaces_only_the_old_default_once() {
        let path = std::env::temp_dir().join(format!("haste-keys-{}.json", HistoryEntry::new_id()));
        for (version, key, expected) in [
            (3, "ctrl+shift+space", "alt+win"),
            (3, "f9", "f9"),
            (4, "ctrl+shift+space", "ctrl+shift+space"),
        ] {
            std::fs::write(
                &path,
                serde_json::json!({"version":version,"command_hotkey":key}).to_string(),
            )
            .unwrap();
            let settings = Settings::load_from(&path);
            assert_eq!(settings.command_hotkey, expected);
            crate::hotkey::validate_configured(&settings).unwrap();
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn legacy_activation_settings_are_dropped_without_changing_custom_shortcuts() {
        let path = std::env::temp_dir().join(format!("haste-keys-{}.json", HistoryEntry::new_id()));
        std::fs::write(
            &path,
            r#"{
                "version": 2,
                "activation_behavior": "smart",
                "talk_hotkey": "RightControl",
                "agent_hotkey": "f8",
                "dictation_hotkey": "f9",
                "paste_hotkey": "f8",
                "kill_hotkey": "f9",
                "dictation_mode": "raw"
            }"#,
        )
        .unwrap();
        let settings = Settings::load_from(&path);
        assert_eq!(settings.talk_hotkey, "RightControl");
        assert_eq!(settings.paste_hotkey, "f8");
        assert_eq!(settings.kill_hotkey, "f9");
        assert_eq!(settings.dictation_mode, "raw");

        settings.save_to(&path).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["talk_hotkey"], "RightControl");
        for key in ["activation_behavior", "agent_hotkey", "dictation_hotkey"] {
            assert!(saved.get(key).is_none(), "{key}");
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn dictations_list_the_newest_and_delete_only_the_chosen_one() {
        let dir = std::env::temp_dir().join(format!("haste-dictated-{}", HistoryEntry::new_id()));
        let store = DictationStore::at(dir.join("dictations.jsonl"));
        for n in 0..KEEP + 2 {
            store
                .append(&DictationEntry {
                    id: n.to_string(),
                    timestamp_unix_ms: n as u64,
                    text: format!("line {n}\n“quoted”"),
                    app: "brave".into(),
                    duration_ms: 900,
                    inserted: n % 2 == 0,
                })
                .unwrap();
        }
        let list = store.list();
        assert_eq!(list.len(), KEEP);
        assert_eq!(list[0].text, "line 501\n“quoted”");
        assert!(!list[0].inserted);
        store.delete("501").unwrap();
        let left = store.list();
        assert_eq!(left, list[1..]);
        store.clear().unwrap();
        assert!(store.list().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn copied_history_explains_failed_discovery_and_keeps_local_readings_identifiable() {
        let mut artifacts = DevArtifacts::default();
        for (action, code) in [("list_apps", "invalid"), ("desktop_report", "ok")] {
            artifacts.report.attempts.push(events::Attempt {
                action: action.into(),
                strategy: "haste".into(),
                requested: 1,
                completed: u32::from(code == "ok"),
                code: code.into(),
                ..Default::default()
            });
        }
        let saved = serde_json::to_vec(&artifacts).unwrap();
        let loaded: DevArtifacts = serde_json::from_slice(&saved).unwrap();
        let text = loaded.to_markdown("What's running?", "");
        assert!(text.contains("format of the app list"));
        assert!(text.contains("desktop_report via haste: 1/1"));
    }

    #[test]
    fn history_append_list_and_delete() {
        let dir = std::env::temp_dir().join(format!("haste-hist-{}", now_unix_ms()));
        let store = HistoryStore::at(dir.join("history.jsonl"));
        let entry = HistoryEntry {
            id: "run-1".into(),
            timestamp_unix_ms: 1000,
            transcript: "check console errors".into(),
            target_window: "Chrome".into(),
            model: "gpt-6.1".into(),
            status: "done".into(),
            summary: "Found 2 errors".into(),
            duration_ms: 4200,
            first_action_ms: Some(320),
            steps: vec!["cdp_logs".into()],
            artifacts: DevArtifacts {
                console_errors: vec!["TypeError: undefined".into()],
                ..Default::default()
            },
        };
        store.append(&entry).unwrap();
        let list = store.list();
        assert_eq!(list.len(), 1);
        assert!(list[0]
            .artifacts
            .to_markdown(&list[0].transcript, &list[0].summary)
            .contains("TypeError: undefined"));
        store.delete("run-1").unwrap();
        assert!(store.list().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
