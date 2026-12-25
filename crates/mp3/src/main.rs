//! voiceme-mp3 <in.wav> <out.mp3> <kbps>
//! Prints "progress 0.5" lines. Deletes nothing.

use mp3lame_encoder::{max_required_buffer_size, Bitrate, Builder, FlushNoGap, InterleavedPcm, MonoPcm, Quality};
use std::error::Error;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use voiceme_engine::wav::WavReader;

const N: usize = 1152 * 32;

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output, kbps] = args.as_slice() else {
        return Err("usage: voiceme-mp3 <in.wav> <out.mp3> <kbps>".into());
    };
    let mut wav = WavReader::open(input.as_ref())?;
    let channels = wav.channels;
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let mut b = Builder::new().ok_or("no memory")?;
    b.set_num_channels(channels as u8).map_err(|e| text(&e))?;
    b.set_sample_rate(48_000).map_err(|e| text(&e))?;
    b.set_brate(match kbps.as_str() {
        "128" => Bitrate::Kbps128,
        "192" => Bitrate::Kbps192,
        "256" => Bitrate::Kbps256,
        _ => Bitrate::Kbps320,
    })
    .map_err(|e| text(&e))?;
    b.set_quality(Quality::Best).map_err(|e| text(&e))?;
    let mut enc = b.build().map_err(|e| text(&e))?;

    let mut out = BufWriter::new(std::fs::File::create(output)?);
    let mut pcm = vec![0f32; N * channels];
    let mut mp3 = Vec::new();
    let mut at = 0i64;
    while at < wav.frames {
        wav.read(at, &mut pcm)?;
        let n = (wav.frames - at).min(N as i64) as usize;
        let part = &pcm[..n * channels];
        mp3.clear();
        mp3.reserve(max_required_buffer_size(n));
        if channels == 1 {
            enc.encode_to_vec(MonoPcm(part), &mut mp3).map_err(|e| text(&e))?;
        } else {
            enc.encode_to_vec(InterleavedPcm(part), &mut mp3).map_err(|e| text(&e))?;
        }
        out.write_all(&mp3)?;
        at += n as i64;
        println!("progress {}", at as f64 / wav.frames as f64);
    }
    mp3.clear();
    mp3.reserve(max_required_buffer_size(0).max(16_384));
    enc.flush_to_vec::<FlushNoGap>(&mut mp3).map_err(|e| text(&e))?;
    out.write_all(&mp3)?;
    // LAME leaves an empty first frame. Fill in the exact length, so players
    // show the right duration and skip the encoder's delay.
    mp3.clear();
    mp3.reserve(enc.lame_tag_size());
    if enc.lame_tag_encode_to_vec(&mut mp3).is_some() {
        out.seek(SeekFrom::Start(0))?;
        out.write_all(&mp3)?;
    }
    out.into_inner()?.sync_all()?;
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
