//! One playback clock per visible surface. Speech levels and partial transcripts
//! never restart a clip or require another texture upload.
use haste_core::overlay::{PillState, TaskView};
use std::time::{Duration, Instant};

pub(crate) const LEAP: Duration = Duration::from_millis(1250);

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
                    if matches!(attempt.strategy.as_str(), "policy" | "routing") {
                        continue;
                    }
                    if attempt.requested == 0
                        || attempt.completed != attempt.requested
                        || attempt.code != "ok"
                    {
                        return Self::Idle;
                    }
                    pose = Self::Success;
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
            Self::Idle => (0.0, 3.0),
            Self::Listening => (24.0, 1.2),
            Self::Command => (48.0, 0.9),
            Self::Working => (72.0, 0.456),
            Self::Attention => (96.0, 2.4),
            Self::Success if reduced || elapsed >= LEAP.as_secs_f32() => {
                return Self::Idle.sample((elapsed - LEAP.as_secs_f32()).max(0.0), reduced);
            }
            Self::Success => (120.0, LEAP.as_secs_f32()),
        };
        if reduced {
            return [base, base, 0.0, 0.0];
        }
        let frame = (elapsed / period).fract() * 24.0;
        let first = frame.floor();
        let next = if self == Self::Success {
            (first + 1.0).min(23.0)
        } else {
            (first + 1.0) % 24.0
        };
        [base + first, base + next, frame.fract(), 0.0]
    }
}

#[derive(Default)]
pub(crate) struct Playback {
    clip: Option<(Pose, Instant)>,
    previous: f32,
    last: f32,
}

impl Playback {
    pub(crate) fn frame(&mut self, pose: Pose, now: Instant, reduced: bool) -> [f32; 4] {
        let start = match self.clip {
            Some((current, start)) if current == pose => start,
            old => {
                self.previous = if old.is_some() && self.last < 120.0 {
                    self.last
                } else {
                    pose.sample(0.0, reduced)[0]
                };
                self.clip = Some((pose, now));
                now
            }
        };
        let elapsed = now.duration_since(start).as_secs_f32();
        let mut frame = pose.sample(elapsed, reduced);
        if !reduced && elapsed < 0.1 && self.previous != frame[0] {
            frame = [self.previous, frame[0], elapsed / 0.1, 0.0];
        }
        self.last = if frame[2] < 0.5 { frame[0] } else { frame[1] };
        frame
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
        assert_eq!(done(vec![receipt]), Pose::Idle);
        assert_eq!(pose.sample(1.24, false)[1], 143.0);
        assert_eq!(pose.sample(1.25, false)[0], 0.0);
        assert!(pose.sample(2.6, false)[0] < 24.0);
        assert_eq!(pose.sample(0.6, true), [0.0; 4]);
    }

    #[test]
    fn an_error_interrupts_a_leap_without_sampling_success_again() {
        let mut playback = Playback::default();
        let now = Instant::now();
        playback.frame(Pose::Success, now, false);
        let later = now + Duration::from_millis(400);
        assert!(playback.frame(Pose::Success, later, false)[0] >= 120.0);
        let error = Pose::for_state(&PillState::Error {
            message: "Could not save".into(),
        });
        let [a, b, ..] = playback.frame(error, later, false);
        assert!((96.0..120.0).contains(&a) && (96.0..120.0).contains(&b));
    }

    #[test]
    fn speech_updates_keep_time_and_reduced_motion_skips_the_blend() {
        let mut playback = Playback::default();
        let now = Instant::now();
        playback.frame(Pose::Listening, now, false);
        let later = now + Duration::from_millis(600);
        assert_eq!(playback.frame(Pose::Listening, later, false)[0], 36.0);
        assert_eq!(
            playback.frame(Pose::Command, later, true),
            [48.0, 48.0, 0.0, 0.0]
        );
        assert_eq!(Pose::Working.sample(0.455, false)[1], 72.0);
    }
}
