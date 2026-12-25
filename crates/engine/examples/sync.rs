//! Sync check on real devices. Plays clicks as "video sound" into a loopback
//! device, records them back, pauses and continues many times, and reports how
//! far each recorded click is from its place in the video.
//!
//! The app hides virtual loopback devices, so this needs a debug build and:
//! VOICEME_VIRTUAL=1 cargo run --example sync -- "<loopback device>" [cycles]

use std::time::Duration;
use voiceme_engine::dsp::SAMPLE_RATE;
use voiceme_engine::engine::{input_devices, Engine};
use voiceme_engine::render::{Program, VideoAudio};
use voiceme_engine::wav::{Format, WavReader, WavWriter};

fn main() {
    let name = std::env::args().nth(1).unwrap_or("BlackHole 2ch".into());
    let cycles: u64 = std::env::args().nth(2).and_then(|x| x.parse().ok()).unwrap_or(20);
    let devices = input_devices();
    for d in &devices {
        println!("mic: {} [{}] {} default={}", d.name, d.id, d.kind, d.is_default);
    }
    let mic = devices.iter().find(|d| d.name.starts_with(&name)).expect("loopback device");

    let dir = std::env::temp_dir().join(format!("voiceme-sync-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let video = dir.join("video.wav");
    let sr = SAMPLE_RATE as usize;
    let (total, every, first) = (sr * 600, sr / 2, 12_345);
    let mut x = vec![0f32; total * 2];
    for at in (first..total).step_by(every) {
        for i in 0..24 {
            x[(at + i) * 2] = 0.5 * (1.0 - i as f32 / 24.0);
            x[(at + i) * 2 + 1] = x[(at + i) * 2];
        }
    }
    let mut w = WavWriter::create(&video, 2, SAMPLE_RATE, Format::I16).unwrap();
    w.write(&x).unwrap();
    w.finish().unwrap();

    let mut e = Engine::new();
    e.use_output(Some(&name));
    e.set_video_mode(VideoAudio::Keep);
    e.open(Some(&mic.id)).unwrap();
    std::thread::sleep(Duration::from_millis(500));

    let mut pos = 0i64;
    let mut worst = 0f64;
    let (mut sent, mut heard) = (-120f32, -120f32);
    let (mut clicks, mut missing, mut gaps, mut underruns) = (0, 0, 0, 0);
    for c in 0..cycles {
        let program = Program {
            audio_dir: dir.clone(),
            video_audio: Some(video.clone()),
            ..Default::default()
        };
        let path = dir.join(format!("take-{c}.wav"));
        e.record_synced(program, &path, pos, pos, None, total as i64).unwrap();
        for _ in 0..(1500 + c * 137 % 900) / 33 {
            std::thread::sleep(Duration::from_millis(33));
            let t = e.tick().0;
            underruns = underruns.max(t.underruns);
            (sent, heard) = (sent.max(t.output), heard.max(t.mic));
        }
        let Some(r) = e.finish_recording().unwrap() else {
            println!("take {c}: nothing was recorded");
            continue;
        };
        if r.start != pos {
            gaps += 1;
        }
        let mut y = vec![0f32; r.len as usize];
        WavReader::open(&r.path).unwrap().read(0, &mut y).unwrap();
        let mut errs = vec![];
        let k0 = (r.start - first as i64).max(0) as usize / every;
        for at in (first + k0 * every..).step_by(every) {
            let i = at as i64 - r.start;
            if i + 2_400 > r.len {
                break;
            }
            if i < 2_400 {
                continue;
            }
            clicks += 1;
            let near = &y[i as usize - 2_400..i as usize + 2_400];
            match near.iter().position(|v| v.abs() > 0.02) {
                Some(p) => errs.push((p as f64 - 2_400.0) / 48.0),
                None => missing += 1,
            }
        }
        worst = errs.iter().fold(worst, |m, v| m.max(v.abs()));
        println!(
            "take {c}: start {} (asked {pos}), {:.2} s, off by {:?} ms, lost {}",
            r.start, r.len as f64 / sr as f64,
            errs.iter().map(|v| (v * 100.0).round() / 100.0).collect::<Vec<_>>(), r.lost
        );
        pos = r.start + r.len;
    }
    println!("\nloudest sent {sent:.1} dB, heard {heard:.1} dB");
    println!("clicks {clicks}, missing {missing}, worst {worst:.2} ms, late starts {gaps}, underruns {underruns}");
    let _ = std::fs::remove_dir_all(&dir);
}
