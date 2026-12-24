//! The actor owns the stop sender and meter, so a real hotkey can preempt
//! capture or playback without an old preview overwriting the live pill.
use super::*;

pub(super) struct MicTest {
    pub levels: mpsc::Receiver<crate::voice::VoiceLevel>,
    pub(super) _stop: std::sync::mpsc::Sender<()>,
}

pub(super) fn start(
    session: &mut Session,
    mode: MicrophoneMode,
    done: oneshot::Sender<Result<f32>>,
) {
    if session.voice_paused {
        let _ = done.send(Err(Error::new(
            "Haste is paused. Resume Haste to test your microphone.",
        )));
        return;
    }
    if session.preview.is_some() || session.mic.busy() || !session.tasks.is_empty() {
        let _ = done.send(Err(Error::new(
            "Finish the current recording or task first.",
        )));
        return;
    }
    session.interrupt_answer();
    let cfg = session.deps.settings.read().unwrap();
    let preferred = cfg.microphone.clone();
    let avoid_bluetooth = cfg.avoid_bluetooth;
    drop(cfg);
    let (stop, stopped) = std::sync::mpsc::channel();
    let (tx, levels) = mpsc::channel(2);
    session.deps.overlay.set(PillState::Listening {
        locked: false,
        command: false,
        partial: match mode {
            MicrophoneMode::Level => "Microphone test",
            MicrophoneMode::Compare => "Original, then isolated",
        }
        .into(),
    });
    tokio::task::spawn_blocking(move || {
        let mut peak = 0.0_f32;
        let result = crate::voice::preview_microphone(
            preferred,
            avoid_bluetooth,
            mode,
            |level| {
                peak = peak.max(level.amplitude);
                let _ = tx.try_send(level);
            },
            stopped,
        );
        let _ = done.send(result.map(|()| peak));
    });
    session.preview = Some(MicTest {
        levels,
        _stop: stop,
    });
}
