use super::*;
use crate::settings::controls::{Paint, ACTIVITY};
use haste_core::storage::HistoryEntry;
use rune::{col, el, icon, row, text, Color, El, Icon, TextStyle, Tx};
use rune_theme_opencode::icons;
use std::borrow::Cow;

static RUNNING: Icon = Icon {
    name: "activity-running",
    view: 24.0,
    body: "<circle cx='12' cy='12' r='9' fill='none' stroke='currentColor' stroke-width='2'/><circle cx='12' cy='12' r='5' fill='currentColor'/>",
};

pub(super) fn glyph(state: &str) -> &'static Icon {
    match state {
        "working" => &RUNNING,
        "waiting" => &work::QUESTION,
        "finished" => &icons::CIRCLE_CHECK,
        "cancelled" => &icons::CIRCLE_BAN_SIGN,
        "idle" => &icons::OUTLINE_DOTS,
        _ => &icons::CIRCLE_EXCLAMATION,
    }
}

pub(super) fn approval(item: &Item) -> Option<&'static str> {
    if item.source != "Haste"
        || item.available_action() != Some("answer")
        || item.revision.ends_with("-choice")
    {
        return None;
    }
    match item.choices.as_slice() {
        [no, yes] if no == "No, cancel" && yes == "Yes, run plan" => Some("Plan ready"),
        [no, yes] if no == "Deny" && yes == "Approve" => Some("Needs approval"),
        _ => None,
    }
}

fn line(label: &str, size: f32, weight: f32, color: Color) -> El {
    text(label)
        .font(TextStyle::new(size, weight).lh((size * 1.35).round()))
        .color(color)
        .min_w(0.0)
        .truncate()
}

pub(super) fn diff(p: Paint, changes: &feed::Changes, size: f32) -> El {
    row()
        .center_y()
        .gap(6.0)
        .min_w(0.0)
        .child(line(
            &quantity(changes.files as usize, "file"),
            size,
            440.0,
            p.k.c.text_muted,
        ))
        .child(line(
            &format!("+{}", changes.added),
            size,
            600.0,
            p.success(),
        ))
        .child(line(
            &format!("−{}", changes.removed),
            size,
            600.0,
            p.k.c.danger.fg,
        ))
}

impl Workspace {
    pub(crate) fn attention(&self) -> usize {
        self.snapshot().map_or(0, |feed| {
            feed.items.iter().filter(|i| section(i) == 0).count()
        })
    }
}

pub(super) fn worker_tile(worker: &feed::Worker, p: Paint, size: f32) -> El {
    match worker.harness.as_deref().filter(|name| !name.is_empty()) {
        Some(name) => panes::tile(name, size),
        None => el()
            .size(size, size)
            .center()
            .radius(size * 0.28)
            .fill(p.k.c.layer_03)
            .child(
                icon(&ACTIVITY, size * 0.66)
                    .color(p.k.c.icon_base)
                    .a11y_hidden(),
            ),
    }
}

pub(super) fn age(item: &Item) -> String {
    match elapsed(item) {
        None => String::new(),
        Some(0..60) => "Just now".into(),
        Some(n @ 60..3600) => format!("{}m", n / 60),
        Some(n @ 3600..86400) => format!("{}h", n / 3600),
        Some(n) => format!("{}d", n / 86400),
    }
}

/// Only a journal-linked local command can supply a result. A matching title,
/// timestamp or an agent's claim is not evidence that Haste paused a player.
pub(super) struct Card<'a> {
    pub item: &'a Item,
    pub entry: Option<&'a HistoryEntry>,
    pub app: &'a str,
    pub player: Option<&'static str>,
}

impl<'a> Card<'a> {
    pub fn new(s: &'a SettingsState, item: &'a Item) -> Self {
        let entry = s
            .workspace
            .links
            .get(&item.id)
            .filter(|_| item.source == "Haste" && is_result(item))
            .and_then(|id| s.history.iter().find(|e| e.id == *id));
        let player = entry
            .filter(|e| {
                item.state == "finished"
                    && e.status == "done"
                    && e.steps
                        .iter()
                        .any(|step| step == "Send playback or speaker command")
            })
            .and_then(|e| match e.summary.as_str() {
                "Spotify is paused." => Some("Spotify"),
                "Apple Music is paused." => Some("Apple Music"),
                _ => None,
            });
        let app = match player {
            Some(name) => name,
            None => panes::identity(item),
        };
        Self {
            item,
            entry,
            app,
            player,
        }
    }

    pub fn title(&self) -> &str {
        if self.player.is_some() {
            return "Playback paused";
        }
        self.entry
            .map(crate::settings::pages::history_title)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.item.title)
    }

    pub fn matches(&self, query: &str) -> bool {
        let i = self.item;
        query.is_empty()
            || [
                self.title(),
                self.app,
                &i.source,
                &i.detail,
                panes::status(&i.state),
                i.project.as_deref().unwrap_or_default(),
                i.model.as_deref().unwrap_or_default(),
                self.entry.map_or("", |e| &e.summary),
            ]
            .into_iter()
            .any(|v| v.to_lowercase().contains(query))
    }

    fn status(&self) -> &'static str {
        let item = self.item;
        match item.state.as_str() {
            "waiting" if approval(item).is_some() => "Needs approval",
            "waiting" if item.available_action() == Some("answer") => "Needs an answer",
            "working" if progress::editing(item) => "Editing",
            "working"
                if matches!(
                    progress::steps(item).last().map(String::as_str),
                    Some("Test" | "Tests" | "Testing")
                ) =>
            {
                "Running tests"
            }
            state => panes::status(state),
        }
    }

    fn proof(&self) -> Cow<'_, str> {
        let item = self.item;
        if approval(item) == Some("Plan ready") {
            return "Plan ready".into();
        }
        if item.state == "waiting" {
            return item
                .detail
                .lines()
                .next()
                .unwrap_or_else(|| self.status())
                .into();
        }
        if self.player.is_some() {
            let host = crate::activity::this_computer()
                .strip_prefix("This ")
                .unwrap_or("Mac");
            return format!("Paused on {host}").into();
        }
        if item.state == "working" && item.source == "Compi" {
            if let Some(step) = item.detail.lines().next() {
                return step.into();
            }
        }
        if let Some(e) = &item.evidence {
            if let Some(n) = e.failed.filter(|n| *n > 0) {
                return format!("{} failed", quantity(n as usize, "test")).into();
            }
            if let Some(n) = e.passed {
                return format!("{} passed", quantity(n as usize, "test")).into();
            }
        }
        self.entry
            .map(|e| e.summary.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&item.detail)
            .lines()
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.status())
            .into()
    }

    pub fn row(&self, w: &Workspace, p: Paint, active: bool) -> El {
        let item = self.item;
        let c = &p.k.c;
        let ink = panes::ink(p, &item.state);
        let waiting = item.state == "waiting";
        let title = self.title();
        let project = item
            .project
            .as_deref()
            .filter(|name| !name.is_empty() && *name != self.app);
        let location = project.unwrap_or(crate::activity::this_computer());
        let status = self.status();
        let changes = item.evidence.as_ref().and_then(|e| {
            e.changes
                .as_ref()
                .filter(|_| item.state == "finished" && !e.failed.is_some_and(|n| n > 0))
        });
        let proof = changes.map_or_else(
            || self.proof(),
            |d| Cow::Owned(format!("{} files, +{}, −{}", d.files, d.added, d.removed)),
        );
        let (id, revision) = (item.id.clone(), item.revision.clone());
        let mut card = row()
            .key(format!("work-{id}"))
            .role("button")
            .checked(active)
            .label(format!(
                "{title}, {}, {location}, {status}, {proof}",
                self.app
            ))
            .focusable(true)
            .focus_ring(1.5, -1.0, c.border_focus)
            .hover(c.layer_02)
            .press(c.pressed)
            .radius(12.0)
            .px(12.0)
            .gap(12.0)
            .center_y()
            .on_press(move |s: &mut SettingsState, _: &mut Tx| {
                s.workspace.select_presented(&id, &revision)
            })
            .child(panes::app_tile(w, self.app, 30.0));
        if active {
            card = card
                .fill(c.bg_accent.alpha(0.17))
                .border(1.0, c.text_accent.alpha(0.28));
        }

        let heading = line(
            title.lines().next().unwrap_or_default(),
            15.5,
            585.0,
            c.text_base,
        );
        let mark = icon(glyph(&item.state), 16.0).color(ink).a11y_hidden();
        let size = 12.5;
        let evidence = match changes {
            Some(d) => diff(p, d, size),
            None => line(
                &proof,
                size,
                440.0,
                if waiting { ink } else { c.text_muted },
            ),
        };
        let age = line(&age(item), size, 435.0, c.text_muted);
        let info = col().grow(1.0).min_w(0.0).gap(4.0);
        let mut subtitle = row().center_y().gap(6.0).child(mark).child(evidence);
        if let Some(project) = project {
            subtitle = subtitle.child(line(&format!("·  {project}"), size, 440.0, c.text_muted));
        }
        card.h(73.0).child(
            info.child(
                row()
                    .center_y()
                    .gap(6.0)
                    .child(heading.grow(1.0))
                    .child(age),
            )
            .child(subtitle),
        )
    }
}
