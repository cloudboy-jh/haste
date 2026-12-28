use super::*;
use haste_core::{
    storage::events::{self, Report},
    storage::{data_dir, now_unix_ms},
};
use std::io::{self, BufWriter, Write};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Erase {
    Statistics,
    Suggestions,
    Vocabulary,
    History,
    Dictations,
}

impl Erase {
    pub(super) fn button(self, s: &SettingsState, p: Paint, label: &str) -> El {
        if s.confirm != Some(self) {
            return p.button(label, move |s| s.confirm = Some(self));
        }
        row()
            .gap(8.0)
            .child(p.button("Cancel", |s| s.confirm = None))
            .child(p.button("Confirm deletion", move |s| {
                s.confirm = None;
                let result = match self {
                    Self::Statistics => events::clear().map(|_| {
                        if s.tab == Tab::Profile {
                            // Discard a pending refresh without scanning the PC again.
                            s.system.loading = false;
                            s.system.profile = Some(Ok(events::Profile::default()));
                        }
                    }),
                    Self::Suggestions => {
                        haste_core::skills::clear_suggestions().map(|_| s.library.refresh())
                    }
                    Self::Vocabulary => {
                        s.settings.vocabulary.clear();
                        s.vocabulary = TextEdit::new("");
                        s.save();
                        return;
                    }
                    Self::History => {
                        s.emit(UiAction::ClearHistory);
                        return;
                    }
                    Self::Dictations => {
                        s.emit(UiAction::ClearDictations);
                        return;
                    }
                };
                s.notice = Some(match result {
                    Ok(()) => "Deleted local records.".into(),
                    Err(e) => e.message,
                });
            }))
    }
}

// Export only the requested store, never settings as a whole. Use exclusive creation
// so a second export can't overwrite a file or follow an existing file symlink.
fn export(
    label: &str,
    write: impl FnOnce(&mut BufWriter<std::fs::File>) -> io::Result<()>,
) -> String {
    let directory = data_dir().join("exports");
    let path = directory.join(format!("haste-{label}-{}.json", now_unix_ms()));
    let open = std::fs::create_dir_all(directory).and_then(|_| std::fs::File::create_new(&path));
    let file = match open {
        Ok(file) => file,
        Err(e) => return format!("Could not create export: {e}"),
    };
    let mut out = BufWriter::new(file);
    let result = write(&mut out).and_then(|_| out.flush());
    drop(out);
    match result {
        Ok(()) => format!(
            "Saved {}. Deleting records in Haste won’t remove this file.",
            path.display()
        ),
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            format!("Could not write export: {e}")
        }
    }
}

pub(super) fn export_json(label: &str, value: &impl serde::Serialize) -> String {
    export(label, |out| {
        serde_json::to_writer_pretty(out, value).map_err(io::Error::other)
    })
}

pub(crate) fn export_history(s: &mut SettingsState) {
    s.notice = Some(export_json("history", &s.history));
}

pub(crate) fn export_dictated(s: &mut SettingsState) {
    s.notice = Some(export_json("dictation", &s.dictated));
}

fn export_stats(s: &mut SettingsState) {
    s.notice = Some(match events::export() {
        Ok(json) => export("statistics", |out| out.write_all(json.as_bytes())),
        Err(e) => e.message,
    });
}

fn diagnostics_json(
    cfg: &Settings,
    speech_installed: bool,
    shortcut_error: bool,
    report: Option<&Report>,
) -> String {
    // Never copy the system inventory, accounts, tasks, paths, URLs or device names.
    serde_json::json!({
        "haste": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "voice_engine": haste_core::voice::ENGINE_NAME,
        "voice_version": haste_core::voice::ENGINE_VERSION,
        "speech_model": haste_core::voice::MODEL_DISPLAY_NAME,
        "timings": haste_core::timing::summary(),
        "speech_installed": speech_installed,
        "speech_device": cfg.speech_device,
        "avoid_bluetooth": cfg.avoid_bluetooth,
        "custom_mic": cfg.microphone.is_some(),
        "dictation_mode": cfg.dictation_mode,
        "shortcut_error": shortcut_error,
        "sound_enabled": cfg.sound.enabled,
        "sound_profile": match cfg.sound.profile.as_str() {
            name @ ("minimal" | "standard" | "silent") => name,
            _ => "unknown",
        },
        "listening_sounds": cfg.sound.listening,
        "completion_sounds": cfg.sound.completion,
        "alert_sounds": cfg.sound.alerts,
        "effects_volume": cfg.sound.volume,
        "suppress_meetings": cfg.sound.suppress_meetings,
        "project_folder_count": cfg.project_roots.len(),
        "repo_alias_count": cfg.repo_aliases.len(),
        "local_model_configured": !cfg.local_model.is_empty(),
        "browser": cfg.browser,
        "browser_access": cfg.browser_access,
        "max_tasks": cfg.max_tasks,
        "approval_policy": cfg.approval_policy,
        "report": report,
    })
    .to_string()
}

fn copy(s: &SettingsState, report: Option<&Report>) -> String {
    let text = diagnostics_json(
        &s.settings,
        s.speech_model.installed,
        s.hotkey_error.is_some(),
        report,
    );
    match haste_core::clipboard::copy_text(&text) {
        Ok(()) => "Copied diagnostics without task text or account details.".into(),
        Err(e) => e.message,
    }
}

fn copy_button(p: Paint) -> El {
    p.button("Copy diagnostics", |s| s.notice = Some(copy(s, None)))
}

pub(super) fn diagnostics(p: Paint) -> El {
    p.section(
        "Troubleshooting",
        p.group(
            "diagnostics",
            [p.item(
                &SLIDERS,
                "System details",
                "Version, platform, configuration, counts and session timings. No task text.",
                copy_button(p),
            )],
        ),
    )
}

pub(crate) fn copy_report(s: &mut SettingsState, id: &str) {
    if let Some(entry) = s.history.iter().find(|e| e.id == id) {
        s.notice = Some(copy(s, Some(&entry.artifacts.report)));
    }
}

fn entry_parts(raw: &str) -> Option<(&str, &str)> {
    if raw.contains(char::is_control) {
        return None;
    }
    let (spoken, written) = raw.split_once('=').unwrap_or((raw, raw));
    let (spoken, written) = (spoken.trim(), written.trim());
    (!spoken.is_empty() && !written.is_empty() && !written.contains('='))
        .then_some((spoken, written))
}

fn add_word(s: &mut SettingsState) {
    let Some((spoken, written)) = entry_parts(&s.vocabulary.text) else {
        s.notice = Some("Enter a term or a single spoken phrase=preferred spelling pair.".into());
        return;
    };
    let normalized = spoken.to_lowercase();
    let item = if spoken == written {
        spoken.to_owned()
    } else {
        format!("{spoken}={written}")
    };
    let words = &mut s.settings.vocabulary;
    if let Some(existing) = words
        .iter_mut()
        .find(|v| entry_parts(v).is_some_and(|(key, _)| key.to_lowercase() == normalized))
    {
        *existing = item;
    } else {
        words.push(item);
    }
    s.vocabulary = TextEdit::new("");
    s.save();
}

pub(super) fn vocabulary(s: &SettingsState, p: Paint) -> El {
    let mut panel = p.surface("vocabulary").padding(16.0).gap(12.0)
        .child(p.caption("Enter a spelling like OpenAI or a correction like open eye=OpenAI. Add the same phrase again to update it."))
        .child(row().center_y().gap(8.0)
            .child(p.field("Term or correction", &s.vocabulary, |s| &mut s.vocabulary).grow(1.0))
            .child(p.button("Add or update", add_word)));
    if !s.settings.vocabulary.is_empty() {
        let mut terms = row().flex_wrap().gap(6.0);
        for (index, word) in s.settings.vocabulary.iter().enumerate() {
            terms = terms.child(
                p.button(&format!("{word}  ×"), move |s| {
                    s.settings.vocabulary.remove(index);
                    s.save();
                })
                .label(format!("Remove {word}"))
                .max_w(480.0),
            );
        }
        panel = panel.child(terms).child(
            row()
                .gap(8.0)
                .child(p.button("Export vocabulary", |s| {
                    s.notice = Some(export_json("vocabulary", &s.settings.vocabulary))
                }))
                .child(Erase::Vocabulary.button(s, p, "Clear vocabulary")),
        );
    }
    p.section("Personal vocabulary", panel)
}

fn rate(raw: &str) -> Option<f64> {
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|price| price.is_finite() && *price >= 0.0)
}

pub(super) fn prices(s: &SettingsState, p: Paint) -> El {
    let edits = row()
        .gap(8.0)
        .center_y()
        .child(p.caption("Input"))
        .child(
            p.field("Input price", &s.input_price, |s| &mut s.input_price)
                .w(106.0),
        )
        .child(p.caption("Output"))
        .child(
            p.field("Output price", &s.output_price, |s| &mut s.output_price)
                .w(106.0),
        )
        .child(spacer())
        .child(p.button("Save prices", |s| {
            let (Some(input), Some(output)) =
                (rate(&s.input_price.text), rate(&s.output_price.text))
            else {
                s.notice = Some("Enter nonnegative dollar amounts, or 0 for unknown.".into());
                return;
            };
            s.settings.input_price = input;
            s.settings.output_price = output;
            s.save();
        }));
    p.section("Cost estimates", p.surface("pricing").padding(16.0).gap(12.0)
        .child(p.caption("USD per million tokens when the provider doesn’t report a price. Use 0 for unknown. Estimates aren’t billing statements."))
        .child(edits))
}

fn stats_actions(s: &SettingsState, p: Paint) -> El {
    row()
        .gap(8.0)
        .flex_wrap()
        .child(p.button("Export statistics", export_stats))
        .child(Erase::Statistics.button(s, p, "Delete statistics"))
}

pub(super) fn privacy(s: &SettingsState, p: Paint) -> El {
    let cfg = &s.settings;
    let retention = row()
        .center_y()
        .gap(8.0)
        .child(p.field("Days", &s.retention, |s| &mut s.retention).w(84.0))
        .child(p.button("Set days", |s| {
            let Ok(days) = s.retention.text.trim().parse::<std::num::NonZeroU32>() else {
                s.notice = Some("Enter a whole number of days, at least 1.".into());
                return;
            };
            s.settings.retention_days = days.get();
            s.save();
        }));
    p.section("Local data", p.group("privacy", [
        p.switch(&CHART, "Usage statistics", "Keep app names, counts, timing and strategy results on this device. Turning this off doesn’t delete past records.",
            cfg.statistics, |cfg| cfg.statistics ^= true),
        p.switch(&BOOK, "Learn from successful tasks", "Suggest repeated commands as skills. With statistics on, prefer strategies that worked before.",
            cfg.learning, |cfg| cfg.learning ^= true),
        p.item(&HISTORY, "Retention in days", "Applies to statistics and suggestions, not history or saved skills.", retention),
        p.item(&CHART, "Statistics", "Includes strategy records.", stats_actions(s,p)),
        p.item(&BOOK, "Skill suggestions", "Saved skills stay in your library.", Erase::Suggestions.button(s,p,"Clear suggestions")),
        p.item(&HISTORY, "Task history", "Includes task text and artifact details.",
            row().gap(8.0).flex_wrap().child(p.button("Review", |s| s.open_history(false)))
                .child(Erase::History.button(s,p,"Clear history"))),
        p.item(&HISTORY, "Dictation history", "Your last 500 dictations, kept only on this device. Clearing also forgets the last dictation.",
            row().gap(8.0).flex_wrap().child(p.button("Review", |s| s.open_history(true)))
                .child(Erase::Dictations.button(s,p,"Clear dictation"))),
        p.item(&MIC, "Personal vocabulary", "Manage, export or remove saved terms and corrections.",
            rune_kit::Button::new("Manage")
                .variant(rune_kit::ButtonVariant::Neutral)
                .on_press(|s: &mut SettingsState, tx: &mut Tx| {
                    s.navigate(Tab::Voice);
                    tx.scroll_into_view("vocabulary");
                })
                .build(p.k)),
    ]))
}

fn success_count(successes: u64, total: u64) -> String {
    if total == 0 {
        return "No tasks".into();
    }
    format!(
        "{successes} of {total} · {:.1}%",
        100.0 * successes as f64 / total as f64
    )
}

fn cost(amount: Option<f64>) -> String {
    match amount {
        Some(n) if n > 0.0 && n < 0.0001 => "< $0.0001".into(),
        Some(n) => format!("${n:.4}"),
        None => "Unknown".into(),
    }
}

fn estimated_savings(words: u64) -> String {
    if words == 0 {
        return "No words".into();
    }
    let seconds = (words as f64 * (60.0 / 40.0 - 60.0 / 130.0)).round() as u64;
    if seconds < 60 {
        format!("About {seconds} s")
    } else {
        format!("About {} min", (seconds + 30) / 60)
    }
}

#[derive(Default)]
pub(super) struct System {
    request: u64,
    loading: bool,
    show_details: bool,
    rows: Vec<(String, String)>,
    profile: Option<haste_core::error::Result<events::Profile>>,
}

impl System {
    // Don't retain device names and activity after leaving the page.
    pub(super) fn forget(&mut self) {
        self.loading = false;
        self.show_details = false;
        self.rows.clear();
        self.profile = None;
    }
    fn complete(
        &mut self,
        request: u64,
        rows: Vec<(String, String)>,
        profile: haste_core::error::Result<events::Profile>,
    ) {
        if self.loading && self.request == request {
            self.loading = false;
            self.rows = rows;
            self.profile = Some(profile);
        }
    }
}

impl SettingsState {
    /// Snapshot fixtures never query the user's hardware or activity log.
    pub(crate) fn snapshot_profile(
        &mut self,
        rows: Vec<(String, String)>,
        profile: events::Profile,
    ) {
        self.system.rows = rows;
        self.system.profile = Some(Ok(profile));
    }

    pub(super) fn request_system(&mut self) {
        if !self.system.loading {
            self.system.request += 1;
            self.system.loading = true;
            self.emit(UiAction::RefreshSystem(self.system.request));
        }
    }
}

pub(crate) fn refresh_system(
    id: u64,
    settings: Settings,
    app: rune::AppHandle<SettingsState>,
    activity: Option<tokio::sync::mpsc::Sender<()>>,
) {
    background(
        app,
        activity,
        move || {
            (
                haste_core::system_profile(&settings),
                events::profile(&settings),
            )
        },
        move |s, result| {
            if let Some((rows, profile)) = result {
                s.system.complete(id, rows, profile);
            } else if s.system.loading && s.system.request == id {
                s.system.loading = false;
                s.notice = Some("Couldn’t refresh system details. Try again.".into());
            }
        },
    );
}

fn system_details(s: &SettingsState, p: Paint) -> El {
    let toggle = p.button(
        if s.system.show_details {
            "Hide details"
        } else {
            "Show details"
        },
        |s| s.system.show_details ^= true,
    );
    let refresh = if s.system.loading {
        p.caption("Refreshing…").role("status")
    } else {
        p.button("Refresh", SettingsState::request_system)
    };
    let controls = row()
        .center_y()
        .gap(8.0)
        .flex_wrap()
        .child(toggle)
        .child(refresh)
        .child(copy_button(p));
    let summary = p.group(
        "my-system",
        [p.item(
            &icons::LAYOUT_BOTTOM,
            "My system",
            "Hardware, displays, audio, apps and diagnostics (omits personal paths and task text).",
            controls,
        )],
    );
    let mut body = col().gap(10.0).child(summary);
    if s.system.show_details {
        if s.system.rows.is_empty() {
            let message = if s.system.loading {
                "Reading local system details…"
            } else {
                "System details unavailable. Select Refresh to try again."
            };
            body = body.child(p.caption(message));
        } else {
            let mut details = p.surface("system-details").padding(16.0).gap(10.0);
            for (label, value) in &s.system.rows {
                details = details.child(
                    row().gap(16.0).child(p.caption(label).w(152.0)).child(
                        text(value.as_str())
                            .font(p.k.ty.ui)
                            .color(p.k.c.text_base)
                            .wrap()
                            .grow(1.0)
                            .min_w(0.0),
                    ),
                );
            }
            body = body.child(details);
        }
    }
    p.section("My system", body)
}

pub(super) fn profile(s: &SettingsState, p: Paint) -> El {
    let mut page = p.page("profile");
    let status = if s.settings.statistics {
        format!(
            "Local records from the last {} days",
            s.settings.retention_days
        )
    } else {
        "Statistics paused. Showing retained records only.".into()
    };
    let refresh = if s.system.loading {
        p.caption("Refreshing…").role("status")
    } else {
        p.button("Refresh", SettingsState::request_system)
    };
    page = page.child(
        row()
            .center_y()
            .gap(8.0)
            .child(p.caption(&status).grow(1.0).min_w(0.0))
            .child(refresh)
            .child(p.button("Privacy & permissions", |s| s.navigate(Tab::Privacy))),
    );
    if s.system.loading && s.system.profile.is_none() {
        return page
            .child(p.caption("Loading local profile statistics…"))
            .child(system_details(s, p));
    }
    match &s.system.profile {
        Some(Ok(profile)) if profile.tasks == 0 && profile.dictations == 0 => {
            page = page
                .child(p.caption("No activity recorded. With usage statistics enabled, try a command or say “hello” in a text field."))
                .child(stats_actions(s, p));
        }
        Some(Ok(profile)) => {
            let usage = p.group("activity", [
                p.item(&MIC, "Words dictated", &format!("{} dictations", profile.dictations), p.value(&profile.words.to_string())),
                p.item(&HISTORY, "Estimated time saved", "Assumes 40 words per minute typing and 130 speaking. Excludes editing and processing time.", p.value(&estimated_savings(profile.words))),
                p.item(&ROUTE, "Successful tasks", "", p.value(&success_count(profile.successes, profile.tasks))),
                p.item(&CURSOR, "Actions completed", "Includes completed parts of interrupted tasks.", p.value(&profile.actions.to_string())),
                p.item(&icons::CUBE, "Tasks without cloud calls", "Includes local model use.", p.value(&profile.local_tasks.to_string())),
            ]);
            page = page.child(p.section("Activity", usage));
            let calls = profile.model_calls;
            let mut model = vec![p.item(
                &icons::CUBE,
                "Model calls",
                "Includes failed calls.",
                p.value(&calls.to_string()),
            )];
            if calls > 0 {
                model.push(p.item(
                    &CHART,
                    "Reported tokens",
                    "Providers may omit usage.",
                    p.value(&format!(
                        "{} in · {} out",
                        profile.input_tokens, profile.output_tokens
                    )),
                ));
                model.push(p.item(
                    &SLIDERS,
                    "Estimated cost",
                    "Reported costs and configured token prices. Missing data makes the total unknown.",
                    p.value(&cost(profile.cost)),
                ));
            }
            page = page.child(p.section("Model usage", p.group("usage", model)));
            if !profile.apps.is_empty() {
                let apps = profile.apps.iter().map(|(app, total, ok)| {
                    p.item(
                        &icons::LAYOUT_BOTTOM,
                        app,
                        "",
                        p.value(&success_count(*ok, *total)),
                    )
                });
                page = page.child(p.section("Successful tasks by app", p.group("apps", apps)));
            }
            if !profile.strategies.is_empty() {
                let rows = profile.strategies.iter().map(|row| {
                    p.item(
                        &ROUTE,
                        &row.strategy,
                        &format!("{} ms average per attempt", row.elapsed_ms / row.attempts),
                        p.value(&success_count(row.verified, row.attempts)),
                    )
                });
                page = page
                    .child(p.section("Verified attempts by strategy", p.group("strategies", rows)));
            }
            page = page.child(stats_actions(s, p));
        }
        Some(Err(e)) => {
            page = page.child(p.caption(&e.message)).child(stats_actions(s, p));
        }
        None => {
            page = page.child(p.caption("Refresh to load local statistics."));
        }
    }
    page.child(system_details(s, p))
}

pub(crate) fn strategies(report: &Report, p: Paint) -> El {
    let mut attempts = col().gap(8.0);
    if report.attempts.is_empty() {
        attempts = attempts.child(p.caption("No strategy attempts recorded."));
    }
    for (index, a) in report.attempts.iter().enumerate() {
        let line = format!("{}. {} · {}", index + 1, a.action, a.strategy);
        let outcome = format!(
            "{} of {} completed · {} ms · {}",
            a.completed,
            a.requested,
            a.ms,
            a.explanation().unwrap_or(&a.code)
        );
        attempts = attempts.child(
            col()
                .gap(2.0)
                .child(
                    text(line)
                        .font(p.k.ty.ui_medium)
                        .color(p.k.c.text_base)
                        .wrap(),
                )
                .child(p.caption(&outcome)),
        );
    }
    if report.model_calls > 0 {
        attempts = attempts.child(p.caption(&format!(
            "Model calls: {} · Reported tokens: {} in, {} out · Estimated cost: {}",
            report.model_calls,
            report.input_tokens,
            report.output_tokens,
            cost(report.cost)
        )));
    }
    p.section("Execution strategies", attempts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_exclude_local_names_and_repository_details() {
        let mut settings = Settings::default();
        settings.project_roots.push(r"C:\Sensitive\Code".into());
        settings.repo_aliases.insert(
            "Sensitive".into(),
            "https://github.com/example/private".into(),
        );
        settings.microphone = Some("Sensitive microphone".into());
        let json = diagnostics_json(&settings, true, false, None);
        assert!(!json.contains("Sensitive"));
        assert!(!json.contains("private"));
    }

    #[test]
    fn an_older_request_cannot_overwrite_a_new_refresh() {
        let mut system = System {
            request: 1,
            loading: true,
            ..Default::default()
        };
        system.forget();
        system.request = 2;
        system.loading = true;
        system.complete(
            1,
            vec![("Device".into(), "Old".into())],
            Ok(events::Profile::default()),
        );
        assert!(system.rows.is_empty());
        assert!(system.profile.is_none());
        assert!(system.loading);
    }

    #[test]
    fn rejects_ambiguous_corrections() {
        assert_eq!(
            entry_parts(" open eye = OpenAI "),
            Some(("open eye", "OpenAI"))
        );
        assert_eq!(entry_parts("OpenAI"), Some(("OpenAI", "OpenAI")));
        for invalid in ["", "a= ", "=b", "a=b=c", "a\nb", "\ta"] {
            assert!(entry_parts(invalid).is_none());
        }
    }

    #[test]
    fn missing_prices_and_empty_samples_never_show_spurious_savings() {
        assert_eq!(cost(None), "Unknown");
        assert_ne!(cost(Some(0.000001)), cost(Some(0.0)));
        assert_eq!(success_count(0, 0), "No tasks");
        assert_eq!(estimated_savings(0), "No words");
        for invalid in ["-2", "NaN", "inf", "1e9999"] {
            assert!(rate(invalid).is_none());
        }
        assert_eq!(rate(" 0.125 "), Some(0.125));
    }
}
