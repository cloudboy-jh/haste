//! All input is mono 16 kHz. Never open a device here: the same path processes
//! an in-memory comparison and a hotkey capture, including the final short hop.
mod model;
#[cfg(test)]
mod tests;

use crate::error::Result;
pub(super) use model::{warm_up, BLOCK};
use model::{Separator, HOP};

pub(super) fn compare(samples: &[f32]) -> Result<Vec<f32>> {
    let mut stream = Stream::new()?;
    let mut output = vec![0.0; samples.len()];
    let mut emit = |start: usize, pcm: &[f32]| {
        output[start..start + pcm.len()].copy_from_slice(pcm);
        Ok(())
    };
    let mut chunks = samples.chunks_exact(BLOCK);
    for chunk in &mut chunks {
        stream.push(chunk, &mut emit, |_| {})?;
    }
    stream.finish(chunks.remainder(), &mut emit)?;
    Ok(output)
}

fn energy(samples: &[f32]) -> f32 {
    samples.iter().map(|x| x * x).sum()
}

// Detect foreground activity on the filtered signal. Learn residual noise
// only while the model is confident nobody is speaking. No calibration pause.
#[derive(Default)]
struct Activity {
    floor: f32,
    confident: u8,
    tail: u8,
}

impl Activity {
    fn observe(&mut self, samples: &[f32], probability: f32, whisper: bool) -> bool {
        let power = energy(samples) / samples.len() as f32;
        if !whisper && probability < 0.3 {
            let rate = if power < self.floor { 0.2 } else { 0.025 };
            self.floor += rate * (power - self.floor);
        }
        let audible = power > (self.floor * 3.0).max(1e-9);
        if audible && (whisper || probability >= 0.85) {
            self.confident = (self.confident + 1).min(5);
        } else {
            self.confident = self.confident.saturating_sub(1);
        }
        if self.confident == 5 || (self.tail > 0 && audible && probability > 0.4) {
            self.tail = 30;
        } else {
            self.tail = self.tail.saturating_sub(1);
        }
        self.tail > 0
    }
}

pub(super) struct Stream {
    separator: Separator,
    activity: Activity,
    // Keep a short history while idle so confirming speech doesn't clip the
    // first syllable. Once speech starts, every block goes straight through.
    onset: Vec<f32>,
    active: bool,
    received: usize,
    emitted: usize,
}

const PREROLL: usize = 3 * BLOCK;

impl Stream {
    pub(super) fn new() -> Result<Self> {
        Ok(Self {
            separator: Separator::new()?,
            activity: Activity::default(),
            onset: Vec::with_capacity(PREROLL + BLOCK),
            active: false,
            received: 0,
            emitted: 0,
        })
    }

    pub(super) fn push(
        &mut self,
        pcm: &[f32],
        emit: &mut impl FnMut(usize, &[f32]) -> Result<()>,
        meter: impl FnOnce(&[f32]),
    ) -> Result<()> {
        self.received += pcm.len();
        self.step(pcm, emit, meter)
    }

    pub(super) fn finish(
        &mut self,
        tail: &[f32],
        emit: &mut impl FnMut(usize, &[f32]) -> Result<()>,
    ) -> Result<()> {
        self.received += tail.len();
        let mut pad = [0.0; BLOCK];
        pad[..tail.len()].copy_from_slice(tail);
        // One extra hop drains the synthesis window, even at a block boundary.
        while self.emitted < self.received {
            self.step(&pad, emit, |_| {})?;
            pad.fill(0.0);
        }
        Ok(())
    }

    fn step(
        &mut self,
        pcm: &[f32],
        emit: &mut impl FnMut(usize, &[f32]) -> Result<()>,
        meter: impl FnOnce(&[f32]),
    ) -> Result<()> {
        let mut out = [0.0; BLOCK];
        let (probabilities, whisper) = self.separator.process(pcm, &mut out)?;
        self.forward(&out, &probabilities, whisper, emit, meter)
    }

    fn forward(
        &mut self,
        out: &[f32; BLOCK],
        probabilities: &[f32],
        whisper: bool,
        emit: &mut impl FnMut(usize, &[f32]) -> Result<()>,
        meter: impl FnOnce(&[f32]),
    ) -> Result<()> {
        // The first synthesis hop precedes the recording. Never forward it
        // or the padding used to flush the last, possibly partial, block.
        let skip = usize::from(self.emitted == 0);
        let len = (BLOCK - skip * HOP).min(self.received - self.emitted);
        let clean = &out[skip * HOP..][..len];
        let start = self.emitted;
        self.emitted += len;
        let mut heard = false;
        for (hop, &probability) in clean.chunks(HOP).zip(&probabilities[skip..]) {
            heard |= self.activity.observe(hop, probability, whisper);
        }
        if !self.active {
            self.onset.extend_from_slice(clean);
            // Bass notes can fool the model. Look for energy above the
            // fundamental before starting a new utterance.
            if heard && !has_speech_band(&self.onset) {
                heard = false;
                self.activity.tail = 0;
            }
        }
        meter(if heard { clean } else { &[0.0; BLOCK][..len] });
        if heard {
            if self.active {
                emit(start, clean)?;
            } else {
                emit(self.emitted - self.onset.len(), &self.onset)?;
                self.onset.clear();
            }
        } else if self.onset.len() > PREROLL {
            self.onset.drain(..self.onset.len() - PREROLL);
        }
        self.active = heard;
        Ok(())
    }
}

fn has_speech_band(samples: &[f32]) -> bool {
    let high = samples
        .windows(2)
        .map(|w| (w[1] - w[0]).powi(2))
        .sum::<f32>();
    high > 0.035 * energy(samples)
}
