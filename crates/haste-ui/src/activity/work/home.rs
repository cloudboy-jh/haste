//! Home owns one dispatched receipt. Never infer a result from the newest
//! journal row, a title match, or whichever task the floating pill selected.
use super::*;
use crate::settings::controls::NEXT;

pub(in crate::activity) struct Current {
    pub(in crate::activity) id: Option<String>,
    view: u64,
}

impl Workspace {
    pub(crate) fn focus_home(&mut self, id: Option<String>, view: u64) {
        self.current = Some(Current { id, view });
        self.review();
    }

    pub(crate) fn focused_task(&self) -> bool {
        self.current.is_some()
    }

    pub(crate) fn retained_current(&self) -> bool {
        self.current
            .as_ref()
            .and_then(|current| current.id.as_ref())
            .is_some_and(|id| self.links.contains_key(id))
    }

    pub(crate) fn close_task(&mut self) -> bool {
        if self.current.take().is_none() {
            return false;
        }
        self.review();
        true
    }

    pub(crate) fn home_projects(&self) -> impl Iterator<Item = &str> {
        self.snapshot()
            .into_iter()
            .flat_map(|feed| &feed.items)
            .filter(|item| item.source != "Haste")
            .filter_map(|item| item.project.as_deref())
            .filter(|name| !name.trim().is_empty() && !name.contains(char::is_control))
    }

    pub(crate) fn show_task(&mut self, id: Option<String>) {
        self.search = None;
        self.filter = None;
        self.filtering = false;
        self.select(id);
        self.ensure_selection();
    }
}

pub(crate) fn home_target(s: &SettingsState, p: Paint) -> El {
    let mut target = row()
        .center_y()
        .gap(8.0)
        .child(icon(&LAPTOP, 17.0).color(p.k.c.icon_muted).a11y_hidden())
        .child(p.caption(crate::activity::this_computer()));
    if let Some(item) = s.workspace.item() {
        let card = cards::Card::new(s, item);
        if card.app != "Haste" {
            target = target
                .child(p.caption("/"))
                .child(panes::app_tile(&s.workspace, card.app, 19.0))
                .child(p.caption(card.app).max_w(210.0).truncate());
        }
    }
    target
}

fn heading(p: Paint, mark: El, title: &str, compact: bool) -> El {
    row()
        .gap(13.0)
        .center_y()
        .child(mark)
        .child(
            copy(
                title,
                if compact { 25.0 } else { 31.0 },
                625.0,
                p.k.c.text_base,
            )
            .role("heading")
            .min_w(0.0)
            .grow(1.0),
        )
        .child(
            panes::button(p, "Close task", |s| {
                if s.tab == Tab::Home {
                    s.workspace.close_task();
                    #[cfg(target_os = "macos")]
                    s.mercury.close_controls();
                }
            })
            .key("close-task")
            .help("Close this view without stopping the task")
            .size(36.0, 36.0)
            .px(0.0)
            .center()
            .child(crate::pill::decision_icon(false, p.k.c.icon_base)),
        )
}

fn footer(s: &SettingsState, p: Paint) -> El {
    static ADD: Icon = Icon {
        name: "home-add-task", view: 24.0,
        body: "<path fill='none' stroke='currentColor' stroke-linecap='round' stroke-width='1.8' d='M12 4v16M4 12h16'/>",
    };
    let id = s.workspace.id().map(str::to_owned);
    let view = row()
        .key("view-activity")
        .label("View in Activity")
        .role("button")
        .focusable(true)
        .focus_ring(1.5, -1.0, p.k.c.border_focus)
        .radius(9.0)
        .h(38.0)
        .gap(6.0)
        .center_y()
        .hover(p.k.c.hover)
        .press(p.k.c.pressed)
        .child(copy("View in Activity", 14.0, 520.0, p.k.c.text_base))
        .child(
            icon(&icons::ARROW_UP_RIGHT, 16.0)
                .color(p.k.c.icon_base)
                .a11y_hidden(),
        )
        .on_press(move |s: &mut SettingsState, tx: &mut Tx| {
            if s.tab != Tab::Home
                || !s.workspace.focused_task()
                || s.workspace.id() != id.as_deref()
            {
                return;
            }
            s.navigate(Tab::Activity);
            s.workspace.show_task(id.clone());
            if let Some(id) = s.workspace.id() {
                tx.scroll_into_view_in("work", format!("work-{id}"));
            }
        });
    let new_task = row()
        .key("new-task")
        .label("New task")
        .role("button")
        .focusable(true)
        .focus_ring(1.5, -1.0, p.k.c.border_focus)
        .radius(9.0)
        .h(38.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .hover(p.k.c.hover)
        .press(p.k.c.pressed)
        .child(icon(&ADD, 16.0).color(p.k.c.icon_base).a11y_hidden())
        .child(copy("New task", 14.0, 520.0, p.k.c.text_base))
        .on_press(|s: &mut crate::settings::SettingsState, tx: &mut Tx| {
            #[cfg(target_os = "macos")]
            crate::settings::home::new_task(s, tx);
            #[cfg(not(target_os = "macos"))]
            {
                let _ = (s, tx);
            }
        });
    col()
        .pt(19.0)
        .gap(12.0)
        .child(rule(p))
        .child(row().center_y().child(view).child(spacer()).child(new_task))
}

pub(in crate::activity) fn result(
    p: Paint,
    entry: &haste_core::storage::HistoryEntry,
    mut body: El,
) -> El {
    let id = entry.id.clone();
    let state = match entry.status.as_str() {
        "done" => "finished",
        "cancelled" => "cancelled",
        "failed" | "error" => "failed",
        _ => "unknown",
    };
    let color = ink(p, state);
    body = body.child(
        row()
            .pt(20.0)
            .center_y()
            .gap(8.0)
            .child(icon(cards::glyph(state), 18.0).color(color).a11y_hidden())
            .child(copy(
                if state == "unknown" {
                    &entry.status
                } else {
                    status(state)
                },
                15.0,
                550.0,
                color,
            ))
            .child(p.caption(&format!("·  {:.1} s", entry.duration_ms as f64 / 1000.0))),
    );
    if !entry.summary.is_empty() && !entry.transcript.is_empty() {
        body = body.child(supporting(p, &entry.summary).selectable(true).pt(14.0));
    }
    if !entry.steps.is_empty() {
        body = body.child(rule(p).mt(20.0));
        for step in &entry.steps {
            body = body.child(
                row()
                    .center_y()
                    .pt(12.0)
                    .gap(10.0)
                    .child(icon(&HISTORY, 17.0).color(p.k.c.icon_muted).a11y_hidden())
                    .child(copy(step, 15.0, 460.0, p.k.c.text_muted).min_w(0.0)),
            );
        }
    }
    body.child(
        row().pt(16.0).child(
            rune_kit::Button::new("Show in History")
                .on_press(move |s: &mut SettingsState, tx: &mut Tx| {
                    s.selected_history_id = Some(id.clone());
                    #[cfg(target_os = "macos")]
                    s.reveal_command(id.clone());
                    s.navigate(Tab::History);
                    tx.scroll_into_view_in("history-list", id.clone());
                })
                .build(p.k),
        ),
    )
}

pub(crate) fn current_task(s: &SettingsState, p: Paint, width: f32, compact: bool) -> El {
    let w = &s.workspace;
    let current = w.current.as_ref().unwrap();
    let item = w.item();
    let card = item.map(|i| cards::Card::new(s, i));
    let linked = w
        .id()
        .and_then(|id| w.links.get(id))
        .and_then(|id| s.history.iter().find(|e| &e.id == id));
    let live = s.tasks.iter().find(|t| t.id == current.view);
    let name = card.as_ref().map_or("Haste", |c| c.app);
    let title = if let Some(entry) = linked {
        crate::settings::pages::history_title(entry)
    } else if let Some(card) = &card {
        card.title()
    } else if let Some(task) = live {
        &task.title
    } else {
        crate::activity::this_computer()
    };
    let mark = panes::app_tile(w, name, if compact { 29.0 } else { 34.0 });
    let mut body = col()
        .w_full()
        .max_w(width)
        .child(heading(p, mark, title, compact));
    if let Some(entry) = linked {
        body = result(p, entry, body);
    } else if let Some(item) = item {
        body = body.child(super::details(s, p, item, width, compact));
    } else if let Some(task) = live {
        let message = task.approval.as_deref().unwrap_or(&task.activity);
        body = body
            .child(supporting(p, message).pt(18.0))
            .child({
                #[cfg(target_os = "macos")]
                {
                    crate::settings::home::live_controls(s, p, task).pt(16.0)
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = (s, task);
                    p.caption(message)
                }
            });
    } else {
        let message = match &w.feed {
            Some(Err(error)) => error.as_str(),
            _ => "Waiting for a task update. Check History for completed requests.",
        };
        body = body.child(p.caption(message).role("status").pt(18.0));
    }
    body.child(footer(s, p))
}

pub(crate) fn home_decision(s: &SettingsState, p: Paint) -> Option<El> {
    let w = &s.workspace;
    let item = w.snapshot()?.items.iter().find(|item| {
        item.state == "waiting"
            && item.available_action() == Some("answer")
            && !w
                .receipts
                .get(&item.id)
                .is_some_and(|r| r.blocks(&item.revision))
    })?;
    let (id, revision) = (item.id.clone(), item.revision.clone());
    let c = &p.k.c;
    let status = cards::approval(item).unwrap_or("Needs an answer");
    let name = identity(item);
    let meta = format!("{status} · {}", item.project.as_deref().unwrap_or(name));
    let review = panes::button(p, format!("Review {}", item.title), move |s| {
        if s.tab != Tab::Home || s.mercury.recording.is_some() {
            return;
        }
        let w = &mut s.workspace;
        if !w.snapshot().is_some_and(|f| {
            f.items.iter().any(|i| {
                i.id == id && i.revision == revision && i.available_action() == Some("answer")
            })
        }) {
            return;
        }
        w.show_task(Some(id.clone()));
        s.navigate(Tab::Activity);
    })
    .key("home-review")
    .h(82.0)
    .gap(14.0)
    .px(0.0)
    .child(panes::app_tile(w, name, 32.0))
    .child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(4.0)
            .child(
                text(&item.title)
                    .font(TextStyle::new(16.0, 550.0))
                    .color(c.text_base)
                    .truncate(),
            )
            .child(
                text(&meta)
                    .font(TextStyle::new(13.0, 430.0))
                    .color(c.text_muted)
                    .truncate(),
            ),
    )
    .child(
        text("Review")
            .font(TextStyle::new(14.0, 540.0))
            .color(c.text_accent),
    )
    .child(icon(&NEXT, 16.0).color(c.text_accent).a11y_hidden());
    Some(col().w_full().max_w(532.0).child(rule(p)).child(review))
}
