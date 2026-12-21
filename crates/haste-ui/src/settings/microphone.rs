use super::*;
use haste_core::error::Result;
use rune_kit::Button;

#[derive(Default)]
pub(crate) struct Preview {
    pub mode: Option<MicrophoneMode>,
    pub left: u8,
    request: u64,
}

pub(crate) fn countdown(mode: MicrophoneMode) -> u8 {
    match mode {
        MicrophoneMode::Level => 0, // The live pill is the level meter.
        MicrophoneMode::Compare => 4,
    }
}

impl Preview {
    pub(crate) fn tick(&mut self, request: u64, left: u8) {
        if self.request == request && self.mode.is_some() {
            self.left = left;
        }
    }
}

impl SettingsState {
    fn start_preview(&mut self, mode: MicrophoneMode) {
        self.notice = None;
        self.confirm = None;
        self.mic.request += 1;
        self.mic.mode = Some(mode);
        self.mic.left = countdown(mode);
        self.emit(UiAction::TestMicrophone(mode, self.mic.request));
    }

    pub(crate) fn stop_preview(&mut self) {
        if self.mic.mode.take().is_some() {
            self.emit(UiAction::StopMicrophoneTest);
        }
    }

    pub(crate) fn finish_preview(&mut self, request: u64, result: Result<f32>) {
        // A prior recording may still be winding down after Cancel and a new start.
        if self.mic.request != request {
            return;
        }
        let Some(mode) = self.mic.mode.take() else {
            return;
        };
        self.notice = Some(match (mode, result) {
            (_, Err(error)) => crate::error_text(error),
            (MicrophoneMode::Compare, Ok(_)) => {
                "Comparison complete. Neither recording was saved.".into()
            }
            (MicrophoneMode::Level, Ok(peak)) if peak > 0.0 => {
                format!("Input detected. Peak level: {:.0}%.", peak * 100.0)
            }
            (MicrophoneMode::Level, Ok(_)) => {
                "No signal detected. Check your input and mute switch.".into()
            }
        });
    }
}

fn start_button(s: &SettingsState, p: Paint, mode: MicrophoneMode, label: &str) -> El {
    Button::new(label)
        .disabled(s.preview || s.mic.mode.is_some())
        .on_press(move |s: &mut SettingsState, tx: &mut Tx| {
            s.start_preview(mode);
            if mode == MicrophoneMode::Compare {
                tx.scroll_into_view("voice-compare");
            }
        })
        .build(p.k)
}

pub(super) fn level(s: &SettingsState, p: Paint) -> El {
    let control = if s.preview {
        p.value("Unavailable in preview")
    } else if s.mic.mode == Some(MicrophoneMode::Level) {
        // An explicit early stop still reports the peak measured so far.
        p.button("Stop test", |s| s.emit(UiAction::StopMicrophoneTest))
    } else {
        start_button(s, p, MicrophoneMode::Level, "Test microphone")
    };
    p.item(
        &MIC,
        "Live pill preview",
        "Speak for up to 10 seconds. Only the input level is used. Nothing is transcribed or saved.",
        control,
    )
}

fn recording(p: Paint, left: u8) -> El {
    let title;
    let (label, color) = if left > 0 {
        title = format!("Recording · {left} s left");
        (title.as_str(), p.k.c.danger.fg)
    } else {
        ("Listen for the difference", p.k.c.text_accent)
    };
    p.row(
        el().size(10.0, 10.0).radius(5.0).fill(color).a11y_hidden(),
        label,
        "You’ll hear the original first, then the same clip with Voice Isolation.",
        p.button("Cancel", SettingsState::stop_preview),
    )
    .role("status")
    .fill(p.k.c.layer_02)
    .radius(12.0)
}

pub(super) fn isolation(s: &SettingsState, p: Paint) -> El {
    let compare = if s.mic.mode == Some(MicrophoneMode::Compare) {
        recording(p, s.mic.left)
    } else {
        p.item(
            &SPEAKER,
            "Hear the difference",
            "Speak for 4 seconds. Hear the original, then the isolated audio. Nothing is saved.",
            start_button(s, p, MicrophoneMode::Compare, "Compare"),
        )
    };
    p.group(
        "voice-isolation",
        [
            p.switch(
                &SPEECH,
                "Voice Isolation",
                "Favor speech near the microphone and reduce room noise and music.",
                s.settings.voice_isolation,
                |cfg| cfg.voice_isolation ^= true,
            ),
            compare.key("voice-compare"),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use haste_core::error::Error;
    use rune::Env;

    #[test]
    fn dictation_ignores_cancelled_comparisons_and_stops_playback_on_toggle() {
        let (send, actions) = std::sync::mpsc::channel();
        let mut spec = rune::AppSpec::without_init("Haste", WINDOW_MIN_SIZE, view);
        spec.fonts = rune_theme_opencode::FONTS;
        spec.families = rune_theme_opencode::FAMILIES;
        let app = rune::App::new_with(spec, move || {
            let mut state = SettingsState::new(
                Settings {
                    first_run_complete: true,
                    voice_isolation: true,
                    ..Default::default()
                },
                vec![],
                UiActions {
                    dispatch: Arc::new(move |action| send.send(action).unwrap()),
                },
            );
            state.tab = Tab::Dictation;
            state.preview = false;
            state.speech_checking = false;
            state
        });
        let handle = app.handle();
        let mut rt = app.headless_runtime(WINDOW_MIN_SIZE, Env::default());
        handle.update(|_, tx| tx.scroll_into_view("voice-isolation"));
        rt.frame(0.0);
        rt.click_by_role("button", "Compare");
        let UiAction::TestMicrophone(MicrophoneMode::Compare, first) = actions.try_recv().unwrap()
        else {
            panic!()
        };
        rt.click_by_role("button", "Cancel");
        assert!(matches!(
            actions.try_recv(),
            Ok(UiAction::StopMicrophoneTest)
        ));
        rt.click_by_role("button", "Compare");
        let UiAction::TestMicrophone(MicrophoneMode::Compare, compare) =
            actions.try_recv().unwrap()
        else {
            panic!()
        };
        rt.state.finish_preview(first, Err(Error::new("Cancelled")));
        assert_eq!(rt.state.mic.mode, Some(MicrophoneMode::Compare));
        assert!(rt.state.notice.is_none());
        rt.click("Voice Isolation");
        assert!(matches!(
            actions.try_recv(),
            Ok(UiAction::StopMicrophoneTest)
        ));
        let UiAction::SaveSettings(settings) = actions.try_recv().unwrap() else {
            panic!()
        };
        assert!(!settings.voice_isolation);
        rt.state.finish_preview(compare, Ok(0.5));
        assert!(rt.state.notice.is_none());
    }
}
