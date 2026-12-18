//! Speech display only. Runs on the mic worker, not in CPAL or the decoder.
use crate::voice::{VoiceLevel, VOICE_BANDS};
use std::f32::consts::TAU;

// Constant-Q bandpass with unity gain at the center and two delay registers.
struct Band {
    gain: f32,
    feedback: f32,
    damping: f32,
    z1: f32,
    z2: f32,
    energy: f32,
}

impl Band {
    fn new(hz: f32, rate: f32) -> Self {
        let (sin, cos) = (TAU * hz / rate).sin_cos();
        let alpha = sin / (2.0 * 4.0);
        let norm = (1.0 + alpha).recip();
        Self {
            gain: alpha * norm,
            feedback: 2.0 * cos * norm,
            damping: (1.0 - alpha) * norm,
            z1: 0.0,
            z2: 0.0,
            energy: 0.0,
        }
    }

    fn accumulate(&mut self, input: &[f32]) {
        for &sample in input {
            let x = sample * self.gain;
            let y = x + self.z1;
            self.z1 = self.z2 + self.feedback * y;
            self.z2 = -x - self.damping * y;
            self.energy += y * y;
        }
    }
}

pub(super) struct Spectrum {
    bands: [Band; VOICE_BANDS],
    window: usize,
    frames: usize,
    energy: f32,
}

impl Spectrum {
    pub fn new(rate: u32) -> Self {
        let upper = (rate as f32 * 0.45).min(7200.0);
        let lower = 85.0_f32.min(upper);
        Self {
            bands: std::array::from_fn(|i| {
                let position = i as f32 / (VOICE_BANDS - 1) as f32;
                Band::new(lower * (upper / lower).powf(position), rate as f32)
            }),
            window: (rate / 100).max(1) as usize,
            frames: 0,
            energy: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.frames = 0;
        self.energy = 0.0;
        for band in &mut self.bands {
            band.z1 = 0.0;
            band.z2 = 0.0;
            band.energy = 0.0;
        }
    }

    // Measure every 10 ms of audio, independent of callback size and OS jitter.
    pub fn push(&mut self, mut input: &[f32], mut emit: impl FnMut(VoiceLevel)) {
        while !input.is_empty() {
            let count = input.len().min(self.window - self.frames);
            let (block, rest) = input.split_at(count);
            input = rest;
            self.energy += block.iter().map(|x| x * x).sum::<f32>();
            for band in &mut self.bands {
                band.accumulate(block);
            }
            self.frames += count;
            if self.frames == self.window {
                emit(self.finish());
            }
        }
    }

    fn finish(&mut self) -> VoiceLevel {
        let rms = (self.energy / self.frames as f32).sqrt();
        self.frames = 0;
        self.energy = 0.0;
        // Compress quiet syllables without normalizing a silent room to full height.
        let drive = ((rms - 0.0008).max(0.0) * 600.0).ln_1p() / 3.7;
        let peak = self.bands.iter().map(|b| b.energy).fold(1e-12, f32::max);
        let bands = std::array::from_fn(|i| {
            let energy = std::mem::take(&mut self.bands[i].energy);
            let relative = (energy / peak).sqrt().sqrt();
            (255.0 * drive.min(1.0) * relative).round() as u8
        });
        VoiceLevel { amplitude: (rms * 6.5).min(1.0), bands }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whispers_and_sibilants_light_different_columns_without_lighting_silence() {
        for rate in [16_000, 44_100, 48_000] {
            let tone = |hz: f32, amplitude: f32| {
                let mut meter = Spectrum::new(rate);
                let samples: Vec<_> = (0..rate / 20)
                    .map(|i| amplitude * (TAU * hz * i as f32 / rate as f32).sin())
                    .collect();
                let mut frames = Vec::new();
                for packet in samples.chunks(113) {
                    meter.push(packet, |v| frames.push(v));
                }
                assert_eq!(frames.len(), 5);
                let frame = frames.last().unwrap();
                let (column, &height) = frame.bands.iter().enumerate().max_by_key(|(_, v)| **v).unwrap();
                meter.push(&vec![0.0; rate as usize / 100], |v| assert_eq!(v.bands, [0; VOICE_BANDS]));
                (column, height)
            };
            let (low, quiet) = tone(200.0, 0.006);
            let (high, loud) = tone(4300.0, 0.2);
            assert!(low < 8 && high > 20);
            assert!(quiet > 60 && quiet < loud && loud > 240);
            assert_eq!(tone(200.0, 0.0005).1, 0);
        }
    }
}
