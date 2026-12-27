//! Home is a short view of the selected Activity item, not a second task store.
use super::*;
use crate::settings::controls::NEXT;
use rune::{GesturePhase, ScrollSpec, WheelEvent};

static BACK: Icon = Icon {
    name: "home-previous", view: 24.0,
    body: "<path fill='none' stroke='currentColor' stroke-width='1.8' stroke-linecap='round' stroke-linejoin='round' d='M15 5l-7 7 7 7'/>",
};

fn recent(item: &Item) -> bool {
    matches!(section(item), 0 | 1)
        || (section(item) == 3 && elapsed(item).is_some_and(|age| age < 3600))
}

impl Workspace {
    pub(in crate::activity) fn select_home_item(&mut self) {
        let Some(feed) = self.snapshot() else { return };
        if self.item().is_some_and(recent) {
            return;
        }
        if let Some(next) = feed
            .items
            .iter()
            .filter(|i| recent(i))
            .min_by_key(|i| section(i))
        {
            self.select(Some(next.id.clone()));
        }
    }

    fn step_card(&mut self, forward: bool) {
        let Some(feed) = self.snapshot() else { return };
        let mut items = feed.items.iter().filter(|i| recent(i)).cycle();
        let Some(first) = items.next() else { return };
        let mut previous = first;
        for next in items.take(feed.items.len()) {
            let (from, to) = if forward {
                (previous, next)
            } else {
                (next, previous)
            };
            if self.id() == Some(&from.id) {
                if from.id != to.id {
                    self.select(Some(to.id.clone()));
                }
                return;
            }
            previous = next;
        }
    }
}

fn swipe(s: &mut SettingsState, event: WheelEvent, tx: &mut Tx) -> bool {
    let w = &mut s.workspace;
    if event.phase == GesturePhase::Began || !event.precise {
        w.swipe = 0.0;
    }
    if event.momentum || event.cancelled || event.phase == GesturePhase::Ended {
        w.swipe = 0.0;
        return false;
    }
    if event.dx.abs() <= event.dy.abs() {
        return false;
    }
    if w.swipe.abs() < 48.0 {
        w.swipe += event.dx;
        if w.swipe.abs() >= 48.0 {
            w.step_card(w.swipe < 0.0);
            return true;
        }
    }
    tx.live_only();
    true
}

fn open(s: &mut SettingsState, id: &str, revision: &str) {
    if s.tab != Tab::Home
        || s.mercury.recording.is_some()
        || !s
            .workspace
            .item()
            .is_some_and(|i| i.id == id && i.revision == revision)
    {
        return;
    }
    let w = &mut s.workspace;
    w.search = None;
    w.filter = None;
    w.filtering = false;
    s.navigate(Tab::Activity);
}

fn footer(w: &Workspace, item: &Item, p: Paint, compact: bool) -> El {
    let c = &p.k.c;
    let age = match cards::age(item).as_str() {
        "" => String::new(),
        "Just now" => "Just now".into(),
        age => format!("Updated {age} ago"),
    };
    let (id, revision) = (item.id.clone(), item.revision.clone());
    let mut bar = row()
        .center_y()
        .h(if compact { 42.0 } else { 56.0 })
        .child(copy(&age, 13.0, 460.0, c.text_muted).grow(1.0).min_w(0.0));
    let items = w
        .snapshot()
        .into_iter()
        .flat_map(|f| &f.items)
        .filter(|i| recent(i));
    let count = items.clone().count();
    if count > 1 {
        let arrow = |label, glyph, forward| {
            panes::button(p, label, move |s| s.workspace.step_card(forward))
                .size(30.0, 30.0)
                .px(0.0)
                .center()
                .child(icon(glyph, 16.0).color(c.icon_base))
        };
        let index = items
            .clone()
            .position(|i| i.id == item.id)
            .unwrap_or_default();
        let start = index.saturating_sub(3).min(count.saturating_sub(7));
        let mut pager = row().center_y().child(arrow("Previous task", &BACK, false));
        for task in items.skip(start).take(7) {
            let active = task.id == item.id;
            let (id, revision) = (task.id.clone(), task.revision.clone());
            let dot = panes::button(p, &task.title, move |s| {
                if s.workspace
                    .snapshot()
                    .is_some_and(|f| f.items.iter().any(|i| i.id == id && recent(i)))
                {
                    s.workspace.select_presented(&id, &revision);
                }
            })
            .key(format!("home-task-{}", task.id))
            .checked(active)
            .px(0.0)
            .size(if active { 28.0 } else { 18.0 }, 30.0)
            .center()
            .child(
                el().size(if active { 21.0 } else { 7.0 }, 7.0)
                    .radius(3.5)
                    .fill(if active {
                        c.text_accent
                    } else {
                        c.text_faint.alpha(0.5)
                    }),
            );
            pager = pager.child(dot);
        }
        bar = bar.child(pager.child(arrow("Next task", &NEXT, true)));
    }
    let link = panes::button(p, "Open in Activity", move |s| open(s, &id, &revision))
        .px(4.0)
        .gap(6.0)
        .h(32.0)
        .child(copy("Open in Activity", 14.0, 550.0, c.text_accent))
        .child(icon(&icons::ARROW_UP_RIGHT, 15.0).color(c.text_accent));
    col()
        .child(rule(p))
        .child(bar.child(row().min_w(0.0).grow(1.0).justify_end().child(link)))
}

fn team(item: &Item, p: Paint, small: bool) -> El {
    let c = &p.k.c;
    let done = item
        .workers
        .iter()
        .filter(|w| w.state == "finished")
        .count();
    let mut group = col().child(rule(p)).child(
        row()
            .center_y()
            .py(if small { 5.0 } else { 15.0 })
            .child(copy(
                "Workers",
                if small { 14.0 } else { 16.0 },
                610.0,
                c.text_base,
            ))
            .child(spacer())
            .child(copy(
                &format!("{done} of {} finished", item.workers.len()),
                13.0,
                440.0,
                c.text_muted,
            )),
    );
    for worker in &item.workers {
        let mut name = copy(
            &worker.name,
            if small { 14.0 } else { 16.0 },
            560.0,
            c.text_base,
        );
        let mut details = if small {
            row().center_y().gap(10.0)
        } else {
            col()
        };
        if small {
            name = name.w(166.0);
        }
        details = details.min_w(0.0).grow(1.0).child(name);
        let model = match (&worker.harness, &worker.model) {
            (Some(h), Some(m)) => Some(format!("{h}  ·  {m}")),
            (Some(v), None) | (None, Some(v)) => Some(v.clone()),
            _ => None,
        };
        if let Some(model) = model {
            details = details.child(copy(&model, 13.0, 440.0, c.text_muted).min_w(0.0));
        }
        group = group.child(
            row()
                .center_y()
                .gap(12.0)
                .min_h(if small { 34.0 } else { 56.0 })
                .child(cards::worker_tile(
                    worker,
                    p,
                    if small { 23.0 } else { 29.0 },
                ))
                .child(details)
                .child(worker_status(p, &worker.state)),
        );
    }
    group
}

fn summary(s: &SettingsState, item: &Item, p: Paint, width: f32, small: bool) -> El {
    let w = &s.workspace;
    let c = &p.k.c;
    let name = identity(item);
    let meta =
        |label: &str| copy(label, if small { 13.0 } else { 15.0 }, 450.0, c.text_muted).min_w(0.0);
    let mut byline = row()
        .center_y()
        .gap(9.0)
        .child(tile(name, if small { 23.0 } else { 28.0 }))
        .child(copy(name, if small { 14.0 } else { 15.0 }, 610.0, c.text_base).min_w(0.0));
    if let Some(model) = &item.model {
        byline = byline.child(meta("·")).child(meta(model));
    }
    byline = byline
        .child(spacer())
        .child(icon(&LAPTOP, 18.0).color(c.icon_muted));
    if let Some(project) = &item.project {
        byline = byline.child(meta(project)).child(meta("·"));
    }
    byline = byline.child(meta("This Mac"));
    let answer = item.available_action() == Some("answer");
    let mut title = row()
        .center_y()
        .gap(10.0)
        .pt(if small { 7.0 } else { 15.0 })
        .child(
            copy(
                &item.title,
                if small { 21.0 } else { 30.0 },
                635.0,
                c.text_base,
            )
            .min_w(0.0)
            .grow(1.0)
            .role("heading"),
        );
    if answer {
        title = title
            .child(icon(&QUESTION, 17.0).color(c.text_accent))
            .child(copy("Needs an answer", 14.0, 530.0, c.text_accent));
    }
    let mut body = col()
        .pt(if small { 9.0 } else { 21.0 })
        .child(byline)
        .child(title);
    let (heading, detail) = parts(&item.detail);
    let gap = if small { 7.0 } else { 14.0 };
    let live = item.state == "working";
    if item.state == "waiting" {
        if !answer {
            body = body.child(copy(status(&item.state), 15.0, 550.0, ink(p, &item.state)).pt(gap));
        }
        body =
            body.child(copy(heading, if small { 18.0 } else { 23.0 }, 600.0, c.text_base).pt(gap));
        if !detail.is_empty() {
            body = body
                .child(copy(detail, if small { 14.0 } else { 16.0 }, 440.0, c.text_muted).pt(3.0));
        }
    } else if live {
        let tests = item.evidence.as_ref().and_then(|e| metric(p, e, small));
        let has_tests = tests.is_some();
        let color = if progress::editing(item) {
            c.text_accent
        } else {
            ink(p, &item.state)
        };
        let label = if heading.is_empty() {
            status(&item.state)
        } else {
            heading
        };
        let lead =
            tests.unwrap_or_else(|| copy(label, if small { 17.0 } else { 21.0 }, 570.0, color));
        let mut line = row()
            .pt(gap)
            .gap(10.0)
            .center_y()
            .child(lead.min_w(0.0).grow(1.0));
        if let Some(rail) = progress::thread(p, item, if small { 390.0 } else { width }) {
            line = line.child(rail);
        }
        body = body.child(line);
        if has_tests {
            body = body.child(copy(label, if small { 14.0 } else { 16.0 }, 500.0, color).pt(3.0));
        }
        if !detail.is_empty() {
            body = body.child(meta(detail).pt(6.0));
        }
        if progress::editing(item) {
            if let Some((_, past)) = progress::steps(item)
                .split_last()
                .filter(|(_, past)| !past.is_empty())
            {
                body = body
                    .child(rule(p).mt(gap))
                    .child(copy("Latest changes", 16.0, 600.0, c.text_base).pt(gap));
                for step in past.iter().rev() {
                    let (label, note) = parts(step);
                    let mut change =
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .child(copy(label, 15.0, 560.0, c.text_base));
                    if !note.is_empty() {
                        change = change.child(meta(note));
                    }
                    body = body.child(
                        row()
                            .center_y()
                            .gap(10.0)
                            .pt(gap)
                            .child(icon(&HISTORY, 18.0).color(c.icon_muted))
                            .child(change),
                    );
                }
            }
        }
    } else {
        body = body.child(worker_status(p, &item.state).pt(gap));
        if !item.detail.is_empty() {
            body = body.child(supporting(p, &item.detail).pt(gap));
        }
    }
    if !live {
        if let Some(report) = &item.evidence {
            for (count, label) in [(report.passed, "passed"), (report.failed, "failed")] {
                if let Some(n) = count {
                    body = body.child(
                        meta(&format!(
                            "{n} {} {label}",
                            if n == 1 { "test" } else { "tests" }
                        ))
                        .pt(3.0),
                    );
                }
            }
        }
    }
    if !item.workers.is_empty() {
        body = body.child(team(item, p, small).pt(if small { 8.0 } else { 18.0 }));
    }
    body = outcome(w, p, &item.id, body);
    let mut bar = row().center_y().gap(8.0);
    if let Some(url) = artifact(item) {
        bar = bar.child(pull_request(p, item, url, s.preview));
    }
    let blocked = w
        .receipts
        .get(&item.id)
        .is_some_and(|r| r.blocks(&item.revision));
    if !blocked && answer {
        if w.actionable(&item.id, &item.revision).is_none() {
            return body.child(actions(s, p, item, width));
        }
        let choice = w
            .work
            .selected
            .as_ref()
            .filter(|choice| choice.matches(item));
        body =
            body.child(choices(p, item, choice, s.preview, if small { 4.0 } else { 11.0 }).pt(gap));
        bar = bar.child(spacer()).child(send_answer(p, choice, s.preview));
    } else if !blocked && item.available_action() == Some("follow_up") {
        let (id, revision) = (item.id.clone(), item.revision.clone());
        bar = bar.child(spacer()).child(
            panes::button(p, "Follow up", move |s| open(s, &id, &revision))
                .h(38.0)
                .fill(c.text_accent)
                .child(copy("Follow up", 14.0, 570.0, c.bg_base)),
        );
    }
    if let Some(error) = &w.open_error {
        body = body.child(p.caption(error).role("status"));
    }
    body.child(bar.pt(gap))
}

pub(crate) fn home_card(
    s: &SettingsState,
    p: Paint,
    available: f32,
    max_height: f32,
    compact: bool,
) -> Option<(f32, f32, El)> {
    let w = &s.workspace;
    let item = w.item().filter(|i| recent(i))?;
    let simple = panes::is_simple(item);
    let (limit, preferred) = if simple {
        (560.0, 464.0)
    } else if item.state == "waiting" {
        (860.0, 650.0)
    } else if !item.workers.is_empty() {
        (860.0, 660.0)
    } else if progress::editing(item) {
        (860.0, 610.0)
    } else {
        (700.0, 497.0)
    };
    let width = (available * 0.71)
        .round()
        .max(674.0)
        .min(limit)
        .min(available - 64.0);
    let height = max_height.min(preferred);
    let inner = width - if compact { 56.0 } else { 78.0 };
    let body = if simple {
        panes::simple(
            s,
            p,
            cards::Card::new(s, item),
            height - if compact { 168.0 } else { 216.0 },
        )
    } else {
        summary(s, item, p, inner, compact)
    };
    let content = col()
        .min_h(0.0)
        .grow(1.0)
        .on_wheel(swipe)
        .child(
            col()
                .key(format!("home-body-{}", item.id))
                .min_h(0.0)
                .grow(1.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(body),
        )
        .child(footer(w, item, p, compact));
    Some((width, height, content))
}
