//! Task detail and explicit, revision-bound replies. Choosing an answer is local;
//! only the separate send control can submit the exact choice that was reviewed.
pub(super) mod home;
use super::panes::{identity, ink, status, tile, LAPTOP};
use super::*;
use crate::settings::controls::{Paint, HISTORY};
use rune::{col, el, icon, row, spacer, text, Color, El, Icon, TextStyle, Tx};
use rune_theme_opencode::icons;

static CLOCK: Icon = Icon {
    name: "haste-work-clock",
    view: 24.0,
    body: "<path fill='none' stroke='currentColor' stroke-linecap='round' stroke-width='1.8' d='M22 12A10 10 0 1 1 2 12a10 10 0 0 1 20 0ZM12 5.5V12H7'/>",
};
static QUESTION: Icon = Icon {
    name: "haste-work-question",
    view: 24.0,
    body: "<path fill='none' stroke='currentColor' stroke-linecap='round' stroke-linejoin='round' stroke-width='1.7' d='M5 2h14a3 3 0 0 1 3 3v11a3 3 0 0 1-3 3h-8l-5 4v-4H5a3 3 0 0 1-3-3V5a3 3 0 0 1 3-3ZM9.5 8a2.6 2.6 0 1 1 4 2.2Q12 11 12 12.2m0 3v.1'/>",
};
static SEND: Icon = Icon {
    name: "haste-work-send",
    view: 24.0,
    body: "<path fill='currentColor' d='M2 9.5 21 2q1.5-.5 1 1L14.5 22q-.6 1.4-1.5 0l-3-8 8-8-9.4 6.8L2 11q-1.4-.6 0-1.5Z'/>",
};

#[derive(Default)]
pub(super) struct Review {
    selected: Option<Choice>,
}

struct Choice {
    id: String,
    revision: String,
    index: usize,
    answer: String,
}

impl Choice {
    fn matches(&self, item: &Item) -> bool {
        self.id == item.id
            && self.revision == item.revision
            && item.available_action() == Some("answer")
            && item.choices.get(self.index) == Some(&self.answer)
    }
}

impl Review {
    pub(super) fn reset(&mut self) {
        self.selected = None;
    }

    pub(super) fn observe(&mut self, feed: &Feed) {
        if let Some(choice) = &self.selected {
            if !feed.items.iter().any(|item| choice.matches(item)) {
                self.reset();
            }
        }
    }
}

impl Workspace {
    pub(crate) fn choose_answer(&mut self, index: usize) {
        let Some(item) = self.item() else { return };
        if item.available_action() != Some("answer")
            || self.actionable(&item.id, &item.revision).is_none()
        {
            return;
        }
        let Some(answer) = item.choices.get(index) else {
            return;
        };
        self.work.selected = Some(Choice {
            id: item.id.clone(),
            revision: item.revision.clone(),
            index,
            answer: answer.clone(),
        });
    }
}

fn rule(p: Paint) -> El {
    el().h(p.hair).fill(p.k.c.border_base).a11y_hidden()
}

fn copy(label: &str, size: f32, weight: f32, color: Color) -> El {
    text(label)
        .font(TextStyle::new(size, weight).lh((size * 1.36).round()))
        .color(color)
        .wrap_anywhere()
}

fn byline(item: &Item, p: Paint, compact: bool) -> El {
    let c = &p.k.c;
    let name = identity(item);
    let mut agent = if compact {
        col().gap(1.0)
    } else {
        row().center_y().gap(9.0)
    }
    .min_w(0.0)
    .grow(1.0)
    .child(copy(name, 16.0, 610.0, c.text_base));
    if let Some(model) = &item.model {
        if !compact {
            agent = agent.child(copy("·", 15.0, 460.0, c.text_muted));
        }
        agent = agent.child(copy(model, 15.0, 450.0, c.text_muted).min_w(0.0));
    }
    row()
        .center_y()
        .gap(11.0)
        .child(tile(name, 32.0))
        .child(agent)
        .child(icon(&LAPTOP, 18.0).color(c.icon_muted).a11y_hidden())
        .child(copy("This Mac", 15.0, 470.0, c.text_base))
}

fn task_title(item: &Item, p: Paint, compact: bool) -> El {
    let c = &p.k.c;
    let mut line = row().center_y().gap(12.0).child(
        copy(
            &item.title,
            if compact { 26.0 } else { 33.0 },
            615.0,
            c.text_base,
        )
        .role("heading")
        .min_w(0.0)
        .grow(1.0),
    );
    if let Some(age) = elapsed(item).filter(|_| item.state == "working") {
        let time = if age >= 3600 {
            format!("{}:{:02}:{:02}", age / 3600, age / 60 % 60, age % 60)
        } else {
            format!("{:02}:{:02}", age / 60, age % 60)
        };
        line = line.child(
            row()
                .center_y()
                .gap(7.0)
                .role("img")
                .label(format!("Time since last update: {time}"))
                .child(icon(&CLOCK, 17.0).color(c.icon_muted).a11y_hidden())
                .child(copy(&time, 15.0, 470.0, c.text_muted)),
        );
    }
    line
}

// Additional lines are source-supplied context. Never manufacture a description
// from the selected answer, test result, project or harness name.
fn parts(label: &str) -> (&str, &str) {
    label.split_once('\n').unwrap_or((label, ""))
}

fn supporting(p: Paint, message: &str) -> El {
    copy(message, 17.0, 430.0, p.k.c.text_base.alpha(0.88))
}

fn decision(p: Paint, item: &Item, compact: bool) -> El {
    let accent = p.k.c.text_accent;
    let prompt = if item.available_action() == Some("answer") {
        "Needs an answer"
    } else {
        status(&item.state)
    };
    let (question, detail) = parts(&item.detail);
    let mut panel = col().gap(14.0).child(
        row()
            .gap(10.0)
            .center_y()
            .pb(3.0)
            .child(icon(&QUESTION, 20.0).color(accent).a11y_hidden())
            .child(copy(prompt, 15.5, 540.0, accent)),
    );
    if !question.is_empty() {
        panel = panel.child(
            copy(
                question,
                if compact { 21.0 } else { 25.0 },
                630.0,
                p.k.c.text_base,
            )
            .role("heading"),
        );
    }
    if !detail.is_empty() {
        panel = panel.child(supporting(p, detail));
    }
    if let Some(report) = &item.evidence {
        for (number, result) in [(report.passed, "passed"), (report.failed, "failed")] {
            if let Some(n) = number {
                let noun = if n == 1 { "test" } else { "tests" };
                panel = panel.child(supporting(p, &format!("{n} {noun} {result}")));
            }
        }
    }
    panel
}

fn metric(p: Paint, report: &feed::Evidence, compact: bool) -> Option<El> {
    let (value, label) = match (report.passed, report.failed) {
        (Some(n), _) => (n, "passed"),
        (_, Some(n)) => (n, "failed"),
        _ => return None,
    };
    let c = &p.k.c;
    let size = if compact || value > 9999 { 35.0 } else { 52.0 };
    let noun = if value == 1 { "test" } else { "tests" };
    let color = if label == "failed" && value != 0 {
        c.danger.fg
    } else {
        c.text_base
    };
    let mut counts = row()
        .center_y()
        .gap(11.0)
        .child(
            text(value.to_string())
                .font(TextStyle::new(size, 670.0).lh(size * 1.1))
                .color(color),
        )
        .child(
            copy(
                &format!("{noun} {label}"),
                if compact { 17.0 } else { 21.0 },
                470.0,
                c.text_base.alpha(0.87),
            )
            .pt(size * 0.31)
            .min_w(0.0),
        );
    if let (Some(_), Some(failed)) = (report.passed, report.failed) {
        let color = if failed == 0 {
            c.text_muted
        } else {
            c.danger.fg
        };
        let failures = copy(&format!("{failed} failed"), 15.0, 535.0, color);
        counts = if compact || value > 999 || failed > 999 {
            col().gap(5.0).child(counts).child(failures)
        } else {
            counts.child(failures.pt(size * 0.31))
        };
    }
    Some(counts)
}

fn activity(p: Paint, item: &Item, width: f32) -> El {
    let compact = width < 460.0;
    let live = item.state == "working";
    let color = if live && progress::editing(item) {
        p.k.c.text_accent
    } else {
        ink(p, &item.state)
    };
    let (heading, detail) = if live && !item.detail.is_empty() {
        parts(&item.detail)
    } else {
        (status(&item.state), item.detail.as_str())
    };
    let metric = item
        .evidence
        .as_ref()
        .and_then(|report| metric(p, report, compact));
    let has_tests = metric.is_some();
    let lead = metric.unwrap_or_else(|| {
        copy(heading, if compact { 20.0 } else { 23.0 }, 590.0, color).role("heading")
    });
    let mut line = row().center_y().gap(14.0).child(lead.min_w(0.0).grow(1.0));
    if live {
        if let Some(rail) = progress::thread(p, item, width) {
            line = if compact && has_tests {
                col().gap(10.0).child(line).child(rail)
            } else {
                line.child(rail)
            };
        }
    }
    let mut summary = col().gap(12.0);
    if has_tests && !live {
        summary = summary.child(copy(heading, 17.0, 585.0, color));
    }
    summary = summary.child(line);
    if has_tests && live {
        summary = summary.child(copy(heading, 16.5, 520.0, color));
    }
    if !detail.is_empty() && detail != heading {
        summary = summary.child(supporting(p, detail));
    }
    summary
}

fn section_label(p: Paint, title: &str) -> El {
    copy(title, 18.0, 620.0, p.k.c.text_base).role("heading")
}

fn separated(p: Paint, header: El) -> El {
    col().child(rule(p)).child(header.pt(28.0).pb(15.0))
}

fn changes(p: Paint, steps: &[String]) -> El {
    let heading = if steps
        .iter()
        .any(|s| matches!(s.as_str(), "Started" | "Working" | "Read" | "Reading"))
    {
        "Latest activity"
    } else {
        "Latest changes"
    };
    let mut body = separated(p, section_label(p, heading));
    for step in steps.iter().rev() {
        let (title, detail) = parts(step);
        let mut note =
            col()
                .gap(3.0)
                .min_w(0.0)
                .grow(1.0)
                .child(copy(title, 16.0, 550.0, p.k.c.text_base));
        if !detail.is_empty() {
            note = note.child(copy(detail, 15.0, 440.0, p.k.c.text_muted));
        }
        body = body.child(
            row()
                .center_y()
                .gap(14.0)
                .py(15.0)
                .child(icon(&HISTORY, 22.0).color(p.k.c.icon_muted).a11y_hidden())
                .child(note),
        );
    }
    body
}

fn worker_status(p: Paint, state: &str) -> El {
    let color = ink(p, state);
    let mark = match state {
        "working" => el()
            .size(15.0, 15.0)
            .radius(7.5)
            .center()
            .border(1.3, color)
            .child(el().size(9.0, 9.0).radius(4.5).fill(color)),
        "finished" => icon(&icons::CIRCLE_CHECK, 17.0).color(color),
        "waiting" => icon(&QUESTION, 17.0).color(color),
        "cancelled" => icon(&icons::CIRCLE_BAN_SIGN, 17.0).color(color),
        _ => icon(&icons::CIRCLE_EXCLAMATION, 17.0).color(color),
    };
    let (label, fg) = if state == "working" {
        ("Running", color)
    } else {
        (status(state), p.k.c.text_muted)
    };
    row()
        .center_y()
        .gap(8.0)
        .child(mark.a11y_hidden())
        .child(copy(label, 15.0, 460.0, fg))
}

fn workers(p: Paint, list: &[feed::Worker], width: f32) -> El {
    let mut body = separated(
        p,
        row()
            .gap(9.0)
            .center_y()
            .child(section_label(p, "Workers"))
            .child(copy(&list.len().to_string(), 15.0, 445.0, p.k.c.text_muted)),
    );
    for worker in list {
        let mut role = col().min_w(0.0).grow(1.0).gap(1.0).child(copy(
            &worker.name,
            16.0,
            565.0,
            p.k.c.text_base,
        ));
        let subtitle = |s: &str| copy(s, 13.5, 440.0, p.k.c.text_muted);
        role = match (&worker.harness, &worker.model) {
            (Some(name), Some(model)) => role.child(subtitle(&format!("{name}  ·  {model}"))),
            (Some(name), None) | (None, Some(name)) => role.child(subtitle(name)),
            _ => role,
        };
        let entry = row()
            .py(10.0)
            .min_h(62.0)
            .gap(13.0)
            .center_y()
            .child(cards::worker_tile(worker, p, 32.0));
        let state = worker_status(p, &worker.state);
        body = body.child(if width < 360.0 {
            entry.child(role.child(state))
        } else {
            entry.child(role).child(state.min_w(92.0))
        });
    }
    body
}

pub(super) fn content(s: &SettingsState, p: Paint, item: &Item, width: f32) -> El {
    let compact = width < 460.0;
    let waiting = item.state == "waiting";
    let w = &s.workspace;
    let mut body = col()
        .min_w(0.0)
        .child(byline(item, p, compact))
        .child(task_title(item, p, compact).pt(if compact { 18.0 } else { 25.0 }));
    if waiting {
        body = body.child(decision(p, item, compact).pt(if compact { 18.0 } else { 30.0 }));
    } else {
        body = body.child(activity(p, item, width).pt(if compact { 22.0 } else { 40.0 }));
        if item.state == "working" && progress::editing(item) {
            if let Some((_, past)) = progress::steps(item)
                .split_last()
                .filter(|(_, past)| !past.is_empty())
            {
                body = body.child(changes(p, past).pt(39.0));
            }
        }
        if !item.workers.is_empty() {
            body = body.child(workers(p, &item.workers, width).pt(30.0));
        }
    }
    body = outcome(w, p, &item.id, body);
    body = body.child(actions(s, p, item, width));
    if waiting && !item.workers.is_empty() {
        body = body.child(workers(p, &item.workers, width).pt(30.0));
    }
    body
}

pub(super) fn outcome(w: &Workspace, p: Paint, id: &str, mut body: El) -> El {
    if let Some(receipt) = w.receipts.get(id) {
        let message = match &receipt.result {
            None => "Sending…".into(),
            Some(Ok(note)) => format!("Accepted by source. {note}"),
            Some(Err(note)) if note.starts_with("unknown:") => {
                "Outcome unknown. Check the original session before sending anything else.".into()
            }
            Some(Err(note)) => format!("Not sent. {note}"),
        };
        body = body.child(p.caption(&message).role("status").wrap_anywhere().pt(15.0));
    }
    let can_edit = w.item().is_some_and(|item| {
        item.available_action() == Some("follow_up") && w.actionable(id, &item.revision).is_some()
    });
    if !can_edit {
        if let Some(edit) = w.drafts.get(id).filter(|e| !e.text.is_empty()) {
            body = body
                .child(p.caption("Draft on this Mac").pt(14.0))
                .child(copy(&edit.text, 15.0, 460.0, p.k.c.text_base));
        }
    }
    body
}

fn interactive(
    p: Paint,
    base: El,
    label: &str,
    press: impl Fn(&mut SettingsState) + 'static,
) -> El {
    base.role("button")
        .label(label)
        .focusable(true)
        .focus_ring(1.5, -1.0, p.k.c.border_focus)
        .hover(p.k.c.hover)
        .press(p.k.c.pressed)
        .on_press(move |s: &mut SettingsState, _: &mut Tx| {
            if !s.preview
                && (matches!(s.tab, Tab::Activity | Tab::Machines)
                    || (s.tab == Tab::Home && s.mercury.recording.is_none()))
            {
                press(s);
            }
        })
}

fn pull_request(p: Paint, item: &Item, url: &str, preview: bool) -> El {
    let repo = url
        .trim_start_matches("https://github.com/")
        .replace("/pull/", " #");
    let link = row()
        .center_y()
        .gap(7.0)
        .py(8.0)
        .radius(8.0)
        .min_w(0.0)
        .child(
            icon(&icons::BRANCH, 18.0)
                .color(p.k.c.icon_muted)
                .a11y_hidden(),
        )
        .child(copy(&repo, 15.0, 535.0, p.k.c.text_base).min_w(0.0))
        .child(
            icon(&icons::ARROW_UP_RIGHT, 14.0)
                .color(p.k.c.icon_muted)
                .a11y_hidden(),
        );
    if preview {
        return link;
    }
    let (id, revision, target) = (item.id.clone(), item.revision.clone(), url.to_owned());
    interactive(p, link, "Open PR", move |s| {
        let w = &mut s.workspace;
        if w.item().is_some_and(|i| {
            i.id == id && i.revision == revision && artifact(i) == Some(target.as_str())
        }) {
            w.open_error = haste_core::auth::open_browser(&target)
                .err()
                .map(|e| e.message);
        }
    })
}

fn choices(p: Paint, item: &Item, selected: Option<&Choice>, preview: bool, padding: f32) -> El {
    let mut list = col().role("radiogroup").label("Answer").child(rule(p));
    let accent = p.k.c.text_accent;
    for (index, answer) in item.choices.iter().enumerate() {
        let checked = selected.is_some_and(|choice| choice.index == index);
        let mut mark = el()
            .center()
            .size(20.0, 20.0)
            .radius(10.0)
            .border(1.6, if checked { accent } else { p.k.c.icon_muted });
        if checked {
            mark = mark.child(el().size(12.0, 12.0).radius(6.0).fill(accent));
        }
        let (label, help) = parts(answer);
        let mut info = col().gap(3.0).grow(1.0).min_w(0.0).child(copy(
            label,
            if padding < 8.0 { 14.0 } else { 17.0 },
            590.0,
            p.k.c.text_base,
        ));
        if !help.is_empty() {
            info = info.child(copy(
                help,
                if padding < 8.0 { 13.0 } else { 15.0 },
                435.0,
                p.k.c.text_muted,
            ));
        }
        let mut entry = row()
            .center_y()
            .gap(17.0)
            .px(3.0)
            .py(padding)
            .key(format!("choice-{index}"))
            .child(mark.a11y_hidden())
            .child(info);
        if !preview {
            let (id, revision, value) = (item.id.clone(), item.revision.clone(), answer.clone());
            entry = interactive(p, entry, answer, move |s| {
                let w = &mut s.workspace;
                if w.actionable(&id, &revision)
                    .is_some_and(|i| i.choices.get(index) == Some(&value))
                {
                    w.choose_answer(index);
                }
            })
            .role("radio")
            .checked(checked);
        }
        list = list.child(entry).child(rule(p));
    }
    list
}

fn send_button(p: Paint, label: &str, enabled: bool) -> El {
    let fill = if enabled {
        p.k.c.text_accent
    } else {
        p.k.c.layer_02
    };
    let fg = if enabled {
        p.k.c.bg_base
    } else {
        p.k.c.text_muted
    };
    row()
        .center()
        .gap(9.0)
        .px(18.0)
        .h(42.0)
        .radius(10.0)
        .fill(fill)
        .child(icon(&SEND, 16.0).color(fg).a11y_hidden())
        .child(copy(label, 14.0, 570.0, fg))
}

fn send_answer(p: Paint, choice: Option<&Choice>, preview: bool) -> El {
    let button = send_button(p, "Send answer", choice.is_some()).key("send-answer");
    let Some(choice) = choice.filter(|_| !preview) else {
        return button;
    };
    let (id, revision, answer) = (
        choice.id.clone(),
        choice.revision.clone(),
        choice.answer.clone(),
    );
    interactive(p, button, "Send answer", move |s| {
        let w = &s.workspace;
        if w.work
            .selected
            .as_ref()
            .is_some_and(|c| c.id == id && c.revision == revision && c.answer == answer)
        {
            s.respond(&id, &revision, Reply::Answer(&answer));
        }
    })
    .hover(p.k.c.text_accent.alpha(0.9))
    .press(p.k.c.text_accent.alpha(0.8))
}

fn follow_up(p: Paint, item: &Item, edit: &TextEdit) -> El {
    let (id, revision) = (item.id.clone(), item.revision.clone());
    let target = format!("To: {} · {}", identity(item), item.title);
    let field = rune_kit::TextArea::new(edit)
        .label("Follow-up")
        .placeholder("Ask for a follow-up…")
        .width(None)
        .rows(3)
        .return_inserts_newline(true)
        .on_edit_opt(move |s: &mut SettingsState| {
            if s.preview || !matches!(s.tab, Tab::Activity | Tab::Machines) {
                return None;
            }
            let w = &mut s.workspace;
            if w.actionable(&id, &revision)?.available_action() != Some("follow_up") {
                return None;
            }
            w.drafts.get_mut(&id)
        })
        .build(p.k);
    let mut panel = col()
        .gap(10.0)
        .child(section_label(p, "Follow up"))
        .child(copy(&target, 15.0, 520.0, p.k.c.text_base));
    if let Some(project) = &item.project {
        panel = panel.child(p.caption(project).wrap_anywhere());
    }
    panel = panel.child(field);
    if edit.text.len() > 4096 {
        return panel.child(
            p.caption("Shorten the message to 4,096 bytes or fewer.")
                .role("status"),
        );
    }
    if edit.text.trim().is_empty() {
        return panel;
    }
    let (id, revision, draft) = (item.id.clone(), item.revision.clone(), edit.text.clone());
    let send = interactive(
        p,
        send_button(p, "Send follow-up", true),
        "Send follow-up",
        move |s| {
            if s.workspace
                .drafts
                .get(&id)
                .is_some_and(|edit| edit.text == draft)
            {
                s.respond(&id, &revision, Reply::FollowUp);
            }
        },
    )
    .hover(p.k.c.text_accent.alpha(0.9))
    .press(p.k.c.text_accent.alpha(0.8));
    panel.child(row().child(spacer()).child(send))
}

fn stop(p: Paint, item: &Item, confirming: bool, preview: bool) -> El {
    let label = if confirming {
        "Confirm stop"
    } else {
        "Stop task"
    };
    let fg = if confirming {
        p.k.c.danger.fg
    } else {
        p.k.c.text_base.alpha(0.88)
    };
    let button = row()
        .center()
        .gap(9.0)
        .h(37.0)
        .px(16.0)
        .radius(10.0)
        .fill(p.k.c.layer_01)
        .border(p.hair, p.k.c.border_base)
        .child(el().size(13.0, 13.0).radius(2.0).fill(fg).a11y_hidden())
        .child(copy(label, 14.0, 535.0, fg));
    if preview {
        return button;
    }
    let (id, revision) = (item.id.clone(), item.revision.clone());
    let button = interactive(p, button, label, move |s| {
        if confirming {
            s.respond(&id, &revision, Reply::Stop);
        } else {
            s.request_stop(&id, &revision);
        }
    });
    if !confirming {
        return button.key("request-stop");
    }
    let (id, revision) = (item.id.clone(), item.revision.clone());
    let cancel = p.button("Cancel", move |s| {
        let w = &mut s.workspace;
        if w.confirming_stop
            .as_ref()
            .is_some_and(|(i, r)| *i == id && *r == revision)
        {
            w.confirming_stop = None;
        }
    });
    col()
        .gap(10.0)
        .child(copy("Stop this OMP turn?", 15.0, 600.0, p.k.c.text_base))
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(cancel)
                .child(button.key("confirm-stop")),
        )
}

fn actions(s: &SettingsState, p: Paint, item: &Item, width: f32) -> El {
    let w = &s.workspace;
    let blocked = w
        .receipts
        .get(&item.id)
        .is_some_and(|r| r.blocks(&item.revision));
    let action = item.available_action().filter(|_| !blocked);
    let pr = artifact(item);
    if action.is_none() && pr.is_none() && (item.state != "waiting" || blocked) {
        return el();
    }
    let draft = w.drafts.get(&item.id);
    let mut panel = col()
        .key(format!("reply-{}-{}", item.id, item.revision))
        .gap(12.0);
    let mut submit = None;
    if action.is_some()
        && (w.reviewed.as_ref() != Some(&item.revision)
            || (action == Some("follow_up") && draft.is_none()))
    {
        let (id, revision) = (item.id.clone(), item.revision.clone());
        panel = panel
            .pt(20.0)
            .child(
                p.caption("This session changed while you were viewing it.")
                    .role("status"),
            )
            .child(p.button("Review updated actions", move |s| {
                if s.workspace
                    .item()
                    .is_some_and(|i| i.id == id && i.revision == revision)
                {
                    s.workspace.review();
                }
            }));
    } else {
        match action {
            Some("answer") => {
                let choice = w.work.selected.as_ref().filter(|c| c.matches(item));
                panel = panel
                    .pt(27.0)
                    .child(choices(p, item, choice, s.preview, 20.0));
                submit = Some(send_answer(p, choice, s.preview));
            }
            Some("stop") => submit = Some(stop(p, item, w.confirming(item), s.preview)),
            Some("follow_up") if !s.preview => {
                if let Some(edit) = draft {
                    panel = panel.pt(24.0).child(follow_up(p, item, edit));
                }
            }
            _ if item.state == "waiting" && !blocked && item.source == "Haste" => {
                panel = panel
                    .pt(16.0)
                    .child(p.caption("Use the Haste pill on this Mac to review this task."));
            }
            _ if item.state == "waiting" && !blocked && item.detail.is_empty() => {
                panel = panel.pt(16.0).child(p.caption(&format!(
                    "Respond in {}. This request can’t be answered here.",
                    item.source
                )));
            }
            _ => {}
        }
    }
    if pr.is_some() || submit.is_some() {
        let stacked = width < 420.0 || w.confirming(item);
        let mut bar = if stacked {
            col().gap(12.0)
        } else {
            row().gap(10.0).center_y()
        };
        if let Some(url) = pr {
            bar = bar.child(pull_request(p, item, url, s.preview));
        }
        if let Some(button) = submit {
            bar = if stacked {
                bar.child(row().child(spacer()).child(button))
            } else {
                bar.child(spacer()).child(button)
            };
        }
        panel = panel.child(bar.pt(if action == Some("answer") { 20.0 } else { 16.0 }));
        if let Some(error) = &w.open_error {
            panel = panel.child(
                p.caption(error)
                    .color(p.k.c.danger.fg)
                    .role("status")
                    .wrap_anywhere(),
            );
        }
    }
    panel
}
