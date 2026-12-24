//! Conversation shares the pill's non-activating drawer. Controls stay in the
//! capsule so scrolling a long answer never hides Copy, Dismiss or a task.
use super::*;

pub(super) const MAX_HEIGHT: f32 = 300.0;

impl PillOverlayState {
    pub(super) fn has_reading(&self) -> bool {
        matches!(self.state, PillState::Answer { .. } | PillState::Discover)
    }

    fn measure_reading(&mut self, [_, _, _, height]: [f32; 4], tx: &mut Tx) {
        // Fit short answers to Rune's wrapped lines, not a character count.
        let height = height.ceil().min(MAX_HEIGHT);
        if self.reading_height == height {
            tx.live_only();
        } else {
            self.reading_height = height;
            self.place();
        }
    }
}

fn anchor(s: &PillOverlayState) -> El {
    line()
        .gap(8.0)
        .pl(14.0)
        .pr(8.0)
        .child(el().key("hare").size(18.0, 18.0).pixels(&s.hare_pearl))
}

pub(super) fn reply(s: &PillOverlayState, message: &str) -> El {
    anchor(s).pr(16.0).child(status(message, PEARL_TEXT))
}

const PROMPT: &str = "What can I help with?";

pub(super) fn controls(s: &PillOverlayState, answer: Option<&str>) -> El {
    // On dismissal keep the icon anchor until the entire silhouette is gone.
    let open = (s.expanded || s.outgoing.is_some()) && s.panel == Panel::Reading;
    let mut bar = anchor(s);
    if !open {
        let preview = match answer {
            Some(body) => body.trim_start().lines().next().unwrap_or("Answer"),
            None => PROMPT,
        };
        bar = bar.child(status(preview, PEARL_TEXT).max_w(184.0));
    }

    let mut buttons = row().center_y().gap(2.0);
    if answer.is_some() {
        let (label, icon, tint) = match s.answer_copied {
            None => ("Copy", Glyph::Copy, PEARL_TEXT),
            Some(true) => ("Copied", Glyph::Check, VIOLET),
            Some(false) => ("Retry copy", Glyph::Alert, CORAL),
        };
        buttons = buttons.child(icon_button("answer-copy", label, icon, tint, |s, _| {
            if let PillState::Answer { text } = &s.state {
                s.answer_copied = Some(clipboard::copy_text(text).is_ok());
            }
        }));
    }
    bar.child(
        buttons
            .child(icon_button(
                "pill-expand",
                if open { "Collapse" } else { "Expand" },
                if open { Glyph::Collapse } else { Glyph::Expand },
                PEARL_TEXT,
                move |s, _| s.expand(!open),
            ))
            .child(icon_button(
                "pill-dismiss",
                "Dismiss",
                Glyph::Close,
                SLATE_MUTED,
                |s, _| {
                    if s.has_reading() {
                        s.set_pill_state(PillState::Idle);
                        s.sync_visibility();
                    }
                },
            )),
    )
}

pub(super) fn contents(s: &PillOverlayState, shell: El) -> El {
    let (key, content) = match s.display_state() {
        PillState::Answer { text: body } => ("answer-panel", answer_content(body)),
        PillState::Discover => ("discover-panel", discover()),
        // An incoming recording can retire a reader before the host shrinks.
        _ => return el(),
    };
    shell.key(key).child(
        col()
            .key("reading-scroll")
            .w_full()
            .min_h(0.0)
            .grow(1.0)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .scroll_edge_fade(12.0)
            .child(content.on_layout_tx(PillOverlayState::measure_reading)),
    )
}

fn answer_content(body: &str) -> El {
    let mut content = col().w_full().px(22.0).py(18.0).gap(12.0);
    let mut detail = body;
    if let Some((lead, rest)) = body.split_once("\n\n") {
        if !lead.contains('\n')
            && !lead.is_empty()
            && lead.chars().count() <= 90
            && !rest.trim().is_empty()
        {
            content = content.child(
                text(lead)
                    .w_full()
                    .font(SUBHEAD)
                    .color(TITLE_INK)
                    .wrap_anywhere(),
            );
            detail = rest;
        }
    }
    content.child(
        text(detail)
            .key("answer-text")
            .w_full()
            .font(BODY)
            .color(PEARL_TEXT)
            .wrap_anywhere(),
    )
}

fn discover() -> El {
    let mut examples = col().w_full().px(10.0).py(10.0)
        .child(text(PROMPT).pl(12.0).font(HEADING).color(TITLE_INK))
        .child(
            text("Speak in a text field to type. Use the Command shortcut to ask or run a command anywhere.")
                .px(12.0)
                .py(4.0)
                .font(LABEL)
                .color(PEARL_TEXT)
                .wrap(),
        );
    for (key, icon, phrase) in [
        ("example-app", Glyph::Settings, "Open Haste Settings"),
        (
            "example-browser",
            Glyph::Browser,
            "Open GitHub in a new tab",
        ),
        ("example-window", Glyph::Split, "Split this window left"),
        ("example-media", Glyph::Pause, "Pause Spotify"),
        (
            "example-code",
            Glyph::Code,
            "Check this page for console errors",
        ),
        (
            "example-question",
            Glyph::Question,
            "What does HTTP 429 mean?",
        ),
    ] {
        examples = examples.child(
            row()
                .key(key)
                .label(phrase)
                .w_full()
                .h(40.0)
                .px(12.0)
                .center_y()
                .gap(12.0)
                .radius(14.0)
                .hover(PEARL_TEXT.alpha(0.07))
                .press(VIOLET_SOFT)
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut PillOverlayState| {
                    // A recording or dismissal can interrupt a press before release.
                    if s.expanded
                        && s.panel == Panel::Reading
                        && matches!(s.state, PillState::Discover)
                    {
                        (s.callbacks.on_command)(SessionCommand::Example(phrase));
                    }
                })
                .child(glyph(icon, VIOLET))
                .child(text(phrase).font(LABEL).color(PEARL_TEXT).grow(1.0))
                .child(glyph(Glyph::Arrow, SLATE_MUTED)),
        );
    }
    examples
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discover_runs_only_the_chosen_example_and_cancels_an_interrupted_press() {
        let (tx, commands) = std::sync::mpsc::channel();
        let mut state = PillOverlayState::new(
            false,
            PillCallbacks {
                on_command: Arc::new(move |command| tx.send(command).unwrap()),
                ..Default::default()
            },
        );
        state.set_pill_state(PillState::Discover);
        state.settle_geometry();
        let size = state.surface_size();
        let mut rt = rune::Runtime::with_text(
            state,
            pill_view,
            size,
            rune::Env::default(),
            rune::text::TextSystem::new(FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.click("example-question");
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::Example("What does HTTP 429 mean?"))
        ));

        let (x, y) = rt.find("example-app").unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.state.set_pill_state(PillState::Listening {
            locked: false,
            command: false,
            partial: String::new(),
        });
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert!(commands.try_recv().is_err());
    }
}
