use crate::dsp::SR;
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

const N: usize = 2048;
/// Bands from 20 Hz to 20 kHz, evenly spaced to the ear.
pub const BANDS: usize = 64;

/// Spectrum shown behind the equalizer curve.
pub struct Spectrum {
    fft: Arc<dyn RealToComplex<f32>>,
    recent: Vec<f32>,
    level: [f32; BANDS],
}

impl Default for Spectrum {
    fn default() -> Self {
        Self {
            fft: RealFftPlanner::new().plan_fft_forward(N),
            recent: vec![0.0; N],
            level: [-90.0; BANDS],
        }
    }
}

impl Spectrum {
    pub fn feed(&mut self, x: &[f32]) {
        let x = &x[x.len().saturating_sub(N)..];
        self.recent.drain(..x.len());
        self.recent.extend_from_slice(x);
    }

    pub fn bands(&mut self) -> Vec<f32> {
        let mut input: Vec<f32> = self
            .recent
            .iter()
            .enumerate()
            .map(|(i, v)| v * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()))
            .collect();
        let mut out = self.fft.make_output_vec();
        if self.fft.process(&mut input, &mut out).is_ok() {
            let edge = |b: usize| 20.0 * 1000f32.powf(b as f32 / BANDS as f32) / SR * N as f32;
            for (b, level) in self.level.iter_mut().enumerate() {
                let lo = edge(b) as usize;
                let hi = (edge(b + 1).ceil() as usize).clamp(lo + 1, out.len());
                let top = out[lo..hi].iter().fold(0f32, |m, c| m.max(c.norm()));
                let db = 20.0 * (top * 4.0 / N as f32).max(1e-6).log10();
                *level = if db > *level { db } else { *level + (db - *level) * 0.25 };
            }
        }
        self.level.to_vec()
    }
}
