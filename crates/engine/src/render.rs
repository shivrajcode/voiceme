//! Turns a take, the video's own sound and the voice chain into finished
//! audio. Playback and export both use this, so they sound the same.

use crate::dsp::biquad::Biquad;
use crate::dsp::chain::Chain;
use crate::dsp::params::ChainSettings;
use crate::dsp::noise::{speaker_level, HOP};
use crate::dsp::{coeff, db_to_gain, SR};
use crate::edit::{Clip, Part};
use crate::wav::WavReader;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoAudio {
    /// Lower the video while the narrator speaks.
    #[default]
    Duck,
    Keep,
    Mute,
}

/// Everything needed to render, detached from the project so it can move to
/// another thread.
#[derive(Clone, Default)]
pub struct Program {
    pub audio_dir: PathBuf,
    pub clips: Vec<Clip>,
    pub video_audio: Option<PathBuf>,
    /// Pieces of the video that are kept. Empty means all of it.
    pub video_parts: Vec<Part>,
    pub video_mode: VideoAudio,
    pub chain: ChainSettings,
    /// False plays the untouched recording.
    pub processed: bool,
    /// dB
    pub voice_gain: f32,
    /// dB
    pub video_gain: f32,
    /// The part of the take that is being recorded over, which must stay silent.
    pub hide: Option<(i64, i64)>,
}

const DUCK_DB: f32 = -14.0;
/// The ducker hears the voice this early, so it is down before the first word.
const DUCK_AHEAD: usize = 4_800;
/// Audio run through the chain before the start position, so the gate,
/// compressor and noise estimate have settled when playback begins.
const WARM_UP: i64 = 36_000;
const EDGE: i64 = 144; // 3 ms, hides clicks at cuts

/// Follows speech and lowers the video under it.
pub struct Ducker {
    env: f32,
    hold: u32,
    gain: f32,
}

impl Default for Ducker {
    fn default() -> Self {
        Self { env: 0.0, hold: 0, gain: 1.0 }
    }
}

impl Ducker {
    #[inline]
    pub fn run(&mut self, voice: f32, down: f32, up: f32) -> f32 {
        let a = voice.abs();
        self.env = if a > self.env { a } else { self.env * 0.9995 };
        if self.env > 0.012 {
            self.hold = 19_200; // 0.4 s, so it does not pump between words
        } else {
            self.hold = self.hold.saturating_sub(1);
        }
        let (target, k) = if self.hold > 0 { (0.2, down) } else { (1.0, up) };
        self.gain += (target - self.gain) * k;
        self.gain
    }

    pub fn speeds() -> (f32, f32) {
        debug_assert!((db_to_gain(DUCK_DB) - 0.2).abs() < 0.01);
        (coeff(35.0), coeff(350.0))
    }
}

pub struct Renderer {
    p: Program,
    pos: i64,
    voice_pos: i64,
    chain: Chain,
    files: HashMap<String, Option<WavReader>>,
    /// The clip whose speaker level the chain knows.
    speaking: Option<usize>,
    video: Option<WavReader>,
    ahead: VecDeque<f32>,
    ducker: Ducker,
    duck_gain: VecDeque<f32>,
    scratch: Vec<f32>,
    voice: Vec<f32>,
    pub reduction: f32,
}

impl Renderer {
    pub fn new(program: Program, pos: i64) -> Self {
        let video = program.video_audio.as_ref().and_then(|p| WavReader::open(p).ok());
        let mut r = Self {
            chain: Chain::new(effective(&program)),
            p: program,
            pos: 0,
            voice_pos: 0,
            files: HashMap::new(),
            speaking: None,
            video,
            ahead: VecDeque::new(),
            ducker: Ducker::default(),
            duck_gain: VecDeque::new(),
            scratch: Vec::new(),
            voice: Vec::new(),
            reduction: 0.0,
        };
        r.seek(pos);
        r
    }

    pub fn pos(&self) -> i64 {
        self.pos
    }

    pub fn set_chain(&mut self, chain: ChainSettings, processed: bool) {
        self.p.chain = chain;
        self.p.processed = processed;
        self.chain.set(effective(&self.p));
    }

    pub fn set_video_mode(&mut self, mode: VideoAudio) {
        self.p.video_mode = mode;
    }

    pub fn seek(&mut self, pos: i64) {
        self.pos = pos;
        self.chain.reset();
        self.ducker = Ducker::default();
        self.ahead.clear();
        self.duck_gain.clear();
        self.voice_pos = pos - WARM_UP;
        let mut left = WARM_UP as usize + Chain::LATENCY;
        while left > 0 {
            let n = left.min(4096);
            self.pull_voice(n);
            left -= n;
        }
        // Only the ducker's look-ahead stays queued.
        self.ahead.clear();
        self.duck_gain.clear();
        self.pull_voice(DUCK_AHEAD);
        self.duck_gain.drain(..DUCK_AHEAD);
    }

    /// Renders the next `n` voice samples into the look-ahead queues.
    fn pull_voice(&mut self, n: usize) {
        self.voice.resize(n, 0.0);
        let mut buf = std::mem::take(&mut self.voice);
        self.read_clips(self.voice_pos, &mut buf);
        self.find_speaker(self.voice_pos - Chain::LATENCY as i64);
        self.voice_pos += n as i64;
        self.chain.process(&mut buf);
        self.reduction = self.chain.reduction_db();
        let (down, up) = Ducker::speeds();
        for &v in &buf {
            self.ahead.push_back(v);
            self.duck_gain.push_back(self.ducker.run(v, down, up));
        }
        self.voice = buf;
    }

    /// Tells the chain how loud the speaker is in the clip at `pos`, so voices
    /// in the background are lowered the same wherever playback starts.
    fn find_speaker(&mut self, pos: i64) {
        let i = self.p.clips.partition_point(|c| c.end() <= pos);
        let Some(c) = self.p.clips.get(i) else { return };
        if self.speaking != Some(i) {
            self.speaking = Some(i);
            let level = level_of(&self.p.audio_dir.join(&c.file));
            self.chain.set_speaker(level.map(|l| l + c.gain));
        }
    }

    fn read_clips(&mut self, pos: i64, out: &mut [f32]) {
        out.fill(0.0);
        let end = pos + out.len() as i64;
        let first = self.p.clips.partition_point(|c| c.end() <= pos);
        for i in first..self.p.clips.len() {
            let c = &self.p.clips[i];
            if c.start >= end {
                break;
            }
            let from = c.start.max(pos);
            let to = c.end().min(end);
            let dir = &self.p.audio_dir;
            let reader = self
                .files
                .entry(c.file.clone())
                .or_insert_with(|| WavReader::open(&dir.join(&c.file)).ok().filter(|r| r.channels == 1));
            let Some(reader) = reader else { continue };
            let n = (to - from) as usize;
            self.scratch.resize(n, 0.0);
            if reader.read(c.offset + from - c.start, &mut self.scratch).is_err() {
                continue;
            }
            let joined = |a: Option<&Clip>, b: Option<&Clip>| {
                matches!((a, b), (Some(a), Some(b)) if a.continues_into(b))
            };
            let before = i.checked_sub(1).map(|j| &self.p.clips[j]);
            let fade_in = if joined(before, Some(c)) { 0 } else { c.fade_in.max(EDGE.min(c.len / 2)) };
            let fade_out = if joined(Some(c), self.p.clips.get(i + 1)) {
                0
            } else {
                c.fade_out.max(EDGE.min(c.len / 2))
            };
            let volume = db_to_gain(c.gain);
            for (k, s) in self.scratch.iter().enumerate() {
                let t = from + k as i64;
                if matches!(self.p.hide, Some((a, b)) if t >= a && t < b) {
                    continue;
                }
                let mut g = volume;
                let since = t - c.start;
                let until = c.end() - 1 - t;
                if since < fade_in {
                    g *= since as f32 / fade_in as f32;
                }
                if until < fade_out {
                    g *= until as f32 / fade_out as f32;
                }
                out[(t - pos) as usize] += s * g;
            }
        }
    }

    /// Fills `out` with interleaved stereo and moves on. The voice alone is
    /// also written to `voice_out` when given.
    pub fn render(&mut self, out: &mut [f32], mut voice_out: Option<&mut Vec<f32>>) {
        let n = out.len() / 2;
        self.pull_voice(n);
        out.fill(0.0);
        if self.p.video_mode != VideoAudio::Mute {
            if let Some(v) = &mut self.video {
                let gain = db_to_gain(self.p.video_gain);
                if v.channels == 2 && read_parts(v, &self.p.video_parts, self.pos, out).is_ok() {
                    out.iter_mut().for_each(|s| *s *= gain);
                } else {
                    out.fill(0.0);
                }
            }
        }
        let gain = db_to_gain(self.p.voice_gain);
        let duck = self.p.video_mode == VideoAudio::Duck;
        for frame in out.chunks_exact_mut(2) {
            let v = self.ahead.pop_front().unwrap_or(0.0) * gain;
            let d = self.duck_gain.pop_front().unwrap_or(1.0);
            for s in frame {
                *s = *s * if duck { d } else { 1.0 } + v;
            }
            if let Some(o) = voice_out.as_deref_mut() {
                o.push(v);
            }
        }
        self.pos += n as i64;
    }
}

/// Reads the video's sound through its cuts, with a 3 ms fade at each one.
fn read_parts(v: &mut WavReader, parts: &[Part], pos: i64, out: &mut [f32]) -> std::io::Result<()> {
    if parts.is_empty() {
        return v.read(pos, out);
    }
    out.fill(0.0);
    let end = pos + out.len() as i64 / 2;
    let mut start = 0;
    for (i, p) in parts.iter().enumerate() {
        let stop = start + p.len;
        let (a, b) = (start.max(pos), stop.min(end));
        if a < b {
            let block = &mut out[(a - pos) as usize * 2..(b - pos) as usize * 2];
            v.read(p.src + a - start, block)?;
            let cut_before = i > 0 && parts[i - 1].src + parts[i - 1].len != p.src;
            let cut_after = parts.get(i + 1).is_some_and(|n| p.src + p.len != n.src);
            for (k, f) in block.chunks_exact_mut(2).enumerate() {
                let t = a + k as i64;
                let mut g = 1.0;
                if cut_before && t - start < EDGE {
                    g *= (t - start) as f32 / EDGE as f32;
                }
                if cut_after && stop - 1 - t < EDGE {
                    g *= (stop - 1 - t) as f32 / EDGE as f32;
                }
                f[0] *= g;
                f[1] *= g;
            }
        }
        start = stop;
        if start >= end {
            break;
        }
    }
    Ok(())
}

/// The speaker's level in a recording. Long ones are measured in up to 120
/// places of one second. Remembered, because recordings never change.
fn level_of(path: &Path) -> Option<f32> {
    static KNOWN: LazyLock<Mutex<HashMap<(PathBuf, i64), Option<f32>>>> = LazyLock::new(Default::default);
    let mut r = WavReader::open(path).ok().filter(|r| r.channels == 1 && r.frames > 0)?;
    let key = (path.to_path_buf(), r.frames);
    if let Some(l) = KNOWN.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return *l;
    }
    const PART: i64 = 48_000;
    let parts = (r.frames as u64).div_ceil(PART as u64).min(120) as i64;
    let mut buf = vec![0f32; PART as usize];
    let mut steps = Vec::with_capacity(parts as usize * 100);
    // Rumble below the voice does not count.
    let mut hp = Biquad::default();
    hp.highpass(SR, 100.0, std::f32::consts::FRAC_1_SQRT_2);
    for i in 0..parts {
        r.read((r.frames - PART).max(0) * i / (parts - 1).max(1), &mut buf).ok()?;
        for b in buf.chunks(HOP) {
            steps.push(b.iter().map(|v| hp.run(*v).powi(2)).sum::<f32>() / HOP as f32);
        }
    }
    let level = speaker_level(&steps);
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).insert(key, level);
    level
}

fn effective(p: &Program) -> ChainSettings {
    let mut s = p.chain;
    s.enabled &= p.processed;
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::{Format, WavWriter};

    fn tone(i: usize) -> f32 {
        (i as f32 * 0.05).sin() * 0.3
    }

    fn setup(dir: &std::path::Path) -> Program {
        let mut w = WavWriter::create(&dir.join("a.wav"), 1, 48_000, Format::I24).unwrap();
        w.write(&(0..96_000).map(tone).collect::<Vec<_>>()).unwrap();
        w.finish().unwrap();
        Program {
            audio_dir: dir.into(),
            clips: vec![Clip {
                file: "a.wav".into(), offset: 0, start: 10_000, len: 96_000, fade_in: 0, fade_out: 0, gain: 0.0,
            }],
            ..Default::default()
        }
    }

    fn all(p: Program, from: i64, n: usize) -> Vec<f32> {
        let mut r = Renderer::new(p, from);
        let mut out = vec![0.0; n * 2];
        out.chunks_mut(2 * 700).for_each(|b| r.render(b, None));
        out.chunks(2).map(|f| f[0]).collect()
    }

    #[test]
    fn voice_lands_on_the_exact_sample() {
        let dir = tempfile::tempdir().unwrap();
        let p = setup(dir.path());
        let y = all(p.clone(), 0, 60_000);
        assert!(y[..10_000].iter().all(|v| *v == 0.0));
        for i in 11_000..60_000 {
            assert!((y[i] - tone(i - 10_000)).abs() < 1e-3, "sample {i}");
        }
        // Starting in the middle gives the same audio at the same place.
        let z = all(p, 30_000, 20_000);
        for i in 0..20_000 {
            assert!((z[i] - y[30_000 + i]).abs() < 1e-3);
        }
    }

    #[test]
    fn a_split_is_inaudible() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = setup(dir.path());
        let whole = all(p.clone(), 0, 60_000);
        crate::edit::split(&mut p.clips, 33_333);
        assert_eq!(p.clips.len(), 2);
        assert_eq!(whole, all(p, 0, 60_000));
    }

    #[test]
    fn processed_voice_stays_in_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = setup(dir.path());
        p.processed = true;
        p.chain.noise.on = false;
        p.chain.eq.on = false;
        p.chain.highpass.on = false;
        let y = all(p, 0, 20_000);
        assert!(y[..10_000].iter().all(|v| v.abs() < 1e-4));
        assert!(y[10_050..10_200].iter().any(|v| v.abs() > 0.05));
    }

    #[test]
    fn video_ducks_before_the_voice() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = setup(dir.path());
        let v = dir.path().join("video.wav");
        let mut w = WavWriter::create(&v, 2, 48_000, Format::I16).unwrap();
        w.write(&vec![0.1; 400_000]).unwrap();
        w.finish().unwrap();
        p.video_audio = Some(v);
        p.voice_gain = -200.0; // listen to the video alone
        let y = all(p.clone(), 0, 190_000);
        assert!((y[1_000] - 0.1).abs() < 0.001);
        assert!(y[10_000] < 0.05, "already down at the first word: {}", y[10_000]);
        assert!((y[60_000] - 0.02).abs() < 0.002);
        assert!(y[189_000] > 0.09, "back up afterwards");
        p.video_mode = VideoAudio::Keep;
        assert!((all(p.clone(), 0, 60_000)[50_000] - 0.1).abs() < 0.001);
        p.video_mode = VideoAudio::Mute;
        assert!(all(p, 0, 60_000)[50_000].abs() < 1e-6);
    }

    #[test]
    fn hidden_range_is_silent() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = setup(dir.path());
        p.hide = Some((20_000, 30_000));
        let y = all(p, 0, 40_000);
        assert!(y[20_000..30_000].iter().all(|v| *v == 0.0));
        assert!(y[30_000..].iter().any(|v| v.abs() > 0.1));
    }

    #[test]
    fn video_sound_follows_the_cuts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.wav");
        let mut w = WavWriter::create(&path, 2, 48_000, Format::F32).unwrap();
        w.write(&(0..96_000).flat_map(|i| [i as f32 / 96_000.0; 2]).collect::<Vec<_>>()).unwrap();
        w.finish().unwrap();
        let p = Program {
            audio_dir: dir.path().into(),
            video_audio: Some(path),
            video_mode: VideoAudio::Keep,
            video_parts: vec![Part { src: 1_000, len: 5_000 }, Part { src: 50_000, len: 9_000 }],
            ..Default::default()
        };
        let y = all(p, 0, 15_000);
        let is = |t: usize, src: f32| assert!((y[t] - src / 96_000.0).abs() < 1e-4, "{t}: {}", y[t] * 96_000.0);
        is(0, 1_000.0);
        is(4_000, 5_000.0);
        is(5_000 + 200, 50_200.0);
        is(13_900, 58_900.0);
        assert_eq!(y[14_500], 0.0);
        assert!(y[5_000].abs() < 1e-6);
    }

    #[test]
    fn sounds_the_same_from_any_start() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = setup(dir.path());
        p.processed = true;
        p.chain = ChainSettings::default();
        let whole = all(p.clone(), 0, 100_000);
        let part = all(p, 60_000, 40_000);
        let power = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>();
        let off: f32 = whole[60_000..].iter().zip(&part).map(|(a, b)| (a - b).powi(2)).sum();
        assert!(off < power(&whole[60_000..]) * 0.02 + 1e-3, "{off} of {}", power(&whole[60_000..]));
    }
}
