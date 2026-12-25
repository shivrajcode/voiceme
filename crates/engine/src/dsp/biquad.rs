use std::f32::consts::PI;

/// Second-order filter (RBJ cookbook), transposed direct form II.
#[derive(Clone, Copy, Default)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    fn set(&mut self, b: [f32; 3], a: [f32; 3]) {
        self.b0 = b[0] / a[0];
        self.b1 = b[1] / a[0];
        self.b2 = b[2] / a[0];
        self.a1 = a[1] / a[0];
        self.a2 = a[2] / a[0];
    }

    pub fn highpass(&mut self, sr: f32, freq: f32, q: f32) {
        let w = 2.0 * PI * freq / sr;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * q);
        self.set(
            [(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0],
            [1.0 + alpha, -2.0 * c, 1.0 - alpha],
        );
    }

    /// First-order high-pass, for 6 and 18 dB/octave slopes.
    pub fn highpass1(&mut self, sr: f32, freq: f32) {
        let k = (PI * freq / sr).tan();
        self.set([1.0, -1.0, 0.0], [1.0 + k, k - 1.0, 0.0]);
    }

    pub fn peak(&mut self, sr: f32, freq: f32, gain_db: f32, q: f32) {
        let a = 10f32.powf(gain_db / 40.0);
        let w = 2.0 * PI * freq.min(sr * 0.49) / sr;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * q);
        self.set(
            [1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a],
        );
    }

    /// High shelf with a slope of 1, used as the de-esser's moving filter.
    pub fn highshelf(&mut self, sr: f32, freq: f32, gain_db: f32) {
        let a = 10f32.powf(gain_db / 40.0);
        let w = 2.0 * PI * freq / sr;
        let (s, c) = w.sin_cos();
        let k = 2.0 * a.sqrt() * s * std::f32::consts::FRAC_1_SQRT_2;
        self.set(
            [
                a * ((a + 1.0) + (a - 1.0) * c + k),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
                a * ((a + 1.0) + (a - 1.0) * c - k),
            ],
            [
                (a + 1.0) - (a - 1.0) * c + k,
                2.0 * ((a - 1.0) - (a + 1.0) * c),
                (a + 1.0) - (a - 1.0) * c - k,
            ],
        );
    }

    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}
