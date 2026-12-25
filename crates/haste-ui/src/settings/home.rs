use super::*;
use crate::holo_painter::HoloUniforms;
use haste_core::hotkey::shortcut_label;
use haste_core::session::SessionCommand;
use haste_core::voice::{VoiceLevel, VOICE_BANDS};
use rune::Live;
use tokio::sync::mpsc;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Recording {
    pub locked: bool,
    pub command: bool,
}

pub(crate) struct Mercury {
    pub commands: Option<mpsc::UnboundedSender<SessionCommand>>,
    pub recording: Option<Recording>,
    pub level: VoiceLevel,
    pub pose: crate::hare::Pose,
    pub playback: crate::hare::Playback,
    pub focused: bool,
    pub system_reduce_motion: bool,
    on_screen: bool,
    rect: Live<[f32; 4]>,
}

impl Default for Mercury {
    fn default() -> Self {
        Self {
            commands: None,
            recording: None,
            level: VoiceLevel::default(),
            pose: Default::default(),
            playback: Default::default(),
            focused: false,
            system_reduce_motion: false,
            on_screen: false,
            rect: Live::new([0.0; 4]),
        }
    }
}

pub(crate) fn poll(s: &mut SettingsState, clock: f64, tx: &mut Tx) -> bool {
    let m = &mut s.mercury;
    let active = s.tab == Tab::Home
        && s.settings.first_run_complete
        && m.visible()
        && !s.settings.pill.reduce_motion
        && !m.system_reduce_motion;
    m.playback
        .poll(m.pose.with_tasks(&s.tasks), clock, active, tx);
    false
}

impl Mercury {
    pub(crate) fn visible(&self) -> bool {
        self.focused && self.on_screen
    }

    // Use the same shader and point geometry as the floating pill, enlarged for Home.
    pub(crate) fn uniforms(&self, size: (u32, u32), scale: f32, reduced: bool) -> HoloUniforms {
        let [x, y, w, h] = self.rect.get();
        let zoom = 2.0;
        let px = scale * zoom;
        let mut bands = [0.0; 28];
        let recording = self.recording.is_some();
        if let Some(mode) = self.recording {
            for (to, from) in bands.iter_mut().zip(self.level.bands) {
                *to = if reduced {
                    self.level.amplitude
                } else {
                    from as f32 / 255.0
                };
            }
            bands[VOICE_BANDS] = f32::from(mode.command);
        }
        HoloUniforms {
            size: [size.0 as f32 / px, size.1 as f32 / px, w / zoom, h / zoom],
            geom: [
                (x + w * 0.5) / zoom,
                (y + h * 0.5) / zoom,
                h / (2.0 * zoom),
                px,
            ],
            anim: [
                1.6,
                self.level.amplitude,
                if reduced { 3.0 } else { 2.0 },
                1.0,
            ],
            weights: [0.0; 4],
            matrix: [14.0, 0.0, 4.0, f32::from(recording)],
            bands,
            panel: [0.0; 4],
            join: [0.0; 4],
            mercury: [f32::from(!recording), 0.0, 0.0, 1.0],
            hare: self.pose.sample(0.0, reduced),
            slot: [0.0; 4],
        }
    }

    fn send(&self, command: SessionCommand) {
        if let Some(tx) = &self.commands {
            let _ = tx.send(command);
        }
    }
}

pub(super) fn status(s: &SettingsState, p: Paint) -> El {
    let k = p.k;
    let color = if s.paused {
        k.c.text_faint
    } else if s.mercury.recording.is_some() {
        k.c.text_accent
    } else if s.voice_ready() {
        p.success()
    } else {
        k.c.text_muted
    };
    let mut line = row()
        .center_y()
        .gap(9.0)
        .child(el().size(7.0, 7.0).radius(4.0).fill(color))
        .child(
            text(s.voice_status())
                .font(k.ty.ui_medium)
                .color(k.c.text_muted),
        );
    if s.voice_ready() && !s.preview {
        line = line.child(p.button(app_label!("Pause "), |s| s.pause_voice(true)));
    }
    line
}

pub(super) fn page(s: &SettingsState, p: Paint) -> El {
    let k = p.k;
    let recording = s.mercury.recording;
    let label = match recording {
        Some(Recording { locked: true, .. }) => "Click to finish",
        Some(_) => "Release to finish",
        None if !s.tasks.is_empty() || !s.activity.is_empty() => "Check the floating pill",
        None if !s.voice_ready() => "Voice setup",
        None => "Click to speak",
    };
    let mut pill = rune::effect(crate::pill::HOLO_EFFECT_MARK)
        .key(if recording.is_some() {
            "home-stop"
        } else {
            "home-talk"
        })
        .size(if recording.is_some() { 320.0 } else { 208.0 }, 80.0)
        .drawn_rect_into(&s.mercury.rect)
        .on_visible(|s: &mut SettingsState, visible, tx| {
            s.mercury.on_screen = visible;
            tx.live_only();
            tx.request_poll();
        })
        .radius(40.0)
        .label(label);
    if recording.is_some_and(|r| r.locked)
        || (recording.is_none() && s.voice_ready() && s.tasks.is_empty() && s.activity.is_empty())
    {
        pill = pill
            .role("button")
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .focus_ring(2.0, 3.0, k.c.border_focus)
            .on_press(move |s: &mut SettingsState, _: &mut Tx| {
                if s.mercury.recording != recording {
                    return;
                }
                if recording.is_some() {
                    s.mercury.send(SessionCommand::StopListening);
                } else if s.voice_ready() && s.tasks.is_empty() && s.activity.is_empty() {
                    // Home has focus, not a text field. Never paste into the app behind it.
                    s.mercury
                        .send(SessionCommand::StartListening { command: true });
                }
            });
    }
    let mut content = col()
        .grow(1.0)
        .min_h(0.0)
        .px(32.0)
        .pb(28.0)
        .center()
        .child(spacer());
    #[cfg(target_os = "macos")]
    if let Some(cards) = crate::activity::cards(s, p) {
        content = content.child(cards).child(el().h(34.0));
    }
    #[cfg(not(target_os = "macos"))]
    if let Some(task) = s
        .tasks
        .iter()
        .find(|t| t.selected)
        .or_else(|| s.tasks.first())
    {
        content = content
            .child(
                p.surface("current")
                    .w(480.0)
                    .padding(20.0)
                    .gap(6.0)
                    .child(p.value(&task.title))
                    .child(p.caption(task.approval.as_deref().unwrap_or(&task.activity))),
            )
            .child(el().h(34.0));
    }
    content = content.child(pill).child(
        text(label)
            .pt(24.0)
            .font(TextStyle::new(19.0, 580.0))
            .color(k.c.text_base),
    );
    if recording.is_some()
        || (s.voice_ready() && s.hotkey_error.is_none() && s.permission_needed().is_none())
    {
        let hint = match recording {
            Some(_) => "Escape to cancel".to_string(),
            None => format!(
                "{} to dictate in a text field   ·   {} for commands",
                shortcut_label(&s.settings.talk_hotkey),
                shortcut_label(&s.settings.command_hotkey)
            ),
        };
        content = content.child(text(hint).pt(9.0).font(k.ty.ui).color(k.c.text_muted));
    } else if s.activity.is_empty() {
        content = content
            .child(el().h(12.0))
            .child(pages::voice_card(s, p).w_full().max_w(600.0));
    }
    let mut tools = row()
        .center_y()
        .gap(10.0)
        .child(p.button("Microphone", |s| s.navigate(Tab::Voice)));
    #[cfg(target_os = "macos")]
    {
        let device = if s.remote.device.as_ref().is_some_and(|d| d.connected) {
            "iPhone connected"
        } else {
            "iPhone sharing"
        };
        tools = tools.child(p.button(device, |s| s.navigate(Tab::Devices)));
    }
    content.child(spacer()).child(tools)
}

pub(super) fn discover(s: &SettingsState, p: Paint) -> El {
    let mut page = p.page("discover").child(p.caption(&format!(
        "Use {} for commands anywhere, or choose an example to run it now.",
        shortcut_label(&s.settings.command_hotkey)
    )));
    for (heading, examples) in [
        (
            "Ask Haste",
            ["What time is it?", "What does HTTP 429 mean?"],
        ),
        (
            "On this computer",
            ["What apps are running?", "How many displays are connected?"],
        ),
        ("Shortcuts", ["Open Haste Settings", "Open Haste History"]),
    ] {
        page = page.child(p.section(
            heading,
            p.group(
                heading,
                examples.into_iter().map(|phrase| {
                    row()
                        .key(phrase)
                        .role("button")
                        .label(phrase)
                        .focusable(true)
                        .focus_ring(1.5, -1.0, p.k.c.border_focus)
                        .center_y()
                        .px(18.0)
                        .h(58.0)
                        .gap(14.0)
                        .hover(p.k.c.hover)
                        .press(p.k.c.pressed)
                        .on_press(move |s: &mut SettingsState, _: &mut Tx| {
                            s.mercury.send(SessionCommand::Example(phrase))
                        })
                        .child(icon(&SPEECH, 18.0).color(p.k.c.text_accent))
                        .child(p.value(phrase))
                        .child(spacer())
                        .child(icon(&NEXT, 14.0).color(p.k.c.icon_muted))
                }),
            ),
        ));
    }
    page
}

pub(super) fn age_label(now: u64, timestamp: u64) -> String {
    let minutes = now.saturating_sub(timestamp) / 60_000;
    match minutes {
        0 => "Just now".into(),
        1..60 => format!("{minutes}m ago"),
        60..1440 => format!("{}h ago", minutes / 60),
        _ => format!("{}d ago", minutes / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_stops_on_blur_or_navigation_and_does_not_replay_a_hidden_result() {
        let (send, _events) = std::sync::mpsc::channel();
        let mut spec = rune::AppSpec::without_init("Home", WINDOW_MIN_SIZE, view);
        spec.fonts = crate::pill::FONTS;
        spec.families = rune_theme_opencode::FAMILIES;
        spec.poll = Some(poll);
        let app = rune::App::new_with(spec, move || {
            SettingsState::new(
                Settings {
                    first_run_complete: true,
                    ..Default::default()
                },
                vec![],
                UiActions {
                    dispatch: Arc::new(move |action| send.send(action).unwrap()),
                },
            )
        })
        .on_focus(|s, focused, _| s.mercury.focused = focused);
        let mut rt = app.headless_runtime(WINDOW_MIN_SIZE, rune::Env::default());
        rt.window_focus(true);
        rt.frame(0.0);
        rt.frame(0.02);
        assert!(rt.state.mercury.visible());
        assert!(!rt.state.mercury.playback.animating());
        assert!(rt.next_wake().is_some_and(|d| d.as_secs() >= 7));
        rt.update(|s, _| s.mercury.pose = crate::hare::Pose::Working);
        rt.frame(0.0);
        rt.frame(0.2);
        let running = rt.state.mercury.playback.frame();
        assert!((72.0..96.0).contains(&running[0]));
        rt.window_focus(false);
        rt.frame(0.0);
        assert!(!rt.state.mercury.playback.animating());
        rt.frame(20.0);
        rt.window_focus(true);
        rt.frame(0.0);
        assert_eq!(rt.state.mercury.playback.frame(), running);
        rt.update(|s, _| s.navigate(Tab::General));
        rt.frame(0.0);
        assert!(!rt.state.mercury.playback.animating());
        rt.update(|s, _| s.mercury.pose = crate::hare::Pose::Success);
        rt.frame(0.0);
        rt.update(|s, _| s.navigate(Tab::Home));
        rt.frame(0.0);
        rt.frame(0.1);
        assert_eq!(rt.state.mercury.playback.frame(), [0.0; 4]);
        assert!(!rt.state.mercury.playback.animating());
    }
}
