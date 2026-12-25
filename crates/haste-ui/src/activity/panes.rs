use super::*;
use crate::settings::{
    controls::{Paint, ACTIVITY, MIC, MONITOR, MUSIC, NEXT, PHONE, ROUTE},
    devices::local_time,
};
use haste_core::storage::now_unix_ms;
use rune::{col, el, icon, row, spacer, text, Color, Cx, El, Icon, ScrollSpec, TextStyle, Tx};
use rune_theme_opencode::icons;

const SECTIONS: [&str; 5] = [
    "Needs you",
    "In progress",
    "Status unknown",
    "Recent results",
    "Idle sessions",
];

pub(crate) fn view(s: &SettingsState, cx: &mut Cx<SettingsState>) -> El {
    let p = Paint::new(cx.env(), s.settings.theme);
    let w = &s.workspace;
    let mut counts = [0; 5];
    if let Some(feed) = w.snapshot() {
        for item in &feed.items {
            counts[section(item)] += 1;
        }
    }
    let right = if w.machines && w.id().is_none() {
        inventory(w, p)
    } else {
        detail(s, p)
    };
    row()
        .key("workspace")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .fill(p.k.c.bg_deep)
        .child(list(s, p, counts).grow(44.0).min_w(0.0).max_w(520.0))
        .child(el().w(p.hair).fill(p.k.c.border_muted).a11y_hidden())
        .child(
            col()
                .grow(56.0)
                .min_w(0.0)
                .h_full()
                .fill(p.k.c.bg_base)
                .child(right),
        )
}

fn button(p: Paint, label: impl Into<String>, press: impl Fn(&mut SettingsState) + 'static) -> El {
    row()
        .role("button")
        .label(label)
        .focusable(true)
        .focus_ring(1.5, -1.0, p.k.c.border_focus)
        .radius(9.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .hover(p.k.c.hover)
        .press(p.k.c.pressed)
        .on_press(move |s: &mut SettingsState, _: &mut Tx| press(s))
}

fn selected(p: Paint, entry: El, active: bool) -> El {
    let entry = entry.checked(active);
    if active {
        entry
            .fill(p.k.c.bg_accent.alpha(0.17))
            .border(1.0, p.k.c.text_accent.alpha(0.29))
    } else {
        entry
    }
}

fn title(p: Paint, label: &str) -> El {
    text(label)
        .role("heading")
        .font(TextStyle::new(22.0, 660.0).lh(29.0))
        .color(p.k.c.text_base)
        .wrap_anywhere()
}

fn heading(p: Paint, name: &str) -> El {
    text(name)
        .role("heading")
        .font(TextStyle::new(14.0, 620.0).lh(20.0))
        .color(p.k.c.text_base)
}

fn group_title(p: Paint, name: &str, count: usize, highlight: bool) -> El {
    let color = if highlight {
        p.k.c.text_accent
    } else {
        p.k.c.text_muted
    };
    row()
        .center_y()
        .gap(8.0)
        .child(heading(p, name).color(color))
        .child(
            text(count.to_string())
                .font(TextStyle::new(12.0, 580.0).lh(16.0))
                .color(color)
                .px(7.0)
                .py(2.0)
                .radius(10.0)
                .fill(color.alpha(0.1)),
        )
}

fn scroll(key: &str) -> El {
    col()
        .key(key)
        .min_h(0.0)
        .grow(1.0)
        .pb(24.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
}

fn list(s: &SettingsState, p: Paint, counts: [usize; 5]) -> El {
    let w = &s.workspace;
    let mut header = row()
        .h(72.0)
        .px(24.0)
        .center_y()
        .child(title(p, if w.machines { "Machines" } else { "Activity" }));
    if s.preview {
        header = header.child(spacer()).child(p.caption("Preview"));
    }
    let mut body = scroll(if w.machines { "sessions" } else { "work" }).px(12.0);
    if w.machines {
        body = body.child(machine_controls(s, p));
    }
    match &w.feed {
        None => body = body.child(p.caption("Checking this Mac…").padding(12.0)),
        Some(Err(message)) => body = body.child(p.caption(message).role("status").padding(12.0)),
        Some(Ok(feed)) => {
            if !feed.unavailable.is_empty() {
                body = body.child(
                    p.caption(&format!("Unavailable: {}", feed.unavailable.join(", ")))
                        .role("status")
                        .padding(12.0),
                );
            }
            let today = local_time(now_unix_ms() / 1000);
            if w.machines {
                body = body.child(session_group(w, p, feed, 4, counts[4], &today));
                if counts[4] == 0 {
                    body = body.child(p.caption("No idle sessions on this Mac.").px(12.0));
                }
            } else if counts[..4].iter().all(|&n| n == 0) {
                body = body.child(
                    col()
                        .gap(6.0)
                        .padding(12.0)
                        .child(heading(p, "No recent activity"))
                        .child(p.caption("New tasks, questions and results will appear here.")),
                );
                if counts[4] > 0 {
                    body = body.child(p.caption("Find idle sessions in Machines.").px(12.0));
                }
            } else {
                for (index, count) in counts.into_iter().take(4).enumerate() {
                    if count > 0 {
                        body = body.child(session_group(w, p, feed, index, count, &today));
                    }
                }
            }
        }
    }
    col().h_full().child(header).child(body)
}

fn session_group(
    w: &Workspace,
    p: Paint,
    feed: &Feed,
    index: usize,
    count: usize,
    today: &str,
) -> El {
    let mut group = col().pb(14.0).gap(3.0).child(
        group_title(p, SECTIONS[index], count, index == 0)
            .px(12.0)
            .py(7.0),
    );
    for item in feed.items.iter().filter(|item| section(item) == index) {
        group = group.child(work_row(p, item, w.id() == Some(&item.id), today));
    }
    group
}

pub(super) fn status(state: &str) -> &'static str {
    match state {
        "waiting" => "Needs you",
        "working" => "Working",
        "failed" => "Failed",
        "finished" => "Finished",
        "cancelled" => "Cancelled",
        "idle" => "Idle",
        _ => "Status unknown",
    }
}

pub(super) fn ink(p: Paint, state: &str) -> Color {
    match state {
        "failed" => p.k.c.danger.fg,
        "waiting" | "working" => p.k.c.text_accent,
        "finished" => p.success(),
        _ => p.k.c.text_muted,
    }
}

fn state_label(p: Paint, state: &str) -> El {
    let glyph = match state {
        "working" => &ACTIVITY,
        "waiting" => &icons::SPEECH_BUBBLE,
        "finished" => &icons::CIRCLE_CHECK,
        "cancelled" => &icons::CIRCLE_BAN_SIGN,
        "idle" => &icons::OUTLINE_DOTS,
        _ => &icons::CIRCLE_EXCLAMATION,
    };
    let color = ink(p, state);
    row()
        .center_y()
        .gap(5.0)
        .child(icon(glyph, 15.0).color(color).a11y_hidden())
        .child(
            text(status(state))
                .font(TextStyle::new(12.5, 545.0).lh(18.0))
                .color(color),
        )
}

pub(super) fn identity(item: &Item) -> &str {
    if item.harness.is_empty() {
        &item.source
    } else {
        &item.harness
    }
}

pub(super) fn tile(name: &str, size: f32) -> El {
    static OMP: Icon = Icon {
        name: "haste-omp",
        view: 24.0,
        body:
            "<path fill='currentColor' d='M1 7 4 3h19l-3 4h-2v10h4l-3 4h-5V7h-4v11l-3 3H2l4-5V7Z'/>",
    };
    static CLAUDE: Icon = Icon {
        name: "haste-claude",
        view: 24.0,
        body: "<path fill='currentColor' d='M10.8 1h2.4l-.4 7.5 4.1-6.2 1.8 1.2-4.4 6 7.1-3.3.9 2.1-7.2 2.9 7.9.4-.2 2.3-7.7-1 6.2 4.7-1.4 1.9-5.9-5.1 3.1 7.1-2.3.9-2.4-7.2-.7 7.8-2.3-.2 1.1-7.9-4.9 6.3-1.7-1.5 5.2-6.1-7.4 3.3-.8-2.2 7.6-2.7-7.4-.7.2-2.3 7.7 1.4-6-4.9 1.6-1.8 5.9 5.5Z'/>",
    };
    static OPEN: Icon = Icon {
        name: "haste-opencode",
        view: 24.0,
        body: "<path fill='currentColor' fill-rule='evenodd' d='M3 2h18v20H3ZM7 6v12h10V6Z'/><path fill='currentColor' opacity='.45' d='M7 10h10v8H7Z'/>",
    };
    static CODEX: Icon = Icon {
        name: "haste-codex",
        view: 24.0,
        body: "<path fill='none' stroke='currentColor' stroke-linecap='round' stroke-linejoin='round' stroke-width='2' d='M6 19a5 5 0 0 1-1-10 7 7 0 0 1 13.6.5A4.8 4.8 0 0 1 18 19ZM8 10l3 3-3 3m5-1h3'/>",
    };
    let frame = el()
        .size(size, size)
        .radius(size * 0.28)
        .center()
        .role("img")
        .label(name);
    let (bg, fg, glyph) = match name {
        "Haste" => return frame.pixels(&crate::icons::app_icon_pixels()),
        "OMP" => (0x432957, 0xf5acff, Some(&OMP)),
        "Claude Code" | "Claude" => (0x522d22, 0xff956e, Some(&CLAUDE)),
        "OpenCode" => (0x343439, 0xf6f6f8, Some(&OPEN)),
        "Codex" => (0x1b3a60, 0x9bd9ff, Some(&CODEX)),
        "Compi" => (0x243719, 0xbcf874, Some(&icons::TERMINAL_ACTIVE)),
        "Terminal" => (0x25272b, 0xedf4ff, Some(&icons::TERMINAL)),
        "Pi" => (0x223e3c, 0x94ebe0, None),
        _ => (0x333347, 0xd6d5e8, None),
    };
    let mark = match glyph {
        Some(symbol) => icon(symbol, size * 0.69),
        None => {
            let initial = if name == "Pi" { "π" } else { name };
            text(initial.chars().take(1).collect::<String>())
                .font(TextStyle::new(size * 0.54, 700.0).lh(size * 0.72))
        }
    };
    frame
        .fill(Color::srgb(bg))
        .border(0.8, Color::WHITE.alpha(0.14))
        .child(mark.color(Color::srgb(fg)).a11y_hidden())
}

fn work_row(p: Paint, item: &Item, active: bool, today: &str) -> El {
    let id = item.id.clone();
    let name = identity(item);
    let mut top = row().center_y().gap(8.0).child(
        text(item.title.as_str())
            .font(TextStyle::new(14.5, 610.0).lh(20.0))
            .color(p.k.c.text_base)
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
    );
    if item.updated_ms != 0 {
        let stamp = local_time(item.updated_ms / 1000);
        let short = match stamp.split_once(" at ") {
            Some((date, time)) if today.starts_with(date) => time,
            Some((date, _)) => date,
            None => &stamp,
        };
        top = top.child(
            text(short)
                .font(TextStyle::new(12.0, 460.0).lh(17.0))
                .color(p.k.c.text_muted),
        );
    }
    let mut meta = name.to_owned();
    if let Some(project) = item.project.as_deref().filter(|project| *project != name) {
        meta.push_str(" · ");
        meta.push_str(project);
    } else if name != item.source {
        meta.push_str(" · ");
        meta.push_str(&item.source);
    }
    let entry = button(
        p,
        format!("{}, {meta}, {}", item.title, status(&item.state)),
        move |s| s.workspace.select(Some(id.clone())),
    )
    .key(format!("work-{}", item.id))
    .h(68.0)
    .gap(12.0)
    .child(tile(name, 38.0))
    .child(
        col().grow(1.0).min_w(0.0).gap(5.0).child(top).child(
            row()
                .center_y()
                .gap(8.0)
                .child(
                    text(meta)
                        .font(TextStyle::new(12.5, 455.0).lh(18.0))
                        .color(p.k.c.text_muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(state_label(p, &item.state)),
        ),
    );
    selected(p, entry, active)
}

fn detail(s: &SettingsState, p: Paint) -> El {
    let w = &s.workspace;
    let mut body = scroll(&format!("detail-{}", w.id().unwrap_or_default()))
        .px(24.0)
        .pt(24.0)
        .gap(18.0);
    let Some(item) = w.item() else {
        if let Some(id) = w.id() {
            body = body.child(title(p, "Session unavailable"))
                .child(p.caption("The original session isn’t available. Nothing will be sent to a different session."));
            return outcome(w, p, id, body);
        }
        return col()
            .grow(1.0)
            .center()
            .gap(10.0)
            .child(icon(&ACTIVITY, 30.0).color(p.k.c.icon_muted).a11y_hidden())
            .child(heading(p, "Select a task to see its details"));
    };
    let name = identity(item);
    let mut who = col().min_w(0.0).grow(1.0).gap(2.0).child(heading(p, name));
    if let Some(model) = &item.model {
        who = who.child(p.caption(model).wrap_anywhere());
    }
    let mut context = row()
        .center_y()
        .gap(6.0)
        .child(icon(&MONITOR, 15.0).color(p.k.c.icon_muted).a11y_hidden())
        .child(p.caption("This Mac"));
    if item.source != name {
        context = context.child(p.caption(&format!("· {}", item.source)));
    }
    if let Some(project) = &item.project {
        context = context
            .child(
                icon(&icons::FOLDER, 15.0)
                    .color(p.k.c.icon_muted)
                    .ml(6.0)
                    .a11y_hidden(),
            )
            .child(p.caption(project).grow(1.0).min_w(0.0).wrap_anywhere());
    }
    body = body
        .child(
            row()
                .center_y()
                .gap(12.0)
                .child(tile(name, 42.0))
                .child(who)
                .child(
                    state_label(p, &item.state)
                        .role("status")
                        .px(9.0)
                        .py(5.0)
                        .radius(14.0)
                        .fill(ink(p, &item.state).alpha(0.1)),
                ),
        )
        .child(col().gap(7.0).child(title(p, &item.title)).child(context));
    let mut summary = p.surface("task-update").padding(16.0).gap(12.0);
    if !item.detail.is_empty() {
        summary = summary.child(
            text(item.detail.as_str())
                .font(TextStyle::new(15.0, 500.0).lh(22.0))
                .color(p.k.c.text_base)
                .wrap_anywhere(),
        );
    }
    if item.updated_ms != 0 {
        summary =
            summary.child(p.caption(&format!("Updated {}", local_time(item.updated_ms / 1000))));
    }
    summary = outcome(w, p, &item.id, summary);
    if !w
        .receipts
        .get(&item.id)
        .is_some_and(|r| r.blocks(&item.revision))
    {
        if s.preview {
            if item.action.as_deref() == Some("answer") {
                for choice in &item.choices {
                    summary = summary.child(
                        answer_label(p, choice)
                            .padding(12.0)
                            .radius(9.0)
                            .fill(p.k.c.layer_02),
                    );
                }
            }
            summary = summary.child(p.caption("Sample data · Replies are off in Preview."));
        } else if item.action.is_some() || item.state == "waiting" {
            summary = summary.child(actions(w, p, item));
        }
    }
    body = body.child(summary);
    if !item.workers.is_empty() {
        let rows = item.workers.iter().map(|worker| {
            let mut role = col().min_w(0.0).grow(1.0).gap(1.0).child(
                text(worker.name.as_str())
                    .font(p.k.ty.ui_medium)
                    .color(p.k.c.text_base)
                    .wrap_anywhere(),
            );
            if let Some(model) = &worker.model {
                role = role.child(p.caption(model).wrap_anywhere());
            }
            row()
                .py(10.0)
                .px(14.0)
                .gap(10.0)
                .center_y()
                .child(
                    icon(&icons::BRANCH, 17.0)
                        .color(p.k.c.icon_muted)
                        .a11y_hidden(),
                )
                .child(role)
                .child(state_label(p, &worker.state))
        });
        body = body.child(
            col()
                .gap(10.0)
                .child(group_title(p, "Workers", item.workers.len(), false))
                .child(p.group("workers", rows)),
        );
    }
    body
}

fn outcome(w: &Workspace, p: Paint, id: &str, mut body: El) -> El {
    let receipt = w.receipts.get(id);
    if let Some(receipt) = receipt {
        let message = match &receipt.result {
            None => "Sending…".into(),
            Some(Ok(note)) => format!("Accepted by source. {note}"),
            Some(Err(note)) if note.starts_with("unknown:") => {
                "Outcome unknown. Check the original session before sending anything else.".into()
            }
            Some(Err(note)) => format!("Not sent. {note}"),
        };
        body = body.child(p.caption(&message).role("status").wrap_anywhere());
    }
    let can_edit = w.item().is_some_and(|i| {
        i.action.as_deref() == Some("follow_up")
            && w.reviewed.as_ref() == Some(&i.revision)
            && !receipt.is_some_and(|r| r.blocks(&i.revision))
    });
    if !can_edit {
        if let Some(edit) = w.drafts.get(id).filter(|e| !e.text.is_empty()) {
            body = body.child(p.caption("Draft on this Mac")).child(
                text(edit.text.as_str())
                    .font(p.k.ty.ui)
                    .color(p.k.c.text_base)
                    .wrap_anywhere(),
            );
        }
    }
    body
}

fn answer_label(p: Paint, choice: &str) -> El {
    text(choice)
        .font(p.k.ty.ui_medium)
        .color(p.k.c.text_base)
        .wrap_anywhere()
}

fn actions(w: &Workspace, p: Paint, item: &Item) -> El {
    let id = item.id.clone();
    let revision = item.revision.clone();
    let mut panel = col().gap(10.0).key(format!("reply-{}-{revision}", id));
    if w.reviewed.as_ref() != Some(&revision)
        || (item.action.as_deref() == Some("follow_up") && !w.drafts.contains_key(&id))
    {
        panel = panel.child(
            p.caption("This session changed while you were viewing it.")
                .role("status"),
        );
        if item.action.is_some() {
            return panel.child(p.button("Review updated actions", move |s| {
                if s.workspace.id() == Some(&id)
                    && s.workspace.item().is_some_and(|i| i.revision == revision)
                {
                    s.workspace.review();
                }
            }));
        }
    }
    match item.action.as_deref() {
        Some("answer") => {
            panel = panel.child(heading(p, "Send an answer"));
            for (index, choice) in item.choices.iter().enumerate() {
                let (id, revision, answer) = (id.clone(), revision.clone(), choice.clone());
                panel = panel.child(
                    button(p, format!("Send answer: {choice}"), move |s| {
                        s.respond(&id, &revision, Some(&answer))
                    })
                    .key(format!("choice-{index}"))
                    .py(13.0)
                    .fill(p.k.c.layer_02)
                    .border(p.hair, p.k.c.border_base)
                    .child(answer_label(p, choice).min_w(0.0).grow(1.0))
                    .child(text("Send").font(p.k.ty.ui_medium).color(p.k.c.text_accent))
                    .child(
                        icon(&icons::ARROW_UP_RIGHT, 16.0)
                            .color(p.k.c.icon_accent)
                            .a11y_hidden(),
                    ),
                );
            }
            panel
        }
        Some("follow_up") => {
            let edit = &w.drafts[&id];
            let target = id.clone();
            let field = rune_kit::TextArea::new(edit)
                .label("Follow-up")
                .placeholder("Ask for a follow-up…")
                .width(None)
                .rows(3)
                .return_inserts_newline(true)
                .on_edit_opt(move |s: &mut SettingsState| {
                    if s.workspace.id() != Some(&target) {
                        return None;
                    }
                    s.workspace.drafts.get_mut(&target)
                })
                .build(p.k);
            panel = panel.child(heading(p, "Follow up")).child(field);
            if edit.text.len() > 4096 {
                panel.child(p.caption("Shorten the message to 4,096 bytes or fewer."))
            } else if edit.text.trim().is_empty() {
                panel
            } else {
                panel.child(p.button("Send follow-up", move |s| s.respond(&id, &revision, None)))
            }
        }
        _ if item.state == "waiting" && item.source == "Haste" => {
            panel.child(p.caption("Use the Haste pill on this Mac to review this task."))
        }
        _ if item.state == "waiting" => panel.child(p.caption(&format!(
            "Respond in {}. This request can’t be answered here.",
            item.source
        ))),
        _ => panel,
    }
}

fn machine_controls(s: &SettingsState, p: Paint) -> El {
    let w = &s.workspace;
    let mut info = col()
        .min_w(0.0)
        .grow(1.0)
        .gap(3.0)
        .child(heading(p, "This Mac"));
    if let Some(Ok(local)) = &w.local {
        let windows: usize = local.apps.iter().map(|(_, count)| count).sum();
        info = info.child(p.caption(&format!(
            "{} · {}",
            quantity(local.apps.len(), "app"),
            quantity(windows, "window"),
        )));
    }
    let mac = button(p, "Machine details", |s| s.workspace.select(None))
        .h(72.0)
        .child(icon(&MONITOR, 31.0).color(p.k.c.icon_accent).a11y_hidden())
        .child(info)
        .child(icon(&NEXT, 15.0).color(p.k.c.icon_muted).a11y_hidden());
    let link = |glyph: &'static Icon, label: &'static str, tab: Tab| {
        button(p, label, move |s| s.navigate(tab))
            .key(label)
            .h(43.0)
            .child(icon(glyph, 17.0).color(p.k.c.icon_base).a11y_hidden())
            .child(text(label).font(p.k.ty.ui_medium).color(p.k.c.text_base))
            .child(spacer())
            .child(icon(&NEXT, 14.0).color(p.k.c.icon_muted).a11y_hidden())
    };
    let remote = &s.remote;
    let phone = if remote.error.is_some() {
        "Check sharing"
    } else if !remote.enabled {
        "Sharing off"
    } else if let Some(device) = &remote.device {
        if device.connected {
            "Connected"
        } else {
            "Disconnected"
        }
    } else if remote.pairing {
        "Pairing…"
    } else {
        "Not paired"
    };
    col()
        .pb(14.0)
        .child(selected(p, mac, w.id().is_none()))
        .child(heading(p, "Controls").px(12.0).pt(22.0).pb(8.0))
        .child(
            p.surface("machine-controls")
                .child(
                    button(p, "iPhone sharing", |s| s.navigate(Tab::Devices))
                        .h(43.0)
                        .child(icon(&PHONE, 17.0).color(p.k.c.icon_base).a11y_hidden())
                        .child(p.value("iPhone sharing"))
                        .child(spacer())
                        .child(p.caption(phone))
                        .child(icon(&NEXT, 14.0).color(p.k.c.icon_muted).a11y_hidden()),
                )
                .child(link(&MIC, "Voice & microphone", Tab::Voice))
                .child(link(&MUSIC, "Media playback", Tab::Media))
                .child(link(
                    &icons::SHIELD,
                    "Privacy & excluded apps",
                    Tab::Privacy,
                )),
        )
}

fn quantity(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

fn inventory(w: &Workspace, p: Paint) -> El {
    let mut pane = col()
        .grow(1.0)
        .min_h(0.0)
        .px(22.0)
        .pt(22.0)
        .gap(10.0)
        .child(title(p, "This Mac"))
        .child(p.caption("Local inventory · Not shared by View Activity"));
    if let Some(feed) = w.snapshot() {
        if !feed.sources.is_empty() {
            pane = pane.child(
                row()
                    .center_y()
                    .gap(7.0)
                    .child(icon(&ROUTE, 15.0).color(p.k.c.icon_muted).a11y_hidden())
                    .child(p.caption(&format!("Activity sources: {}", feed.sources.join(", ")))),
            );
        }
    }
    let local = match w.local.as_ref() {
        None => return pane.child(p.caption("Checking apps and terminals…")),
        Some(Err(message)) => return pane.child(p.caption(message).role("status")),
        Some(Ok(local)) => local,
    };
    let mut shortcuts = row().gap(7.0).pt(6.0);
    for (key, label, count) in [
        ("apps", "Apps", local.apps.len()),
        ("terminals", "Terminals", local.terminals.len()),
        ("agents", "Agents", local.agents.len()),
    ] {
        shortcuts = shortcuts.child(
            row()
                .key(format!("jump-{key}"))
                .role("button")
                .label(format!("Show {label}, {count}"))
                .focusable(true)
                .focus_ring(1.5, -1.0, p.k.c.border_focus)
                .grow(1.0)
                .min_w(0.0)
                .h(42.0)
                .gap(6.0)
                .center()
                .radius(10.0)
                .fill(p.k.c.layer_02)
                .hover(p.k.c.hover)
                .press(p.k.c.pressed)
                .on_press(move |_: &mut SettingsState, tx: &mut Tx| {
                    tx.scroll_center_in("local-inventory", key);
                })
                .child(
                    text(count.to_string())
                        .font(p.k.ty.ui_medium)
                        .color(p.k.c.text_accent),
                )
                .child(text(label).font(p.k.ty.ui_medium).color(p.k.c.text_base)),
        );
    }
    let mut body = scroll("local-inventory").gap(10.0);
    let section = |key: &'static str, name: &str| heading(p, name).key(key).pt(10.0);
    body = body.child(section("apps", "Apps & windows"));
    if local.apps.is_empty() {
        body = body.child(p.caption("No visible apps."));
    } else {
        let apps = local.apps.iter().map(|(name, count)| {
            row()
                .center_y()
                .px(12.0)
                .py(8.0)
                .gap(10.0)
                .child(tile(name, 26.0))
                .child(p.value(name).min_w(0.0).grow(1.0))
                .child(p.caption(&quantity(*count, "window")))
        });
        body = body.child(p.group("local-apps", apps));
    }
    body = body.child(section("terminals", "Terminals"));
    if local.terminals.is_empty() {
        body = body.child(p.caption("No terminals detected."));
    } else {
        let terminals = local.terminals.iter().map(|line| {
            row()
                .center_y()
                .px(14.0)
                .py(10.0)
                .gap(10.0)
                .child(
                    icon(&icons::TERMINAL, 18.0)
                        .color(p.k.c.icon_base)
                        .a11y_hidden(),
                )
                .child(
                    text(line.as_str())
                        .font(p.k.ty.ui)
                        .color(p.k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap_anywhere(),
                )
        });
        body = body.child(p.group("local-terminals", terminals));
    }
    body = body.child(section("agents", "Agent processes"));
    if local.agents.is_empty() {
        body = body.child(p.caption("No agent processes detected."));
    } else {
        let agents = local.agents.iter().map(|agent| {
            row()
                .center_y()
                .px(12.0)
                .py(8.0)
                .gap(10.0)
                .child(tile(agent.name, 28.0))
                .child(p.value(agent.name).min_w(0.0).grow(1.0))
                .child(p.caption(&format!("PID {}", agent.process.pid)))
        });
        body = body
            .child(p.caption("A process alone doesn’t indicate a live task or allow input."))
            .child(p.group("local-agents", agents));
    }
    pane.child(shortcuts).child(body)
}
