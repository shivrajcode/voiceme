//! Noise suppression, and lowering of other voices in the room.
//!
//! `Deep` runs DPDFNet, a small neural network that keeps speech and removes
//! everything else: clicks, typing, traffic, breaths, fans. `Light` runs the
//! older RNNoise, which removes less but answers sooner. It is used only for
//! monitoring without a noticeable delay.

use super::{db_to_gain, gain_to_db};
use nnnoiseless::DenoiseState;
use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};
use tract_onnx::prelude::*;

/// Both models work in steps of 10 ms.
pub const HOP: usize = 480;
const WINDOW: usize = HOP * 2;
const BINS: usize = HOP + 1;
/// The model looks this many steps ahead.
const LOOK: usize = 4;

/// What the user can set, turned into gains.
#[derive(Clone, Copy)]
pub struct Amount {
    pub on: bool,
    /// Part of the untouched sound that is left in.
    pub residual: f32,
    /// 0 to 1: how far quieter voices are lowered.
    pub voices: f32,
    /// Level of the main speaker in dBFS, if it is known.
    pub speaker: Option<f32>,
}

pub enum NoiseStage {
    Deep(Box<Deep>),
    Light(Box<Light>),
}

impl NoiseStage {
    pub const DEEP_DELAY: usize = HOP * (2 + LOOK);

    pub fn deep() -> Self {
        Self::Deep(Box::new(Deep::new()))
    }

    pub fn light() -> Self {
        Self::Light(Box::new(Light::new()))
    }

    pub fn reset(&mut self) {
        match self {
            Self::Deep(s) => s.reset(),
            Self::Light(s) => s.reset(),
        }
    }

    #[inline]
    pub fn run(&mut self, x: f32, a: &Amount) -> f32 {
        match self {
            Self::Deep(s) => s.run(x, a),
            Self::Light(s) => s.run(x, a),
        }
    }
}

// ---------------------------------------------------------------- DPDFNet

struct Net {
    plan: Arc<TypedSimplePlan>,
    /// State before the first step: zeros and the model's starting averages.
    start: Tensor,
}

impl Net {
    /// Loaded once and shared. Takes about 0.15 s the first time.
    fn get() -> &'static Net {
        static NET: OnceLock<Net> = OnceLock::new();
        NET.get_or_init(|| Net::load().expect("the built-in noise model is valid"))
    }

    fn load() -> TractResult<Net> {
        let bytes: &[u8] = include_bytes!("../../models/dpdfnet2_48khz_hr.onnx");
        let onnx = onnx();
        let proto = onnx.proto_model_for_read(&mut &bytes[..])?;
        let numbers = |key: &str| -> TractResult<Vec<f32>> {
            let p = proto.metadata_props.iter().find(|p| p.key == key).ok_or_else(|| TractError::msg(format!("{key} is missing")))?;
            Ok(p.value.split(',').map(|v| v.trim().parse()).collect::<Result<_, _>>()?)
        };
        let mut start = numbers("erb_norm_init")?;
        start.extend(numbers("spec_norm_init")?);
        start.resize(numbers("state_size")?[0] as usize, 0.0);
        let plan = onnx
            .model_for_proto_model(&proto)?
            .with_input_fact(0, f32::fact([1, 1, BINS, 2]).into())?
            .with_input_fact(1, f32::fact([start.len()]).into())?
            .into_optimized()?
            .into_runnable()?;
        Ok(Net { plan, start: Tensor::from_shape(&[start.len()], &start)? })
    }

    /// Cleans one spectrum in place.
    fn step(&self, state: &mut TValue, spec: &mut [Complex32]) -> TractResult<()> {
        let mut x = Tensor::zero::<f32>(&[1, 1, BINS, 2])?;
        for (d, s) in x.try_as_plain_ram_mut()?.as_slice_mut::<f32>()?.chunks_exact_mut(2).zip(&*spec) {
            (d[0], d[1]) = (s.re, s.im);
        }
        let mut out = self.plan.run(tvec!(x.into(), state.clone()))?;
        *state = out.pop().ok_or_else(|| TractError::msg("no state"))?;
        for (d, s) in spec.iter_mut().zip(out[0].try_as_plain_ram()?.as_slice::<f32>()?.chunks_exact(2)) {
            *d = Complex32::new(s[0], s[1]);
        }
        Ok(())
    }
}

/// Loads the model ahead of its first use.
pub fn preload() {
    Net::get();
}

pub struct Deep {
    net: &'static Net,
    state: TValue,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    spec: Vec<Complex32>,
    frame: Vec<f32>,
    fft: Vec<Complex32>,
    /// The last two steps of input.
    input: Vec<f32>,
    /// Second half of the last cleaned window, waiting to be overlapped.
    tail: Vec<f32>,
    /// The untouched sound, as late as the cleaned one.
    dry: VecDeque<f32>,
    /// Loudest of the untouched steps in `dry`, so a word is seen coming.
    ahead: [f32; LOOK + 1],
    output: [f32; HOP],
    at: usize,
    /// 0 = untouched, 1 = suppression fully faded in. `None` before the first
    /// step, which starts without a fade.
    mix: Option<f32>,
    /// Steps since the model was started, to wait for its first answer.
    steps: usize,
    /// Steps of complete silence. The model rests during them.
    silent: usize,
    voices: Voices,
}

impl Deep {
    fn new() -> Self {
        let mut plan = RealFftPlanner::new();
        let (forward, inverse) = (plan.plan_fft_forward(WINDOW), plan.plan_fft_inverse(WINDOW));
        let net = Net::get();
        let half = std::f32::consts::FRAC_PI_2;
        Self {
            net,
            state: net.start.clone().into(),
            fft: vec![Complex32::ZERO; forward.get_scratch_len().max(inverse.get_scratch_len())],
            forward,
            inverse,
            window: (0..WINDOW)
                .map(|i| (half * ((i as f32 + 0.5) / HOP as f32 * half).sin().powi(2)).sin())
                .collect(),
            spec: vec![Complex32::ZERO; BINS],
            frame: vec![0.0; WINDOW],
            input: vec![0.0; WINDOW],
            tail: vec![0.0; HOP],
            dry: VecDeque::from(vec![0.0; HOP * (LOOK + 1)]),
            ahead: [-120.0; LOOK + 1],
            output: [0.0; HOP],
            at: 0,
            mix: None,
            steps: 0,
            silent: 0,
            voices: Voices::default(),
        }
    }

    fn reset(&mut self) {
        self.stop_model();
        self.input.fill(0.0);
        self.dry.iter_mut().for_each(|v| *v = 0.0);
        self.ahead = [-120.0; LOOK + 1];
        self.output.fill(0.0);
        self.at = 0;
        self.mix = None;
        self.voices = Voices::default();
    }

    fn stop_model(&mut self) {
        self.state = self.net.start.clone().into();
        self.tail.fill(0.0);
        self.steps = 0;
        self.silent = 0;
    }

    #[inline]
    fn run(&mut self, x: f32, a: &Amount) -> f32 {
        self.input[HOP + self.at] = x;
        let y = self.output[self.at];
        self.at += 1;
        if self.at == HOP {
            self.at = 0;
            self.hop(a);
        }
        y
    }

    fn hop(&mut self, a: &Amount) {
        let mut clean = [0f32; HOP];
        // The model runs on for a moment after it is switched off, so the
        // change can be cross-faded.
        let mut mix = self.mix.unwrap_or(if a.on { 1.0 } else { 0.0 });
        let active = a.on || mix > 0.0;
        if active {
            self.clean(&mut clean);
        } else if self.steps > 0 {
            self.stop_model();
        }
        self.dry.extend(&self.input[HOP..]);
        self.ahead.rotate_left(1);
        self.ahead[LOOK] = level_db(&self.input[HOP..]);
        self.input.copy_within(HOP.., 0);

        let step = match a.on {
            true if self.steps >= LOOK + 2 || mix == 1.0 => 1.0,
            true => 0.0,
            false => -1.0,
        } / HOP as f32;
        let mut wet = [0f32; HOP];
        for (i, d) in self.dry.drain(..HOP).enumerate() {
            self.output[i] = d;
            wet[i] = clean[i] + (d - clean[i]) * a.residual;
        }
        if active {
            let ahead = self.ahead.iter().fold(-120f32, |m, v| m.max(*v));
            self.voices.run(level_db(&clean), ahead, &mut wet, a);
            for (o, w) in self.output.iter_mut().zip(wet) {
                mix = (mix + step).clamp(0.0, 1.0);
                *o += (w - *o) * mix;
            }
        }
        self.mix = Some(mix);
    }

    fn clean(&mut self, out: &mut [f32; HOP]) {
        self.steps += 1;
        let loud = self.input[HOP..].iter().any(|v| v.abs() > 1e-6);
        self.silent = if loud { 0 } else { self.silent + 1 };
        if self.silent > LOOK + 2 {
            out.copy_from_slice(&self.tail);
            self.tail.fill(0.0);
            return;
        }
        for ((f, x), w) in self.frame.iter_mut().zip(&self.input).zip(&self.window) {
            *f = x * w;
        }
        // The sizes are fixed, so neither the transforms nor the model can
        // fail. If one did, silence for 10 ms is the safest answer.
        let done = self.forward.process_with_scratch(&mut self.frame, &mut self.spec, &mut self.fft).is_ok()
            && self.net.step(&mut self.state, &mut self.spec).is_ok();
        if !done {
            self.spec.fill(Complex32::ZERO);
        }
        // Both ends of the spectrum are real numbers.
        self.spec[0].im = 0.0;
        self.spec[HOP].im = 0.0;
        if self.inverse.process_with_scratch(&mut self.spec, &mut self.frame, &mut self.fft).is_err() {
            self.frame.fill(0.0);
        }
        for ((f, w), n) in self.frame.iter_mut().zip(&self.window).zip(0..) {
            *f *= w / WINDOW as f32;
            if !f.is_finite() {
                *f = 0.0;
            }
            if n < HOP {
                out[n] = self.tail[n] + *f;
            }
        }
        self.tail.copy_from_slice(&self.frame[HOP..]);
    }
}

// ------------------------------------------------------------ other voices

/// Lowers speech that is much quieter than the main speaker, such as people
/// talking further away. It only sees sound the model has cleaned, so what is
/// left is speech. It cannot separate two people who talk at the same time.
struct Voices {
    /// Level of the main speaker, followed live when it is not given.
    heard: Option<f32>,
    /// Steps left before it may close, so word endings are kept.
    hold: u32,
    gain: f32,
}

impl Default for Voices {
    fn default() -> Self {
        Self { heard: None, hold: 0, gain: 1.0 }
    }
}

const HOLD: u32 = 25;

impl Voices {
    /// `level` is the cleaned sound now. `ahead` is what comes next, not yet
    /// cleaned: a click in it only opens the gain for a moment.
    fn run(&mut self, level: f32, ahead: f32, out: &mut [f32; HOP], a: &Amount) {
        let speaker = a.speaker.unwrap_or_else(|| self.follow(level));
        // At 60 %: lower what is 12 dB under the speaker, by up to 24 dB.
        let limit = speaker - (17.0 - 9.0 * a.voices);
        let down = if level.max(ahead) >= limit {
            self.hold = HOLD;
            0.0
        } else if self.hold > 0 {
            self.hold -= 1;
            0.0
        } else {
            ((limit - level) * 3.0).min(40.0 * a.voices)
        };
        let to = db_to_gain(-down);
        // Opens within one step, closes over about 100 ms.
        let to = if to >= self.gain { to } else { self.gain + (to - self.gain) * 0.1 };
        let step = (to - self.gain) / HOP as f32;
        for v in out {
            self.gain += step;
            *v *= self.gain;
        }
        self.gain = to;
    }

    fn follow(&mut self, level: f32) -> f32 {
        let Some(s) = &mut self.heard else {
            if level > -55.0 {
                self.heard = Some(level);
            }
            return -120.0;
        };
        if level > *s - 10.0 {
            *s += (level - *s) * 0.05;
        } else if level > *s - 30.0 {
            // Slowly believes that the speaker has moved away.
            *s -= 0.003;
        }
        *s
    }
}

fn level_db(x: &[f32]) -> f32 {
    gain_to_db((x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt())
}

/// Level of the person speaking in a recording, in dBFS: the average of its
/// loud parts. `steps` is the power of each 10 ms. `None` when it is silent.
pub fn speaker_level(steps: &[f32]) -> Option<f32> {
    let mean = |over: f32| {
        let (n, sum) = steps.iter().filter(|p| **p > over).fold((0u32, 0f64), |(n, s), p| (n + 1, s + *p as f64));
        (n > 0).then_some((sum / n as f64) as f32)
    };
    let all = mean(1e-7)?;
    mean(all * 0.1).map(|p| gain_to_db(p.sqrt()))
}

// ---------------------------------------------------------------- RNNoise

pub struct Light {
    model: Box<DenoiseState<'static>>,
    input: [f32; HOP],
    previous: [f32; HOP],
    output: [f32; HOP],
    at: usize,
    mix: f32,
}

impl Light {
    fn new() -> Self {
        Self {
            model: DenoiseState::new(),
            input: [0.0; HOP],
            previous: [0.0; HOP],
            output: [0.0; HOP],
            at: 0,
            mix: 0.0,
        }
    }

    fn reset(&mut self) {
        // The model has no reset of its own. A few silent frames flush its
        // audio history, and its noise estimate adapts again quickly.
        let silence = [0f32; HOP];
        for _ in 0..4 {
            self.model.process_frame(&mut self.output, &silence);
        }
        self.input = silence;
        self.previous = silence;
        self.output = silence;
        self.at = 0;
    }

    #[inline]
    fn run(&mut self, x: f32, a: &Amount) -> f32 {
        self.input[self.at] = x * 32_768.0;
        let y = self.output[self.at];
        self.at += 1;
        if self.at == HOP {
            self.at = 0;
            let mut clean = [0f32; HOP];
            if a.on || self.mix > 0.0 {
                self.model.process_frame(&mut clean, &self.input);
            }
            let step = if a.on { 1.0 } else { -1.0 } / HOP as f32;
            for i in 0..HOP {
                self.mix = (self.mix + step).clamp(0.0, 1.0);
                let dry = self.previous[i];
                let wet = clean[i] + (dry - clean[i]) * a.residual;
                self.output[i] = (dry + (wet - dry) * self.mix) / 32_768.0;
            }
            self.previous = self.input;
        }
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Amount = Amount { on: true, residual: 0.0, voices: 0.0, speaker: None };

    /// A voice-like sound: a buzz with syllables.
    fn talk(n: usize, amp: f32) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                let buzz: f32 = (1..25)
                    .map(|h| (t * 130.0 * h as f32 * std::f32::consts::TAU).sin() / h as f32)
                    .sum();
                amp * buzz * (t * 3.0 * std::f32::consts::TAU).sin().max(0.0)
            })
            .collect()
    }

    fn run(x: &[f32], a: Amount) -> Vec<f32> {
        let mut s = NoiseStage::deep();
        x.iter().map(|v| s.run(*v, &a)).collect()
    }

    fn power(x: &[f32]) -> f32 {
        x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32
    }

    #[test]
    fn removes_clicks() {
        // Short bursts, four a second, like a mouse button.
        let x: Vec<f32> = (0..144_000)
            .map(|i| {
                let k = i % 12_000;
                0.3 * (-(k as f32) / 60.0).exp() * (k as f32 * 0.5).sin()
            })
            .collect();
        let y = run(&x, ON);
        let lowered = gain_to_db((power(&x) / power(&y).max(1e-12)).sqrt());
        assert!(lowered > 30.0, "{lowered}");
    }

    #[test]
    fn switching_does_not_click() {
        let x = talk(96_000, 0.1);
        let mut s = NoiseStage::deep();
        let y: Vec<f32> =
            x.iter().enumerate().map(|(i, v)| s.run(*v, &Amount { on: i / 24_000 % 2 == 1, ..ON })).collect();
        let jump = |x: &[f32]| x.windows(2).fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(jump(&y) < jump(&x) * 1.5, "{} {}", jump(&y), jump(&x));
    }

    #[test]
    fn rests_in_silence_and_returns() {
        let mut x = talk(48_000, 0.1);
        x.extend(vec![0.0; 96_000]);
        x.extend(talk(48_000, 0.1));
        let y = run(&x, Amount { residual: 1.0, ..ON });
        // With everything left in, the output is the delayed input.
        let d = NoiseStage::DEEP_DELAY;
        let off = (d..x.len()).fold(0f32, |m, i| m.max((y[i] - x[i - d]).abs()));
        assert!(off < 1e-5, "{off}");
        assert!(power(&run(&x, ON)[60_000..140_000]) < 1e-9);
    }

    #[test]
    fn quiet_voices_are_lowered() {
        let gain = |db: f32| {
            let mut v = Voices::default();
            let a = Amount { voices: 0.6, speaker: Some(-20.0), ..ON };
            let mut last = [0f32; HOP];
            for _ in 0..200 {
                last = [1.0; HOP];
                v.run(db, db, &mut last, &a);
            }
            gain_to_db(last[HOP - 1])
        };
        assert_eq!(gain(-20.0), 0.0);
        assert_eq!(gain(-30.0), 0.0);
        assert!((gain(-45.0) + 24.0).abs() < 0.1, "{}", gain(-45.0));
    }

    #[test]
    fn follows_the_speaker() {
        let mut v = Voices::default();
        for i in 0..3_000 {
            v.follow(if i % 100 < 50 { -25.0 } else { -70.0 });
        }
        assert!((v.heard.unwrap() + 25.0).abs() < 1.0, "{:?}", v.heard);
    }

    #[test]
    fn speaker_level_ignores_pauses() {
        let mut p = vec![db_to_gain(-24.0).powi(2); 100];
        p.extend(vec![db_to_gain(-70.0).powi(2); 900]);
        assert!((speaker_level(&p).unwrap() + 24.0).abs() < 0.1);
        assert_eq!(speaker_level(&[0.0; 50]), None);
    }
}
