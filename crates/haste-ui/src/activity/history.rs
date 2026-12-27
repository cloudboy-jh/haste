//! Local records only. Dictations never enter the task feed or its command actions.
use super::{
    panes::{self, FILTER, LAPTOP, SEARCH},
    SettingsState, UiAction,
};
use crate::settings::{
    controls::{Paint, MIC, NEXT},
    data,
    pages::history_title,
    skills,
};
use haste_core::{
    clipboard, dictation,
    hotkey::shortcut_label,
    storage::{now_unix_ms, DictationEntry, HistoryEntry},
};
use rune::{
    col, el, icon, row, spacer, text, Align, Color, El, GrowthSpec, Icon, LocalTime, ScrollSpec,
    TextEdit, TextStyle, Tx,
};
use rune_kit::headless::{Segmented, SegmentedItem};
use rune_theme_opencode::icons;
use std::{cell::RefCell, rc::Rc};

const COPY: Icon = Icon {
    name: "history-copy",
    view: 24.0,
    body: "<path fill='none' d='M5 6h7l4 4v11H5ZM9 6V2h7l4 4v11h-4m-4-11v5h4m0-9v5h4' stroke='currentColor' stroke-width='1.6' stroke-linejoin='round'/>",
};
const INSERT: Icon = Icon {
    name: "history-insert",
    view: 24.0,
    body: "<path fill='none' d='M15 5h6m-6 5h6M3 15h18M3 20h18M6.5 5.5v4m-2-2h4M11 7.5a4.5 4.5 0 1 1-9 0 4.5 4.5 0 0 1 9 0Z' stroke='currentColor' stroke-width='1.7' stroke-linecap='round'/>",
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    All,
    Dictation,
    Commands,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Period {
    #[default]
    Anytime,
    Today,
    Week,
}

#[derive(Default)]
pub(super) struct History {
    kind: Kind,
    period: Period,
    search: TextEdit,
    searching: bool,
    filters: bool,
    actions: bool,
    confirm: bool,
    // Pin the first visible record, even before an explicit click. A background
    // refresh may prepend rows while the user is reading a transcript.
    selected: RefCell<Option<String>>,
    sample: Option<(u64, &'static str)>,
}

impl SettingsState {
    pub(crate) fn reveal_command(&mut self, id: String) {
        self.history_filter(false);
        *self.workspace.history.selected.get_mut() = Some(id.clone());
        self.selected_history_id = Some(id);
    }

    pub(crate) fn history_filter(&mut self, dictated: bool) {
        self.close_history();
        self.workspace.history = History {
            kind: if dictated {
                Kind::Dictation
            } else {
                Kind::Commands
            },
            ..Default::default()
        };
    }

    pub(crate) fn close_history(&mut self) {
        dictation::cancel_insert();
        self.workspace.history.actions = false;
        self.workspace.history.confirm = false;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Record {
    Dictation(usize),
    Command(usize),
}

impl Record {
    fn id(self, s: &SettingsState) -> &str {
        match self {
            Self::Dictation(i) => &s.dictated[i].id,
            Self::Command(i) => &s.history[i].id,
        }
    }

    fn timestamp(self, s: &SettingsState) -> u64 {
        match self {
            Self::Dictation(i) => s.dictated[i].timestamp_unix_ms,
            Self::Command(i) => s.history[i].timestamp_unix_ms,
        }
    }

    fn matches(self, s: &SettingsState, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let contains = |value: &str| {
            if value.is_ascii() {
                value
                    .as_bytes()
                    .windows(query.len())
                    .any(|part| part.eq_ignore_ascii_case(query.as_bytes()))
            } else {
                value.to_lowercase().contains(query)
            }
        };
        match self {
            Self::Dictation(i) => {
                let e = &s.dictated[i];
                contains(&e.app) || contains(&e.text)
            }
            Self::Command(i) => {
                let e = &s.history[i];
                [
                    &e.transcript,
                    &e.summary,
                    &e.target_window,
                    &e.model,
                    &e.status,
                ]
                .into_iter()
                .any(|v| contains(v))
                    || e.artifacts
                        .report
                        .attempts
                        .iter()
                        .any(|a| contains(&a.strategy) || contains(&a.action) || contains(&a.code))
            }
        }
    }
}

fn day(ms: u64, local: LocalTime) -> i64 {
    (ms as i64 / 1000 + i64::from(local.offset)).div_euclid(86_400)
}

fn date_label(days_ago: i64, local: LocalTime) -> String {
    match days_ago {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => format!("{:04}-{:02}-{:02}", local.year, local.month, local.day),
    }
}

fn time_label(now: u64, ms: u64, local: LocalTime) -> String {
    if now.checked_sub(ms).is_some_and(|age| age < 60_000) {
        return "Just now".into();
    }
    let hour = (local.hour + 11) % 12 + 1;
    let suffix = if local.hour < 12 { "AM" } else { "PM" };
    format!("{hour}:{:02} {suffix}", local.minute)
}

impl History {
    fn now(&self) -> u64 {
        self.sample.map_or_else(now_unix_ms, |(now, _)| now)
    }

    // Each local store is newest first. Merge indices, not transcripts or artifacts.
    fn records<'a>(&self, s: &'a SettingsState, today: i64) -> impl Iterator<Item = Record> + 'a {
        let mut dictations = (0..s.dictated.len()).map(Record::Dictation).peekable();
        let mut commands = (0..s.history.len()).map(Record::Command).peekable();
        let kind = self.kind;
        let period = self.period;
        let query = self.search.text.trim().to_lowercase();
        std::iter::from_fn(move || match kind {
            Kind::Dictation => dictations.next(),
            Kind::Commands => commands.next(),
            Kind::All => match (dictations.peek(), commands.peek()) {
                (Some(a), Some(b)) if a.timestamp(s) >= b.timestamp(s) => dictations.next(),
                (_, Some(_)) => commands.next(),
                _ => dictations.next(),
            },
        })
        .filter(move |record| {
            if period != Period::Anytime {
                let ms = record.timestamp(s);
                let ago = today - day(ms, LocalTime::at(ms as i64));
                if !(0..if period == Period::Today { 1 } else { 7 }).contains(&ago) {
                    return false;
                }
            }
            record.matches(s, &query)
        })
    }

    fn current(&self, s: &SettingsState, mut rows: impl Iterator<Item = Record>) -> Option<Record> {
        let first = rows.next()?;
        let mut selected = self.selected.borrow_mut();
        if let Some(id) = selected.as_deref() {
            if id == first.id(s) {
                return Some(first);
            }
            if let Some(record) = rows.find(|entry| entry.id(s) == id) {
                return Some(record);
            }
        }
        *selected = Some(first.id(s).to_owned());
        Some(first)
    }
}

fn tool(p: Paint, label: &'static str, glyph: &'static Icon, active: bool) -> El {
    let c = &p.k.c;
    row()
        .key(label)
        .size(34.0, 34.0)
        .center()
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .focus_ring(1.5, -1.0, c.border_focus)
        .radius(9.0)
        .hover(c.hover)
        .press(c.pressed)
        .child(
            icon(glyph, 19.0)
                .color(if active { c.text_accent } else { c.text_muted })
                .a11y_hidden(),
        )
}

fn segments(
    p: Paint,
    label: &'static str,
    names: [&'static str; 3],
    selected: usize,
    choose: fn(&mut History, usize),
) -> El {
    let c = &p.k.c;
    let rail = if p.k.dark { c.layer_01 } else { c.layer_03 };
    let thumb = if p.k.dark { c.layer_03 } else { c.bg_base };
    Segmented::new(label)
        .label(label)
        .selected(selected)
        .container(row().padding(2.0).h(36.0).radius(10.0).fill(rail))
        .items(names.map(|name| SegmentedItem::new(name, name)))
        .render_item(move |item| {
            let c = &p.k.c;
            let tab = row()
                .grow(1.0)
                .min_w(0.0)
                .center()
                .radius(8.0)
                .focus_ring(1.5, -1.0, c.border_focus)
                .child(
                    text(item.label)
                        .font(
                            TextStyle::new(13.0, if item.selected { 590.0 } else { 440.0 })
                                .lh(18.0),
                        )
                        .color(if item.selected {
                            c.text_base
                        } else {
                            c.text_muted
                        })
                        .truncate()
                        .a11y_hidden(),
                );
            if item.selected {
                tab.fill(thumb)
            } else {
                tab.hover(c.hover)
            }
        })
        .on_select(move |s: &mut SettingsState, i, _| {
            s.close_history();
            choose(&mut s.workspace.history, i);
        })
        .build()
}

fn controls(s: &SettingsState, p: Paint) -> El {
    let h = &s.workspace.history;
    let search = if h.searching {
        "Close search"
    } else {
        "Search history"
    };
    let mut header = row()
        .h(72.0)
        .center_y()
        .pl(22.0)
        .pr(12.0)
        .gap(5.0)
        .child(
            text("History")
                .font(TextStyle::new(25.0, 620.0).lh(32.0))
                .color(p.k.c.text_base)
                .role("heading"),
        )
        .child(spacer())
        .child(tool(p, search, &SEARCH, h.searching).on_press(
            |s: &mut SettingsState, tx: &mut Tx| {
                s.close_history();
                let h = &mut s.workspace.history;
                h.searching = !h.searching;
                if h.searching {
                    tx.focus("history-query", true);
                } else {
                    h.search = TextEdit::default();
                    tx.return_focus("Search history", true);
                }
            },
        ))
        .child(
            tool(
                p,
                "Filter history",
                &FILTER,
                h.filters || h.period != Period::Anytime,
            )
            .on_press(|s: &mut SettingsState, _: &mut Tx| {
                s.workspace.history.filters ^= true;
            }),
        );
    if h.searching {
        let field = rune_kit::TextInput::new(&h.search)
            .label("Search history")
            .placeholder("Search history")
            .width(None)
            .clear_button()
            .on_edit(|s: &mut SettingsState| &mut s.workspace.history.search)
            .on_change(|s: &mut SettingsState, _: &mut Tx| s.close_history())
            .build(p.k)
            .key("history-query");
        header = col()
            .child(header)
            .child(col().px(23.0).pb(6.0).child(field));
    }
    let mut filters = col().px(23.0).pt(6.0).gap(8.0).child(segments(
        p,
        "History type",
        ["All", "Dictation", "Commands"],
        h.kind as usize,
        |h, i| h.kind = [Kind::All, Kind::Dictation, Kind::Commands][i],
    ));
    if h.filters {
        filters = filters.child(segments(
            p,
            "History dates",
            ["Any time", "Today", "Last 7 days"],
            h.period as usize,
            |h, i| h.period = [Period::Anytime, Period::Today, Period::Week][i],
        ));
    }
    col().child(header).child(filters)
}

// Notes' folded yellow binding, perforation and ruled paper at both tile sizes.
fn app_icon(app: &str, size: f32, p: Paint) -> El {
    if app.is_empty() {
        return icon(&MIC, size).color(p.k.c.text_muted).a11y_hidden();
    }
    if !app.eq_ignore_ascii_case("Notes") {
        return panes::tile(app, size);
    }
    let paper = Color::srgb(0xadadb1);
    let mut perforation = row().px(size * 0.06).justify_between();
    for _ in 0..15 {
        perforation = perforation.child(el().size(size * 0.026, size * 0.018).fill(paper));
    }
    let rule = || {
        el().h((size * 0.016).max(p.hair))
            .fill(paper)
            .ml(size * 0.13)
            .mr(size * 0.13)
    };
    col()
        .size(size, size)
        .radius(size * 0.26)
        .linear_gradient(
            std::f32::consts::PI,
            [
                (0.0, Color::srgb(0xffd313)),
                (0.245, Color::srgb(0xffdf48)),
                (0.25, Color::WHITE),
                (1.0, Color::srgb(0xebebeb)),
            ],
        )
        .border(p.hair, Color::srgb(0x999999).alpha(0.24))
        .pt(size * 0.27)
        .gap(size * 0.22)
        .child(perforation)
        .child(rule())
        .child(rule())
        .a11y_hidden()
}

fn item(s: &SettingsState, p: Paint, entry: Record, time: String, selected: bool) -> El {
    let c = &p.k.c;
    let (name, words, tile) = match entry {
        Record::Dictation(i) => {
            let e = &s.dictated[i];
            let app = if e.app.is_empty() {
                "Dictation"
            } else {
                e.app.as_str()
            };
            let name = if e.inserted {
                app.to_owned()
            } else {
                format!("{app} · Not inserted")
            };
            (name, e.text.as_str(), app_icon(&e.app, 22.0, p))
        }
        Record::Command(i) => {
            let e = &s.history[i];
            (
                format!("Command · {}", e.status),
                history_title(e),
                panes::tile("Haste", 22.0),
            )
        }
    };
    let id = entry.id(s).to_owned();
    let item = col()
        .role("button")
        .label(words)
        .checked(selected)
        .focusable(true)
        .focus_ring(1.5, -1.0, c.border_focus)
        .radius(15.0)
        .hover(c.hover)
        .press(c.pressed)
        .px(14.0)
        .pt(13.0)
        .pb(15.0)
        .gap(8.0)
        .on_press(move |s: &mut SettingsState, _: &mut Tx| {
            s.close_history();
            *s.workspace.history.selected.get_mut() = Some(id.clone());
            if matches!(entry, Record::Command(_)) {
                s.selected_history_id = Some(id.clone());
            }
        })
        .child(
            row()
                .gap(9.0)
                .center_y()
                .child(tile)
                .child(
                    text(name)
                        .font(TextStyle::new(13.5, 580.0).lh(19.0))
                        .color(c.text_base)
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    text(time)
                        .font(TextStyle::new(12.5, 430.0).lh(18.0))
                        .color(c.text_muted),
                ),
        )
        .child(
            text(words)
                .font(TextStyle::new(14.5, 440.0).lh(20.0))
                .color(c.text_base)
                .wrap_anywhere()
                .max_lines(2),
        );
    if selected {
        item.fill(c.bg_accent.alpha(if p.k.dark { 0.17 } else { 0.105 }))
            .border(1.0, c.text_accent.alpha(if p.k.dark { 0.32 } else { 0.25 }))
    } else {
        item
    }
}

fn scroll(key: &str) -> El {
    col().key(key).grow(1.0).min_h(0.0).scroll(ScrollSpec {
        stick_bottom: false,
    })
}

pub(super) fn list(s: &SettingsState, p: Paint) -> El {
    let h = &s.workspace.history;
    let c = &p.k.c;
    let now = h.now();
    let today = day(now, LocalTime::at(now as i64));
    let rows = Rc::new(h.records(s, today).collect::<Vec<_>>());
    let body = if let Some(selected) = h.current(s, rows.iter().copied()) {
        let keys = Rc::clone(&rows);
        col()
            .key("history-rows")
            .growth(GrowthSpec::default())
            .virtual_rows(
                rows.len(),
                104.0,
                move |s: &SettingsState, i| keys[i].id(s).into(),
                move |s: &SettingsState, i| {
                    let entry = rows[i];
                    let ms = entry.timestamp(s);
                    let local = LocalTime::at(ms as i64);
                    let date = day(ms, local);
                    let group = i == 0 || {
                        let prev = rows[i - 1].timestamp(s);
                        date != day(prev, LocalTime::at(prev as i64))
                    };
                    let c = &p.k.c;
                    let before = if group {
                        text(date_label(today - date, local))
                            .font(TextStyle::new(14.0, 570.0).lh(20.0))
                            .color(c.text_muted)
                            .role("heading")
                            .px(11.0)
                            .pt(if i == 0 { 24.0 } else { 18.0 })
                            .pb(14.0)
                    } else if entry != selected && rows[i - 1] != selected {
                        col()
                            .h(6.0)
                            .px(11.0)
                            .justify_center()
                            .child(el().h(p.hair).fill(c.border_muted).a11y_hidden())
                    } else {
                        el().h(6.0)
                    };
                    col().child(before).child(item(
                        s,
                        p,
                        entry,
                        time_label(now, ms, local),
                        entry == selected,
                    ))
                },
            )
    } else {
        p.caption(
            if !h.search.text.is_empty() || h.period != Period::Anytime {
                "No matching records."
            } else {
                match h.kind {
                    Kind::All => "No local history yet.",
                    Kind::Dictation => "No dictations yet.",
                    Kind::Commands => "No commands yet.",
                }
            },
        )
        .px(11.0)
        .pt(22.0)
    };
    col()
        .h_full()
        .fill(c.bg_deep)
        .child(controls(s, p))
        .child(
            scroll("history-list")
                .role("list")
                .focus_group()
                .px(12.0)
                .pb(15.0)
                .child(body),
        )
        .child(
            col()
                .px(23.0)
                .child(el().h(p.hair).fill(c.border_muted).a11y_hidden())
                .child(
                    row()
                        .center_y()
                        .gap(9.0)
                        .h(36.0)
                        .child(icon(&LAPTOP, 17.0).color(c.icon_muted).a11y_hidden())
                        .child(
                            text("On this Mac only")
                                .font(TextStyle::new(12.5, 430.0).lh(17.0))
                                .color(c.text_muted),
                        ),
                ),
        )
}

fn management(s: &SettingsState, p: Paint, entry: Record) -> El {
    let dictated = matches!(entry, Record::Dictation(_));
    let mut body = col().gap(8.0).pb(12.0);
    let buttons = row().gap(8.0).flex_wrap();
    if s.workspace.history.confirm {
        body = body.child(p.caption(if dictated {
            "Delete all dictations on this Mac? This also forgets the last dictation."
        } else {
            "Delete all command history and artifact details on this Mac?"
        }));
        return body.child(
            buttons
                .child(p.button("Cancel", |s| s.workspace.history.confirm = false))
                .child(p.button(
                    if dictated {
                        "Delete all"
                    } else {
                        "Delete all runs"
                    },
                    move |s| {
                        s.close_history();
                        s.emit(if dictated {
                            UiAction::ClearDictations
                        } else {
                            UiAction::ClearHistory
                        });
                    },
                )),
        );
    }
    let id = entry.id(s).to_owned();
    let buttons = buttons.child(p.button("Delete", move |s| {
        s.close_history();
        s.emit(if dictated {
            UiAction::DeleteDictation(id.clone())
        } else {
            UiAction::DeleteHistory(id.clone())
        });
    }));
    let buttons = if dictated {
        buttons.child(p.button("Export dictation", data::export_dictated))
    } else {
        buttons.child(p.button("Export history", data::export_history))
    };
    body.child(buttons.child(p.button(
        if dictated {
            "Clear dictation"
        } else {
            "Clear history"
        },
        |s| {
            s.workspace.history.confirm = true;
        },
    )))
    .child(p.caption(if dictated {
        "Export includes all dictated text on this Mac."
    } else {
        "Export includes all command text and artifact details."
    }))
}

fn action(p: Paint, label: &'static str, glyph: &'static Icon, primary: bool) -> El {
    let c = &p.k.c;
    let (bg, fg) = if primary {
        (
            c.text_accent,
            if p.k.dark { c.bg_deep } else { Color::WHITE },
        )
    } else {
        (if p.k.dark { c.layer_01 } else { c.layer_02 }, c.text_base)
    };
    let button = row()
        .key(label)
        .role("button")
        .label(label)
        .focusable(true)
        .focus_ring(1.5, 2.0, c.border_focus)
        .h(40.0)
        .min_w(if primary { 141.0 } else { 106.0 })
        .center()
        .px(15.0)
        .gap(7.0)
        .radius(10.0)
        .fill(bg)
        .hover(c.hover)
        .press(c.pressed)
        .child(icon(glyph, 17.0).color(fg).a11y_hidden())
        .child(
            text(label)
                .font(TextStyle::new(14.5, 540.0).lh(20.0))
                .color(fg),
        );
    if primary {
        button
    } else {
        button.border(1.0, c.border_muted)
    }
}

fn dictate_actions(s: &SettingsState, p: Paint, e: &DictationEntry) -> El {
    let copy = e.id.clone();
    let insert = e.id.clone();
    let pending = dictation::insert_pending(&insert);
    let buttons = row()
        .center()
        .flex_wrap()
        .gap(11.0)
        .child(action(p, "Copy", &COPY, false).on_press(
            move |s: &mut SettingsState, _: &mut Tx| {
                if let Some(e) = s.dictated.iter().find(|e| e.id == copy) {
                    s.notice = Some(match clipboard::copy_text(&e.text) {
                        Ok(()) => "Copied dictation.".into(),
                        Err(error) => error.message,
                    });
                }
            },
        ))
        .child(
            action(
                p,
                if pending {
                    "Cancel insert"
                } else {
                    "Insert again"
                },
                &INSERT,
                true,
            )
            .on_press(move |s: &mut SettingsState, tx: &mut Tx| {
                if pending {
                    dictation::cancel_insert();
                    return;
                }
                let Some(e) = s.dictated.iter().find(|e| e.id == insert) else {
                    return;
                };
                s.notice = if s.preview {
                    Some("Insert again is unavailable in preview.".into())
                } else if s.paused {
                    Some("Resume voice shortcuts before inserting, or use Copy.".into())
                } else if let Some(error) = &s.hotkey_error {
                    Some(error.clone())
                } else {
                    match dictation::prepare_insert(e) {
                        Ok(()) => {
                            tx.wake_at_wall_time(
                                std::time::SystemTime::now() + dictation::INSERT_WINDOW,
                            );
                            None
                        }
                        Err(error) => Some(error.message),
                    }
                };
            }),
        );
    if !pending {
        return buttons;
    }
    col().gap(10.0).child(buttons)
        .child(p.caption(&format!(
            "Click in the destination field and press {} once within {} seconds. New dictation cancels this selection.",
            shortcut_label(&s.settings.paste_hotkey), dictation::INSERT_WINDOW.as_secs()
        )).align(Align::Center).wrap_anywhere().role("status"))
}

fn dictated(s: &SettingsState, p: Paint, e: &DictationEntry, width: f32, height: f32) -> El {
    let h = &s.workspace.history;
    let now = h.now();
    let c = &p.k.c;
    let compact = height < 570.0 || width < 510.0;
    let long = e.text.chars().take(141).count() > 140 || e.text.lines().nth(2).is_some();
    let label = match (e.inserted, e.app.is_empty()) {
        (true, false) => format!("Inserted in {}", e.app),
        (true, true) => "Inserted".into(),
        (false, false) => format!("Not inserted in {}", e.app),
        (false, true) => "Not inserted".into(),
    };
    let ms = e.timestamp_unix_ms;
    let local = LocalTime::at(ms as i64);
    let mut time = time_label(now, ms, local);
    let ago = day(now, LocalTime::at(now as i64)) - day(ms, local);
    if ago != 0 {
        time = format!("{} at {time}", date_label(ago, local));
    }
    let machine = h.sample.map_or("This Mac", |(_, machine)| machine);
    let font = if long {
        TextStyle::new(17.0, 440.0).lh(27.0)
    } else if compact {
        TextStyle::new(21.0, 570.0).lh(31.0)
    } else {
        TextStyle::new(24.5, 570.0).lh(36.0)
    };
    let max = width.min(if long { 620.0 } else { 470.0 });
    let actions = dictate_actions(s, p, e);
    let mut body = col()
        .w(max)
        .self_center()
        .items_center()
        .child(app_icon(
            &e.app,
            if compact || long { 48.0 } else { 62.0 },
            p,
        ))
        .child(
            text(label)
                .font(TextStyle::new(15.5, 480.0).lh(22.0))
                .align(Align::Center)
                .color(c.text_muted)
                .wrap_anywhere()
                .w_full()
                .pt(14.0),
        )
        .child(
            text(&e.text)
                .w_full()
                .font(font)
                .color(c.text_base)
                .wrap_anywhere()
                .selectable(true)
                .align(if long { Align::Start } else { Align::Center })
                .pt(if compact || long { 20.0 } else { 34.0 }),
        )
        .child(
            text(format!("{machine}  ·  {time}"))
                .w_full()
                .align(Align::Center)
                .font(TextStyle::new(14.0, 430.0).lh(20.0))
                .color(c.text_muted)
                .wrap_anywhere()
                .pt(if compact { 15.0 } else { 22.0 }),
        );
    let viewport = scroll(&format!("dictation-{}", e.id));
    if long {
        return col()
            .grow(1.0)
            .min_h(0.0)
            .child(viewport.child(body.pt(14.0).pb(20.0)))
            .child(col().pt(14.0).pb(12.0).child(actions));
    }
    body = body.child(
        col()
            .w_full()
            .pt(if compact { 22.0 } else { 34.0 })
            .child(actions),
    );
    let available = height
        - 72.0
        - if h.actions { 96.0 } else { 0.0 }
        - if s.notice.is_some() { 52.0 } else { 0.0 };
    viewport.child(
        col()
            .min_h(available)
            .justify_center()
            .pt(12.0)
            .pb(if compact { 18.0 } else { 44.0 })
            .child(body),
    )
}

fn command(p: Paint, e: &HistoryEntry) -> El {
    let transfer = |send: bool| {
        let id = e.id.clone();
        move |s: &mut SettingsState| {
            let Some(e) = s.history.iter().find(|e| e.id == id) else {
                return;
            };
            let md = if e.transcript.is_empty() && e.artifacts.is_empty() {
                e.summary.clone()
            } else {
                e.artifacts.to_markdown(&e.transcript, &e.summary)
            };
            if send {
                s.emit(UiAction::SendArtifactToCompi(md));
            } else {
                s.notice = Some(match clipboard::copy_text(&md) {
                    Ok(()) => "Copied task and artifacts.".into(),
                    Err(error) => error.message,
                });
            }
        }
    };
    let id = e.id.clone();
    let mut actions = row()
        .gap(8.0)
        .flex_wrap()
        .child(p.button("Copy", transfer(false)))
        .child(p.button("Send to Compi", transfer(true)))
        .child(p.button("Copy diagnostics", move |s| data::copy_report(s, &id)));
    if e.status == "done" {
        let id = e.id.clone();
        actions =
            actions.child(p.button("Create skill from task", move |s| skills::promote(s, &id)));
    }
    let mut body = scroll(&format!("command-{}", e.id))
        .gap(18.0)
        .pb(24.0)
        .child(
            text(history_title(e))
                .font(TextStyle::new(23.0, 610.0).lh(32.0))
                .role("heading")
                .color(p.k.c.text_base)
                .wrap_anywhere()
                .selectable(true),
        )
        .child(
            p.caption(&format!(
                "{}  ·  {:.1} s  ·  {}",
                e.status,
                e.duration_ms as f64 / 1000.0,
                crate::settings::devices::local_time(e.timestamp_unix_ms / 1000)
            ))
            .wrap_anywhere(),
        )
        .child(actions);
    let body_text = |value: &str| {
        text(value)
            .font(TextStyle::new(14.0, 440.0).lh(21.0))
            .color(p.k.c.text_base)
            .wrap_anywhere()
            .selectable(true)
    };
    if !e.transcript.is_empty() && !e.summary.is_empty() {
        body = body.child(body_text(&e.summary));
    }
    let artifacts = &e.artifacts;
    if !e.transcript.is_empty() || !artifacts.is_empty() {
        body = body.child(data::strategies(&artifacts.report, p));
    }
    for (label, value) in [("Target", &e.target_window), ("Model", &e.model)] {
        if !value.is_empty() {
            body = body.child(p.section(label, body_text(value)));
        }
    }
    if let Some(ms) = e.first_action_ms {
        body = body.child(p.section("Time to first action", body_text(&format!("{ms} ms"))));
    }
    for (label, lines, join) in [
        ("Steps", &e.steps, " → "),
        ("Console errors", &artifacts.console_errors, "\n"),
        ("Network", &artifacts.network_logs, "\n"),
        ("Reproduction steps", &artifacts.repro_steps, "\n"),
    ] {
        if !lines.is_empty() {
            body = body.child(p.section(label, body_text(&lines.join(join))));
        }
    }
    if !artifacts.screenshots.is_empty() {
        let mut paths = col().gap(4.0);
        for path in &artifacts.screenshots {
            paths = paths.child(body_text(&path.to_string_lossy()));
        }
        body = body.child(p.section("Screenshots", paths));
    }
    body
}

pub(super) fn detail(s: &SettingsState, p: Paint, width: f32, height: f32) -> El {
    let c = &p.k.c;
    let h = &s.workspace.history;
    let now = h.now();
    let current = h.current(s, h.records(s, day(now, LocalTime::at(now as i64))));
    let margin = if width < 540.0 { 24.0 } else { 42.0 };
    let mut header = row().h(72.0).center_y().gap(10.0).child(
        text("History")
            .font(TextStyle::new(14.0, 440.0).lh(20.0))
            .color(c.text_muted),
    );
    if let Some(record) = current {
        let label = match record {
            Record::Dictation(_) => "Dictation",
            Record::Command(_) => "Command",
        };
        header = header
            .child(icon(&NEXT, 16.0).color(c.icon_muted).a11y_hidden())
            .child(
                text(label)
                    .font(TextStyle::new(14.0, 520.0).lh(20.0))
                    .color(c.text_base),
            )
            .child(spacer())
            .child(
                tool(p, "History actions", &icons::OUTLINE_DOTS, h.actions).on_press(
                    |s: &mut SettingsState, _: &mut Tx| {
                        let open = !s.workspace.history.actions;
                        s.close_history();
                        s.workspace.history.actions = open;
                    },
                ),
            );
    }
    let mut pane = col()
        .h(height)
        .min_w(0.0)
        .px(margin)
        .fill(c.bg_base)
        .child(header);
    if let Some(record) = current.filter(|_| h.actions) {
        pane = pane.child(management(s, p, record));
    }
    if let Some(note) = &s.notice {
        pane = pane.child(p.notice(note));
    }
    pane.child(match current {
        Some(Record::Dictation(i)) => dictated(s, p, &s.dictated[i], width - margin * 2.0, height),
        Some(Record::Command(i)) => command(p, &s.history[i]),
        None => col().grow(1.0).center().child(p.caption(
            if !h.search.text.is_empty() || h.period != Period::Anytime {
                "Try a different search or date range."
            } else {
                match h.kind {
                    Kind::All => "Your dictations and commands will appear here.",
                    Kind::Dictation => "Your dictated words will appear here.",
                    Kind::Commands => "Your completed commands will appear here.",
                }
            },
        )),
    })
}

pub(super) fn sample(s: &mut SettingsState, long: bool) {
    // Fixed local wall time keeps snapshots stable across time zones and midnight.
    let eleven = 1_735_729_200_000_i64;
    let now = (eleven - i64::from(LocalTime::at(eleven).offset) * 1000) as u64;
    s.history_filter(true);
    s.workspace.history.sample = Some((now, "MacBook Pro"));
    s.dictated = [
        (
            0,
            "Keep the shortcut local. Only send the command when I switch modes.",
        ),
        (32, "Check the microphone after the Mac wakes up."),
        (
            79,
            "Send the release notes to Jack before the afternoon build.",
        ),
        (
            1108,
            "Try the new layout on both displays. Start with the phone folded.",
        ),
        (1312, "Move the keyboard shortcut into Voice settings."),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (minutes, words))| DictationEntry {
        id: format!("dictation-sample-{i}"),
        timestamp_unix_ms: now - minutes * 60_000,
        app: "Notes".into(),
        text: words.into(),
        duration_ms: 3200,
        inserted: true,
    })
    .collect();
    if long {
        s.dictated[0].text.push_str("\n\nBefore we send the next build, check the microphone after the Mac wakes up. Try the new layout on both displays and start with the phone folded. Move the keyboard shortcut into Voice settings, then check that the old shortcut still works after restarting the app.\n\nI want to be able to look back at a longer note without losing my place. The words should wrap at the edge of the window. If I resize it or receive another dictation, keep the note I was reading selected.\n\nNext, send the release notes to Jack before the afternoon build. Make sure the instructions include the shortcut for inserting the last dictation. I should be able to put the cursor in another document and choose exactly where the words go.\n\nFinally, try a note with a long reference: desktop-activity-dictation-history-responsive-reading-and-insertion-verification-across-multiple-displays. Keep the entire reference together when copying it.");
    }
}
