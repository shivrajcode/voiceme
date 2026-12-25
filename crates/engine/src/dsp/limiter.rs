/// Look-ahead peak limiter. Always delays by `LOOKAHEAD`, even when bypassed,
/// so switching it on or off never shifts the voice in time.
pub const LOOKAHEAD: usize = 240; // 5 ms

const N: usize = LOOKAHEAD + 1;

pub struct PeakLimiter {
    delay: Vec<f32>,
    /// Monotonic queue of (sample index, needed gain) for the sliding minimum.
    queue: Vec<(u64, f32)>,
    head: usize,
    len: usize,
    average: Vec<f32>,
    sum: f64,
    at: usize,
    index: u64,
    env: f32,
}

impl Default for PeakLimiter {
    fn default() -> Self {
        Self {
            delay: vec![0.0; N],
            queue: vec![(0, 1.0); N + 1],
            head: 0,
            len: 0,
            average: vec![1.0; N],
            sum: N as f64,
            at: 0,
            index: 0,
            env: 1.0,
        }
    }
}

impl PeakLimiter {
    pub fn reset(&mut self) {
        self.delay.fill(0.0);
        self.average.fill(1.0);
        self.sum = N as f64;
        self.len = 0;
        self.head = 0;
        self.at = 0;
        self.index = 0;
        self.env = 1.0;
    }

    /// `ceiling` is linear, `release` is a one-pole coefficient per sample.
    #[inline]
    pub fn run(&mut self, x: f32, ceiling: f32, release: f32) -> f32 {
        let level = x.abs();
        let need = if level > ceiling { ceiling / level } else { 1.0 };

        let cap = self.queue.len();
        while self.len > 0 && self.queue[(self.head + self.len - 1) % cap].1 >= need {
            self.len -= 1;
        }
        self.queue[(self.head + self.len) % cap] = (self.index, need);
        self.len += 1;
        if self.queue[self.head].0 + N as u64 <= self.index {
            self.head = (self.head + 1) % cap;
            self.len -= 1;
        }
        let min = self.queue[self.head].1;
        self.index += 1;

        // Fall at once, recover slowly. The moving average below turns the
        // sudden fall into a smooth ramp that completes just before the peak.
        self.env = min.min(self.env + (1.0 - self.env) * release);

        self.sum += self.env as f64 - self.average[self.at] as f64;
        self.average[self.at] = self.env;
        self.delay[self.at] = x;
        self.at = (self.at + 1) % N;
        let out = self.delay[self.at] * (self.sum / N as f64) as f32;
        out.clamp(-ceiling.max(1.0), ceiling.max(1.0))
    }
}
