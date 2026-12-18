//! Level-only audition. The actor owns the receiver, so a real hotkey can
//! discard queued samples without an old preview overwriting the live pill.
use super::*;

pub(super) struct MicTest {
    pub levels: mpsc::Receiver<crate::voice::VoiceLevel>,
    _stop: std::sync::mpsc::Sender<()>,
}

pub(super) fn start(deps: &SessionDeps, done: oneshot::Sender<Result<f32>>) -> MicTest {
    let cfg = deps.settings.read().unwrap();
    let preferred = cfg.microphone.clone();
    let avoid_bluetooth = cfg.avoid_bluetooth;
    drop(cfg);
    let (stop, stopped) = std::sync::mpsc::channel();
    let (tx, levels) = mpsc::channel(2);
    deps.overlay.set(PillState::Listening {
        locked: false,
        partial: "Microphone test".into(),
    });
    tokio::task::spawn_blocking(move || {
        let mut peak = 0.0_f32;
        let result = crate::voice::preview_microphone(
            preferred,
            avoid_bluetooth,
            |level| {
                peak = peak.max(level.amplitude);
                let _ = tx.try_send(level);
            },
            stopped,
        );
        let _ = done.send(result.map(|()| peak));
    });
    MicTest {
        levels,
        _stop: stop,
    }
}
