//! Renders a take to a WAV file at a chosen loudness.

use crate::dsp::limiter::{PeakLimiter, LOOKAHEAD};
use crate::dsp::{coeff, db_to_gain, SAMPLE_RATE};
use crate::render::{Program, Renderer};
use crate::wav::{Format, WavReader, WavWriter};
use ebur128::{EbuR128, Mode};
use std::path::Path;

/// Leaves room for the small overshoot that MP3 and AAC add.
const CEILING_DB: f32 = -1.0;
/// Never lift a nearly silent take, which would only raise its noise.
const MAX_BOOST_DB: f64 = 24.0;
const N: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Done {
    /// Loudness of the finished file, or `None` for silence.
    pub lufs: Option<f64>,
}

fn meter(channels: u32) -> Result<EbuR128, String> {
    let mut m = EbuR128::new(channels, SAMPLE_RATE, Mode::I).map_err(|e| e.to_string())?;
    if channels == 1 {
        // A mono voice is played by both speakers.
        m.set_channel(0, ebur128::Channel::DualMono).map_err(|e| e.to_string())?;
    }
    Ok(m)
}

fn loudness(m: &EbuR128) -> Option<f64> {
    m.loudness_global().ok().filter(|l| l.is_finite() && *l > -70.0)
}

/// `progress` gets 0 to 1 and returns false to cancel. `target` is in LUFS, or
/// `None` to keep the level as it is.
pub fn render_wav(
    program: Program, len: i64, stereo: bool, target: Option<f64>, scratch: &Path, out: &Path,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Done, String> {
    let io = |e: std::io::Error| format!("The export could not be written. {e}");
    if len <= 0 {
        return Err("There is nothing to export yet.".into());
    }
    let ch = if stereo { 2 } else { 1 };
    let mut check = |done: i64, part: f32| {
        let p = (part + done as f32 / len as f32) * 0.5;
        if progress(p.min(1.0)) { Ok(()) } else { Err("cancelled".to_string()) }
    };

    let mut r = Renderer::new(program, 0);
    let mut w = WavWriter::create(scratch, ch as u16, SAMPLE_RATE, Format::F32).map_err(io)?;
    let mut m = meter(ch as u32)?;
    let mut buf = vec![0f32; N * 2];
    let mut mono = Vec::with_capacity(N);
    let mut at = 0;
    while at < len {
        let n = (len - at).min(N as i64) as usize;
        r.render(&mut buf[..n * 2], None);
        let block = if stereo {
            &buf[..n * 2]
        } else {
            mono.clear();
            mono.extend(buf[..n * 2].iter().step_by(2));
            &mono[..]
        };
        m.add_frames_f32(block).map_err(|e| e.to_string())?;
        w.write(block).map_err(io)?;
        at += n as i64;
        check(at, 0.0)?;
    }
    w.finish().map_err(io)?;

    let gain = match (target, loudness(&m)) {
        (Some(t), Some(l)) => db_to_gain((t - l).min(MAX_BOOST_DB) as f32),
        _ => 1.0,
    };
    let mut src = WavReader::open(scratch).map_err(io)?;
    let mut w = WavWriter::create(out, ch as u16, SAMPLE_RATE, Format::I24).map_err(io)?;
    let mut m = meter(ch as u32)?;
    let mut limiter = StereoLimiter::default();
    let mut buf = vec![0f32; N * ch];
    let mut skip = LOOKAHEAD * ch;
    let (mut at, mut written) = (0i64, 0i64);
    while written < len {
        src.read(at, &mut buf).map_err(io)?;
        at += N as i64;
        for f in buf.chunks_exact_mut(ch) {
            limiter.run(f, gain);
        }
        let block = &buf[skip..];
        skip = 0;
        let n = ((len - written) as usize).min(block.len() / ch);
        m.add_frames_f32(&block[..n * ch]).map_err(|e| e.to_string())?;
        w.write(&block[..n * ch]).map_err(io)?;
        written += n as i64;
        check(written, 1.0)?;
    }
    w.finish().map_err(io)?;
    Ok(Done { lufs: loudness(&m) })
}

/// Turns both channels down together, so the stereo image does not move.
struct StereoLimiter {
    level: PeakLimiter,
    delay: [[f32; 2]; LOOKAHEAD],
    at: usize,
    ceiling: f32,
    release: f32,
}

impl Default for StereoLimiter {
    fn default() -> Self {
        Self {
            level: PeakLimiter::default(),
            delay: [[0.0; 2]; LOOKAHEAD],
            at: 0,
            ceiling: db_to_gain(CEILING_DB),
            release: coeff(100.0),
        }
    }
}

impl StereoLimiter {
    fn run(&mut self, frame: &mut [f32], gain: f32) {
        let mut x = [0f32; 2];
        for (a, b) in x.iter_mut().zip(frame.iter()) {
            *a = b * gain;
        }
        let peak = x[0].abs().max(x[1].abs());
        // The limiter returns the delayed peak after reduction. Compared with
        // the delayed peak before it, that gives the gain for both channels.
        let limited = self.level.run(peak, self.ceiling, self.release);
        let old = std::mem::replace(&mut self.delay[self.at], x);
        self.at = (self.at + 1) % LOOKAHEAD;
        let before = old[0].abs().max(old[1].abs());
        let g = if before > 1e-9 { limited / before } else { 1.0 };
        for (out, v) in frame.iter_mut().zip(old) {
            *out = (v * g).clamp(-self.ceiling, self.ceiling);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Clip;

    fn voice(dir: &Path, amp: f32) -> Program {
        let path = dir.join("a.wav");
        let _ = std::fs::remove_file(&path);
        let mut w = WavWriter::create(&path, 1, SAMPLE_RATE, Format::I24).unwrap();
        let x: Vec<f32> = (0..SAMPLE_RATE * 6)
            .map(|i| (i as f32 * 0.06).sin() * amp * if i / 9_000 % 3 == 0 { 0.1 } else { 1.0 })
            .collect();
        w.write(&x).unwrap();
        w.finish().unwrap();
        Program {
            audio_dir: dir.into(),
            clips: vec![Clip {
                file: "a.wav".into(), offset: 0, start: 0, len: x.len() as i64, fade_in: 0, fade_out: 0, gain: 0.0,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn reaches_the_loudness_target() {
        let dir = tempfile::tempdir().unwrap();
        for (k, (target, stereo, amp)) in
            [(-16.0, false, 0.02), (-14.0, true, 0.3), (-20.0, false, 0.9)].into_iter().enumerate()
        {
            let p = voice(dir.path(), amp);
            let out = dir.path().join(format!("{k}.wav"));
            let tmp = dir.path().join(format!("{k}.tmp"));
            let len = SAMPLE_RATE as i64 * 6;
            let d = render_wav(p, len, stereo, Some(target), &tmp, &out, |_| true).unwrap();
            assert!((d.lufs.unwrap() - target).abs() < 0.3, "{d:?} for {target}");
            let mut r = WavReader::open(&out).unwrap();
            assert_eq!((r.frames, r.channels), (len, if stereo { 2 } else { 1 }));
            let mut x = vec![0.0; len as usize * r.channels];
            r.read(0, &mut x).unwrap();
            let top = x.iter().fold(0f32, |m, v| m.max(v.abs()));
            assert!(top <= db_to_gain(-1.0) + 1e-4, "{top}");
        }
    }

    #[test]
    fn limiter_keeps_timing() {
        let mut l = StereoLimiter::default();
        let mut hit = None;
        for i in 0..2_000 {
            let mut f = if i == 500 { [0.2, 2.0] } else { [0.0, 0.0] };
            l.run(&mut f, 1.0);
            if f[1].abs() > 0.1 {
                hit = Some((i, f));
            }
        }
        let (i, f) = hit.unwrap();
        assert_eq!(i, 500 + LOOKAHEAD);
        assert!((f[1] - 0.891).abs() < 0.01 && (f[0] - 0.0891).abs() < 0.001, "{f:?}");
    }

    #[test]
    fn can_be_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let p = voice(dir.path(), 0.3);
        let r = render_wav(
            p, 288_000, false, None, &dir.path().join("t"), &dir.path().join("o"), |x| x < 0.3,
        );
        assert_eq!(r, Err("cancelled".into()));
    }
}
