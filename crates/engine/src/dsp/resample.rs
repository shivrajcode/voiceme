use std::f64::consts::PI;

const TAPS: usize = 32;
const PHASES: usize = 256;

/// Streaming windowed-sinc resampler for one channel. Allocates only in `new`.
pub struct Resampler {
    table: Vec<f32>,
    history: [f32; TAPS * 2],
    write: usize,
    /// Input samples advanced per output sample.
    step: f64,
    phase: f64,
}

impl Resampler {
    pub fn new(from: f64, to: f64) -> Self {
        let step = from / to;
        let cutoff = (1.0 / step).min(1.0) * 0.95;
        let half = TAPS as f64 / 2.0;
        let mut table = vec![0f32; (PHASES + 1) * TAPS];
        for p in 0..=PHASES {
            let frac = p as f64 / PHASES as f64;
            let row = &mut table[p * TAPS..(p + 1) * TAPS];
            let mut sum = 0.0;
            for (t, slot) in row.iter_mut().enumerate() {
                let x = t as f64 - (half - 1.0) - frac;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { (PI * x * cutoff).sin() / (PI * x * cutoff) };
                let w = x / half;
                let window = if w.abs() >= 1.0 {
                    0.0
                } else {
                    0.42 + 0.5 * (PI * w).cos() + 0.08 * (2.0 * PI * w).cos()
                };
                *slot = (sinc * window) as f32;
                sum += sinc * window;
            }
            for slot in row.iter_mut() {
                *slot /= sum as f32;
            }
        }
        Self { table, history: [0.0; TAPS * 2], write: 0, step, phase: 0.0 }
    }

    /// How late the output is, in input samples.
    pub const fn delay() -> f64 {
        TAPS as f64 / 2.0
    }

    pub fn is_unity(&self) -> bool {
        self.step == 1.0
    }

    /// Feeds one input sample and calls `out` for each output sample it yields.
    #[inline]
    pub fn push(&mut self, x: f32, mut out: impl FnMut(f32)) {
        self.history[self.write] = x;
        self.history[self.write + TAPS] = x;
        self.write = (self.write + 1) % TAPS;
        while self.phase < 1.0 {
            let pos = self.phase * PHASES as f64;
            let p = pos as usize;
            let f = (pos - p as f64) as f32;
            let a = &self.table[p * TAPS..(p + 1) * TAPS];
            let b = &self.table[(p + 1) * TAPS..(p + 2).min(PHASES + 1) * TAPS];
            let h = &self.history[self.write..self.write + TAPS];
            let mut y = 0.0;
            for i in 0..TAPS {
                y += h[i] * (a[i] + (b[i] - a[i]) * f);
            }
            out(y);
            self.phase += self.step;
        }
        self.phase -= 1.0;
    }
}
