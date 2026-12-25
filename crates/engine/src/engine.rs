//! Real-time recording, monitoring and playback.
//!
//! The audio device is the master clock. Each output callback notes which
//! timeline position will be heard at which moment. Each input callback knows
//! when its samples were captured. Together they place every recorded word at
//! the exact video position the narrator heard while speaking, whatever the
//! delay of the devices.
//!
//! Rules for the two callbacks: no locks, no allocation, no file access.

use crate::dsp::chain::Chain;
use crate::dsp::params::ChainSettings;
use crate::dsp::resample::Resampler;
use crate::dsp::{gain_to_db, SAMPLE_RATE};
use crate::render::{Ducker, Program, Renderer, VideoAudio};
use crate::wav::{Format, WavReader, WavWriter, PEAK_BLOCK};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, StreamConfig};
use rtrb::{Consumer, Producer, RingBuffer};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicU8, Ordering::*};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const SR: f64 = SAMPLE_RATE as f64;
const BLOCK: usize = 1024;

type Result<T> = std::result::Result<T, String>;

fn latency_ns(uid: &str, input: bool, rate: u32) -> i64 {
    crate::coreaudio::latency(uid, input) as i64 * 1_000_000_000 / rate as i64
}

/// Nanoseconds on the clock that the audio timestamps use.
fn now_ns() -> i64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `t` is valid for the write. CLOCK_UPTIME_RAW is mach_absolute_time.
    unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut t) };
    t.tv_sec * 1_000_000_000 + t.tv_nsec
}

fn nanos(t: cpal::StreamInstant) -> i64 {
    t.as_nanos() as i64
}

// ---------------------------------------------------------------- devices

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputDevice {
    /// Device UID and channel. Stays the same after a restart.
    pub id: String,
    pub name: String,
    /// "builtin", "external" or "interface", for the icon.
    pub kind: String,
    pub is_default: bool,
}

fn split_id(id: &str) -> (&str, usize) {
    match id.rsplit_once('#') {
        Some((uid, ch)) => (uid, ch.parse().unwrap_or(0)),
        None => (id, 0),
    }
}

fn uid(d: &cpal::Device) -> Option<String> {
    Some(d.id().ok()?.id().to_string())
}

fn device_name(d: &cpal::Device) -> String {
    d.description().map_or_else(|_| d.to_string(), |x| x.name().to_string())
}

/// Virtual devices such as BlackHole are not microphones or speakers, so the
/// app never lists or opens them. Only automated checks may use one, because
/// they must not play into the room or record it.
fn usable(uid: &str) -> bool {
    let checks = cfg!(debug_assertions) && std::env::var_os("VOICEME_VIRTUAL").is_some();
    checks || !crate::coreaudio::is_virtual(uid)
}

fn inputs(host: &cpal::Host) -> Vec<(String, cpal::Device)> {
    let list = host.input_devices().into_iter().flatten();
    list.filter_map(|d| Some((uid(&d)?, d))).filter(|(id, _)| usable(id)).collect()
}

fn outputs(host: &cpal::Host) -> Vec<(String, cpal::Device)> {
    let list = host.output_devices().into_iter().flatten();
    list.filter_map(|d| Some((uid(&d)?, d))).filter(|(id, _)| usable(id)).collect()
}

/// The headphone jack is also "built in", but what is plugged in is not.
fn built_in_mic(uid: &str) -> bool {
    uid.starts_with("BuiltInMicrophone")
}

fn output_kind(uid: &str, name: &str) -> &'static str {
    let lower = format!("{name} {uid}").to_lowercase();
    let personal = ["headphone", "headset", "airpods", "earphone", "earpods", "buds", "beats"];
    if personal.iter().any(|w| lower.contains(w)) {
        "headphones"
    } else if uid.starts_with("BuiltInSpeaker") {
        "builtin"
    } else {
        "speaker"
    }
}

/// The microphone used until another one is chosen: the Mac's own. Macs
/// without one use what System Settings says.
fn default_input(host: &cpal::Host, list: &[(String, cpal::Device)]) -> Option<usize> {
    let system = host.default_input_device().and_then(|d| uid(&d));
    list.iter()
        .position(|(id, _)| built_in_mic(id))
        .or_else(|| list.iter().position(|(id, _)| Some(id) == system.as_ref()))
        .or(if list.is_empty() { None } else { Some(0) })
}

/// The output used until another one is chosen: headphones when there are any,
/// so the microphone does not hear the playback. Otherwise the Mac's output.
fn default_output(host: &cpal::Host, list: &[(String, cpal::Device)]) -> Option<usize> {
    let system = host.default_output_device().and_then(|d| uid(&d));
    let score = |(id, d): &(String, cpal::Device)| {
        let kind = output_kind(id, &device_name(d));
        let current = Some(id) == system.as_ref();
        (kind == "headphones", current, kind == "builtin")
    };
    (0..list.len()).max_by_key(|&i| (score(&list[i]), std::cmp::Reverse(i)))
}

/// Lists microphones. An interface with several inputs is listed once per input.
pub fn input_devices() -> Vec<InputDevice> {
    let host = cpal::default_host();
    let list = inputs(&host);
    let default = default_input(&host, &list);
    let mut out = Vec::new();
    for (i, (id, d)) in list.iter().enumerate() {
        let Ok(config) = d.default_input_config() else { continue };
        let name = device_name(d);
        let channels = (config.channels() as usize).clamp(1, 16);
        let kind = if channels > 1 { "interface" } else if built_in_mic(id) { "builtin" } else { "external" };
        for ch in 0..channels {
            out.push(InputDevice {
                id: format!("{id}#{ch}"),
                name: if channels > 1 { format!("{name} · Input {}", ch + 1) } else { name.clone() },
                kind: kind.into(),
                is_default: ch == 0 && Some(i) == default,
            });
        }
    }
    out.sort_by_key(|d| !d.is_default);
    out
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputDevice {
    pub id: String,
    pub name: String,
    /// "headphones", "builtin" for the Mac's own speakers, or "speaker".
    pub kind: String,
    /// Used when nothing else was chosen.
    pub is_default: bool,
}

/// Lists headphones and speakers.
pub fn output_devices() -> Vec<OutputDevice> {
    let host = cpal::default_host();
    let list = outputs(&host);
    let default = default_output(&host, &list);
    let mut out: Vec<_> = list
        .iter()
        .enumerate()
        .map(|(i, (id, d))| {
            let name = device_name(d);
            let kind = output_kind(id, &name).into();
            OutputDevice { id: id.clone(), name, kind, is_default: Some(i) == default }
        })
        .collect();
    out.sort_by_key(|d| !d.is_default);
    out
}

/// The Mac input volume of a device from [`input_devices`], 0 to 1.
pub fn input_volume(id: &str) -> Option<f32> {
    crate::coreaudio::get(split_id(id).0)
}

pub fn set_input_volume(id: &str, volume: f32) -> bool {
    crate::coreaudio::set(split_id(id).0, volume)
}

// ----------------------------------------------------------- shared state

/// Which timeline position is heard at which moment. Written by the output
/// callback only, read from anywhere without locks.
#[derive(Default)]
struct Clock {
    seq: AtomicU32,
    pos: AtomicI64,
    at: AtomicI64,
}

impl Clock {
    fn publish(&self, pos: i64, at: i64) {
        let s = self.seq.load(Relaxed);
        self.seq.store(s.wrapping_add(1), Relaxed);
        std::sync::atomic::fence(Release);
        self.pos.store(pos, Relaxed);
        self.at.store(at, Relaxed);
        self.seq.store(s.wrapping_add(2), Release);
    }

    /// `None` while playback has not started.
    fn read(&self) -> Option<(i64, i64)> {
        loop {
            let a = self.seq.load(Acquire);
            let v = (self.pos.load(Relaxed), self.at.load(Relaxed));
            std::sync::atomic::fence(Acquire);
            if a % 2 == 0 && a == self.seq.load(Relaxed) {
                return (v.1 != 0).then_some(v);
            }
        }
    }

    /// Timeline position heard at `ns`.
    fn at(&self, ns: i64) -> Option<f64> {
        let (pos, at) = self.read()?;
        Some(pos as f64 + (ns - at) as f64 * SR / 1e9)
    }
}

const OUT_IDLE: u8 = 0; // discards leftovers in the ring
const OUT_FILL: u8 = 1; // waits for the renderer
const OUT_PLAY: u8 = 2;

const REC_IDLE: u8 = 0;
const REC_ARMED: u8 = 1;
const REC_RUN: u8 = 2;
const REC_DONE: u8 = 3;

#[derive(Default)]
struct Shared {
    clock: Clock,
    out_state: AtomicU8,
    out_start: AtomicI64,

    rec_state: AtomicU8,
    rec_first: AtomicI64,
    rec_count: AtomicI64,
    rec_lost: AtomicI64,
    /// Where the clock says the last block began, to measure drift between
    /// the microphone's clock and the output's.
    rec_last_pos: AtomicU64,
    rec_last_count: AtomicI64,

    monitor: AtomicBool,
    /// Monitor with the short delay instead of the best noise suppression.
    monitor_fast: AtomicBool,
    /// A take is played back and nothing is recorded.
    playback: AtomicBool,
    live_duck: AtomicBool,
    speaking: AtomicBool,

    mic_peak: AtomicU32,
    voice_peak: AtomicU32,
    out_peak: AtomicU32,
    live_reduction: AtomicU32,
    play_reduction: AtomicU32,
    underruns: AtomicU32,

    /// Delay between the output's timestamps and what is heard, in ns.
    out_latency: AtomicI64,

    input_error: AtomicBool,
    output_error: AtomicBool,
}

/// Keeps the loudest value until it is read. Peaks are not negative, so their
/// bit patterns sort like the numbers.
fn raise(a: &AtomicU32, v: f32) {
    a.fetch_max(v.max(0.0).to_bits(), Relaxed);
}

fn take(a: &AtomicU32) -> f32 {
    f32::from_bits(a.swap(0, Relaxed))
}

#[derive(Clone, Copy)]
enum InputMsg {
    /// Record from the next sample on and call it timeline position `pos`.
    Now { pos: i64 },
    /// Record what is said while timeline `from..to` is heard.
    Synced { from: i64, to: i64 },
    Stop,
}

// --------------------------------------------------------- input callback

struct Input {
    shared: Arc<Shared>,
    msgs: Consumer<InputMsg>,
    rec: Producer<f32>,
    raw_tap: Producer<f32>,
    /// To the voice thread, which runs the effects.
    voice: Producer<f32>,
    voice_thread: std::thread::Thread,
    resampler: Resampler,
    channels: usize,
    channel: usize,
    rate: f64,
    block: Vec<f32>,
    from: Option<i64>,
    pos: i64,
    to: i64,
}

impl Input {
    fn run(&mut self, data: &[f32], captured: i64) {
        while let Ok(m) = self.msgs.pop() {
            match m {
                InputMsg::Now { pos } => {
                    (self.from, self.pos, self.to) = (None, pos, i64::MAX);
                    self.shared.rec_state.store(REC_ARMED, Release);
                }
                InputMsg::Synced { from, to } => {
                    (self.from, self.to) = (Some(from), to);
                    self.shared.rec_state.store(REC_ARMED, Release);
                }
                InputMsg::Stop => {
                    if matches!(self.shared.rec_state.load(Relaxed), REC_ARMED | REC_RUN) {
                        self.shared.rec_state.store(REC_DONE, Release);
                    }
                }
            }
        }
        let late = if self.resampler.is_unity() { 0.0 } else { Resampler::delay() };
        for (i, part) in data.chunks(BLOCK * self.channels).enumerate() {
            let mut block = std::mem::take(&mut self.block);
            block.clear();
            for frame in part.chunks_exact(self.channels) {
                let x = frame[self.channel];
                if self.resampler.is_unity() {
                    block.push(x);
                } else {
                    self.resampler.push(x, |y| {
                        if block.len() < block.capacity() {
                            block.push(y);
                        }
                    });
                }
            }
            let offset = (i * BLOCK) as f64 - late;
            self.block_48k(&mut block, captured + (offset * 1e9 / self.rate) as i64);
            self.block = block;
        }
    }

    fn block_48k(&mut self, block: &mut [f32], captured: i64) {
        let sh = &self.shared;
        raise(&sh.mic_peak, block.iter().fold(0f32, |m, v| m.max(v.abs())));
        let _ = self.raw_tap.push_partial_slice(block);
        self.record(block, captured);
        let _ = self.voice.push_partial_slice(block);
        self.voice_thread.unpark();
    }

    fn record(&mut self, block: &[f32], captured: i64) {
        let sh = &self.shared;
        let state = sh.rec_state.load(Relaxed);
        if state != REC_ARMED && state != REC_RUN {
            return;
        }
        let heard = self.from.and_then(|_| sh.clock.at(captured));
        let mut part = block;
        if state == REC_ARMED {
            let first = match self.from {
                None => self.pos,
                Some(from) => {
                    let Some(heard) = heard else { return };
                    let heard = heard.round() as i64;
                    let skip = (from - heard).max(0);
                    if skip >= block.len() as i64 {
                        return;
                    }
                    part = &block[skip as usize..];
                    heard + skip
                }
            };
            sh.rec_first.store(first, Relaxed);
            sh.rec_state.store(REC_RUN, Release);
        }
        let first = sh.rec_first.load(Relaxed);
        let count = sh.rec_count.load(Relaxed);
        if let Some(heard) = heard {
            sh.rec_last_pos.store((heard + (block.len() - part.len()) as f64).to_bits(), Relaxed);
            sh.rec_last_count.store(count, Relaxed);
        }
        let room = (self.to - first - count).clamp(0, part.len() as i64) as usize;
        let (_, lost) = self.rec.push_partial_slice(&part[..room]);
        sh.rec_lost.fetch_add(lost.len() as i64, Relaxed);
        sh.rec_count.store(count + room as i64, Release);
        if first + count + room as i64 >= self.to {
            sh.rec_state.store(REC_DONE, Release);
        }
    }
}

// ----------------------------------------------------------- voice thread

/// Runs the effects on the live microphone. The noise model needs over a
/// millisecond at a time, which is too much for the input callback: there it
/// could disturb the recording.
struct Voice {
    shared: Arc<Shared>,
    input: Consumer<f32>,
    chains: Consumer<ChainSettings>,
    monitor: Producer<f32>,
    tap: Producer<f32>,
    settings: ChainSettings,
    speech: f32,
}

impl Voice {
    fn run(mut self) {
        urgent_thread();
        let mut full = Chain::new(self.settings);
        let mut quick = Chain::quick(self.settings);
        let mut buf = [0f32; BLOCK];
        let mut was = None;
        loop {
            while let Ok(s) = self.chains.pop() {
                full.set(s);
                quick.set(s);
            }
            let n = self.input.pop_partial_slice(&mut buf).0.len();
            if n == 0 {
                if self.input.is_abandoned() {
                    return;
                }
                std::thread::park_timeout(Duration::from_millis(100));
                continue;
            }
            let sh = &self.shared;
            let monitor = sh.monitor.load(Relaxed);
            // Nobody hears or sees the live voice during plain playback.
            if sh.playback.load(Relaxed) && !monitor {
                was = None;
                continue;
            }
            // Without monitoring only the meters need the live voice. The light
            // chain is enough for them and saves most of the processor time.
            let fast = !monitor || sh.monitor_fast.load(Relaxed);
            let chain = if fast { &mut quick } else { &mut full };
            if was != Some(fast) {
                chain.reset();
                was = Some(fast);
            }
            let block = &mut buf[..n];
            chain.process(block);
            let peak = block.iter().fold(0f32, |m, v| m.max(v.abs()));
            raise(&sh.voice_peak, peak);
            raise(&sh.live_reduction, chain.reduction_db());
            self.speech = if peak > 0.012 { 0.3 } else { self.speech - n as f32 / SR as f32 };
            sh.speaking.store(self.speech > 0.0, Relaxed);
            let _ = self.tap.push_partial_slice(block);
            if monitor {
                let _ = self.monitor.push_partial_slice(block);
            }
        }
    }
}

/// Asks macOS to run this thread before background work.
fn urgent_thread() {
    #[cfg(target_os = "macos")]
    // SAFETY: changes only the calling thread, with a valid class.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
}

// -------------------------------------------------------- output callback

struct Output {
    shared: Arc<Shared>,
    program: Consumer<f32>,
    monitor: Consumer<f32>,
    channels: usize,
    left: Resampler,
    right: Resampler,
    ready: Vec<(f32, f32)>,
    ready_at: usize,
    playing: bool,
    pos: i64,
    behind: usize,
    ducker: Ducker,
    monitoring: bool,
}

/// Monitoring keeps at most this much audio waiting, about 21 ms.
const MONITOR_MAX: usize = 1024;

impl Output {
    fn run(&mut self, data: &mut [f32], heard_at: i64) {
        let state = self.shared.out_state.load(Acquire);
        if state == OUT_IDLE {
            let n = self.program.slots();
            if let Ok(c) = self.program.read_chunk(n) {
                c.commit_all();
            }
            if self.playing {
                self.playing = false;
                self.shared.clock.publish(0, 0);
            }
        } else if state == OUT_PLAY && !self.playing {
            self.playing = true;
            self.pos = self.shared.out_start.load(Relaxed);
            self.behind = 0;
            self.ready.clear();
            self.ready_at = 0;
        }
        let unity = self.left.is_unity();
        if self.playing {
            let waiting = (self.ready.len() - self.ready_at) as f64;
            let late = if unity { 0.0 } else { Resampler::delay() + waiting };
            self.shared.clock.publish(self.pos, heard_at + (late * 1e9 / SR) as i64);
        }

        // Catch up when the microphone's clock runs faster than ours.
        let on = self.shared.monitor.load(Relaxed);
        let waiting = self.monitor.slots();
        let frames = data.len() / self.channels;
        let keep = MONITOR_MAX.max(frames * 2);
        if !on || waiting > keep * 2 {
            if let Ok(c) = self.monitor.read_chunk(if on { waiting - keep } else { waiting }) {
                c.commit_all();
            }
        }
        // Wait for a small cushion before starting, so it does not crackle.
        if !on || waiting == 0 {
            self.monitoring = false;
        } else if waiting >= frames.max(256) * 2 {
            self.monitoring = true;
        }

        let (down, up) = Ducker::speeds();
        let mut peak = 0f32;
        for frame in data.chunks_exact_mut(self.channels) {
            let (l, r) = if unity {
                self.next(down, up)
            } else {
                while self.ready_at >= self.ready.len() {
                    self.ready.clear();
                    self.ready_at = 0;
                    let (l, r) = self.next(down, up);
                    let ready = &mut self.ready;
                    self.left.push(l, |y| ready.push((y, 0.0)));
                    let mut i = 0;
                    self.right.push(r, |y| {
                        if let Some(p) = ready.get_mut(i) {
                            p.1 = y;
                        }
                        i += 1;
                    });
                }
                self.ready_at += 1;
                self.ready[self.ready_at - 1]
            };
            let (l, r) = (l.clamp(-1.0, 1.0), r.clamp(-1.0, 1.0));
            peak = peak.max(l.abs()).max(r.abs());
            frame.fill(0.0);
            if self.channels == 1 {
                frame[0] = (l + r) * 0.5;
            } else {
                frame[0] = l;
                frame[1] = r;
            }
        }
        if self.playing {
            raise(&self.shared.out_peak, peak);
        }
    }

    #[inline]
    fn next(&mut self, down: f32, up: f32) -> (f32, f32) {
        let mut out = (0.0, 0.0);
        if self.playing {
            // If the renderer was late, skip what is now in the past. The
            // timeline never stops, so the recording stays in sync.
            while self.behind > 0 && self.program.slots() >= 4 {
                let _ = (self.program.pop(), self.program.pop());
                self.behind -= 1;
            }
            if self.behind == 0 && self.program.slots() >= 2 {
                out = (self.program.pop().unwrap_or(0.0), self.program.pop().unwrap_or(0.0));
            } else {
                self.behind += 1;
                self.shared.underruns.fetch_add(1, Relaxed);
            }
            self.pos += 1;
            let talk = self.shared.live_duck.load(Relaxed) && self.shared.speaking.load(Relaxed);
            let g = self.ducker.run(if talk { 1.0 } else { 0.0 }, down, up);
            if self.shared.live_duck.load(Relaxed) {
                out = (out.0 * g, out.1 * g);
            }
        }
        if self.monitoring {
            let v = self.monitor.pop().unwrap_or(0.0);
            out = (out.0 + v, out.1 + v);
        }
        out
    }
}

// ----------------------------------------------------------------- engine

struct Streams {
    _input: Option<cpal::Stream>,
    _output: Option<cpal::Stream>,
    msgs: Producer<InputMsg>,
    chains: Producer<ChainSettings>,
    raw_tap: Consumer<f32>,
    voice_tap: Consumer<f32>,
    program: Option<Producer<f32>>,
    rec: Option<Consumer<f32>>,
    device: String,
    /// Empty when there is no output.
    output_device: String,
}

enum PlayMsg {
    Chain(ChainSettings, bool),
    Video(VideoAudio),
}

struct Player {
    thread: JoinHandle<Producer<f32>>,
    stop: Arc<AtomicBool>,
    msgs: mpsc::Sender<PlayMsg>,
    start: i64,
    end: i64,
}

struct Recorder {
    thread: JoinHandle<(Consumer<f32>, std::io::Result<()>)>,
    abort: Arc<AtomicBool>,
    path: PathBuf,
    peaks: Arc<Mutex<Vec<f32>>>,
    synced: bool,
    limited: bool,
}

#[derive(Clone, Debug)]
pub struct Recording {
    pub path: PathBuf,
    /// Timeline position of the first sample.
    pub start: i64,
    pub len: i64,
    /// Samples that could not be saved because the disk was too slow.
    pub lost: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Event {
    /// Playback reached the end.
    Ended,
    /// The re-recorded section is complete.
    SectionDone,
    /// The microphone was unplugged.
    MicLost,
    OutputLost,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Telemetry {
    pub playing: bool,
    /// True once recorded audio is arriving.
    pub recording: bool,
    /// Timeline position heard right now, in samples.
    pub position: i64,
    /// Samples recorded so far and where they start.
    pub rec_start: i64,
    pub rec_len: i64,
    /// dBFS
    pub mic: f32,
    pub voice: f32,
    pub output: f32,
    pub reduction: f32,
    pub underruns: u32,
}

pub struct Engine {
    shared: Arc<Shared>,
    streams: Option<Streams>,
    player: Option<Player>,
    recorder: Option<Recorder>,
    chain: ChainSettings,
    processed: bool,
    video_mode: VideoAudio,
    /// Chosen output by id. `None` picks one, see `default_output`.
    output: Option<String>,
    play_voice: Arc<Mutex<Vec<f32>>>,
    noise: Option<(Instant, Vec<f32>)>,
    spectrum: crate::spectrum::Spectrum,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

fn pick(range: impl Iterator<Item = cpal::SupportedStreamConfigRange>, default: &cpal::SupportedStreamConfig) -> u32 {
    let ch = default.channels();
    let fits = range
        .filter(|c| c.channels() == ch)
        .any(|c| (c.min_sample_rate()..=c.max_sample_rate()).contains(&SAMPLE_RATE));
    if fits { SAMPLE_RATE } else { default.sample_rate() }
}

impl Engine {
    pub fn new() -> Self {
        // So the first playback does not wait for it.
        std::thread::spawn(crate::dsp::noise::preload);
        Self {
            shared: Arc::default(),
            streams: None,
            player: None,
            recorder: None,
            chain: ChainSettings::default(),
            processed: true,
            video_mode: VideoAudio::Duck,
            output: None,
            play_voice: Arc::default(),
            noise: None,
            spectrum: Default::default(),
        }
    }

    /// Chooses headphones or speakers for the next `open`. `None` uses
    /// headphones when there are any, or the Mac's current output.
    pub fn use_output(&mut self, id: Option<&str>) {
        self.output = id.map(String::from);
    }

    /// True when a better output is there now, for example after headphones
    /// were plugged in, and nothing is playing or recording.
    pub fn output_changed(&self) -> bool {
        let idle = self.player.is_none() && self.recorder.is_none();
        let Some(open) = self.streams.as_ref().map(|s| &s.output_device).filter(|_| idle) else { return false };
        let host = cpal::default_host();
        let list = outputs(&host);
        self.wanted_output(&host, &list).is_some_and(|i| list[i].0 != *open)
    }

    /// The chosen output. One that is not connected now falls back to the default.
    fn wanted_output(&self, host: &cpal::Host, list: &[(String, cpal::Device)]) -> Option<usize> {
        let chosen = self.output.as_ref().and_then(|want| list.iter().position(|(id, _)| id == want));
        chosen.or_else(|| default_output(host, list))
    }

    pub fn is_open(&self) -> bool {
        self.streams.is_some()
    }

    pub fn device(&self) -> Option<&str> {
        self.streams.as_ref().map(|s| s.device.as_str()).filter(|d| !d.is_empty())
    }

    /// Opens the microphone (or the Mac's own) and the output.
    pub fn open(&mut self, id: Option<&str>) -> Result<()> {
        if self.recorder.is_some() {
            return Err("Stop recording before changing the microphone.".into());
        }
        self.close();
        let shared = Arc::new(Shared::default());
        shared.monitor.store(self.shared.monitor.load(Relaxed), Relaxed);
        shared.monitor_fast.store(self.shared.monitor_fast.load(Relaxed), Relaxed);
        self.shared = shared;

        let (msgs_tx, msgs_rx) = RingBuffer::new(256);
        let (rec_tx, rec_rx) = RingBuffer::new(SAMPLE_RATE as usize * 10);
        let (mon_tx, mon_rx) = RingBuffer::new(SAMPLE_RATE as usize / 4);
        let (raw_tx, raw_rx) = RingBuffer::new(SAMPLE_RATE as usize);
        let (voice_tx, voice_rx) = RingBuffer::new(SAMPLE_RATE as usize / 2);
        let (live_tx, live_rx) = RingBuffer::new(SAMPLE_RATE as usize);
        let (chains_tx, chains_rx) = RingBuffer::new(256);
        let (prog_tx, prog_rx) = RingBuffer::new(SAMPLE_RATE as usize / 4 * 2);

        let (output, output_device) = self.open_output(prog_rx, mon_rx).unzip();
        // Ends by itself when the input stream, which feeds it, is closed.
        let voice = Voice {
            shared: self.shared.clone(),
            input: live_rx,
            chains: chains_rx,
            monitor: mon_tx,
            tap: voice_tx,
            settings: self.chain,
            speech: 0.0,
        };
        let voice = std::thread::Builder::new().name("voice".into()).spawn(|| voice.run()).map_err(|e| e.to_string())?;
        let input = self.open_input(id, msgs_rx, rec_tx, raw_tx, live_tx, voice.thread().clone());
        let (input, device, problem) = match input {
            Ok((s, d)) => (Some(s), d, None),
            Err(e) => (None, String::new(), Some(e)),
        };
        self.streams = Some(Streams {
            _input: input,
            program: output.is_some().then_some(prog_tx),
            _output: output,
            msgs: msgs_tx,
            chains: chains_tx,
            raw_tap: raw_rx,
            voice_tap: voice_rx,
            rec: Some(rec_rx),
            device,
            output_device: output_device.unwrap_or_default(),
        });
        self.send_chain();
        problem.map_or(Ok(()), Err)
    }

    fn open_input(
        &self, id: Option<&str>, msgs: Consumer<InputMsg>, rec: Producer<f32>, raw_tap: Producer<f32>,
        voice: Producer<f32>, voice_thread: std::thread::Thread,
    ) -> Result<(cpal::Stream, String)> {
        let host = cpal::default_host();
        let wanted = id.map(split_id);
        let mut list = inputs(&host);
        let i = wanted
            .and_then(|(want, _)| list.iter().position(|(id, _)| id == want))
            .or_else(|| default_input(&host, &list))
            .ok_or("No microphone found. Connect one and choose it from the list.")?;
        let (uid, device) = list.swap_remove(i);
        let default = device.default_input_config().map_err(|e| e.to_string())?;
        let channels = default.channels() as usize;
        let channel = match wanted {
            Some((u, ch)) if u == uid && ch < channels => ch,
            _ => 0,
        };
        let rate = pick(device.supported_input_configs().map_err(|e| e.to_string())?, &default);
        // cpal's own `capture` and `playback` times count the buffer twice and
        // leave out the stream delay, so they are worked out here instead.
        let latency = latency_ns(&uid, true, rate);
        let build = |buffer_size, mut state: Input| {
            let sh = self.shared.clone();
            device.build_input_stream::<f32, _, _>(
                StreamConfig { channels: default.channels(), sample_rate: rate, buffer_size },
                move |data, info| state.run(data, nanos(info.timestamp().callback) - latency),
                move |e| {
                    if fatal(&e) {
                        sh.input_error.store(true, Relaxed);
                    }
                },
                None,
            )
        };
        let state = Input {
            shared: self.shared.clone(),
            msgs, rec, raw_tap, voice, voice_thread,
            resampler: Resampler::new(rate as f64, SR),
            channels,
            channel,
            rate: rate as f64,
            block: Vec::with_capacity(BLOCK * 8),
            from: None,
            pos: 0,
            to: 0,
        };
        let stream = build(buffer(default.buffer_size()), state).map_err(|e| format!("The microphone could not be opened. {e}"))?;
        stream.play().map_err(|e| format!("The microphone could not be started. {e}"))?;
        Ok((stream, format!("{uid}#{channel}")))
    }

    fn open_output(&self, program: Consumer<f32>, monitor: Consumer<f32>) -> Option<(cpal::Stream, String)> {
        let host = cpal::default_host();
        let mut list = outputs(&host);
        let i = self.wanted_output(&host, &list)?;
        let (uid, device) = list.swap_remove(i);
        let default = device.default_output_config().ok()?;
        let rate = pick(device.supported_output_configs().ok()?, &default);
        let mut state = Output {
            shared: self.shared.clone(),
            program,
            monitor,
            channels: default.channels() as usize,
            left: Resampler::new(SR, rate as f64),
            right: Resampler::new(SR, rate as f64),
            ready: Vec::with_capacity(64),
            ready_at: 0,
            playing: false,
            pos: 0,
            behind: 0,
            ducker: Ducker::default(),
            monitoring: false,
        };
        self.shared.out_latency.store(latency_ns(&uid, false, rate), Relaxed);
        let sh = self.shared.clone();
        let stream = device
            .build_output_stream::<f32, _, _>(
                StreamConfig {
                    channels: default.channels(),
                    sample_rate: rate,
                    buffer_size: buffer(default.buffer_size()),
                },
                move |data, info| {
                    let late = state.shared.out_latency.load(Relaxed);
                    state.run(data, nanos(info.timestamp().callback) + late)
                },
                move |e| {
                    if fatal(&e) {
                        sh.output_error.store(true, Relaxed);
                    }
                },
                None,
            )
            .ok()?;
        stream.play().ok()?;
        Some((stream, uid))
    }

    pub fn close(&mut self) {
        self.stop();
        self.noise = None;
        self.streams = None;
    }

    fn send_chain(&mut self) {
        let mut s = self.chain;
        s.enabled &= self.processed;
        if let Some(st) = &mut self.streams {
            let _ = st.chains.push(s);
        }
    }

    pub fn set_chain(&mut self, chain: ChainSettings, processed: bool) {
        self.chain = chain.sanitized();
        self.processed = processed;
        self.send_chain();
        if let Some(p) = &self.player {
            let _ = p.msgs.send(PlayMsg::Chain(self.chain, processed));
        }
    }

    pub fn set_video_mode(&mut self, mode: VideoAudio) {
        self.video_mode = mode;
        if self.recorder.is_some() {
            self.shared.live_duck.store(mode == VideoAudio::Duck, Relaxed);
        }
        if let Some(p) = &self.player {
            let _ = p.msgs.send(PlayMsg::Video(mode));
        }
    }

    /// `fast` gives a shorter delay with weaker noise suppression.
    pub fn set_monitor(&mut self, on: bool, fast: bool) {
        self.shared.monitor_fast.store(fast, Relaxed);
        self.shared.monitor.store(on, Relaxed);
    }

    // ------------------------------------------------------------ playback

    /// Plays from `from` until `end`.
    pub fn play(&mut self, mut program: Program, from: i64, end: i64) -> Result<()> {
        self.stop_player();
        program.chain = self.chain;
        program.processed = self.processed;
        program.video_mode = self.video_mode;
        let st = self.streams.as_mut().ok_or("Audio is not ready.")?;
        let mut ring = st.program.take().ok_or("No speakers or headphones found.")?;
        self.shared.out_state.store(OUT_IDLE, Release);
        wait(200, || ring.slots() == ring.buffer().capacity());
        self.shared.out_state.store(OUT_FILL, Release);
        self.shared.out_start.store(from, Relaxed);
        self.shared.underruns.store(0, Relaxed);

        let stop = Arc::new(AtomicBool::new(false));
        let (msgs, inbox) = mpsc::channel();
        let (shared, halt, voice_log) = (self.shared.clone(), stop.clone(), self.play_voice.clone());
        let (primed_tx, primed) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("voiceme-render".into())
            .spawn(move || {
                urgent_thread();
                let mut r = Renderer::new(program, from);
                let mut buf = vec![0f32; 512 * 2];
                let mut voice = Vec::with_capacity(512);
                let mut primed = Some(primed_tx);
                while !halt.load(Acquire) {
                    for m in inbox.try_iter() {
                        match m {
                            PlayMsg::Chain(c, p) => r.set_chain(c, p),
                            PlayMsg::Video(m) => r.set_video_mode(m),
                        }
                    }
                    // About 85 ms ahead: enough to ride out a busy Mac, short
                    // enough for a filter change to be heard at once.
                    let queued = ring.buffer().capacity() - ring.slots();
                    if queued >= 4096 * 2 {
                        if let Some(p) = primed.take() {
                            let _ = p.send(());
                        }
                        std::thread::sleep(Duration::from_millis(4));
                        continue;
                    }
                    voice.clear();
                    r.render(&mut buf, Some(&mut voice));
                    raise(&shared.play_reduction, r.reduction);
                    let _ = ring.push_entire_slice(&buf);
                    if let Ok(mut log) = voice_log.lock() {
                        let spare = (log.len() + voice.len()).saturating_sub(8192);
                        let spare = spare.min(log.len());
                        log.drain(..spare);
                        log.extend_from_slice(&voice);
                    }
                }
                ring
            })
            .map_err(|e| e.to_string())?;
        self.player = Some(Player { thread, stop, msgs, start: from, end });
        self.shared.playback.store(self.recorder.is_none(), Relaxed);
        let _ = primed.recv_timeout(Duration::from_secs(2));
        self.shared.out_state.store(OUT_PLAY, Release);
        Ok(())
    }

    fn stop_player(&mut self) {
        self.shared.out_state.store(OUT_IDLE, Release);
        self.shared.live_duck.store(false, Relaxed);
        self.shared.playback.store(false, Relaxed);
        if let Some(p) = self.player.take() {
            p.stop.store(true, Release);
            if let (Ok(ring), Some(st)) = (p.thread.join(), &mut self.streams) {
                st.program = Some(ring);
            }
        }
    }

    /// Position heard right now, or the start position before sound arrives.
    pub fn position(&self) -> Option<i64> {
        let p = self.player.as_ref()?;
        let heard = self.shared.clock.at(now_ns()).map_or(p.start, |x| x.round() as i64);
        Some(heard.clamp(p.start, p.end.max(p.start)))
    }

    /// Stops playback and returns the last position heard.
    pub fn stop(&mut self) -> Option<i64> {
        let at = self.position();
        self.stop_player();
        at
    }

    // ----------------------------------------------------------- recording

    /// Records at once, without playback. The first sample gets position `pos`.
    pub fn record(&mut self, path: &Path, pos: i64) -> Result<()> {
        self.stop_player();
        self.start_recorder(path, InputMsg::Now { pos }, false, false)
    }

    /// Plays from `play_from` and records what is said while `from..to` is heard.
    pub fn record_synced(
        &mut self, program: Program, path: &Path, play_from: i64, from: i64, to: Option<i64>, end: i64,
    ) -> Result<()> {
        self.stop_player();
        let to_pos = to.unwrap_or(end).max(from + 1);
        self.start_recorder(path, InputMsg::Synced { from, to: to_pos }, true, true)?;
        let program = Program { hide: Some((from, to.unwrap_or(i64::MAX))), ..program };
        if let Err(e) = self.play(program, play_from, end.max(to_pos)) {
            let _ = self.finish_recording();
            let _ = std::fs::remove_file(path);
            return Err(e);
        }
        self.shared.live_duck.store(self.video_mode == VideoAudio::Duck, Relaxed);
        Ok(())
    }

    fn start_recorder(&mut self, path: &Path, msg: InputMsg, synced: bool, limited: bool) -> Result<()> {
        if self.recorder.is_some() {
            return Err("Already recording.".into());
        }
        let sh = self.shared.clone();
        let st = self.streams.as_mut().ok_or("Audio is not ready.")?;
        if st._input.is_none() || sh.input_error.load(Relaxed) {
            return Err("No microphone is connected.".into());
        }
        let mut file = WavWriter::create(path, 1, SAMPLE_RATE, Format::I24)
            .map_err(|e| format!("The recording could not be saved. {e}"))?;
        let mut ring = st.rec.take().ok_or("Audio is not ready.")?;
        while ring.pop().is_ok() {}
        sh.rec_count.store(0, Relaxed);
        sh.rec_lost.store(0, Relaxed);
        sh.rec_last_count.store(0, Relaxed);
        sh.rec_state.store(REC_IDLE, Release);
        let abort = Arc::new(AtomicBool::new(false));
        let peaks = Arc::new(Mutex::new(Vec::new()));
        let (quit, live) = (abort.clone(), peaks.clone());
        let thread = std::thread::Builder::new()
            .name("voiceme-writer".into())
            .spawn(move || {
                let mut buf = vec![0f32; 4096];
                let (mut top, mut filled) = (0f32, 0usize);
                let mut saved = Instant::now();
                let mut result = Ok(());
                loop {
                    let done = quit.load(Acquire) || sh.rec_state.load(Acquire) == REC_DONE;
                    let n = ring.pop_partial_slice(&mut buf).0.len();
                    if n > 0 {
                        if result.is_ok() {
                            result = file.write(&buf[..n]);
                        }
                        let mut fresh = Vec::new();
                        for v in &buf[..n] {
                            top = top.max(v.abs());
                            filled += 1;
                            if filled == PEAK_BLOCK {
                                fresh.push(top);
                                (top, filled) = (0.0, 0);
                            }
                        }
                        live.lock().unwrap().extend(fresh);
                    }
                    if saved.elapsed() > Duration::from_secs(1) {
                        let _ = file.checkpoint();
                        saved = Instant::now();
                    }
                    if n == 0 {
                        if done {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(8));
                    }
                }
                if filled > 0 {
                    live.lock().unwrap().push(top);
                }
                (ring, result.and(file.finish()))
            })
            .map_err(|e| e.to_string())?;
        self.recorder = Some(Recorder { thread, abort, path: path.into(), peaks, synced, limited });
        let _ = self.streams.as_mut().unwrap().msgs.push(msg);
        Ok(())
    }

    pub fn is_recording(&self) -> bool {
        self.recorder.is_some()
    }

    /// Waveform of the current recording from block `from` on.
    pub fn live_peaks(&self, from: usize) -> Vec<f32> {
        self.recorder
            .as_ref()
            .and_then(|r| Some(r.peaks.lock().ok()?.get(from..)?.to_vec()))
            .unwrap_or_default()
    }

    /// Stops recording and playback. `None` when nothing was captured.
    pub fn finish_recording(&mut self) -> Result<Option<Recording>> {
        let Some(rec) = self.recorder.take() else { return Ok(None) };
        if let Some(st) = &mut self.streams {
            let _ = st.msgs.push(InputMsg::Stop);
        }
        let sh = self.shared.clone();
        // The callback confirms. If the microphone is gone, carry on without it.
        if !wait(400, || sh.rec_state.load(Acquire) == REC_DONE) {
            sh.rec_state.store(REC_DONE, Release);
        }
        rec.abort.store(true, Release);
        self.stop_player();
        let (ring, saved) = rec.thread.join().map_err(|_| "Recording stopped unexpectedly.")?;
        if let Some(st) = &mut self.streams {
            st.rec = Some(ring);
        }
        let mut len = WavReader::open(&rec.path).map_or(0, |r| r.frames);
        if len == 0 {
            let _ = std::fs::remove_file(&rec.path);
            return saved.map(|_| None).map_err(|e| format!("The recording could not be saved. {e}"));
        }
        let start = sh.rec_first.load(Relaxed);
        let mut path = rec.path;
        if rec.synced {
            let counted = sh.rec_last_count.load(Relaxed) as f64;
            let heard = f64::from_bits(sh.rec_last_pos.load(Relaxed)) - start as f64;
            // Two devices never run at exactly the same speed. Correct it once
            // it could be noticed (3 ms), and ignore implausible measurements.
            let off = heard - counted;
            if off.abs() > 144.0 && counted > SR && (heard / counted - 1.0).abs() < 0.002 {
                if let Ok((p, l)) = restretch(&path, counted / heard) {
                    (path, len) = (p, l);
                }
            }
        }
        if let Err(e) = saved {
            return Err(format!("The disk may be full. Part of the recording was kept. {e}"));
        }
        Ok(Some(Recording { path, start, len, lost: sh.rec_lost.load(Relaxed) }))
    }

    // ------------------------------------------------- measuring and meters

    pub fn start_noise_sample(&mut self) {
        if let Some(st) = &mut self.streams {
            while st.raw_tap.pop().is_ok() {}
        }
        self.noise = Some((Instant::now(), Vec::new()));
    }

    /// Room noise in dBFS once five seconds were heard. Loud moments, such as
    /// a door or a cough, are left out.
    pub fn noise_result(&mut self) -> Option<f32> {
        let (_, heard) = self.noise.as_ref()?;
        if heard.len() < SAMPLE_RATE as usize * 5 {
            return None;
        }
        let mut levels: Vec<f32> = heard
            .chunks_exact(2400)
            .map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt())
            .collect();
        levels.sort_by(f32::total_cmp);
        self.noise = None;
        Some(gain_to_db(levels[levels.len() / 2]))
    }

    /// Spectrum of the voice being heard or recorded, in dB per band.
    pub fn spectrum(&mut self) -> Vec<f32> {
        if self.player.is_some() && self.recorder.is_none() {
            if let Ok(v) = self.play_voice.lock() {
                self.spectrum.feed(&v);
            }
        }
        self.spectrum.bands()
    }

    /// Meters and position. Call about 30 times a second.
    pub fn tick(&mut self) -> (Telemetry, Option<Event>) {
        let playing_back = self.player.is_some() && self.recorder.is_none();
        if let Some(st) = &mut self.streams {
            let mut buf = [0f32; 2048];
            loop {
                let got = st.raw_tap.pop_partial_slice(&mut buf).0.len();
                if got == 0 {
                    break;
                }
                if let Some((_, heard)) = &mut self.noise {
                    heard.extend_from_slice(&buf[..got]);
                }
            }
            loop {
                let got = st.voice_tap.pop_partial_slice(&mut buf).0.len();
                if got == 0 {
                    break;
                }
                if !playing_back {
                    self.spectrum.feed(&buf[..got]);
                }
            }
        }
        let sh = &self.shared;
        let state = sh.rec_state.load(Acquire);
        let live = take(&sh.live_reduction);
        let play = take(&sh.play_reduction);
        let position = self.position();
        let recording = self.recorder.is_some() && matches!(state, REC_RUN | REC_DONE);
        let (voice, output) = (take(&sh.voice_peak), take(&sh.out_peak));
        let t = Telemetry {
            playing: self.player.is_some(),
            recording,
            position: position.unwrap_or(0),
            rec_start: if recording { sh.rec_first.load(Relaxed) } else { 0 },
            rec_len: if recording { sh.rec_count.load(Relaxed) } else { 0 },
            mic: gain_to_db(take(&sh.mic_peak)),
            voice: gain_to_db(voice),
            output: gain_to_db(output),
            reduction: if playing_back { play } else { live },
            underruns: sh.underruns.load(Relaxed),
        };
        let event = if sh.input_error.swap(false, Relaxed) {
            Some(Event::MicLost)
        } else if sh.output_error.swap(false, Relaxed) {
            Some(Event::OutputLost)
        } else if self.recorder.as_ref().is_some_and(|r| r.limited) && state == REC_DONE {
            Some(Event::SectionDone)
        } else if playing_back && matches!((&self.player, position), (Some(p), Some(x)) if x >= p.end) {
            Some(Event::Ended)
        } else {
            None
        };
        (t, event)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.finish_recording();
        self.close();
    }
}

fn fatal(e: &cpal::Error) -> bool {
    matches!(
        e.kind(),
        cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated
    )
}

/// 256 frames is about 5 ms: short enough to monitor your own voice.
fn buffer(supported: &cpal::SupportedBufferSize) -> BufferSize {
    match supported {
        cpal::SupportedBufferSize::Range { min, max } => BufferSize::Fixed(256.clamp(*min, *max)),
        cpal::SupportedBufferSize::Unknown => BufferSize::Default,
    }
}

fn wait(ms: u64, mut ready: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + Duration::from_millis(ms);
    while !ready() {
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

/// Writes a copy that runs slightly faster or slower. The original stays.
fn restretch(path: &Path, step: f64) -> std::io::Result<(PathBuf, i64)> {
    let mut r = WavReader::open(path)?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let to = path.with_file_name(format!("{name}-synced.wav"));
    let mut w = WavWriter::create(&to, 1, SAMPLE_RATE, Format::I24)?;
    let mut rs = Resampler::new(step, 1.0);
    let mut skip = (Resampler::delay() / step).round() as usize;
    let mut buf = vec![0f32; 8192];
    let mut out = Vec::with_capacity(9000);
    let mut len = 0;
    let mut at = 0;
    let want = (r.frames as f64 / step).round() as i64;
    while len < want {
        r.read(at, &mut buf)?;
        at += buf.len() as i64;
        out.clear();
        for &x in &buf {
            rs.push(x, |y| {
                if skip > 0 {
                    skip -= 1;
                } else {
                    out.push(y);
                }
            });
        }
        out.truncate((want - len) as usize);
        w.write(&out)?;
        len += out.len() as i64;
    }
    w.finish()?;
    Ok((to, len))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_extrapolates() {
        let c = Clock::default();
        assert!(c.at(5).is_none());
        c.publish(48_000, 1_000_000_000);
        assert_eq!(c.at(1_500_000_000), Some(72_000.0));
        assert_eq!(c.at(500_000_000), Some(24_000.0));
    }

    #[test]
    fn restretch_moves_the_end_not_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.wav");
        let mut w = WavWriter::create(&p, 1, SAMPLE_RATE, Format::I24).unwrap();
        let mut x = vec![0f32; 480_000];
        x[1_000] = 0.9;
        x[470_000] = 0.9;
        w.write(&x).unwrap();
        w.finish().unwrap();
        // The recording has 480 000 samples, but 480 480 were heard.
        let (q, len) = restretch(&p, 480_000.0 / 480_480.0).unwrap();
        assert_eq!(len, 480_480);
        let mut y = vec![0f32; len as usize];
        WavReader::open(&q).unwrap().read(0, &mut y).unwrap();
        let top = |r: std::ops::Range<usize>| r.max_by(|a, b| y[*a].total_cmp(&y[*b])).unwrap() as i64;
        assert!((top(0..2_000) - 1_001).abs() <= 1, "{}", top(0..2_000));
        assert!((top(460_000..480_000) - 470_470).abs() <= 1, "{}", top(460_000..480_000));
        assert!(p.exists());
    }

    #[test]
    fn voice_thread_processes_and_ends() {
        let shared = Arc::new(Shared::default());
        let (mut live, input) = RingBuffer::new(48_000);
        let (_chains, chains) = RingBuffer::new(4);
        let (monitor, mut heard) = RingBuffer::new(48_000);
        let (tap, _tap) = RingBuffer::new(48_000);
        let settings = ChainSettings { enabled: false, ..Default::default() };
        let voice = Voice { shared: shared.clone(), input, chains, monitor, tap, settings, speech: 0.0 };
        shared.monitor.store(true, Relaxed);
        let thread = std::thread::spawn(|| voice.run());
        let x: Vec<f32> = (0..12_000).map(|i| (i as f32 * 0.03).sin() * 0.5).collect();
        for b in x.chunks(256) {
            let _ = live.push_partial_slice(b);
            thread.thread().unpark();
        }
        assert!(wait(3_000, || heard.slots() == x.len()));
        let mut y = vec![0f32; x.len()];
        let _ = heard.pop_partial_slice(&mut y);
        for i in Chain::LATENCY..x.len() {
            assert!((y[i] - x[i - Chain::LATENCY]).abs() < 1e-5, "sample {i}");
        }
        assert!(shared.speaking.load(Relaxed));

        // Plain playback: the live voice rests.
        shared.monitor.store(false, Relaxed);
        shared.playback.store(true, Relaxed);
        take(&shared.voice_peak);
        let _ = live.push_partial_slice(&x);
        thread.thread().unpark();
        assert!(wait(3_000, || live.slots() == 48_000));
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(take(&shared.voice_peak), 0.0);

        drop(live);
        assert!(wait(3_000, || thread.is_finished()));
    }
}
