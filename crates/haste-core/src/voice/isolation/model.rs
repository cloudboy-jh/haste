//! Scicom Voice Isolator CPU agent/int8, 16 kHz. Only the model is shared;
//! attention, recurrent state and overlap-add belong to one microphone hold.
use crate::error::{Error, Result};
use ort::session::{Session, SessionInputValue};
use ort::value::{DynValue, Tensor, TensorRef};
use realfft::{num_complex::Complex32, ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

pub(super) const HOP: usize = 160;
const WINDOW: usize = 2 * HOP;
const BINS: usize = HOP + 1;
// Amortize the 999-frame attention cache over 120 ms of audio per call.
const FRAMES: usize = 12;
pub(in crate::voice) const BLOCK: usize = FRAMES * HOP;
const HEADS: usize = 6;
const WIDTH: usize = 64;
const LAYERS: usize = 8;
const HISTORY: usize = 999;
const RECURRENT: usize = 6;

static MODEL: LazyLock<Result<Mutex<Session>>> = LazyLock::new(|| {
    let env = ort::init().with_telemetry(false).build().map_err(failure)?;
    let session = Session::builder(&env)
        .map_err(failure)?
        // The quantized filter runs on CPU. Core ML splits this small graph
        // across devices and misinfers the rank of the fixed-size output.
        .with_auto_device(ort::session::builder::AutoDevicePolicy::PreferCPU)
        .map_err(failure)?
        .with_intra_threads(1)
        .map_err(failure)?
        // Both regular input and the padded final block have the same
        // shape. Let ORT plan the attention buffers once at load time.
        .with_dimension_override("C", FRAMES as i64)
        .map_err(failure)?
        .with_dimension_override("RC", (HISTORY + FRAMES) as i64)
        .map_err(failure)?
        .commit_from_memory(include_bytes!(
            "../../../../../assets/voice-isolation/step.onnx"
        ))
        .map_err(failure)?;
    Ok(Mutex::new(session))
});

// The model's built-in foreground setting is a learned constant, not all zeros.
static FOREGROUND: LazyLock<Vec<f32>> = LazyLock::new(|| {
    #[derive(serde::Deserialize)]
    struct Config {
        null: Vec<f32>,
    }
    serde_json::from_str::<Config>(include_str!(
        "../../../../../assets/voice-isolation/config.json"
    ))
    .unwrap()
    .null
});

fn failure(e: impl std::fmt::Display) -> Error {
    Error::with_fix(
        format!("Voice Isolation failed: {e}"),
        "restart Haste or switch off Voice Isolation in Settings",
    )
}

fn model() -> Result<MutexGuard<'static, Session>> {
    MODEL
        .as_ref()
        .map_err(Clone::clone)?
        .lock()
        .map_err(failure)
}

pub(in crate::voice) fn warm_up() -> Result<()> {
    MODEL.as_ref().map_err(Clone::clone)?;
    LazyLock::force(&FOREGROUND);
    Ok(())
}

struct Fft {
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    scratch: Vec<Complex32>,
    window: [f32; WINDOW],
    time: [f32; WINDOW],
    bins: [Complex32; BINS],
}

impl Fft {
    fn new() -> Self {
        let mut planner = RealFftPlanner::new();
        let forward = planner.plan_fft_forward(WINDOW);
        let inverse = planner.plan_fft_inverse(WINDOW);
        let len = forward.get_scratch_len().max(inverse.get_scratch_len());
        Self {
            forward,
            inverse,
            scratch: vec![Complex32::default(); len],
            // Square root of a periodic Hann, with 50% overlap.
            window: std::array::from_fn(|i| {
                (std::f32::consts::PI * i as f32 / WINDOW as f32).sin()
            }),
            time: [0.0; WINDOW],
            bins: [Complex32::default(); BINS],
        }
    }

    fn analyze(&mut self, left: &[f32], right: &[f32]) -> Result<()> {
        for (i, sample) in left.iter().chain(right).enumerate() {
            self.time[i] = sample * self.window[i];
        }
        self.forward
            .process_with_scratch(&mut self.time, &mut self.bins, &mut self.scratch)
            .map_err(failure)
    }

    fn synthesize(&mut self, tail: &mut [f32; HOP], out: &mut [f32]) -> Result<()> {
        self.bins[0].im = 0.0;
        self.bins[HOP].im = 0.0;
        self.inverse
            .process_with_scratch(&mut self.bins, &mut self.time, &mut self.scratch)
            .map_err(failure)?;
        for i in 0..HOP {
            out[i] = (tail[i] + self.time[i] * self.window[i] / WINDOW as f32).clamp(-1.0, 1.0);
            tail[i] = self.time[i + HOP] * self.window[i + HOP] / WINDOW as f32;
        }
        Ok(())
    }
}

pub(super) struct Separator {
    fft: Fft,
    previous: [f32; HOP],
    tail: [f32; HOP],
    frame: usize,
    // Alternating key and value tensors for each layer, then LSTM states.
    states: Vec<DynValue>,
    bias: Vec<f32>,
}

impl Separator {
    pub(super) fn new() -> Result<Self> {
        let session = model()?;
        let mut states = Vec::with_capacity(2 * LAYERS + RECURRENT);
        for input in &session.inputs()[6..] {
            let shape = input.dtype().tensor_shape().unwrap();
            let tensor = Tensor::from_array((&shape[..], vec![0.0f32; shape.num_elements()]))
                .map_err(failure)?;
            states.push(tensor.into_dyn());
        }
        drop(session);
        let mut separator = Self {
            fft: Fft::new(),
            previous: [0.0; HOP],
            tail: [0.0; HOP],
            frame: 0,
            states,
            bias: vec![0.0; FRAMES * (HISTORY + FRAMES)],
        };
        // Give the recurrent filter a silent first block while the mic is
        // filling its queue. Otherwise it can suppress an immediate first word.
        // This block never reaches the activity detector, meter or decoder.
        separator.process(&[0.0; BLOCK], &mut [0.0; BLOCK])?;
        Ok(separator)
    }

    // Attention sees the previous 999 frames plus the causal prefix of this
    // block. When a ring wraps, mask slots too old for each successive row.
    fn position(&mut self, cos: &mut [f32], sin: &mut [f32]) {
        static RATES: LazyLock<[f64; WIDTH / 2]> = LazyLock::new(|| {
            std::array::from_fn(|i| 10000.0f64.powf(-2.0 * i as f64 / WIDTH as f64))
        });
        let (rows, _) = self.bias.as_chunks_mut::<{ HISTORY + FRAMES }>();
        for (i, row) in rows.iter_mut().enumerate() {
            for (j, rate) in RATES.iter().enumerate() {
                let (s, c) = ((self.frame + i) as f64 * rate).sin_cos();
                sin[i * WIDTH / 2 + j] = s as f32;
                cos[i * WIDTH / 2 + j] = c as f32;
            }
            row[..self.frame.min(HISTORY)].fill(0.0);
            row[self.frame.min(HISTORY)..HISTORY].fill(-1e9);
            for t in self.frame..self.frame + i {
                row[t % HISTORY] = -1e9;
            }
            row[HISTORY + i + 1..].fill(-1e9);
        }
    }

    pub(super) fn process(
        &mut self,
        pcm: &[f32],
        out: &mut [f32; BLOCK],
    ) -> Result<([f32; FRAMES], [bool; FRAMES])> {
        // Low-output mics can put even voiced speech below the separator's
        // working range. Scale only its inputs, including the overlapping hop,
        // and restore the real level before synthesis and activity detection.
        let peak = self
            .previous
            .iter()
            .chain(pcm)
            .fold(0.0_f32, |p, x| p.max(x.abs()));
        let gain = (0.1 / peak.max(0.1 / 32.0)).max(1.0);
        let restore = gain.recip();
        let mut re = [0.0; FRAMES * BINS];
        let mut im = [0.0; FRAMES * BINS];
        let mut vowels = [false; FRAMES];
        let mut power = [0.0; FRAMES];
        let mut fricatives = 0;
        for (i, hop) in pcm.as_chunks::<HOP>().0.iter().enumerate() {
            self.fft.analyze(&self.previous, hop)?;
            self.previous.copy_from_slice(hop);
            // The model can mistake a whisper for hiss. Look for energy
            // spread across the vowel band (800–3600 Hz), not a single tone.
            // Each bin spans 50 Hz.
            let mut bands = [0.0; 3];
            let mut peak = 0.0_f32;
            for (j, z) in self.fft.bins.iter().enumerate() {
                re[i * BINS + j] = z.re * gain;
                im[i * BINS + j] = z.im * gain;
                let power = z.norm_sqr();
                bands[usize::from(j >= 16) + usize::from(j >= 72)] += power;
                peak = peak.max(power);
            }
            let total = bands.iter().sum::<f32>();
            power[i] = total;
            if peak < 0.45 * total {
                vowels[i] = bands[1] > 0.65 * total;
                fricatives += usize::from(bands[2] > 0.65 * total);
            }
        }
        let mut cos = [0.0; FRAMES * WIDTH / 2];
        let mut sin = [0.0; FRAMES * WIDTH / 2];
        self.position(&mut cos, &mut sin);
        let mut inputs: Vec<SessionInputValue<'_>> = Vec::with_capacity(6 + self.states.len());
        let foreground_shape = [1, FOREGROUND.len()];
        for (shape, data) in [
            (&[1, FRAMES, BINS][..], &re[..]),
            (&[1, FRAMES, BINS], &im),
            (&foreground_shape, FOREGROUND.as_slice()),
            (&[FRAMES, WIDTH / 2], &cos),
            (&[FRAMES, WIDTH / 2], &sin),
            (&[1, 1, FRAMES, HISTORY + FRAMES], &self.bias),
        ] {
            inputs.push(
                TensorRef::from_array_view((shape, data))
                    .map_err(failure)?
                    .into(),
            );
        }
        inputs.extend(self.states.iter().map(SessionInputValue::from));
        let mut session = model()?;
        let outputs = session.run(inputs.as_slice()).map_err(failure)?;
        drop(inputs);
        let floats = |idx: usize| {
            outputs[idx]
                .try_extract_tensor::<f32>()
                .map(|(_, v)| v)
                .map_err(failure)
        };
        let (clean_re, clean_im) = (floats(0)?, floats(1)?);
        let logits = floats(4 + RECURRENT)?;
        let presence = std::array::from_fn(|i| 1.0 / (1.0 + (-logits[i]).exp()));
        let suppressed = presence.iter().all(|&p| p < 0.5);
        // Count sustained vowels across inference blocks, not just those
        // fitting inside one block.
        if !suppressed {
            vowels.fill(false);
        }
        let preserve =
            suppressed && (vowels.iter().filter(|&&v| v).count() >= 2 || fricatives >= 5);
        for (i, hop) in out.as_chunks_mut::<HOP>().0.iter_mut().enumerate() {
            // A stop consonant can look like noise until the vowel arrives.
            // Keep its attack only above the preceding noise and immediately
            // before confident speech. This never confirms speech by itself.
            let attack = i >= 2
                && power[i] > 4.0 * power[i - 2]
                && presence[i] < 0.5
                && presence[i + 1..].iter().take(5).any(|&p| p >= 0.85);
            for (j, z) in self.fft.bins.iter_mut().enumerate() {
                let k = i * BINS + j;
                *z = Complex32::new(clean_re[k], clean_im[k]);
                if (attack || preserve || vowels[i]) && j >= 6 {
                    *z = *z * 0.75 + Complex32::new(re[k], im[k]) * 0.25;
                }
                *z *= restore;
            }
            self.fft.synthesize(&mut self.tail, hop)?;
        }
        if out.iter().chain(&presence).any(|v| !v.is_finite()) {
            return Err(Error::new("Voice Isolation produced invalid audio"));
        }
        // Update only the new rows, not the entire 10 s attention history.
        for (kind, values) in [floats(2)?, floats(3)?].into_iter().enumerate() {
            for layer in 0..LAYERS {
                let (_, ring) = self.states[2 * layer + kind]
                    .try_extract_tensor_mut::<f32>()
                    .map_err(failure)?;
                for head in 0..HEADS {
                    for i in 0..FRAMES {
                        let src = ((layer * HEADS + head) * FRAMES + i) * WIDTH;
                        let dst = (head * HISTORY + (self.frame + i) % HISTORY) * WIDTH;
                        ring[dst..dst + WIDTH].copy_from_slice(&values[src..src + WIDTH]);
                    }
                }
            }
        }
        for (slot, (_, value)) in self.states[2 * LAYERS..]
            .iter_mut()
            .zip(outputs.into_iter().skip(4))
        {
            *slot = value;
        }
        self.frame += FRAMES;
        Ok((presence, vowels))
    }
}
