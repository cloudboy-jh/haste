use super::*;
use crate::settings::controls::{Paint, ACTIVITY};
use haste_core::storage::HistoryEntry;
use rune::{col, el, icon, row, text, Color, El, Icon, TextStyle, Tx};
use rune_theme_opencode::icons;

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
            return "Pause playback";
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

    pub fn row(&self, p: Paint, active: bool) -> El {
        static RUNNING: Icon = Icon { name: "activity-running", view: 24.0,
            body: "<circle cx='12' cy='12' r='9' fill='none' stroke='currentColor' stroke-width='2'/><circle cx='12' cy='12' r='5' fill='currentColor'/>" };
        let k = p.k;
        let item = self.item;
        let id = item.id.clone();
        let revision = item.revision.clone();
        let title = self.title();
        let small = TextStyle::new(13.0, 410.0).lh(18.0);
        let mut agent = row()
            .center_y()
            .gap(7.0)
            .min_w(0.0)
            .grow(1.0)
            .child(panes::tile(self.app, 22.0))
            .child(
                text(self.app)
                    .font(TextStyle::new(13.0, 510.0))
                    .color(k.c.text_base)
                    .truncate(),
            );
        if let Some(model) = &item.model {
            agent = agent.child(
                text(format!("·  {model}"))
                    .font(small)
                    .color(k.c.text_muted)
                    .min_w(0.0)
                    .truncate(),
            );
        }
        let (glyph, description) = match item.state.as_str() {
            "working" => (
                &RUNNING,
                item.detail
                    .lines()
                    .next()
                    .filter(|v| !v.is_empty())
                    .unwrap_or("Working"),
            ),
            "waiting" if item.available_action() == Some("answer") => {
                (&icons::SPEECH_BUBBLE, "Needs an answer")
            }
            "waiting" => (&icons::SPEECH_BUBBLE, "Needs attention"),
            "finished" => (
                &icons::CIRCLE_CHECK,
                if self.player.is_some() {
                    "Paused"
                } else {
                    "Finished"
                },
            ),
            "cancelled" => (&icons::CIRCLE_BAN_SIGN, "Cancelled"),
            "idle" => (&icons::OUTLINE_DOTS, "Idle"),
            state => (&icons::CIRCLE_EXCLAMATION, panes::status(state)),
        };
        let ink = panes::ink(p, &item.state);
        let mut bottom = row()
            .center_y()
            .gap(8.0)
            .child(icon(glyph, 16.0).color(ink).a11y_hidden())
            .child(
                text(description)
                    .font(small)
                    .color(if section(item) == 0 {
                        ink
                    } else {
                        k.c.text_muted
                    })
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            );
        if let Some(project) = item
            .project
            .as_deref()
            .or((item.source == "Haste").then_some("Haste"))
        {
            bottom = bottom.child(
                text(project)
                    .font(small)
                    .color(k.c.text_muted)
                    .max_w(90.0)
                    .truncate(),
            );
        }
        let mut card = col()
            .key(format!("work-{id}"))
            .role("button")
            .checked(active)
            .label(format!("{title}, {}, {description}", self.app))
            .focusable(true)
            .focus_ring(1.5, -1.0, k.c.border_focus)
            .hover(k.c.layer_02)
            .press(k.c.pressed)
            .radius(15.0)
            .px(14.0)
            .py(12.0)
            .gap(3.0)
            .on_press(move |s: &mut SettingsState, _: &mut Tx| {
                s.workspace.select_presented(&id, &revision)
            })
            .child(
                row()
                    .center_y()
                    .gap(6.0)
                    .child(agent)
                    .child(text(age(item)).font(small).color(k.c.text_faint)),
            )
            .child(
                text(title.lines().next().unwrap_or_default())
                    .font(TextStyle::new(16.5, 555.0).lh(21.0))
                    .color(k.c.text_base)
                    .truncate(),
            )
            .child(bottom);
        if active {
            card = card
                .fill(Color::srgb(if k.dark { 0x282337 } else { 0xeae7fa }))
                .border(1.0, k.c.text_accent.alpha(0.28));
        }
        card
    }
}
