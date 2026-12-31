//! Revision-bound replies. Approval buttons send the exact advertised decision;
//! open questions require a selection and a separate send.
pub(super) mod home;
use super::panes::{identity, ink, status, LAPTOP};
use super::*;
use crate::settings::controls::{Paint, HISTORY};
use rune::{col, el, icon, row, spacer, text, Color, El, Icon, TextStyle, Tx};
use rune_theme_opencode::icons;

static CLOCK: Icon = Icon {
    name: "haste-work-clock",
    view: 24.0,
    body: "<path fill='none' stroke='currentColor' stroke-linecap='round' stroke-width='1.8' d='M22 12A10 10 0 1 1 2 12a10 10 0 0 1 20 0ZM12 5.5V12H7'/>",
};
pub(super) static QUESTION: Icon = Icon {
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
    composing: bool,
    workers_collapsed: Option<bool>,
    files_expanded: bool,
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
        *self = Self::default();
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
    pub(crate) fn toggle_files(&mut self) {
        self.work.files_expanded = !self.work.files_expanded;
    }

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

fn context(p: Paint, detail: &str) -> El {
    let mut lines = col().gap(6.0);
    for line in detail.lines() {
        let note = match line
            .strip_prefix("Branch: ")
            .filter(|name| !name.is_empty())
        {
            Some(name) => row()
                .center_y()
                .gap(7.0)
                .child(
                    icon(&icons::BRANCH, 17.0)
                        .color(p.k.c.icon_muted)
                        .label("Branch"),
                )
                .child(
                    copy(name, 15.0, 485.0, p.k.c.text_muted)
                        .min_w(0.0)
                        .selectable(true),
                ),
            None => supporting(p, line).selectable(true),
        };
        lines = lines.child(note);
    }
    lines
}

fn decision(p: Paint, item: &Item, compact: bool) -> El {
    let accent = p.k.c.text_accent;
    let prompt = cards::approval(item).unwrap_or_else(|| {
        if item.available_action() == Some("answer") {
            "Needs an answer"
        } else {
            status(&item.state)
        }
    });
    let message = if prompt == "Plan ready" {
        item.detail.strip_prefix("Plan: ").unwrap_or(&item.detail)
    } else {
        &item.detail
    };
    let (question, detail) = parts(message);
    let mut panel = col().gap(if compact { 6.0 } else { 14.0 }).child(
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
                if compact { 19.0 } else { 25.0 },
                630.0,
                p.k.c.text_base,
            )
            .role("heading"),
        );
    }
    let description = |line: &str| {
        if compact {
            copy(line, 15.0, 430.0, p.k.c.text_base.alpha(0.88))
        } else {
            supporting(p, line)
        }
    };
    if cards::approval(item).is_some() && detail.contains('\n') {
        let (intro, steps) = parts(detail);
        panel = panel.child(description(intro)).child(rule(p));
        for step in steps.lines().filter(|s| !s.is_empty()) {
            panel = panel
                .child(description(step).py(if compact { 2.0 } else { 4.0 }))
                .child(rule(p));
        }
    } else if !detail.is_empty() {
        panel = panel.child(description(detail));
    }
    panel
}

fn answer(s: &SettingsState, p: Paint, item: &Item, compact: bool) -> El {
    let w = &s.workspace;
    let c = &p.k.c;
    let mut header = row()
        .center_y()
        .gap(7.0)
        .child(section_label(p, "Answer"))
        .child(spacer())
        .child(
            icon(cards::glyph("finished"), 16.0)
                .color(p.success())
                .a11y_hidden(),
        )
        .child(p.caption("Turn finished"));
    let age = cards::age(item);
    if !age.is_empty() {
        header = header.child(p.caption("·")).child(p.caption(&age));
    }
    let content = match &w.answer {
        Some(Answer {
            text: Some(body), ..
        }) => text(body)
            .key("agent-answer")
            .font(if compact {
                TextStyle::new(15.5, 435.0).lh(23.0)
            } else {
                TextStyle::new(17.0, 435.0).lh(26.0)
            })
            .color(c.text_base)
            .wrap_anywhere()
            .selectable(true),
        None if !s.preview && w.visible => p
            .caption("Loading answer…")
            .role("status")
            .on_mount(|s: &mut SettingsState, _| s.read_answer()),
        _ if w.reading.stop.is_some() => p.caption("Loading answer…").role("status"),
        _ => {
            let note = if item.source == "Compi" {
                "Answer unavailable. Check this session in Compi."
            } else {
                "Answer unavailable. Check this session in the OMP terminal."
            };
            p.caption(note).role("status").wrap_anywhere()
        }
    };
    col()
        .gap(9.0)
        .pt(if compact { 14.0 } else { 20.0 })
        .child(header)
        .child(content)
}

fn evidence(p: Paint, item: &Item, mut body: El) -> El {
    let Some(report) = &item.evidence else {
        return body;
    };
    if report.files.is_empty() {
        if let Some(changes) = &report.changes {
            body = body.child(cards::diff(p, changes, 16.5).pt(14.0).flex_wrap());
        }
    }
    if item.state == "working" || (report.passed.is_none() && report.failed.is_none()) {
        return body;
    }
    let mut counts = row().center_y().gap(12.0).py(12.0).flex_wrap();
    if let Some(passed) = report.passed {
        let passed_all = passed > 0 && report.failed == Some(0);
        if passed_all {
            counts = counts.child(
                icon(&icons::CIRCLE_CHECK, 19.0)
                    .color(p.success())
                    .a11y_hidden(),
            );
        }
        counts = counts.child(copy(
            &format!("{} passed", quantity(passed as usize, "test")),
            15.5,
            555.0,
            p.k.c.text_base,
        ));
    }
    if let Some(failed) = report.failed {
        let color = if failed == 0 {
            p.k.c.text_muted
        } else {
            p.k.c.danger.fg
        };
        let label = if report.passed.is_none() {
            format!("{} failed", quantity(failed as usize, "test"))
        } else {
            format!("{failed} failed")
        };
        counts = counts.child(copy(&label, 15.0, 510.0, color));
    }
    if agent_result(item) {
        body.child(counts)
    } else {
        body.child(rule(p).mt(18.0)).child(counts).child(rule(p))
    }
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
    if !live {
        let label = status(&item.state);
        let color = ink(p, &item.state);
        let mut summary = col().gap(14.0).child(
            row()
                .center_y()
                .gap(9.0)
                .child(
                    icon(cards::glyph(&item.state), 20.0)
                        .color(color)
                        .a11y_hidden(),
                )
                .child(copy(label, 15.5, 540.0, color)),
        );
        let (lead, detail) = parts(&item.detail);
        if !lead.is_empty() && lead != label {
            summary = summary.child(
                copy(
                    lead,
                    if compact { 20.0 } else { 23.0 },
                    605.0,
                    p.k.c.text_base,
                )
                .selectable(true),
            );
        }
        if !detail.is_empty() {
            summary = summary.child(context(p, detail));
        }
        return summary;
    }
    let color = if progress::editing(item) {
        p.k.c.text_accent
    } else {
        ink(p, &item.state)
    };
    let (heading, detail) = if !item.detail.is_empty() {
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
    if let Some(rail) = progress::thread(p, item, width) {
        line = if compact && has_tests {
            col().gap(10.0).child(line).child(rail)
        } else {
            line.child(rail)
        };
    }
    let mut summary = col().gap(12.0).child(line);
    if has_tests {
        summary = summary.child(copy(heading, 16.5, 520.0, color));
    }
    if !detail.is_empty() && detail != heading {
        summary = summary.child(context(p, detail));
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

fn chevron(p: Paint, expanded: bool) -> El {
    let mark = if expanded {
        &icons::CHEVRON_DOWN
    } else {
        &icons::CHEVRON_RIGHT
    };
    icon(mark, 16.0).color(p.k.c.icon_muted).a11y_hidden()
}

fn delta(p: Paint, added: u32, removed: u32) -> El {
    row()
        .center_y()
        .gap(8.0)
        .child(copy(&format!("+{added}"), 14.5, 575.0, p.success()))
        .child(copy(&format!("−{removed}"), 14.5, 575.0, p.k.c.danger.fg))
}

fn file_row(p: Paint, file: &feed::FileActivity) -> El {
    let mut entry = row()
        .center_y()
        .gap(11.0)
        .py(7.0)
        .child(crate::icons::file_icon(&file.name, 19.0, p.k.c.icon_muted))
        .child(
            copy(&file.name, 15.0, 510.0, p.k.c.text_base)
                .min_w(0.0)
                .grow(1.0)
                .selectable(true),
        );
    if let (Some(added), Some(removed)) = (file.added, file.removed) {
        entry = entry.child(delta(p, added, removed));
    }
    let label = if file.edited { "Edited" } else { "Read" };
    entry.child(
        row()
            .w(47.0)
            .justify_end()
            .child(copy(label, 14.0, 450.0, p.k.c.text_muted)),
    )
}

fn files(p: Paint, item: &Item, report: &feed::Evidence, expanded: bool) -> El {
    let edited = report.files.iter().filter(|f| f.edited).count();
    let read = report.files.len() - edited;
    let summary = match (edited, read) {
        (0, _) => format!("{read} read"),
        (_, 0) => format!("{edited} edited"),
        _ => format!("{edited} edited · {read} read"),
    };
    let id = item.id.clone();
    let label = if expanded { "Hide files" } else { "Show files" };
    let mut toggle = panes::button(p, label, move |s| {
        if s.workspace.id() == Some(&id) {
            s.workspace.toggle_files();
        }
    })
    .key("task-files")
    .expanded(expanded)
    .px(0.0)
    .min_h(40.0)
    .child(section_label(p, "Files"))
    .child(copy(&summary, 15.0, 445.0, p.k.c.text_muted).min_w(0.0));
    if report.more_files {
        toggle = toggle.child(copy("and more", 14.0, 440.0, p.k.c.text_muted));
    }
    toggle = toggle.child(chevron(p, expanded));
    let mut body = col().child(rule(p));
    if let Some(diff) = &report.changes {
        // A partial list need not cover the whole published diff.
        if !report.more_files && edited > 0 && edited == diff.files as usize {
            toggle = toggle
                .child(spacer())
                .child(delta(p, diff.added, diff.removed));
        } else {
            body = body.child(cards::diff(p, diff, 15.0).pt(12.0).flex_wrap());
        }
    }
    body = body.child(toggle.mt(7.0));
    if expanded {
        for edited in [true, false] {
            for file in report.files.iter().filter(|file| file.edited == edited) {
                body = body.child(file_row(p, file));
            }
        }
        if report.more_files {
            body = body.child(p.caption("Additional files aren’t shown.").pt(6.0));
        }
    }
    body
}

fn worker_status(p: Paint, state: &str) -> El {
    let color = ink(p, state);
    let mark = icon(cards::glyph(state), 17.0).color(color);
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

fn workers(p: Paint, item: &Item, width: f32, collapsed: bool) -> El {
    let list = &item.workers;
    let id = item.id.clone();
    let toggle = panes::button(
        p,
        if collapsed {
            "Show workers"
        } else {
            "Hide workers"
        },
        move |s| {
            if s.workspace.id() == Some(&id) {
                s.workspace.work.workers_collapsed = Some(!collapsed);
            }
        },
    )
    .px(0.0)
    .h(32.0)
    .expanded(!collapsed)
    .child(section_label(p, "Workers"))
    .child(copy(&list.len().to_string(), 15.0, 445.0, p.k.c.text_muted))
    .child(chevron(p, !collapsed));
    let mut header = row().center_y().child(toggle).pt(12.0);
    if collapsed {
        header = header.child(spacer()).gap(6.0);
        for worker in list.iter().take(3) {
            header = header.child(cards::worker_tile(worker, p, 25.0));
        }
    }
    let mut body = col().child(rule(p)).child(header);
    if collapsed {
        return body;
    }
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

pub(super) fn content(s: &SettingsState, p: Paint, item: &Item, width: f32, short: bool) -> El {
    let compact = short || width < 460.0;
    col()
        .min_w(0.0)
        .child(task_title(item, p, compact))
        .child(details(s, p, item, width, compact))
}

fn details(s: &SettingsState, p: Paint, item: &Item, width: f32, compact: bool) -> El {
    let w = &s.workspace;
    let report = item.evidence.as_ref().filter(|r| !r.files.is_empty());
    let mut body = col().min_w(0.0);
    let agent = agent_result(item) && matches!(s.tab, Tab::Activity | Tab::Machines);
    if agent {
        body = body.child(answer(s, p, item, compact));
        // Only supplemental metadata belongs here. In particular, never use
        // the feed's "Turn ended" status as a substitute for a missing answer.
        let (_, detail) = parts(&item.detail);
        if !detail.is_empty()
            || artifact(item).is_some()
            || item.evidence.as_ref().is_some_and(|r| {
                r.passed.is_some()
                    || r.failed.is_some()
                    || (r.files.is_empty() && r.changes.is_some())
            })
        {
            body = body
                .child(rule(p).mt(22.0))
                .child(section_label(p, "Evidence").pt(16.0));
            if !detail.is_empty() {
                body = body.child(context(p, detail).pt(10.0));
            }
        }
    } else if item.state == "waiting" {
        body = body.child(decision(p, item, compact).pt(if compact { 12.0 } else { 30.0 }));
    } else {
        let gap = if compact || report.is_some() {
            22.0
        } else {
            40.0
        };
        body = body.child(activity(p, item, width).pt(gap));
    }
    body = evidence(p, item, body);
    if let Some(url) = artifact(item) {
        body = body.child(pull_request(p, item, url, s.preview).mt(4.0));
        if let Some(error) = &w.open_error {
            body = body.child(
                p.caption(error)
                    .color(p.k.c.danger.fg)
                    .role("status")
                    .wrap_anywhere(),
            );
        }
    }
    // Live decisions stay above long file and worker lists. For a finished
    // agent turn the reply is pinned outside the answer's scroll viewport.
    let controls = item.available_action().is_some();
    if controls && !agent {
        body = body.child(reply(s, p, item, width, compact));
    }
    if let Some(report) = report {
        body = body.child(files(p, item, report, w.work.files_expanded).pt(16.0));
    }
    if item.state == "working" && progress::editing(item) {
        if let Some((_, past)) = progress::steps(item)
            .split_last()
            .filter(|(_, past)| !past.is_empty())
        {
            body = body.child(changes(p, past).pt(24.0));
        }
    }
    if !item.workers.is_empty() {
        let collapsed = w.work.workers_collapsed.unwrap_or(agent);
        body = body.child(workers(p, item, width, collapsed).pt(16.0));
    }
    if !controls && !agent {
        body = body.child(reply(s, p, item, width, compact));
    }
    body
}

pub(super) fn reply(s: &SettingsState, p: Paint, item: &Item, width: f32, compact: bool) -> El {
    outcome(&s.workspace, p, &item.id, col()).child(actions(s, p, item, width, compact))
}

pub(super) fn outcome(w: &Workspace, p: Paint, id: &str, mut body: El) -> El {
    if let Some(receipt) = w.receipts.get(id).filter(|receipt| {
        !matches!(receipt.result, Some(Ok(_)))
            || w.item().is_none_or(|i| i.revision == receipt.revision)
    }) {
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
            body = body.child(p.caption("Local draft").pt(14.0)).child(copy(
                &edit.text,
                15.0,
                460.0,
                p.k.c.text_base,
            ));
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
            if s.reviewing_task() {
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

fn follow_up(s: &SettingsState, p: Paint, item: &Item, edit: &TextEdit) -> El {
    let (id, revision) = (item.id.clone(), item.revision.clone());
    let card = cards::Card::new(s, item);
    let target = format!("To: {} · {}", card.byline(), this_computer());
    let field = rune_kit::TextArea::new(edit)
        .label("Follow-up")
        .placeholder("Ask for a follow-up…")
        .width(None)
        .rows(3)
        .return_inserts_newline(true)
        .on_edit_opt(move |s: &mut SettingsState| {
            if !s.reviewing_task() {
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
        .gap(7.0)
        .child(copy(&target, 15.0, 550.0, p.k.c.text_base))
        .child(copy(&item.title, 15.0, 485.0, p.k.c.text_base));
    if let Some(project) = item.project.as_deref().filter(|name| *name != item.source) {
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
        .child(copy("Stop this task?", 15.0, 600.0, p.k.c.text_base))
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(cancel)
                .child(button.key("confirm-stop")),
        )
}

fn approval_buttons(p: Paint, item: &Item, preview: bool) -> El {
    let mut buttons = row().gap(9.0).flex_wrap();
    for (index, answer) in item.choices.iter().enumerate() {
        let primary = index == 1;
        let fg = if primary {
            p.k.c.bg_base
        } else {
            p.k.c.text_base
        };
        let fill = if primary {
            p.k.c.text_accent
        } else {
            p.k.c.layer_02
        };
        let label = if cards::approval(item) == Some("Plan ready") {
            crate::pill::plan_label(primary)
        } else {
            answer.as_str()
        };
        let mut button = row()
            .key(format!("decision-{index}"))
            .center()
            .px(15.0)
            .h(40.0)
            .radius(9.0)
            .fill(fill)
            .gap(6.0)
            .child(crate::pill::decision_icon(primary, fg))
            .child(copy(label, 14.5, 565.0, fg));
        if !preview {
            let (id, revision, choice) = (item.id.clone(), item.revision.clone(), answer.clone());
            button = interactive(p, button, label, move |s| {
                s.respond(&id, &revision, Reply::Answer(&choice));
            });
            if primary {
                button = button.hover(fill.alpha(0.90)).press(fill.alpha(0.80));
            }
        }
        buttons = buttons.child(button);
    }
    buttons
}

fn actions(s: &SettingsState, p: Paint, item: &Item, width: f32, compact: bool) -> El {
    let w = &s.workspace;
    let blocked = w
        .receipts
        .get(&item.id)
        .is_some_and(|r| r.blocks(&item.revision));
    let action = item.available_action().filter(|_| !blocked);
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
            Some("answer") if cards::approval(item).is_some() => {
                submit = Some(approval_buttons(p, item, s.preview));
            }
            Some("answer") => {
                let choice = w.work.selected.as_ref().filter(|c| c.matches(item));
                panel = panel.pt(if compact { 14.0 } else { 27.0 }).child(choices(
                    p,
                    item,
                    choice,
                    s.preview,
                    if compact || item.choices.len() > 3 {
                        11.0
                    } else {
                        20.0
                    },
                ));
                submit = Some(send_answer(p, choice, s.preview));
                #[cfg(target_os = "macos")]
                if item.source == "Haste" && !s.preview {
                    if let Some(task) = s.tasks.iter().find(|task| {
                        !task.choices.is_empty()
                            && task.approval.as_deref() == Some(item.detail.as_str())
                            && task.choices == item.choices
                            && haste_core::daemon::feed::task_id(task.id).as_deref()
                                == Some(item.id.as_str())
                    }) {
                        panel = panel
                            .child(row().child(crate::settings::home::live_controls(s, p, task)));
                    }
                }
            }
            Some("stop") => submit = Some(stop(p, item, w.confirming(item), s.preview)),
            Some("follow_up") => {
                if let Some(edit) = draft.filter(|d| {
                    !s.preview && (w.work.composing || item.state == "idle" || !d.text.is_empty())
                }) {
                    panel = panel.pt(14.0).child(follow_up(s, p, item, edit));
                } else {
                    let (id, revision) = (item.id.clone(), item.revision.clone());
                    let button = send_button(p, "Follow up", true);
                    submit = Some(if s.preview {
                        button
                    } else {
                        interactive(p, button, "Follow up", move |s| {
                            if s.workspace.actionable(&id, &revision).is_some() {
                                s.workspace.work.composing = true;
                            }
                        })
                        .hover(p.k.c.text_accent.alpha(0.9))
                        .press(p.k.c.text_accent.alpha(0.8))
                    });
                }
            }
            _ if item.state == "waiting" && !blocked && item.source == "Haste" => {
                panel = panel
                    .pt(16.0)
                    .child(p.caption("Use the Haste pill on this computer to review this task."));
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
    if submit.is_some() || s.tab == Tab::Activity {
        let mut bar = row().center_y().gap(10.0);
        if s.tab == Tab::Activity {
            bar = bar.child(panes::dismiss_button(p, item));
        }
        if let Some(button) = submit {
            if (width < 390.0 && action != Some("follow_up")) || w.confirming(item) {
                bar = col()
                    .gap(10.0)
                    .child(bar)
                    .child(row().child(spacer()).child(button));
            } else {
                bar = bar.child(spacer());
                if action == Some("follow_up") && width >= 400.0 {
                    bar = bar.child(p.caption(&cards::Card::new(s, item).byline()).truncate());
                }
                bar = bar.child(button);
            }
        }
        panel = panel.child(bar.pt(if compact {
            12.0
        } else if action == Some("answer") {
            20.0
        } else {
            16.0
        }));
    }
    panel
}
