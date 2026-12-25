//! Small WAV reader and writer made for this app: random access for playback,
//! and recordings that stay readable after a crash.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::FileExt;
use std::path::Path;

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    I16,
    I24,
    F32,
}

impl Format {
    fn bytes(self) -> usize {
        match self {
            Format::I16 => 2,
            Format::I24 => 3,
            Format::F32 => 4,
        }
    }
}

pub struct WavReader {
    file: File,
    data: u64,
    pub channels: usize,
    pub sample_rate: u32,
    pub frames: i64,
    format: Format,
    scratch: Vec<u8>,
}

impl WavReader {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut head = [0u8; 12];
        file.read_exact(&mut head)?;
        if &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
            return Err(bad("not a WAV file"));
        }
        let mut fmt: Option<(u16, u16, u32, u16)> = None;
        let mut at = 12u64;
        loop {
            let mut h = [0u8; 8];
            file.seek(SeekFrom::Start(at))?;
            file.read_exact(&mut h).map_err(|_| bad("WAV file has no audio"))?;
            let len = u32::from_le_bytes(h[4..8].try_into().unwrap()) as u64;
            match &h[0..4] {
                b"fmt " => {
                    let mut b = vec![0u8; len.min(40) as usize];
                    file.read_exact(&mut b)?;
                    if b.len() < 16 {
                        return Err(bad("broken WAV header"));
                    }
                    let u16at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
                    let mut tag = u16at(0);
                    if tag == 0xFFFE && b.len() >= 26 {
                        tag = u16at(24);
                    }
                    let rate = u32::from_le_bytes(b[4..8].try_into().unwrap());
                    fmt = Some((tag, u16at(2), rate, u16at(14)));
                }
                b"data" => {
                    let (tag, channels, sample_rate, bits) =
                        fmt.ok_or_else(|| bad("broken WAV header"))?;
                    let format = match (tag, bits) {
                        (1, 16) => Format::I16,
                        (1, 24) => Format::I24,
                        (3, 32) => Format::F32,
                        _ => return Err(bad("unsupported WAV format")),
                    };
                    if channels == 0 {
                        return Err(bad("broken WAV header"));
                    }
                    let data = at + 8;
                    // Our own files end with the audio. If the app crashed, the
                    // length in the header is old, so trust the file size.
                    let bytes = if len == 0 || is_unfinished(&head, size) {
                        size - data
                    } else {
                        len.min(size - data)
                    };
                    return Ok(Self {
                        file,
                        data,
                        channels: channels as usize,
                        sample_rate,
                        frames: (bytes / (format.bytes() as u64 * channels as u64)) as i64,
                        format,
                        scratch: Vec::new(),
                    });
                }
                _ => {}
            }
            at += 8 + len + (len & 1);
        }
    }

    /// Reads interleaved samples from `frame` on. Anything outside the file is silence.
    pub fn read(&mut self, frame: i64, out: &mut [f32]) -> io::Result<()> {
        out.fill(0.0);
        let ch = self.channels as i64;
        let want = out.len() as i64 / ch;
        let from = frame.max(0);
        let to = (frame + want).min(self.frames);
        if to <= from {
            return Ok(());
        }
        let width = self.format.bytes();
        let count = ((to - from) * ch) as usize;
        self.scratch.resize(count * width, 0);
        self.file
            .read_exact_at(&mut self.scratch, self.data + (from * ch) as u64 * width as u64)?;
        let out = &mut out[((from - frame) * ch) as usize..][..count];
        let raw = self.scratch.chunks_exact(width);
        match self.format {
            Format::I16 => out.iter_mut().zip(raw).for_each(|(o, b)| {
                *o = i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0;
            }),
            Format::I24 => out.iter_mut().zip(raw).for_each(|(o, b)| {
                *o = (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0;
            }),
            Format::F32 => out.iter_mut().zip(raw).for_each(|(o, b)| {
                *o = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            }),
        }
        Ok(())
    }
}

/// True when the RIFF length does not match the file, as after a crash.
fn is_unfinished(head: &[u8; 12], size: u64) -> bool {
    let riff = u32::from_le_bytes(head[4..8].try_into().unwrap()) as u64;
    riff + 8 < size
}

pub struct WavWriter {
    file: File,
    format: Format,
    channels: u16,
    rate: u32,
    bytes: u64,
    buf: Vec<u8>,
}

impl WavWriter {
    pub fn create(path: &Path, channels: u16, rate: u32, format: Format) -> io::Result<Self> {
        let file = File::create_new(path)?;
        let mut w = Self { file, format, channels, rate, bytes: 0, buf: Vec::new() };
        w.header()?;
        w.file.seek(SeekFrom::Start(44))?;
        Ok(w)
    }

    fn header(&mut self) -> io::Result<()> {
        let width = self.format.bytes() as u32;
        let ch = self.channels as u32;
        let data = self.bytes.min(u32::MAX as u64 - 36) as u32;
        let tag: u16 = if self.format == Format::F32 { 3 } else { 1 };
        let mut h = Vec::with_capacity(44);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36 + data).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&tag.to_le_bytes());
        h.extend_from_slice(&self.channels.to_le_bytes());
        h.extend_from_slice(&self.rate.to_le_bytes());
        h.extend_from_slice(&(self.rate * ch * width).to_le_bytes());
        h.extend_from_slice(&((ch * width) as u16).to_le_bytes());
        h.extend_from_slice(&((width * 8) as u16).to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&data.to_le_bytes());
        self.file.write_all_at(&h, 0)
    }

    pub fn write(&mut self, samples: &[f32]) -> io::Result<()> {
        self.buf.clear();
        for &s in samples {
            let s = if s.is_finite() { s } else { 0.0 };
            match self.format {
                Format::I16 => {
                    let v = (s * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16;
                    self.buf.extend_from_slice(&v.to_le_bytes());
                }
                Format::I24 => {
                    let v = (s as f64 * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32;
                    self.buf.extend_from_slice(&v.to_le_bytes()[..3]);
                }
                Format::F32 => self.buf.extend_from_slice(&s.to_le_bytes()),
            }
        }
        self.file.write_all(&self.buf)?;
        self.bytes += self.buf.len() as u64;
        Ok(())
    }

    /// Updates the lengths in the header, so other apps can read the file now.
    pub fn checkpoint(&mut self) -> io::Result<()> {
        self.header()
    }

    pub fn finish(mut self) -> io::Result<()> {
        self.header()?;
        self.file.sync_all()
    }
}

/// Samples per value in the waveform overview.
pub const PEAK_BLOCK: usize = 256;

/// Loudest sample of each block of `PEAK_BLOCK` frames, for drawing waveforms.
pub fn peaks(path: &Path) -> io::Result<Vec<f32>> {
    let mut r = WavReader::open(path)?;
    let mut out = Vec::with_capacity((r.frames as usize).div_ceil(PEAK_BLOCK));
    let mut buf = vec![0f32; PEAK_BLOCK * 64 * r.channels];
    let mut at = 0i64;
    while at < r.frames {
        r.read(at, &mut buf)?;
        for block in buf.chunks(PEAK_BLOCK * r.channels) {
            out.push(block.iter().fold(0f32, |m, v| m.max(v.abs())));
        }
        at += (PEAK_BLOCK * 64) as i64;
    }
    out.truncate((r.frames as usize).div_ceil(PEAK_BLOCK));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_silence_outside() {
        let dir = tempfile::tempdir().unwrap();
        for f in [Format::I16, Format::I24, Format::F32] {
            let p = dir.path().join(format!("{f:?}.wav"));
            let x: Vec<f32> = (0..2000).map(|i| (i as f32 * 0.01).sin() * 0.9).collect();
            let mut w = WavWriter::create(&p, 2, 48_000, f).unwrap();
            w.write(&x).unwrap();
            w.finish().unwrap();
            let mut r = WavReader::open(&p).unwrap();
            assert_eq!((r.frames, r.channels), (1000, 2));
            let mut y = vec![9.0; 2400];
            r.read(-100, &mut y).unwrap();
            assert!(y[..200].iter().all(|v| *v == 0.0));
            assert!(y[2200..].iter().all(|v| *v == 0.0));
            assert!(x.iter().zip(&y[200..]).all(|(a, b)| (a - b).abs() < 1e-4));
        }
    }

    #[test]
    fn readable_after_a_crash() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("crash.wav");
        let mut w = WavWriter::create(&p, 1, 48_000, Format::I24).unwrap();
        w.write(&[0.5; 1000]).unwrap();
        w.checkpoint().unwrap();
        w.write(&[0.25; 500]).unwrap();
        drop(w); // no finish: the header still says 1000
        assert_eq!(WavReader::open(&p).unwrap().frames, 1500);
    }

    #[test]
    fn never_overwrites_a_recording() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.wav");
        WavWriter::create(&p, 1, 48_000, Format::I24).unwrap();
        assert!(WavWriter::create(&p, 1, 48_000, Format::I24).is_err());
    }
}
