use super::*;
use haste_core::storage::now_unix_ms;
use rune::Color;

pub(super) fn page(s: &SettingsState, p: Paint) -> El {
    let microphone = s.settings.microphone.as_deref().unwrap_or("Automatic");
    let isolation = if s.settings.voice_isolation {
        "Voice Isolation on"
    } else {
        "Voice Isolation off"
    };
    let inputs = row().gap(10.0).child(
        tile(
            p,
            &MIC,
            "Microphone",
            &format!("{microphone} · {isolation}"),
        )
        .on_press(|s: &mut SettingsState, tx: &mut Tx| {
            s.navigate(Tab::Voice);
            tx.scroll_into_view("mic-trigger");
        }),
    );
    #[cfg(target_os = "macos")]
    let inputs = inputs.child(devices(s, p));
    p.page("home")
        .gap(22.0)
        .child(col().gap(10.0).child(pages::voice_card(s, p)).child(inputs))
        .child(p.section("Current tasks", tasks(s, p)))
        .child(recent(s, p))
}

// Keep long device names and transcripts from displacing the trailing controls.
fn line(p: Paint, glyph: &'static Icon, color: Color, title: &str, detail: &str) -> El {
    let k = p.k;
    let mut copy = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(title)
            .font(k.ty.ui_medium)
            .color(k.c.text_base)
            .truncate(),
    );
    if !detail.is_empty() {
        copy = copy.child(
            text(detail)
                .font(TextStyle::new(12.5, 410.0).lh(18.0))
                .color(k.c.text_muted)
                .truncate(),
        );
    }
    row()
        .center_y()
        .min_h(58.0)
        .gap(12.0)
        .px(16.0)
        .child(icon(glyph, 16.0).color(color).a11y_hidden())
        .child(copy)
}

fn link(p: Paint, item: El, label: &str) -> El {
    let k = p.k;
    item.role("button")
        .label(label)
        .focusable(true)
        .focus_ring(1.5, -1.0, k.c.border_focus)
        .radius(12.0)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .child(icon(&NEXT, 14.0).color(k.c.icon_muted).a11y_hidden())
}

fn tile(p: Paint, glyph: &'static Icon, title: &str, detail: &str) -> El {
    let item = line(p, glyph, p.k.c.icon_accent, title, detail);
    link(p, item, title)
        .key(title)
        .w(0.0)
        .grow(1.0)
        .min_h(68.0)
        .fill(p.k.c.layer_01)
}

#[cfg(target_os = "macos")]
fn devices(s: &SettingsState, p: Paint) -> El {
    let status = &s.remote;
    let phone;
    let detail = if status.error.is_some() {
        "Review sharing settings"
    } else if !status.enabled {
        "Sharing off"
    } else if let Some(device) = &status.device {
        let state = if device.connected {
            "Connected"
        } else {
            "Disconnected"
        };
        phone = format!("{state} · {}", device.name);
        &phone
    } else if status.pairing {
        "Pairing iPhone…"
    } else {
        "No iPhone paired"
    };
    tile(p, &PHONE, "iPhone sharing", detail)
        .on_press(|s: &mut SettingsState, _: &mut Tx| s.navigate(Tab::Devices))
}

fn tasks(s: &SettingsState, p: Paint) -> El {
    let k = p.k;
    if s.tasks.is_empty() {
        return p.surface("idle").child(
            row()
                .h(52.0)
                .center_y()
                .px(16.0)
                .gap(12.0)
                .child(icon(&ROUTE, 16.0).color(k.c.icon_muted).a11y_hidden())
                .child(p.caption("No tasks running")),
        );
    }
    p.group(
        "current",
        s.tasks.iter().map(|task| {
            let (status, detail, color) = if let Some(action) = &task.approval {
                (
                    "Needs approval",
                    action.as_str(),
                    Color::srgb(if k.dark { 0xf0c586 } else { 0x895400 }),
                )
            } else if task.paused {
                ("Paused", "", k.c.text_muted)
            } else {
                ("Running", task.activity.as_str(), k.c.text_accent)
            };
            line(p, &ROUTE, color, &task.title, detail)
                .key(task.id.to_string())
                .child(
                    text(status)
                        .font(k.ty.text_xsmall)
                        .color(color)
                        .px(9.0)
                        .py(4.0)
                        .radius(8.0)
                        .fill(color.alpha(0.1)),
                )
        }),
    )
}

fn recent(s: &SettingsState, p: Paint) -> El {
    let heading = row()
        .center_y()
        .child(
            text("Recent activity")
                .role("heading")
                .font(TextStyle::new(14.0, 620.0).lh(20.0))
                .color(p.k.c.text_base),
        )
        .child(spacer())
        .child(p.button("History", |s| s.open_history(false)));
    let section = col().gap(10.0).child(heading);
    if s.history.is_empty() && s.dictations.is_empty() {
        let hint = if s.settings.statistics {
            "Completed tasks and dictation word counts will appear here."
        } else {
            "Your completed tasks will appear here. Dictation statistics are off."
        };
        return section.child(p.surface("empty").padding(16.0).child(p.caption(hint)));
    }

    // Merge the two newest-first stores without copying or sorting the full log.
    let now = now_unix_ms();
    let mut history = s.history.iter().peekable();
    let mut dictations = s.dictations.iter().copied().peekable();
    let rows = std::iter::from_fn(|| {
        if let Some(&(at, words)) = dictations.peek() {
            if history.peek().is_none_or(|e| at > e.timestamp_unix_ms) {
                dictations.next();
                let title = if words == 1 {
                    "1 word dictated".into()
                } else {
                    format!("{words} words dictated")
                };
                let item = line(
                    p,
                    &SPEECH,
                    p.k.c.icon_accent,
                    &title,
                    "Dictation",
                )
                .child(age(p, now, at));
                return Some(
                    link(p, item, &title)
                        .key(format!("dictation-{at}"))
                        .on_press(|s: &mut SettingsState, _: &mut Tx| s.open_history(true)),
                );
            }
        }
        history.next().map(|entry| history_row(p, now, entry))
    });
    section.child(p.group("recent", rows.take(5)))
}

fn history_row(p: Paint, now: u64, e: &HistoryEntry) -> El {
    let (status, color) = match e.status.as_str() {
        "done" => ("Completed", p.success()),
        "cancelled" => ("Cancelled", p.k.c.icon_muted),
        "question" => ("Needs detail", p.k.c.icon_accent),
        "stuck" => ("Stuck", p.k.c.danger.fg),
        "limit" => ("Limit reached", p.k.c.danger.fg),
        "error" => ("Error", p.k.c.danger.fg),
        other => (other, p.k.c.icon_muted),
    };
    let title = pages::history_title(e);
    let summary;
    let detail = if !e.summary.is_empty() && title != e.summary && e.summary != e.status {
        summary = format!("{status} · {}", e.summary);
        &summary
    } else {
        status
    };
    let item = line(p, &ROUTE, color, title, detail).child(age(p, now, e.timestamp_unix_ms));
    let id = e.id.clone();
    link(p, item, title)
        .key(id.as_str())
        .on_press(move |s: &mut SettingsState, tx: &mut Tx| {
            // A previous search must not hide the run the user just picked.
            s.search = TextEdit::default();
            s.selected_history_id = Some(id.clone());
            s.open_history(false);
            tx.scroll_into_view_in("runs", id.as_str());
        })
}

pub(super) fn age_label(now: u64, timestamp: u64) -> String {
    let minutes = now.saturating_sub(timestamp) / 60_000;
    match minutes {
        0 => "Just now".into(),
        1..60 => format!("{minutes}m ago"),
        60..1440 => format!("{}h ago", minutes / 60),
        _ => format!("{}d ago", minutes / 1440),
    }
}

fn age(p: Paint, now: u64, timestamp: u64) -> El {
    text(age_label(now, timestamp))
        .font(p.k.ty.text_xsmall)
        .color(p.k.c.text_faint)
}
