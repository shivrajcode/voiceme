use serde::{Deserialize, Serialize};

/// Settings for the whole voice chain. `Copy`, so it can be sent to the
/// real-time thread without allocating.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChainSettings {
    pub enabled: bool,
    pub gain: Gain,
    pub highpass: HighPass,
    pub noise: Noise,
    pub gate: Gate,
    pub eq: Eq,
    pub compressor: Compressor,
    pub deesser: DeEsser,
    pub limiter: Limiter,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gain {
    pub on: bool,
    /// dB
    pub gain: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HighPass {
    pub on: bool,
    /// Hz
    pub cutoff: f32,
    /// dB per octave: 6, 12, 18 or 24
    pub slope: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "SavedNoise")]
pub struct Noise {
    pub on: bool,
    /// 0 to 100 %
    pub amount: f32,
    /// 0 to 100 %: how far voices in the background are lowered.
    pub voices: f32,
}

const VOICES: f32 = 60.0;

#[derive(Deserialize)]
struct SavedNoise {
    on: bool,
    amount: f32,
    voices: Option<f32>,
}

impl From<SavedNoise> for Noise {
    /// Projects without `voices` were made for the first, weaker noise
    /// suppression. The same intention is 35 % higher on today's scale.
    fn from(s: SavedNoise) -> Self {
        let old = s.voices.is_none() && s.amount > 0.0;
        Self {
            on: s.on,
            amount: if old { (s.amount + 35.0).min(100.0) } else { s.amount },
            voices: s.voices.unwrap_or(VOICES),
        }
    }
}

/// Times are in milliseconds, thresholds in dBFS.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    pub on: bool,
    pub threshold: f32,
    pub attack: f32,
    pub hold: f32,
    pub release: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub freq: f32,
    pub gain: f32,
    pub q: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Eq {
    pub on: bool,
    pub bands: [Band; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Compressor {
    pub on: bool,
    pub threshold: f32,
    pub ratio: f32,
    pub attack: f32,
    pub release: f32,
    pub makeup: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeEsser {
    pub on: bool,
    pub freq: f32,
    pub threshold: f32,
    pub range: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limiter {
    pub on: bool,
    pub ceiling: f32,
    pub release: f32,
}

fn recipe(gain: f32, cut: f32, noise: f32, thr: f32, ratio: f32, eq: [f32; 3]) -> ChainSettings {
    ChainSettings {
        enabled: true,
        gain: Gain { on: true, gain },
        highpass: HighPass { on: true, cutoff: cut, slope: 12.0 },
        noise: Noise { on: true, amount: noise, voices: VOICES },
        gate: Gate { on: false, threshold: -45.0, attack: 5.0, hold: 100.0, release: 180.0 },
        eq: Eq {
            on: true,
            bands: [
                Band { freq: 140.0, gain: eq[0], q: 0.8 },
                Band { freq: 850.0, gain: eq[1], q: 1.1 },
                Band { freq: 4200.0, gain: eq[2], q: 0.9 },
            ],
        },
        compressor: Compressor {
            on: true,
            threshold: thr,
            ratio,
            attack: 10.0,
            release: 120.0,
            makeup: 0.0,
        },
        deesser: DeEsser { on: false, freq: 6500.0, threshold: -24.0, range: 5.0 },
        limiter: Limiter { on: true, ceiling: -1.0, release: 100.0 },
    }
}

/// The four built-in presets, in the order shown in the app.
pub fn builtin_presets() -> [(&'static str, ChainSettings); 4] {
    [
        ("Natural", recipe(0.0, 65.0, 60.0, -14.0, 2.0, [1.0, -1.0, 1.0])),
        ("Podcast", recipe(2.0, 90.0, 90.0, -20.0, 4.0, [2.0, -3.0, 3.0])),
        ("Narration", recipe(3.0, 80.0, 80.0, -18.0, 3.0, [2.0, -2.0, 2.5])),
        ("Deep & Warm", recipe(2.0, 60.0, 65.0, -16.0, 2.5, [4.0, -1.0, 1.0])),
    ]
}

impl Default for ChainSettings {
    fn default() -> Self {
        builtin_presets()[2].1
    }
}

impl ChainSettings {
    /// Clamps every value to the range the controls allow. Settings can come
    /// from a hand-edited project file, and a NaN would silence the voice.
    pub fn sanitized(mut self) -> Self {
        fn c(v: &mut f32, lo: f32, hi: f32, fallback: f32) {
            *v = if v.is_finite() { v.clamp(lo, hi) } else { fallback };
        }
        c(&mut self.gain.gain, -24.0, 24.0, 0.0);
        c(&mut self.highpass.cutoff, 20.0, 240.0, 80.0);
        c(&mut self.highpass.slope, 6.0, 24.0, 12.0);
        c(&mut self.noise.amount, 0.0, 100.0, 80.0);
        c(&mut self.noise.voices, 0.0, 100.0, VOICES);
        c(&mut self.gate.threshold, -80.0, 0.0, -45.0);
        c(&mut self.gate.attack, 1.0, 80.0, 5.0);
        c(&mut self.gate.hold, 0.0, 500.0, 100.0);
        c(&mut self.gate.release, 10.0, 900.0, 180.0);
        for b in &mut self.eq.bands {
            c(&mut b.freq, 30.0, 20_000.0, 1000.0);
            c(&mut b.gain, -12.0, 12.0, 0.0);
            c(&mut b.q, 0.2, 5.0, 1.0);
        }
        c(&mut self.compressor.threshold, -36.0, 0.0, -18.0);
        c(&mut self.compressor.ratio, 1.0, 10.0, 3.0);
        c(&mut self.compressor.attack, 1.0, 100.0, 10.0);
        c(&mut self.compressor.release, 10.0, 500.0, 120.0);
        c(&mut self.compressor.makeup, -12.0, 12.0, 0.0);
        c(&mut self.deesser.freq, 3000.0, 10_000.0, 6500.0);
        c(&mut self.deesser.threshold, -60.0, 0.0, -24.0);
        c(&mut self.deesser.range, 0.0, 15.0, 5.0);
        c(&mut self.limiter.ceiling, -12.0, 0.0, -1.0);
        c(&mut self.limiter.release, 10.0, 500.0, 100.0);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_projects_get_the_new_scale() {
        let read = |s: &str| serde_json::from_str::<Noise>(s).unwrap();
        assert_eq!(read(r#"{"on":true,"amount":45}"#), ChainSettings::default().noise);
        let n = Noise { on: true, amount: 45.0, voices: 0.0 };
        assert_eq!(read(&serde_json::to_string(&n).unwrap()), n);
    }
}
