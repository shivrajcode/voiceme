//! Runs a WAV file through noise suppression alone, to compare by ear.
//! cargo run --release --example chain -- in.wav out.wav [amount] [voices] [quick]
use std::path::Path;
use voiceme_engine::dsp::{chain::Chain, noise::speaker_level, params::*, SAMPLE_RATE};
use voiceme_engine::wav::{Format, WavReader, WavWriter};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut s = ChainSettings::default();
    s.gain.on = false;
    s.highpass.on = false;
    s.eq.on = false;
    s.compressor.on = false;
    s.limiter.on = false;
    s.noise.amount = a.get(2).map_or(100.0, |x| x.parse().unwrap());
    s.noise.voices = a.get(3).map_or(0.0, |x| x.parse().unwrap());
    let mut r = WavReader::open(Path::new(&a[0])).unwrap();
    let mut x = vec![0f32; r.frames as usize + Chain::LATENCY];
    let n = r.frames as usize;
    r.read(0, &mut x[..n]).unwrap();
    let t = std::time::Instant::now();
    let mut c = if a.len() > 4 { Chain::quick(s) } else { Chain::new(s) };
    let steps: Vec<f32> = x.chunks(480).map(|b| b.iter().map(|v| v * v).sum::<f32>() / 480.0).collect();
    c.set_speaker(speaker_level(&steps));
    x.chunks_mut(512).for_each(|b| c.process(b));
    eprintln!("{:.2} % of real time", 100.0 * t.elapsed().as_secs_f64() / (n as f64 / 48_000.0));
    let mut w = WavWriter::create(Path::new(&a[1]), 1, SAMPLE_RATE, Format::I24).unwrap();
    w.write(&x[Chain::LATENCY..]).unwrap();
    w.finish().unwrap();
}
