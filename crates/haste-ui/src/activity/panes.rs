mod machines;

use super::*;
use crate::settings::{
    controls::{Paint, ACTIVITY, MUSIC, NEXT},
    mercury_height, mercury_slot, sidebar_width,
};
use cards::Card;
use rune::{col, el, icon, row, spacer, text, Color, Cx, El, Icon, ScrollSpec, TextStyle, Tx};
use rune_theme_opencode::icons;

const SECTIONS: [&str; 5] = [
    "Needs you",
    "Working",
    "Status unknown",
    "Recent results",
    "Idle sessions",
];

pub(super) static LAPTOP: Icon = Icon {
    name: "activity-laptop", view: 24.0,
    body: "<path fill='none' stroke='currentColor' stroke-width='1.65' stroke-linecap='round' d='M4 18V6h16v12M1 18h22'/>",
};
pub(super) static SEARCH: Icon = Icon {
    name: "activity-search", view: 24.0,
    body: "<path fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' d='M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0ZM15 15l6 6'/>",
};
pub(super) static FILTER: Icon = Icon {
    name: "activity-filter", view: 24.0,
    body: "<path fill='none' stroke='currentColor' stroke-width='1.7' stroke-linecap='round' d='M3 7h18M5 12h14M8 17h8'/>",
};

pub(crate) fn view(s: &SettingsState, cx: &mut Cx<SettingsState>) -> El {
    let p = Paint::new(cx.env(), s.settings.theme);
    let (width, height) = cx.window_size();
    let available = width - sidebar_width(s);
    let list_width = (available * 0.34).clamp(288.0, 354.0);
    let width = available - list_width;
    let height = height - mercury_height(height);
    let w = &s.workspace;
    let (left, right) = if s.tab == Tab::History {
        (history::list(s, p), history::detail(s, p, width, height))
    } else if w.machines {
        let right = if w.id().is_none() {
            machines::inventory(s, p, width, height)
        } else {
            detail(s, p, width, height)
        };
        (machines::list(s, p), right)
    } else {
        (list(s, p), detail(s, p, width, height))
    };
    let rule = || el().w(p.hair).fill(p.k.c.border_muted).a11y_hidden();
    row()
        .key("workspace")
        .w_full()
        .min_h(0.0)
        .h_full()
        .fill(p.k.c.bg_deep)
        .child(rule())
        .child(col().w(list_width - 2.0 * p.hair).h_full().child(left))
        .child(rule())
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .fill(p.k.c.bg_base)
                .child(col().min_h(0.0).grow(1.0).child(right))
                .child(if w.machines {
                    machines::voice(s, p, cx)
                } else {
                    mercury_slot(s, p, cx)
                }),
        )
}

pub(super) fn button(
    p: Paint,
    label: impl Into<String>,
    press: impl Fn(&mut SettingsState) + 'static,
) -> El {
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

fn tool(
    p: Paint,
    name: &'static str,
    glyph: &'static Icon,
    active: bool,
    act: impl Fn(&mut SettingsState) + 'static,
) -> El {
    button(p, name, act)
        .key(name)
        .help(name)
        .size(36.0, 36.0)
        .px(0.0)
        .center()
        .child(
            icon(glyph, 20.0)
                .color(if active {
                    p.k.c.text_accent
                } else {
                    p.k.c.icon_muted
                })
                .a11y_hidden(),
        )
}

fn list(s: &SettingsState, p: Paint) -> El {
    let w = &s.workspace;
    let header = row()
        .h(72.0)
        .pl(22.0)
        .pr(12.0)
        .center_y()
        .child(title(p, "Activity").font(TextStyle::new(25.0, 620.0).lh(32.0)))
        .child(spacer())
        .child(tool(
            p,
            "Search activity",
            &SEARCH,
            w.search.is_some(),
            |s| {
                let w = &mut s.workspace;
                w.search = w.search.is_none().then(TextEdit::default);
            },
        ))
        .child(tool(
            p,
            "Filter activity",
            &FILTER,
            w.filtering || w.filter.is_some(),
            |s| {
                let w = &mut s.workspace;
                w.filtering = !w.filtering;
                if !w.filtering {
                    w.filter = None;
                }
            },
        ));
    let mut pane = col().h_full().child(header);
    if let Some(edit) = &w.search {
        pane = pane.child(
            col()
                .px(18.0)
                .pb(8.0)
                .child(p.field("Search tasks", edit, |s| {
                    s.workspace.search.as_mut().unwrap()
                })),
        );
    }
    if w.filtering {
        let mut filters = row().flex_wrap().gap(4.0).px(14.0).pb(8.0);
        for (filter, label) in [
            (None, "All"),
            (Some(0), "Needs you"),
            (Some(1), "Working"),
            (Some(2), "Unknown"),
            (Some(3), "Results"),
        ] {
            let choice = button(p, label, move |s| s.workspace.filter = filter)
                .h(29.0)
                .px(8.0)
                .child(p.caption(label));
            filters = filters.child(selected(p, choice, w.filter == filter));
        }
        pane = pane.child(filters);
    }
    let mut body = scroll("work").px(11.0);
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
            let query = w
                .search
                .as_ref()
                .map(|e| e.text.trim().to_lowercase())
                .unwrap_or_default();
            let mut groups: [Vec<Card>; 5] = Default::default();
            for item in &feed.items {
                let index = section(item);
                if index == 4 || w.filter.is_some_and(|f| f != index) {
                    continue;
                }
                let card = Card::new(s, item);
                if card.matches(&query) {
                    groups[index].push(card);
                }
            }
            if groups.iter().all(Vec::is_empty) {
                let empty = if !query.is_empty() || w.filter.is_some() {
                    "No matching activity."
                } else {
                    "New tasks, questions and results will appear here."
                };
                body = body.child(p.caption(empty).padding(12.0));
            }
            for (index, group) in groups.into_iter().enumerate() {
                if group.is_empty() {
                    continue;
                }
                let mut line = group_title(p, SECTIONS[index], group.len(), index == 0)
                    .pl(12.0)
                    .center_y()
                    .h(36.0);
                if index == 3 {
                    line = line.child(spacer()).child(tool(
                        p,
                        "Recent result actions",
                        &icons::OUTLINE_DOTS,
                        w.clearing,
                        |s| s.workspace.clearing = !s.workspace.clearing,
                    ));
                }
                let mut block = col().pb(10.0).gap(2.0).child(line);
                if index == 3 && w.clearing {
                    let keys: Vec<_> = group.iter().map(|c| result_key(c.item)).collect();
                    block = block.child(p.button("Clear shown results from Activity", move |s| {
                        s.dismiss_results(&keys)
                    }));
                }
                let mut previous: Option<bool> = None;
                for card in group {
                    let active = w.id() == Some(&card.item.id);
                    if let Some(was_active) = previous {
                        let mut rule = el().h(p.hair).ml(14.0).mr(14.0).a11y_hidden();
                        if !was_active && !active {
                            rule = rule.fill(p.k.c.border_muted);
                        }
                        block = block.child(rule);
                    }
                    block = block.child(card.row(p, active));
                    previous = Some(active);
                }
                body = body.child(block);
            }
        }
    }
    pane = pane.child(body);
    let mut foot = row()
        .h(36.0)
        .gap(9.0)
        .center_y()
        .child(icon(&LAPTOP, 17.0).color(p.k.c.icon_muted))
        .child(
            text("This Mac")
                .font(TextStyle::new(13.0, 520.0))
                .color(p.k.c.text_muted),
        );
    if w.snapshot()
        .is_some_and(|feed| feed.sources.iter().any(|name| name == "Haste"))
    {
        foot = foot.child(spacer()).child(
            el().size(8.0, 8.0)
                .radius(4.0)
                .fill(p.success())
                .label("Connected"),
        );
    }
    pane.child(col().px(22.0).child(p.divider()).child(foot))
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
        "failed" => Color::srgb(if p.k.dark { 0xffb963 } else { 0x954510 }),
        "waiting" => p.k.c.text_accent,
        "working" => Color::srgb(if p.k.dark { 0x91caff } else { 0x245ca5 }),
        "finished" => p.success(),
        _ => p.k.c.text_muted,
    }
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
        body: "<path fill='currentColor' d='M2 3h20v4h-3v14h-5V7h-4v14H5V7H2Z'/>",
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
        "Spotify" => {
            static MARK: Icon = Icon { name: "spotify-player", view: 24.0,
                body: "<path d='M5.5 9Q12 7 18.5 10.2M6.5 12.4Q12 10.5 17.4 13.6M7.2 15.5Q12 14 16.5 16.6' stroke='currentColor' stroke-width='1.6' fill='none' stroke-linecap='round'/>" };
            let black = Color::srgb(0x020203);
            return frame.fill(black).child(
                el().size(size * 0.82, size * 0.82)
                    .radius(size * 0.41)
                    .fill(Color::srgb(0x1ed760))
                    .center()
                    .child(icon(&MARK, size * 0.9).color(black).a11y_hidden()),
            );
        }
        "Apple Music" => (0xf73456, 0xffffff, Some(&MUSIC)),
        "OMP" => (0x432247, 0xd2b3ef, Some(&OMP)),
        "Claude Code" | "Claude" => (0x533521, 0xffb979, Some(&CLAUDE)),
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
        .linear_gradient(
            2.55,
            [
                (0.0, Color::srgb(fg).alpha(0.33)),
                (0.65, Color::srgb(fg).alpha(0.0)),
                (1.0, Color::srgb(0x000000).alpha(0.28)),
            ],
        )
        .border(0.8, Color::WHITE.alpha(0.14))
        .child(mark.color(Color::srgb(fg)).a11y_hidden())
}

fn detail(s: &SettingsState, p: Paint, width: f32, height: f32) -> El {
    let w = &s.workspace;
    let margin = ((width - 390.0) * 0.15).clamp(22.0, 42.0);
    let mut body = scroll(&format!("detail-{}", w.id().unwrap_or_default())).px(margin);
    let Some(item) = w.item() else {
        if let Some(id) = w.id() {
            body = body
                .pt(45.0)
                .gap(12.0)
                .child(title(p, "Session unavailable"))
                .child(p.caption("Nothing will be sent to another session."));
            return work::outcome(w, p, id, body);
        }
        return col()
            .grow(1.0)
            .center()
            .gap(12.0)
            .child(icon(&ACTIVITY, 30.0).color(p.k.c.icon_muted))
            .child(heading(p, "Select a task to see its details"));
    };
    let card = Card::new(s, item);
    let crumb = item.project.as_deref().unwrap_or(card.app);
    let mut header = row()
        .h(72.0)
        .center_y()
        .gap(8.0)
        .child(if w.machines {
            button(p, "Back to machine", |s| s.workspace.select(None))
                .px(0.)
                .h(34.)
                .child(
                    text(w.machine.name())
                        .font(p.k.ty.ui_medium)
                        .max_w(150.)
                        .truncate()
                        .color(p.k.c.text_accent),
                )
        } else {
            text("Activity")
                .font(TextStyle::new(14.0, 500.0))
                .color(p.k.c.text_muted)
        })
        .child(icon(&NEXT, 15.0).color(p.k.c.icon_muted).a11y_hidden())
        .child(
            text(crumb)
                .font(TextStyle::new(14.0, 540.0))
                .color(p.k.c.text_base)
                .min_w(0.0)
                .truncate(),
        )
        .child(spacer())
        .child(tool(p, "Task actions", &icons::OUTLINE_DOTS, w.more, |s| {
            s.workspace.more = !s.workspace.more
        }));
    if w.more {
        let id = item.id.clone();
        let revision = item.revision.clone();
        let mut options = row().gap(8.0).flex_wrap();
        if dismissible(item) {
            let key = result_key(item);
            options = options
                .child(p.button("Dismiss from Activity", move |s| s.dismiss_results(&[key])));
        }
        options = options.child(p.button("Copy details", move |s| {
            let Some(i) = s
                .workspace
                .item()
                .filter(|i| i.id == id && i.revision == revision)
            else {
                return;
            };
            let card = Card::new(s, i);
            let message = format!(
                "{}\n{}",
                card.title(),
                card.entry.map_or(i.detail.as_str(), |e| e.summary.as_str())
            );
            s.notice = Some(match haste_core::clipboard::copy_text(&message) {
                Ok(_) => "Copied task details.".into(),
                Err(e) => e.message,
            });
            s.workspace.more = false;
        }));
        header = col().child(header).child(options);
    }
    body = body.child(header);
    if let Some(note) = &s.notice {
        body = body.child(p.notice(note));
    }
    if is_simple(item) {
        body.child(simple(s, p, card, height))
    } else {
        body.child(
            work::content(s, p, item, width - 2.0 * margin).pt(if height < 540.0 {
                8.0
            } else {
                30.0
            }),
        )
    }
}

pub(super) fn is_simple(item: &Item) -> bool {
    item.source == "Haste"
        && dismissible(item)
        && item.workers.is_empty()
        && item.available_action().is_none()
}

pub(super) fn simple(s: &SettingsState, p: Paint, card: Card, height: f32) -> El {
    let k = p.k;
    let item = card.item;
    let summary = if card.player.is_some() {
        "Playback paused"
    } else {
        card.entry
            .map(|e| e.summary.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&item.detail)
    };
    let home = s.tab == Tab::Home;
    let compact = home || height < 540.0;
    let mut result = col()
        .min_h(if home {
            height
        } else {
            (height - 128.0).max(0.0)
        })
        .center()
        .child(tile(card.app, if compact { 64.0 } else { 84.0 }))
        .child(
            text(summary)
                .font(
                    TextStyle::new(
                        if summary.chars().nth(90).is_some() {
                            21.0
                        } else if home {
                            25.0
                        } else {
                            31.0
                        },
                        610.0,
                    )
                    .tracking(-0.6),
                )
                .color(k.c.text_base)
                .align(rune::Align::Center)
                .wrap_anywhere()
                .selectable(true)
                .pt(if compact { 16.0 } else { 28.0 }),
        )
        .child(
            text(if home {
                format!("{}  ·  This Mac", card.app)
            } else if item.updated_ms == 0 {
                "This Mac".into()
            } else {
                format!("This Mac  ·  {}", cards::age(item))
            })
            .font(TextStyle::new(15.5, 455.0).lh(22.0))
            .color(k.c.text_muted)
            .pt(12.0),
        );
    let id = item.id.clone();
    let revision = item.revision.clone();
    if let Some(player) = card.player {
        if let Some(status) = s.workspace.playback.get(&id) {
            let note = match status {
                None => "Resuming…",
                Some(Ok(note) | Err(note)) => note,
            };
            result = result.child(p.caption(note).wrap_anywhere().pt(18.0).role("status"));
            if !matches!(status, Some(Err(_))) {
                return result;
            }
        }
        static PLAY: Icon = Icon {
            name: "activity-play",
            view: 24.0,
            body: "<path fill='currentColor' d='M5 3q0-2 2-1l15 9q2 1 0 2L7 22q-2 1-2-1Z'/>",
        };
        result = result.child(
            button(p, "Resume", move |s| {
                if s.preview
                    || !matches!(s.tab, Tab::Activity | Tab::Home)
                    || s.mercury.recording.is_some()
                    || !s.workspace.item().is_some_and(|i| {
                        i.id == id
                            && i.revision == revision
                            && Card::new(s, i).player == Some(player)
                    })
                    || matches!(s.workspace.playback.get(&id), Some(None | Some(Ok(_))))
                {
                    return;
                }
                s.workspace.playback.insert(id.clone(), None);
                s.emit(UiAction::ResumePlayback {
                    id: id.clone(),
                    player,
                });
            })
            .mt(if home { 20.0 } else { 34.0 })
            .size(130.0, 42.0)
            .center()
            .fill(k.c.text_accent)
            .hover(k.c.text_accent.alpha(0.86))
            .press(k.c.text_accent.alpha(0.72))
            .child(icon(&PLAY, 17.0).color(k.c.bg_base))
            .child(
                text("Resume")
                    .font(TextStyle::new(14.0, 580.0))
                    .color(k.c.bg_base),
            ),
        );
    } else if let Some(entry) = card.entry {
        let history = entry.id.clone();
        result = result.child(
            rune_kit::Button::new("Show in History")
                .on_press(move |s: &mut SettingsState, tx: &mut Tx| {
                    s.reveal_command(history.clone());
                    s.navigate(Tab::History);
                    tx.scroll_into_view_in("history-list", history.clone());
                })
                .build(k)
                .mt(28.0),
        );
    }
    result
}
