//! One playback clock per visible surface. Speech levels and partial transcripts
//! never restart a clip or require another texture upload.
use haste_core::overlay::{PillState, TaskView};
use rune::{Tx, WakeKey};
use std::time::Duration;

pub(crate) const LEAP: Duration = Duration::from_millis(1250);
const FADE: f64 = 0.100;
const TWITCH: f64 = 0.240;
const EAR: WakeKey = WakeKey::new(2);
// Vary the rests without a timer thread or an RNG on the paint path.
const RESTS: [f64; 7] = [11.0, 8.5, 14.0, 9.5, 12.5, 15.0, 8.0];

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Pose {
    #[default]
    Idle,
    Listening,
    Command,
    Working,
    Attention,
    Success,
}

impl Pose {
    pub(crate) fn for_state(state: &PillState) -> Self {
        match state {
            PillState::Listening { command: true, .. } => Self::Command,
            PillState::Listening { .. } => Self::Listening,
            PillState::Thinking | PillState::ToolRunning { .. } => Self::Working,
            PillState::NeedsApproval { .. }
            | PillState::Stuck { .. }
            | PillState::Limit { .. }
            | PillState::Error { .. } => Self::Attention,
            PillState::Done { artifacts, .. } => {
                // A result label, a policy check or a partial dispatch isn't a receipt.
                let mut pose = Self::Idle;
                for attempt in &artifacts.report.attempts {
                    if attempt.requested == 0
                        || attempt.completed != attempt.requested
                        || attempt.code != "ok"
                    {
                        return Self::Idle;
                    }
                    if !matches!(attempt.strategy.as_str(), "policy" | "routing") {
                        pose = Self::Success;
                    }
                }
                pose
            }
            PillState::Idle
            | PillState::Cancelled
            | PillState::Reply { .. }
            | PillState::Answer { .. }
            | PillState::Discover => Self::Idle,
        }
    }

    pub(crate) fn with_tasks(self, tasks: &[TaskView]) -> Self {
        if self != Self::Idle || tasks.is_empty() {
            self
        } else if tasks.iter().any(|t| t.approval.is_some() || t.paused) {
            Self::Attention
        } else {
            Self::Working
        }
    }

    // First tile, second tile, interpolation weight. Never filter across clips.
    pub(crate) fn sample(self, elapsed: f32, reduced: bool) -> [f32; 4] {
        let (base, period) = match self {
            // Idle elapsed is time *inside* a flick. Between flicks it stays zero.
            Self::Idle => {
                if reduced || elapsed <= 0.0 || elapsed >= TWITCH as f32 {
                    return [0.0; 4];
                }
                let tile = elapsed.min(TWITCH as f32 - elapsed) * 50.0;
                return [tile.floor(), tile.ceil(), tile.fract(), 0.0];
            }
            Self::Listening => (24.0, 1.2),
            Self::Command => (48.0, 0.9),
            Self::Working => (72.0, 0.456),
            Self::Attention => (96.0, 2.4),
            Self::Success if reduced || elapsed >= LEAP.as_secs_f32() => {
                return [0.0; 4];
            }
            // The final held drawing is smaller than the resting hare. Settle
            // into the seated stance before the completion deadline expires.
            Self::Success if elapsed > LEAP.as_secs_f32() - FADE as f32 => {
                let remaining = (LEAP.as_secs_f32() - elapsed) / FADE as f32;
                return [0.0, 143.0, remaining, 0.0];
            }
            Self::Success => (120.0, LEAP.as_secs_f32()),
        };
        if reduced {
            return [base, base, 0.0, 0.0];
        }
        let frame = (elapsed / period).fract() * 24.0;
        let first = frame.floor();
        let next = (first + 1.0) % 24.0;
        [base + first, base + next, frame.fract(), 0.0]
    }
}

#[derive(Clone, Copy, Default)]
struct Clip {
    pose: Pose,
    elapsed: f64,
}

impl Clip {
    fn sample(self) -> [f32; 4] {
        self.pose.sample(self.elapsed as f32, false)
    }

    fn tile(self) -> f32 {
        let [a, b, mix, _] = self.sample();
        if mix < 0.5 {
            a
        } else {
            b
        }
    }
}

// Lives with the surface, not its GPU resources. A new device must not restart
// a leap, and the runtime's unscaled clock drives both sampling and timer wakes.
#[derive(Default)]
pub(crate) struct Playback {
    from: Clip,
    to: Clip,
    mix: f64,
    last: Option<f64>,
    landed: bool,
    twitch: Option<f64>,
    rest: usize,
}

impl Playback {
    pub(crate) fn frame(&self) -> [f32; 4] {
        if self.last.is_none() {
            self.to.pose.sample(0.0, true)
        } else if self.mix < 1.0 {
            [self.from.tile(), self.to.tile(), self.mix as f32, 0.0]
        } else {
            self.to.sample()
        }
    }

    pub(crate) fn animating(&self) -> bool {
        self.last.is_some() && self.wake().is_none()
    }

    fn wake(&self) -> Option<f64> {
        self.twitch
            .filter(|&at| self.last.is_some_and(|now| now < at))
    }

    pub(crate) fn poll(&mut self, pose: Pose, now: f64, enabled: bool, tx: &mut Tx) {
        let wake = self.wake();
        self.advance(pose, now, enabled && tx.window_visible());
        let next = self.wake();
        if next != wake {
            if let Some(at) = next {
                tx.wake_at_key(EAR, at);
            } else if self.twitch.is_some() {
                // A resting Rune timer runs poll alone. Ask for the first draw;
                // the compositor keeps the display link only through the flick.
                tx.wake_after(Duration::ZERO);
            } else {
                tx.cancel_wake(EAR);
            }
        }
    }

    fn advance(&mut self, mut pose: Pose, now: f64, enabled: bool) {
        let dt = self.last.map_or(0.0, |last| (now - last).max(0.0));
        if pose != Pose::Success {
            self.landed = false;
        } else {
            self.landed |= !enabled
                || (self.to.pose == Pose::Success && self.to.elapsed + dt >= LEAP.as_secs_f64());
            if self.landed {
                pose = Pose::Idle;
            }
        }

        // Don't blend an airborne success into a cancellation or a new request.
        let interrupted = self.to.pose == Pose::Success && pose != self.to.pose;
        if !enabled || self.last.is_none() || interrupted {
            // Hold the phase of an ongoing recording/task across a suspension.
            // A new request, unlike the suspended one, starts at its first tile.
            if self.to.pose != pose || pose == Pose::Idle {
                self.to = Clip { pose, elapsed: 0.0 };
            }
            self.mix = 1.0;
        } else if pose != self.to.pose {
            // Reverse the two actual layers, not a rounded copy of the last
            // mix. A third pose first resolves to the closer endpoint (≤50 ms).
            if self.mix < 1.0 && (pose == self.from.pose || self.mix < 0.5) {
                std::mem::swap(&mut self.from, &mut self.to);
                self.mix = 1.0 - self.mix;
            }
            if pose != self.to.pose {
                if self.mix < 1.0 {
                    self.mix = (self.mix + dt / FADE).min(1.0);
                } else {
                    self.from = self.to;
                    self.to = Clip { pose, elapsed: 0.0 };
                    self.mix = 0.0;
                }
            }
        } else {
            self.mix = (self.mix + dt / FADE).min(1.0);
            if pose != Pose::Idle {
                self.to.elapsed += dt;
            }
        }

        let sleeping = self.wake().is_some();
        self.last = enabled.then_some(now);
        if enabled && pose == Pose::Idle && self.to.pose == pose && self.mix == 1.0 {
            if let Some(at) = self.twitch.filter(|&at| now < at + TWITCH) {
                // Coalesced timer: start at rest rather than halfway through.
                let start = if sleeping { now.max(at) } else { at };
                self.twitch = Some(start);
                self.to.elapsed = (now - start).max(0.0);
            } else {
                self.to.elapsed = 0.0;
                self.twitch = Some(now + RESTS[self.rest]);
                self.rest = (self.rest + 1) % RESTS.len();
            }
        } else {
            self.twitch = None;
            if self.to.pose == Pose::Idle {
                self.to.elapsed = (self.to.elapsed - dt).max(0.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use haste_core::storage::events::Attempt;

    #[test]
    fn only_verified_completion_leaps_and_it_lands_once() {
        let done = |attempts| {
            let mut artifacts = haste_core::storage::DevArtifacts::default();
            artifacts.report.attempts = attempts;
            Pose::for_state(&PillState::Done {
                summary: "Done".into(),
                artifacts,
            })
        };
        let mut receipt = Attempt {
            requested: 2,
            completed: 1,
            code: "ok".into(),
            ..Default::default()
        };
        assert_eq!(done(vec![]), Pose::Idle);
        assert_eq!(done(vec![receipt.clone()]), Pose::Idle);
        receipt.completed = 2;
        let pose = done(vec![receipt.clone()]);
        assert_eq!(pose, Pose::Success);
        receipt.code = "unverified".into();
        assert_eq!(done(vec![receipt.clone()]), Pose::Idle);
        receipt.code = "ok".into();
        let verified = receipt.clone();
        receipt.strategy = "routing".into();
        assert_eq!(done(vec![receipt.clone()]), Pose::Idle);
        receipt.strategy = "policy".into();
        receipt.code = "denied".into();
        receipt.completed = 0;
        assert_eq!(done(vec![verified, receipt]), Pose::Idle);
        let [rest, landing, weight, _] = pose.sample(1.20, false);
        assert_eq!([rest, landing], [0.0, 143.0]);
        assert!((weight - 0.5).abs() < 0.001);
        assert_eq!(pose.sample(1.25, false)[0], 0.0);
        assert!(pose.sample(2.6, false)[0] < 24.0);
        assert_eq!(pose.sample(0.6, true), [0.0; 4]);
    }

    #[test]
    fn an_error_interrupts_a_leap_without_sampling_success_again() {
        let mut playback = Playback::default();
        playback.advance(Pose::Success, 0.0, true);
        playback.advance(Pose::Success, 0.4, true);
        assert!(playback.frame()[0] >= 120.0);
        let error = Pose::for_state(&PillState::Error {
            message: "Could not save".into(),
        });
        playback.advance(error, 0.4, true);
        let [a, b, ..] = playback.frame();
        assert!((96.0..120.0).contains(&a) && (96.0..120.0).contains(&b));
    }

    #[test]
    fn speech_updates_keep_time_and_reduced_motion_skips_the_blend() {
        let mut playback = Playback::default();
        playback.advance(Pose::Listening, 0.0, true);
        playback.advance(Pose::Listening, 0.6, true);
        assert_eq!(playback.frame()[0], 36.0);
        playback.advance(Pose::Command, 0.6, false);
        assert!(!playback.animating());
        assert_eq!(playback.frame(), [48.0, 48.0, 0.0, 0.0]);
        assert_eq!(Pose::Working.sample(0.455, false)[1], 72.0);
    }

    #[test]
    fn still_between_flicks_and_no_catch_up_after_sleep() {
        let mut player = Playback::default();
        player.advance(Pose::Idle, 0.0, true);
        for _ in 0..RESTS.len() {
            let at = player.wake().unwrap();
            let now = player.last.unwrap();
            assert!((now + 8.0..=now + 15.0).contains(&at));
            player.advance(Pose::Idle, at - 0.01, true);
            assert_eq!(player.frame(), [0.0; 4]);
            assert!(!player.animating());
            for (time, tile) in [(0.0, 0.0), (0.06, 3.0), (0.12, 6.0), (0.18, 3.0)] {
                player.advance(Pose::Idle, at + time, true);
                assert!(player.animating());
                assert_eq!(player.to.tile(), tile);
                assert!(player.frame()[1] <= 6.0);
            }
            player.advance(Pose::Idle, at + TWITCH, true);
            assert_eq!(player.frame(), [0.0; 4]);
            assert!(!player.animating());
        }
        let late = player.wake().unwrap() + 0.16;
        player.advance(Pose::Idle, late, true);
        assert_eq!(player.frame(), [0.0; 4]);
        player.advance(Pose::Idle, late + 0.12, true);
        assert_eq!(player.to.tile(), 6.0);
        player.advance(Pose::Idle, 1000.0, true);
        assert_eq!(player.frame(), [0.0; 4]);
        assert!(player.wake().unwrap() >= 1008.0);
    }

    #[test]
    fn reversal_keeps_both_tiles_and_a_third_pose_does_not_pop() {
        let mut player = Playback::default();
        player.advance(Pose::Idle, 0.0, true);
        player.advance(Pose::Listening, 7.0, true);
        player.advance(Pose::Listening, 7.04, true);
        let [a, b, mix, _] = player.frame();
        assert!(mix > 0.0 && mix < 0.5);
        player.advance(Pose::Idle, 7.04, true);
        let [c, d, reversed, _] = player.frame();
        assert_eq!([c, d], [b, a]);
        assert!((mix + reversed - 1.0).abs() < 0.001);
        player.advance(Pose::Command, 7.04, true);
        assert_eq!(player.frame(), [c, d, reversed, 0.0]);
        for i in 1..=12 {
            player.advance(Pose::Command, 7.04 + i as f64 / 60.0, true);
        }
        assert!((48.0..72.0).contains(&player.frame()[0]));
    }

    #[test]
    fn cancellation_removes_both_leap_layers_even_during_takeoff() {
        let mut player = Playback::default();
        player.advance(Pose::Working, 0.0, true);
        player.advance(Pose::Success, 0.3, true);
        player.advance(Pose::Success, 0.36, true);
        assert!(player.frame()[1] >= 120.0);
        let cancelled = Pose::for_state(&PillState::Cancelled);
        player.advance(cancelled, 0.36, true);
        assert_eq!(player.frame(), [0.0; 4]);
        assert!(!player.animating());
        player.advance(Pose::Listening, 0.4, true);
        let [a, b, ..] = player.frame();
        assert!(a < 120.0 && b < 120.0);
    }

    #[test]
    fn leap_cannot_replay_after_landing_suspension_or_reduced_motion() {
        for pause in [None, Some(0.0), Some(0.4)] {
            let mut player = Playback::default();
            player.advance(Pose::Success, 0.0, pause != Some(0.0));
            if let Some(at) = pause {
                player.advance(Pose::Success, at, false);
                assert!(!player.animating() && player.wake().is_none());
                player.advance(Pose::Success, at + 0.1, true);
                assert_eq!(player.frame(), [0.0; 4]);
            }
            player.advance(Pose::Success, 1.25, true);
            assert_eq!(player.frame(), [0.0; 4]);
            assert!(!player.animating());
            player.advance(Pose::Success, 3.0, true);
            assert_eq!(player.frame(), [0.0; 4]);
        }
    }
}
