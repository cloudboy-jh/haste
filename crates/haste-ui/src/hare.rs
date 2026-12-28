//! One playback clock per visible surface. Speech levels and partial transcripts
//! never restart a pose or require another texture upload.
use haste_core::overlay::{PillState, TaskView};
use rune::{Tx, WakeKey};
use std::time::Duration;

pub(crate) const LEAP: Duration = Duration::from_millis(1250);
const FADE: f64 = 0.180;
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

    // Match Mercury.swift. Offsets are fractions of the visible height, angles
    // clockwise degrees. Head: x, y, stretch, tilt. Details: ears, eye, glow.
    pub(crate) fn sample(self, elapsed: f32, reduced: bool) -> [f32; 8] {
        use std::f32::consts::{PI, TAU};
        let t = if reduced { 0.0 } else { elapsed };
        match self {
            Self::Idle => {
                if t <= 0.0 || t >= TWITCH as f32 {
                    return [0.0; 8];
                }
                let flick = (PI * t / TWITCH as f32).sin();
                [0.0, 0.0, 0.0, 0.0, 0.0, 8.0 * flick * flick, 0.0, 0.0]
            }
            Self::Listening => {
                let bob = (TAU * t / 1.2).sin();
                [0.0, -0.03 * bob, 0.02 * bob, 0.0, 6.0, 6.0, 0.08, 0.0]
            }
            Self::Command => {
                let snap = (0.5 + 0.5 * (TAU * t / 0.9).cos()).powi(3);
                let ear = 6.0 + 4.0 * snap;
                [
                    0.04 * snap,
                    0.04,
                    0.0,
                    2.0 + 2.0 * snap,
                    ear,
                    ear,
                    -0.25,
                    0.0,
                ]
            }
            Self::Working => {
                let bounce = (TAU * t / 0.456).sin();
                let ear = -4.0 + 4.0 * (TAU * (t - 0.080) / 0.456).sin();
                [0.0, -0.04 * bounce, 0.03 * bounce, -2.0, ear, ear, 0.0, 0.0]
            }
            Self::Attention => {
                let pulse = 0.34 + 0.30 * (TAU * t / 2.4).cos();
                [0.0, 0.0, 0.0, -8.0, 0.0, 0.0, 0.18, pulse]
            }
            Self::Success if reduced => [0.0, 0.0, 0.0, -4.0, 5.0, 5.0, -0.4, 0.3],
            Self::Success if t < LEAP.as_secs_f32() => {
                let hop = (PI * (t / 0.86).min(1.0)).sin().max(0.0);
                let land = (PI * ((t - 0.76) / 0.49).clamp(0.0, 1.0)).sin().max(0.0);
                let stretch = 0.03 * hop - 0.04 * land;
                [
                    0.0,
                    -0.10 * hop + 0.02 * land,
                    stretch,
                    -5.0 * hop,
                    -6.0 * hop,
                    -6.0 * hop,
                    -0.5 * land,
                    0.3 * hop,
                ]
            }
            Self::Success => [0.0; 8],
        }
    }
}

// Lives with the surface, not its GPU resources. A new device must not restart
// a leap, and the runtime's unscaled clock drives both sampling and timer wakes.
#[derive(Default)]
pub(crate) struct Playback {
    from: [f32; 8],
    pose: Pose,
    elapsed: f64,
    mix: f64,
    last: Option<f64>,
    landed: bool,
    twitch: Option<f64>,
    rest: usize,
}

impl Playback {
    pub(crate) fn frame(&self) -> [f32; 8] {
        let to = self.pose.sample(self.elapsed as f32, self.last.is_none());
        if self.mix >= 1.0 {
            return to;
        }
        let t = self.mix as f32;
        let weight = t * t * (3.0 - 2.0 * t);
        std::array::from_fn(|i| self.from[i] + weight * (to[i] - self.from[i]))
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
            self.landed |=
                !enabled || (self.pose == Pose::Success && self.elapsed + dt >= LEAP.as_secs_f64());
            if self.landed {
                pose = Pose::Idle;
            }
        }

        // Don't blend an airborne success into a cancellation or a new request.
        let interrupted = self.pose == Pose::Success && pose != self.pose;
        if !enabled || self.last.is_none() || interrupted {
            if self.pose != pose || pose == Pose::Idle {
                self.elapsed = 0.0;
            }
            self.mix = 1.0;
        } else if pose != self.pose {
            // Start from what was actually drawn, even on a third rapid change.
            self.from = self.frame();
            self.elapsed = 0.0;
            self.mix = 0.0;
        } else {
            self.mix = (self.mix + dt / FADE).min(1.0);
            if pose != Pose::Idle {
                self.elapsed += dt;
            }
        }

        let sleeping = self.wake().is_some();
        self.pose = pose;
        self.last = enabled.then_some(now);
        if enabled && pose == Pose::Idle && self.mix == 1.0 {
            if let Some(at) = self.twitch.filter(|&at| now < at + TWITCH) {
                // Coalesced timer: start at rest rather than halfway through.
                let start = if sleeping { now.max(at) } else { at };
                self.twitch = Some(start);
                self.elapsed = (now - start).max(0.0);
            } else {
                self.elapsed = 0.0;
                self.twitch = Some(now + RESTS[self.rest]);
                self.rest = (self.rest + 1) % RESTS.len();
            }
        } else {
            self.twitch = None;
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
        assert!(pose.sample(0.43, false)[1] < -0.09);
        assert!(pose.sample(1.0, false)[2] < -0.03);
        assert_eq!(pose.sample(1.25, false), [0.0; 8]);
        assert_eq!(pose.sample(2.6, false), [0.0; 8]);
        assert_eq!(pose.sample(0.6, true)[1], 0.0);
    }

    #[test]
    fn an_error_interrupts_a_leap_without_sampling_success_again() {
        let mut playback = Playback::default();
        playback.advance(Pose::Success, 0.0, true);
        playback.advance(Pose::Success, 0.4, true);
        assert!(playback.frame()[1] < -0.09);
        let error = Pose::for_state(&PillState::Error {
            message: "Could not save".into(),
        });
        playback.advance(error, 0.4, true);
        assert_eq!(playback.frame(), Pose::Attention.sample(0.0, false));
    }

    #[test]
    fn speech_updates_keep_time_and_reduced_motion_skips_the_blend() {
        let mut playback = Playback::default();
        playback.advance(Pose::Listening, 0.0, true);
        playback.advance(Pose::Listening, 0.3, true);
        assert!(playback.frame()[1] < -0.029);
        playback.advance(Pose::Command, 0.3, false);
        assert!(!playback.animating());
        assert_eq!(playback.frame(), Pose::Command.sample(0.0, true));
    }

    #[test]
    fn loops_return_to_their_start_and_reduced_poses_stay_distinct() {
        let poses = [
            (Pose::Idle, 0.24),
            (Pose::Listening, 1.2),
            (Pose::Command, 0.9),
            (Pose::Working, 0.456),
            (Pose::Attention, 2.4),
            (Pose::Success, 1.25),
        ];
        for (i, (pose, period)) in poses.into_iter().enumerate() {
            let still = pose.sample(0.0, true);
            assert_eq!(pose.sample(0.31, true), still);
            for (other, _) in &poses[..i] {
                assert_ne!(still, other.sample(0.0, true));
            }
            let start = pose.sample(0.0, false);
            let end = pose.sample(period, false);
            assert!(start.iter().zip(end).all(|(a, b)| (a - b).abs() < 0.0001));
            assert_ne!(start, pose.sample(period * 0.25, false));
        }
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
            assert_eq!(player.frame(), [0.0; 8]);
            assert!(!player.animating());
            for (time, angle) in [(0.0, 0.0), (0.06, 4.0), (0.12, 8.0), (0.18, 4.0)] {
                player.advance(Pose::Idle, at + time, true);
                assert!(player.animating());
                assert!((player.frame()[5] - angle).abs() < 0.001);
            }
            player.advance(Pose::Idle, at + TWITCH, true);
            assert_eq!(player.frame(), [0.0; 8]);
            assert!(!player.animating());
        }
        let late = player.wake().unwrap() + 0.16;
        player.advance(Pose::Idle, late, true);
        assert_eq!(player.frame(), [0.0; 8]);
        player.advance(Pose::Idle, late + 0.12, true);
        assert!(player.frame()[5] > 7.9);
        player.advance(Pose::Idle, 1000.0, true);
        assert_eq!(player.frame(), [0.0; 8]);
        assert!(player.wake().unwrap() >= 1008.0);
    }

    #[test]
    fn reversal_and_a_third_pose_start_from_the_visible_transform() {
        let mut player = Playback::default();
        player.advance(Pose::Idle, 0.0, true);
        player.advance(Pose::Listening, 7.0, true);
        player.advance(Pose::Listening, 7.09, true);
        let visible = player.frame();
        assert!((visible[5] - 3.0).abs() < 0.001);
        player.advance(Pose::Idle, 7.09, true);
        assert_eq!(player.frame(), visible);
        player.advance(Pose::Command, 7.09, true);
        assert_eq!(player.frame(), visible);
        player.advance(Pose::Command, 7.29, true);
        assert_eq!(player.frame(), Pose::Command.sample(0.2, false));
    }

    #[test]
    fn cancellation_stops_the_leap_even_during_takeoff() {
        let mut player = Playback::default();
        player.advance(Pose::Working, 0.0, true);
        player.advance(Pose::Success, 0.3, true);
        player.advance(Pose::Success, 0.36, true);
        assert!(player.frame()[1] < 0.0);
        let cancelled = Pose::for_state(&PillState::Cancelled);
        player.advance(cancelled, 0.36, true);
        assert_eq!(player.frame(), [0.0; 8]);
        assert!(!player.animating());
        player.advance(Pose::Listening, 0.4, true);
        assert_eq!(player.frame(), [0.0; 8]);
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
                assert_eq!(player.frame(), [0.0; 8]);
            }
            player.advance(Pose::Success, 1.25, true);
            assert_eq!(player.frame(), [0.0; 8]);
            assert!(!player.animating());
            player.advance(Pose::Success, 3.0, true);
            assert_eq!(player.frame(), [0.0; 8]);
        }
    }
}
