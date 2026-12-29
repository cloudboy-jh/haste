//! A local speech gate for decoder results, not a gate on the audio itself.
//! Keep the whole onset and tail, including short words and unvoiced consonants.

use super::{CaptureMarks, TARGET_SAMPLE_RATE};

const FRAME: usize = TARGET_SAMPLE_RATE as usize / 50; // 20 ms
const HALF_RATE: usize = TARGET_SAMPLE_RATE as usize / 2;
const NORMAL_POWER: f32 = FRAME as f32 / 2.0 * 0.0005 * 0.0005; // -66 dBFS RMS

pub(in crate::voice) struct SpeechActivity<'a> {
    marks: Option<&'a CaptureMarks>,
    frame: [f32; FRAME / 2],
    filled: usize,
    recent: [f32; 5],
    next: usize,
    detected: bool,
}

impl<'a> SpeechActivity<'a> {
    pub(in crate::voice) fn new(marks: Option<&'a CaptureMarks>) -> Self {
        Self {
            marks,
            frame: [0.0; FRAME / 2],
            filled: 0,
            recent: [0.0; 5],
            next: 0,
            detected: false,
        }
    }

    fn confirm(&mut self) {
        self.detected = true;
        CaptureMarks::detected(&mut self.marks);
    }

    pub(in crate::voice) fn detected(&self) -> bool {
        self.detected
    }

    pub(in crate::voice) fn observe(&mut self, samples: &[f32]) {
        if self.detected {
            return;
        }
        // Average pairs at 8 kHz for the pitch test only. Decoder PCM remains
        // untouched, and packet boundaries need not coincide with a frame.
        for &sample in samples {
            let slot = &mut self.frame[self.filled / 2];
            if self.filled.is_multiple_of(2) {
                *slot = sample;
            } else {
                *slot = (*slot + sample) * 0.5;
            }
            self.filled += 1;
            if self.filled == FRAME {
                self.filled = 0;
                let power = voiced_power(&mut self.frame);
                // Require a changing envelope (~2.5 dB) within 100 ms. Keep
                // the two-frame path for normal speech. At very low levels
                // require a third pitched frame as well as upper harmonics.
                if power > 0.0 {
                    let mut voiced = 1;
                    let mut changed = false;
                    for &prior in &self.recent {
                        if prior == 0.0 {
                            continue;
                        }
                        voiced += 1;
                        if power.max(prior) > power.min(prior) * 1.8 {
                            changed = true;
                            if power.min(prior) >= NORMAL_POWER {
                                self.confirm();
                                return;
                            }
                        }
                    }
                    if changed && voiced >= 3 {
                        self.confirm();
                        return;
                    }
                }
                self.recent[self.next] = power;
                self.next = (self.next + 1) % self.recent.len();
            }
        }
    }
}

fn voiced_power(frame: &mut [f32]) -> f32 {
    let mean = frame.iter().sum::<f32>() / frame.len() as f32;
    let mut power = 0.0;
    for x in &mut *frame {
        *x -= mean;
        power += *x * *x;
    }
    if power < frame.len() as f32 * super::isolation::MIN_POWER {
        return 0.0;
    }
    if power < NORMAL_POWER {
        // As in isolation's speech-band check, compare the first difference
        // with total energy (~480 Hz at this 8 kHz rate). A faint cycling
        // motor or mains hum can otherwise pass both pitch and envelope.
        let high = frame.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>();
        if high <= 0.14 * power {
            return 0.0;
        }
    }
    // Look for a repeating pitch period (80–400 Hz). Compare the energy
    // of the difference to that of both windows; no FFT or scratch buffers.
    for lag in HALF_RATE / 400..=HALF_RATE / 80 {
        let mut difference = 0.0;
        let mut energy = 0.0;
        for (&a, &b) in frame.iter().zip(&frame[lag..]) {
            difference += (a - b) * (a - b);
            energy += a * a + b * b;
        }
        // Long lags can omit the middle of the frame. Don't mistake a
        // click surrounded by two quiet, highly correlated tails for pitch.
        if energy >= power * 0.5 && difference < 0.4 * energy {
            return power;
        }
    }
    0.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    #[test]
    fn silence_bias_hum_and_isolated_impulses_are_not_speech() {
        let marks = CaptureMarks::default();
        let mut activity = SpeechActivity::new(Some(&marks));
        activity.observe(&[0.0; FRAME]);
        activity.observe(&[0.1; FRAME * 3]);
        let mut click = [0.0; FRAME];
        click[FRAME / 2] = 1.0;
        activity.observe(&click);
        click[FRAME / 2] = 0.5;
        activity.observe(&click);
        for i in 0..30 {
            let hum = std::array::from_fn::<_, FRAME, _>(|j| {
                let t = (i * FRAME + j) as f32 / TARGET_SAMPLE_RATE as f32;
                0.05 * (TAU * 60.0 * t).sin()
            });
            activity.observe(&hum);
        }
        assert!(!activity.detected());
        assert!(marks.speech.get().is_none());
    }

    #[test]
    fn broadband_noise_with_changing_gain_cannot_trigger_a_command() {
        let mut activity = SpeechActivity::new(None);
        let mut state = 1u32;
        for frame in 0..100 {
            let gain = if frame % 2 == 0 { 0.025 } else { 0.1 };
            let noise = std::array::from_fn::<_, FRAME, _>(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                state as i32 as f32 / i32::MAX as f32 * gain
            });
            activity.observe(&noise);
        }
        assert!(!activity.detected());
    }

    #[test]
    fn very_soft_speech_requires_sustained_pitch_and_harmonics() {
        for speech in [false, true] {
            let marks = CaptureMarks::default();
            let mut activity = SpeechActivity::new(Some(&marks));
            for (frame, gain) in [0.0001, 0.0003, 0.0001].into_iter().enumerate() {
                let samples = std::array::from_fn::<_, FRAME, _>(|i| {
                    let phase = TAU * 200.0 * i as f32 / TARGET_SAMPLE_RATE as f32;
                    let harmonic = if speech {
                        0.6 * (6.0 * phase).sin()
                    } else {
                        0.0
                    };
                    gain * (phase.sin() + harmonic)
                });
                activity.observe(&samples);
                assert_eq!(activity.detected(), speech && frame == 2);
                assert_eq!(marks.speech.get().is_some(), speech && frame == 2);
            }
        }
    }

    #[test]
    fn quiet_voiced_onset_survives_short_holds_and_odd_packet_boundaries() {
        let mut activity = SpeechActivity::new(None);
        let syllable = std::array::from_fn::<_, { FRAME * 3 }, _>(|j| {
            let phase = TAU * 180.0 * j as f32 / TARGET_SAMPLE_RATE as f32;
            let gain = [0.001, 0.003, 0.001][j / FRAME];
            gain * (phase.sin() + 0.4 * (phase * 3.0).sin())
        });
        for chunk in syllable.chunks(37) {
            activity.observe(chunk);
        }
        assert!(activity.detected());
        activity.observe(&[0.0; FRAME * 10]);
        assert!(activity.detected());
    }
}
