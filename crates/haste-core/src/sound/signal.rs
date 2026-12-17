use super::Cue;
use std::f32::consts::TAU;

/// A single oscillator voice. When interrupted, finish a short release before
/// starting the latest replacement. More interrupts never extend that release.
pub(super) struct Voice {
    rate: u32,
    current: Option<Tone>,
    replacement: Option<Tone>,
    fade_left: u32,
    fade_frames: u32,
}

impl Voice {
    pub(super) fn new(rate: u32) -> Self {
        Self {
            rate,
            current: None,
            replacement: None,
            fade_left: 0,
            fade_frames: (rate / 200).max(1),
        }
    }

    pub(super) fn interrupt(&mut self, cue: Cue, level: u8) {
        let next = (level > 0).then(|| Tone::new(cue, level, self.rate));
        if self.current.is_none() {
            self.current = next;
        } else {
            self.replacement = next;
            if self.fade_left == 0 {
                self.fade_left = self.fade_frames;
            }
        }
    }

    pub(super) fn sample(&mut self) -> f32 {
        let Some(tone) = &mut self.current else {
            return 0.0;
        };
        let mut sample = tone.sample();
        if self.fade_left > 0 {
            self.fade_left -= 1;
            sample *= ease(self.fade_left as f32 / self.fade_frames as f32);
        } else if tone.frame < tone.frames {
            return sample;
        }
        if self.fade_left == 0 || tone.frame == tone.frames {
            self.current = self.replacement.take();
            self.fade_left = 0;
        }
        sample
    }
}

struct Tone {
    frame: u32,
    frames: u32,
    attack: u32,
    gain: f32,
    step: f32,
    sweep: f32,
    fifth: bool,
}

impl Tone {
    fn new(cue: Cue, level: u8, rate: u32) -> Self {
        // Linear frequency glides in Hz, duration and attack in ms, peak gain
        // at 100% effects volume. The quieter ticks sit below the alerts.
        let (start, end, duration, attack, peak) = match cue {
            Cue::Listen => (438.0, 662.0, 104, 14, 0.18),
            Cue::Release => (552.0, 439.0, 73, 9, 0.14),
            Cue::Accepted => (660.0, 739.0, 58, 7, 0.12),
            Cue::Complete => (589.0, 586.0, 176, 18, 0.20),
            Cue::Approval => (698.0, 932.0, 169, 24, 0.21),
            Cue::Error => (393.0, 247.0, 186, 13, 0.21),
            Cue::Inserted => (883.0, 830.0, 37, 5, 0.10),
            Cue::Cancelled => (370.0, 308.0, 64, 6, 0.11),
        };
        let frames = rate * duration / 1000;
        let radians = TAU / rate as f32;
        Self {
            frame: 0,
            frames,
            attack: rate * attack / 1000,
            gain: peak * level as f32 / 100.0,
            step: start * radians,
            sweep: (end - start) * radians / (2.0 * frames as f32),
            fifth: cue == Cue::Complete,
        }
    }

    fn sample(&mut self) -> f32 {
        let frame = self.frame;
        self.frame += 1;
        let remaining = self.frames - self.frame;
        let envelope = if frame < self.attack {
            ease(frame as f32 / self.attack as f32)
        } else {
            ease(remaining as f32 / (self.frames - self.attack - 1) as f32)
        };
        let t = frame as f32;
        let phase = t * (self.step + t * self.sweep);
        let wave = if self.fifth {
            0.72 * phase.sin() + 0.28 * (phase * 1.5).sin()
        } else {
            phase.sin()
        };
        self.gain * envelope * wave
    }
}

fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}
