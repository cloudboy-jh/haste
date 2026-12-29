//! A single local task can stay in the floating host from kickoff to receipt.
//! Multiple tasks and explicit steering still use the full task drawer.
use super::*;

impl PillOverlayState {
    // Session IDs are retired before a completion reaches the UI. Carry the
    // resolved receipt through exactly one single-task → result handoff.
    pub(crate) fn set_activity_target(&mut self, target: Option<String>) {
        self.outgoing_target = self.activity_target.take().filter(|_| {
            target.is_none() && matches!(self.tasks.as_slice(), [task] if task.selected)
        });
        self.activity_target = target;
    }

    pub(super) fn has_dispatch(&self) -> bool {
        match (&self.state, self.tasks.as_slice()) {
            (PillState::NeedsApproval { action }, [task]) => {
                task.selected && !task.stopping && task.approval.as_ref() == Some(action)
            }
            (PillState::ToolRunning { .. } | PillState::Thinking, [task]) => {
                task.selected && task.approval.is_none()
            }
            (PillState::Done { summary, artifacts }, []) => {
                !quick_result(artifacts)
                    || summary.contains('\n')
                    || summary.len() > 56
                    || artifacts
                        .report
                        .attempts
                        .iter()
                        .any(|a| matches!(a.action.as_str(), "browser_tabs" | "media_control"))
            }
            _ => false,
        }
    }

    pub(super) fn present_dispatch(&mut self, old: &PillState) -> bool {
        let outgoing = self.outgoing_target.take();
        if self.tasks.is_empty() {
            self.activity_target =
                outgoing.filter(|_| matches!(self.state, PillState::Done { .. }));
        }
        if !self.has_dispatch() {
            if self.dispatch_open() {
                self.expand(false);
            }
            return false;
        }
        // Don't reopen over a deliberate collapse or a switch to the full
        // controls on every tool call. A decision or result is a new surface.
        let id = self.tasks.first().map(|task| task.id);
        let changed = id != self.dispatch_task;
        self.dispatch_task = id;
        changed
            || !matches!(
                (&self.state, old),
                (
                    PillState::Thinking | PillState::ToolRunning { .. },
                    PillState::Thinking | PillState::ToolRunning { .. }
                ) | (
                    PillState::NeedsApproval { .. },
                    PillState::NeedsApproval { .. }
                )
            )
    }

    pub(super) fn open_dispatch(&mut self) {
        if !self.dispatch_open() || !self.has_dispatch() {
            return;
        }
        self.expand(false);
        (self.callbacks.on_open_activity)(self.activity_target.clone());
    }
}

fn button(c: &PillColors, key: &str, label: &str, primary: bool, mark: Option<Glyph>) -> El {
    let (bg, ink, border) = if primary {
        (c.primary, c.neutral.0, c.primary)
    } else {
        c.neutral
    };
    let mut button = row()
        .key(key)
        .role("button")
        .label(label)
        .h(33.0)
        .px(12.0)
        .center()
        .radius(10.0)
        .fill(bg)
        .border(1.0, border)
        .hover(ink.alpha(0.08))
        .press(ink.alpha(0.16))
        .cursor(Cursor::Pointer);
    if let Some(mark) = mark {
        button = button.gap(5.0).child(glyph(mark, ink));
    }
    button.child(text(label).font(geist(14.0, 560.0)).color(ink))
}

fn link(c: &PillColors, key: &str, label: &str) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(33.0)
        .center_y()
        .cursor(Cursor::Pointer)
        .radius(8.0)
        .hover(c.text.alpha(0.08))
        .press(c.text.alpha(0.16))
        .child(text(label).font(LABEL).color(c.muted))
}

fn mark(side: f32) -> El {
    el().size(side, side)
        .radius(side * 0.28)
        .pixels(&crate::icons::app_icon_pixels())
        .a11y_hidden()
}

fn source(c: &PillColors) -> El {
    row()
        .center_y()
        .gap(8.0)
        .pb(14.0)
        .child(mark(25.0))
        .child(text(app_label!("")).font(geist(14.0, 600.0)).color(c.title))
        .child(spacer())
        .child(
            rune::icon(&crate::settings::controls::MONITOR, 16.0)
                .color(c.muted)
                .a11y_hidden(),
        )
        .child(text("This Mac").font(geist(13.0, 450.0)).color(c.muted))
        .child(icon_button(
            "dispatch-hide",
            "Hide",
            Glyph::Close,
            c.muted,
            |s, _| {
                s.expand(false);
            },
        ))
}

fn detail(c: &PillColors, heading: &str, body: &str) -> El {
    let mut content = col().w_full().px(25.0).py(22.0).child(source(c)).child(
        text(heading)
            .role("heading")
            .w_full()
            .font(HEADING)
            .color(c.title)
            .wrap_anywhere(),
    );
    if !body.is_empty() {
        content = content.child(
            text(body)
                .pt(7.0)
                .w_full()
                .font(geist(15.0, 420.0).lh(22.0))
                .color(c.text)
                .wrap_anywhere(),
        );
    }
    content
}

fn approval(task: &TaskView, prompt: &str, c: &PillColors) -> El {
    let id = task.id;
    let decide = |yes| {
        let key = if yes { "approve" } else { "deny" };
        let mark = if yes { Glyph::Check } else { Glyph::Close };
        button(
            c,
            &format!("{key}-{id}"),
            decision_label(prompt, yes),
            yes,
            Some(mark),
        )
        .on_press(move |s: &mut PillOverlayState| {
            // TaskView IDs are single-approval capabilities. Re-check them
            // on release even if the replacement prompt has identical text.
            if s.dispatch_open()
                && s.has_dispatch()
                && s.tasks.first().is_some_and(|t| {
                    t.id == id && t.approval.is_some() && t.choices.is_empty() && !t.stopping
                })
            {
                (s.callbacks.on_command)(SessionCommand::Decide(id, yes));
            }
        })
    };
    let open = activity_link(c, id);
    let bar = row()
        .pt(16.0)
        .center_y()
        .gap(8.0)
        .child(open)
        .child(spacer());
    let (body, actions) = if task.choices.is_empty() {
        (
            prompt.strip_prefix("Plan: ").unwrap_or(prompt),
            bar.child(decide(false)).child(decide(true)),
        )
    } else {
        (prompt, bar.child(stop(c, id)))
    };
    detail(c, &task.title, body)
        .key(format!("prompt-{id}"))
        .child(actions)
}

fn activity_link(c: &PillColors, id: u64) -> El {
    link(c, "dispatch-activity", "View in Activity")
        .gap(5.0)
        .child(
            rune::icon(&rune_theme_opencode::icons::ARROW_UP_RIGHT, 15.0)
                .color(c.muted)
                .a11y_hidden(),
        )
        .on_press(move |s: &mut PillOverlayState| {
            if s.tasks.first().is_some_and(|t| t.id == id) {
                s.open_dispatch();
            }
        })
}

fn stop(c: &PillColors, id: u64) -> El {
    button(
        c,
        &format!("pill-stop-{id}"),
        "Stop",
        false,
        Some(Glyph::Stop),
    )
    .on_press(move |s: &mut PillOverlayState| {
        if s.dispatch_open()
            && s.has_dispatch()
            && s.tasks.first().is_some_and(|t| t.id == id && !t.stopping)
        {
            (s.callbacks.on_command)(SessionCommand::StopTask(id));
        }
    })
}

fn progress(task: &TaskView, activity: &str, c: &PillColors) -> El {
    let id = task.id;
    let title = col()
        .key(format!("controls-{id}"))
        .label("Show task controls")
        .role("button")
        .cursor(Cursor::Pointer)
        .min_w(0.0)
        .grow(1.0)
        .gap(3.0)
        .child(text(&task.title).font(SUBHEAD).color(c.title).truncate())
        .child(text(activity).font(BODY).color(c.text).truncate())
        .on_press(move |s: &mut PillOverlayState| {
            if s.tasks.first().is_some_and(|t| t.id == id) {
                s.set_panel(Panel::Tasks, true);
            }
        });
    let mut actions = row().center_y().child(activity_link(c, id)).child(spacer());
    if !task.stopping {
        actions = actions.child(stop(c, id));
    }
    col()
        .w_full()
        .px(25.0)
        .py(18.0)
        .gap(12.0)
        .child(
            row()
                .center_y()
                .gap(13.0)
                .child(mark(33.0))
                .child(title)
                .child(icon_button(
                    "dispatch-hide",
                    "Hide",
                    Glyph::Close,
                    c.muted,
                    |s, _| {
                        s.expand(false);
                    },
                )),
        )
        .child(actions)
}

fn result(s: &PillOverlayState, summary: &str, c: &PillColors) -> El {
    let revision = s.revision;
    let (heading, body) = summary.split_once('\n').unwrap_or((summary, ""));
    let dismiss =
        link(c, "dispatch-dismiss", "Dismiss").on_press(move |s: &mut PillOverlayState| {
            if s.revision == revision && matches!(s.state, PillState::Done { .. }) {
                s.dismiss_feedback(revision);
            }
        });
    let review = button(c, "dispatch-review", "Review result", true, None).on_press(
        move |s: &mut PillOverlayState| {
            if s.revision == revision {
                s.open_dispatch();
            }
        },
    );
    detail(c, heading, body.trim()).child(
        row()
            .pt(16.0)
            .center_y()
            .child(dismiss)
            .child(spacer())
            .child(review),
    )
}

pub(super) fn contents(s: &PillOverlayState, shell: El) -> El {
    let c = s.colors();
    let content = match (s.display_state(), s.tasks.as_slice()) {
        (PillState::Done { summary, .. }, []) => result(s, summary, c),
        (PillState::NeedsApproval { action }, [task]) if task.approval.as_ref() == Some(action) => {
            approval(task, action, c)
        }
        (PillState::ToolRunning { activity, .. }, [task]) => progress(task, activity, c),
        (PillState::Thinking, [task]) => progress(task, "Reviewing request…", c),
        _ => return shell.inert(),
    };
    shell.key("dispatch-panel").child(
        col()
            .key("task-list")
            .min_h(0.0)
            .grow(1.0)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .scroll_edge_fade(10.0)
            .child(content.on_layout_tx(PillOverlayState::measure_reading)),
    )
}
