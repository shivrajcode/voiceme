use super::biquad::Biquad;
use super::limiter::{PeakLimiter, LOOKAHEAD};
use super::noise::{Amount, NoiseStage};
use super::params::ChainSettings;
use super::{coeff, db_to_gain, gain_to_db, SR};

/// The voice chain:
/// gain > high-pass > noise suppression > gate > EQ > compressor > de-esser > limiter.
///
/// The same code runs live, in playback and in export. Noise suppression takes
/// over a millisecond at a time, so this must not run on an audio thread.
pub struct Chain {
    s: ChainSettings,
    speaker: Option<f32>,
    gain: f32,
    hp: [Biquad; 2],
    noise: NoiseStage,
    gate: GateStage,
    eq: [Biquad; 3],
    comp_db: f32,
    comp_gain: f32,
    ess: Biquad,
    ess_shelf: Biquad,
    ess_tick: u32,
    ess_env: f32,
    ess_db: f32,
    limiter: PeakLimiter,
    reduction: f32,
}

impl Chain {
    /// Delay added to the voice. Constant, whatever is switched on.
    pub const LATENCY: usize = NoiseStage::DEEP_DELAY + LOOKAHEAD;

    pub fn new(settings: ChainSettings) -> Self {
        Self::with(settings, NoiseStage::deep())
    }

    /// A chain with a much shorter delay and weaker noise suppression, for
    /// hearing yourself while you speak.
    pub fn quick(settings: ChainSettings) -> Self {
        Self::with(settings, NoiseStage::light())
    }

    fn with(settings: ChainSettings, noise: NoiseStage) -> Self {
        let mut chain = Self {
            s: settings,
            speaker: None,
            gain: 1.0,
            hp: Default::default(),
            noise,
            gate: GateStage::default(),
            eq: Default::default(),
            comp_db: 0.0,
            comp_gain: 1.0,
            ess: Biquad::default(),
            ess_shelf: Biquad::default(),
            ess_tick: 0,
            ess_env: 0.0,
            ess_db: 0.0,
            limiter: PeakLimiter::default(),
            reduction: 0.0,
        };
        chain.set(settings);
        chain.gain = chain.target_gain();
        chain
    }

    pub fn settings(&self) -> &ChainSettings {
        &self.s
    }

    /// Compressor gain reduction of the last block, in dB (0 or more).
    pub fn reduction_db(&self) -> f32 {
        self.reduction
    }

    /// How loud the main speaker is before the chain, in dBFS. Without it the
    /// level is followed while they speak.
    pub fn set_speaker(&mut self, level: Option<f32>) {
        self.speaker = level;
    }

    fn target_gain(&self) -> f32 {
        if self.s.enabled && self.s.gain.on {
            db_to_gain(self.s.gain.gain)
        } else {
            1.0
        }
    }

    pub fn set(&mut self, settings: ChainSettings) {
        let s = settings.sanitized();
        let hp = s.highpass;
        // The slope control moves in steps of 6 dB per octave.
        match (hp.slope / 6.0).round() as i32 {
            1 => self.hp[0].highpass1(SR, hp.cutoff),
            2 => self.hp[0].highpass(SR, hp.cutoff, std::f32::consts::FRAC_1_SQRT_2),
            3 => {
                self.hp[0].highpass1(SR, hp.cutoff);
                self.hp[1].highpass(SR, hp.cutoff, 1.0);
            }
            _ => {
                self.hp[0].highpass(SR, hp.cutoff, 0.541_196);
                self.hp[1].highpass(SR, hp.cutoff, 1.306_563);
            }
        }
        for (f, b) in self.eq.iter_mut().zip(s.eq.bands) {
            f.peak(SR, b.freq, b.gain, b.q);
        }
        self.ess.highpass(SR, s.deesser.freq, std::f32::consts::FRAC_1_SQRT_2);
        self.s = s;
    }

    pub fn reset(&mut self) {
        self.hp.iter_mut().for_each(Biquad::reset);
        self.eq.iter_mut().for_each(Biquad::reset);
        self.ess.reset();
        self.ess_shelf.reset();
        self.ess_tick = 0;
        self.noise.reset();
        self.gate = GateStage::default();
        self.comp_db = 0.0;
        self.comp_gain = 1.0;
        self.ess_env = 0.0;
        self.ess_db = 0.0;
        self.limiter.reset();
        self.gain = self.target_gain();
        self.reduction = 0.0;
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let s = self.s;
        let on = s.enabled;
        let gain = self.target_gain();
        let gain_k = coeff(10.0);
        let two_hp = s.highpass.slope > 15.0;

        let gate_open = db_to_gain(s.gate.threshold);
        let gate_shut = db_to_gain(s.gate.threshold - 4.0);
        let gate_attack = coeff(s.gate.attack);
        let gate_release = coeff(s.gate.release);
        let gate_hold = (s.gate.hold * 0.001 * SR) as u32;

        let comp_attack = coeff(s.compressor.attack);
        let comp_release = coeff(s.compressor.release);
        let makeup = db_to_gain(s.compressor.makeup);

        let ess_attack = coeff(1.0);
        let ess_release = coeff(60.0);
        let ceiling = if on && s.limiter.on { db_to_gain(s.limiter.ceiling) } else { f32::MAX };
        let lim_release = coeff(s.limiter.release);
        let noise = Amount {
            on: on && s.noise.on,
            residual: if s.noise.amount >= 100.0 { 0.0 } else { db_to_gain(-0.7 * s.noise.amount) },
            voices: s.noise.voices * 0.01,
            speaker: self.speaker.map(|l| l + gain_to_db(gain)),
        };
        let mut worst = 0f32;

        for x in buf.iter_mut() {
            let mut v = if x.is_finite() { *x } else { 0.0 };
            self.gain += (gain - self.gain) * gain_k;
            v *= self.gain;

            if on && s.highpass.on {
                v = self.hp[0].run(v);
                if two_hp {
                    v = self.hp[1].run(v);
                }
            }

            v = self.noise.run(v, &noise);

            if on && s.gate.on {
                v *= self.gate.run(v, gate_open, gate_shut, gate_attack, gate_hold, gate_release);
            }
            if on && s.eq.on {
                for f in &mut self.eq {
                    v = f.run(v);
                }
            }

            if on && s.compressor.on {
                let over = knee(gain_to_db(v.abs()) - s.compressor.threshold)
                    * (1.0 - 1.0 / s.compressor.ratio);
                let k = if over > self.comp_db { comp_attack } else { comp_release };
                self.comp_db += (over - self.comp_db) * k;
                self.comp_gain = db_to_gain(-self.comp_db);
                worst = worst.max(self.comp_db);
                v *= self.comp_gain * makeup;
            }

            if on && s.deesser.on {
                let high = self.ess.run(v);
                let level = high.abs();
                let k = if level > self.ess_env { ess_attack } else { ess_release };
                self.ess_env += (level - self.ess_env) * k;
                let want = (gain_to_db(self.ess_env) - s.deesser.threshold)
                    .clamp(0.0, s.deesser.range);
                self.ess_db += (want - self.ess_db) * ess_attack;
                if self.ess_tick % 16 == 0 {
                    self.ess_shelf.highshelf(SR, s.deesser.freq, -self.ess_db);
                }
                self.ess_tick = self.ess_tick.wrapping_add(1);
                v = self.ess_shelf.run(v);
            }

            *x = self.limiter.run(v, ceiling, lim_release);
        }
        self.reduction = worst;
    }
}

/// 4 dB soft knee around the threshold.
#[inline]
fn knee(over: f32) -> f32 {
    const W: f32 = 4.0;
    if over <= -W / 2.0 {
        0.0
    } else if over >= W / 2.0 {
        over
    } else {
        (over + W / 2.0).powi(2) / (2.0 * W)
    }
}

#[derive(Default)]
struct GateStage {
    level: f32,
    gain: f32,
    open: bool,
    held: u32,
}

impl GateStage {
    #[inline]
    fn run(&mut self, x: f32, open: f32, shut: f32, attack: f32, hold: u32, release: f32) -> f32 {
        let a = x.abs();
        self.level = if a > self.level { a } else { self.level * 0.9985 };
        if self.level >= open {
            self.open = true;
            self.held = hold;
        } else if self.level < shut {
            if self.held > 0 {
                self.held -= 1;
            } else {
                self.open = false;
            }
        }
        let (target, k) = if self.open { (1.0, attack) } else { (0.001, release) };
        self.gain += (target - self.gain) * k;
        self.gain
    }
}

#[cfg(test)]
mod tests {
    use super::super::params::*;
    use super::*;

    fn off() -> ChainSettings {
        let mut s = ChainSettings::default();
        s.gain.on = false;
        s.highpass.on = false;
        s.noise.on = false;
        s.gate.on = false;
        s.eq.on = false;
        s.compressor.on = false;
        s.deesser.on = false;
        s.limiter.on = false;
        s
    }

    fn sine(freq: f32, amp: f32, secs: f32) -> Vec<f32> {
        (0..(secs * SR) as usize)
            .map(|i| amp * (i as f32 * freq * std::f32::consts::TAU / SR).sin())
            .collect()
    }

    fn run(s: ChainSettings, mut x: Vec<f32>) -> Vec<f32> {
        let mut c = Chain::new(s);
        x.chunks_mut(311).for_each(|b| c.process(b));
        x
    }

    /// Level of the second half of a signal, relative to full scale sine peak.
    fn level(x: &[f32]) -> f32 {
        let t = &x[x.len() / 2..];
        gain_to_db((t.iter().map(|v| v * v).sum::<f32>() / t.len() as f32).sqrt() * 2f32.sqrt())
    }

    fn pseudo_noise(amp: f32, n: usize) -> Vec<f32> {
        let mut s = 1u32;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                amp * (s as f32 / u32::MAX as f32 * 2.0 - 1.0)
            })
            .collect()
    }

    #[test]
    fn bypass_only_delays() {
        let x = pseudo_noise(0.5, 20_000);
        let y = run(off(), x.clone());
        for i in Chain::LATENCY..x.len() {
            assert!((y[i] - x[i - Chain::LATENCY]).abs() < 1e-5, "sample {i}");
        }
    }

    #[test]
    fn noise_suppression_keeps_time() {
        // A tonal burst through the suppressor must line up with the dry path.
        let mut x = vec![0f32; 96_000];
        for i in 0..24_000 {
            let t = i as f32 / SR;
            let env = (t * 8.0 * std::f32::consts::PI).sin().max(0.0);
            x[48_000 + i] = 0.3
                * env
                * (1..20).map(|h| (t * 140.0 * h as f32 * std::f32::consts::TAU).sin() / h as f32).sum::<f32>();
        }
        let mut s = off();
        s.noise = Noise { on: true, amount: 100.0, voices: 0.0 };
        let y = run(s, x.clone());
        let score = |lag: usize| -> f32 {
            (48_000..90_000).map(|i| y[i] * x[i - lag]).sum()
        };
        let best = (Chain::LATENCY - 300..Chain::LATENCY + 300)
            .max_by(|a, b| score(*a).total_cmp(&score(*b)))
            .unwrap();
        assert!(best.abs_diff(Chain::LATENCY) <= 2, "best lag {best}");
    }

    #[test]
    fn noise_suppression_lowers_hiss() {
        // Room noise is darker than white noise, like a fan or an air conditioner.
        let mut low = 0.0;
        let x: Vec<f32> = pseudo_noise(0.2, 48_000 * 4)
            .into_iter()
            .map(|v| {
                low += (v - low) * 0.05;
                low
            })
            .collect();
        let mut s = off();
        s.noise = Noise { on: true, amount: 100.0, voices: 0.0 };
        let full = level(&run(s, x.clone()));
        s.noise.amount = 45.0;
        let part = level(&run(s, x.clone()));
        let dry = level(&x);
        assert!(dry - full > 20.0, "full {dry} -> {full}");
        assert!((29.0..34.0).contains(&(dry - part)), "part {dry} -> {part}");
    }

    #[test]
    fn highpass_slopes() {
        for (slope, want) in [(6.0, 12.3), (12.0, 24.1), (18.0, 36.1), (24.0, 48.2)] {
            let mut s = off();
            s.highpass = HighPass { on: true, cutoff: 200.0, slope };
            let lost = -20.0 * 0.5f32.log10() + level(&sine(50.0, 1.0, 4.0))
                - level(&run(s, sine(50.0, 1.0, 4.0)))
                - 6.02;
            assert!((lost - want).abs() < 1.0, "slope {slope}: {lost}");
        }
    }

    #[test]
    fn eq_gain_at_centre() {
        let mut s = off();
        s.eq.on = true;
        s.eq.bands = [
            Band { freq: 1000.0, gain: 6.0, q: 1.0 },
            Band { freq: 200.0, gain: 0.0, q: 1.0 },
            Band { freq: 8000.0, gain: 0.0, q: 1.0 },
        ];
        let y = level(&run(s, sine(1000.0, 0.1, 1.0)));
        assert!((y - (-14.0)).abs() < 0.1, "{y}");
    }

    #[test]
    fn compressor_follows_ratio() {
        let mut s = off();
        s.compressor = Compressor {
            on: true, threshold: -18.0, ratio: 3.0, attack: 1.0, release: 500.0, makeup: 0.0,
        };
        // 12 dB over at 3:1 leaves 4 dB over. The slow release holds the peak level.
        let y = level(&run(s, sine(1000.0, db_to_gain(-6.0), 2.0)));
        assert!((y - (-14.0)).abs() < 1.0, "{y}");
        let quiet = level(&run(s, sine(1000.0, db_to_gain(-30.0), 1.0)));
        assert!((quiet - (-30.0)).abs() < 0.1, "{quiet}");
    }

    #[test]
    fn gate_closes_and_opens() {
        let mut s = off();
        s.gate = Gate { on: true, threshold: -40.0, attack: 5.0, hold: 50.0, release: 50.0 };
        assert!(level(&run(s, sine(300.0, db_to_gain(-50.0), 2.0))) < -100.0);
        let open = level(&run(s, sine(300.0, db_to_gain(-20.0), 2.0)));
        assert!((open + 20.0).abs() < 0.1, "{open}");
    }

    #[test]
    fn deesser_only_touches_highs() {
        let mut s = off();
        s.deesser = DeEsser { on: true, freq: 5000.0, threshold: -30.0, range: 10.0 };
        let low = level(&run(s, sine(300.0, 0.5, 1.0)));
        assert!((low - gain_to_db(0.5)).abs() < 0.3, "{low}");
        let high = level(&run(s, sine(12_000.0, 0.5, 1.0)));
        assert!((gain_to_db(0.5) - high - 10.0).abs() < 1.5, "{high}");
    }

    #[test]
    fn limiter_never_exceeds_ceiling() {
        let mut s = off();
        s.gain = Gain { on: true, gain: 24.0 };
        s.limiter = Limiter { on: true, ceiling: -1.0, release: 100.0 };
        let mut x = pseudo_noise(1.0, 48_000);
        for (i, v) in x.iter_mut().enumerate() {
            *v *= if (i / 4000) % 2 == 0 { 1.0 } else { 0.01 };
        }
        let top = run(s, x).iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(top <= db_to_gain(-1.0) + 1e-4, "{top}");
        assert!(top > db_to_gain(-1.5), "{top}");
    }

    #[test]
    fn bad_samples_do_not_stick() {
        let mut s = ChainSettings::default();
        // Leaves everything in: a plain tone is not speech and would be removed.
        s.noise.amount = 0.0;
        let mut c = Chain::new(s);
        let mut bad = vec![f32::NAN; 100];
        c.process(&mut bad);
        let mut good = sine(300.0, 0.1, 1.0);
        c.process(&mut good);
        assert!(good.iter().all(|v| v.is_finite()));
        assert!(good[40_000..].iter().any(|v| v.abs() > 0.01));
    }

    #[test]
    fn fast_enough_for_live_use() {
        let mut s = ChainSettings::default();
        s.gate.on = true;
        s.deesser.on = true;
        let mut c = Chain::new(s);
        let mut x = pseudo_noise(0.1, 48_000 * 5);
        let t = std::time::Instant::now();
        x.chunks_mut(256).for_each(|b| c.process(b));
        let load = t.elapsed().as_secs_f32() / 5.0;
        println!("chain uses {:.1} % of one core", load * 100.0);
        assert!(load < 0.5);
    }
}
