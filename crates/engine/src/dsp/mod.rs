pub mod biquad;
pub mod chain;
pub mod limiter;
pub mod noise;
pub mod params;
pub mod resample;

/// Everything inside the engine runs at this rate.
pub const SAMPLE_RATE: u32 = 48_000;
pub const SR: f32 = SAMPLE_RATE as f32;

#[inline]
pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

#[inline]
pub fn gain_to_db(gain: f32) -> f32 {
    20.0 * gain.max(1e-6).log10()
}

/// One-pole smoothing coefficient that covers 63 % of a step in `ms`.
#[inline]
pub fn coeff(ms: f32) -> f32 {
    1.0 - (-1.0 / (ms.max(0.01) * 0.001 * SR)).exp()
}
