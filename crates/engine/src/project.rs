//! A project is a folder with `project.json`, the recordings in `audio/`, and
//! for voice-over the video. Recordings are never changed or deleted by edits.

use crate::dsp::params::ChainSettings;
use crate::dsp::SAMPLE_RATE;
use crate::edit::{self, Clip, Fade, Part};
use crate::render::{Program, VideoAudio};
use crate::wav::WavReader;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

type Result<T> = std::result::Result<T, String>;

const FILE: &str = "project.json";
const JOURNAL: &str = "recording.json";
const UNDO_STEPS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Voice,
    VoiceOver,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Video {
    /// File name inside the project folder.
    pub file: String,
    pub width: u32,
    pub height: u32,
    /// Samples at 48 kHz.
    pub len: i64,
    /// Sound of the video as WAV, when it has any.
    pub audio: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Take {
    pub id: u32,
    pub clips: Vec<Clip>,
}

/// The edit timeline of a voice recording: blocks from any of the takes. The
/// takes stay as they were recorded.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Arrangement {
    pub clips: Vec<Clip>,
    /// Recordings that were put here, so deleted ones do not come back.
    pub known: Vec<String>,
}

/// The part of a project that undo and redo cover.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Content {
    pub takes: Vec<Take>,
    /// Id of the take being worked on.
    pub active: u32,
    pub chain: ChainSettings,
    pub preset: String,
    pub video_mode: VideoAudio,
    /// The pieces of the video that are kept, in order.
    #[serde(default)]
    pub video_parts: Vec<Part>,
    /// `None` until editing starts.
    #[serde(default)]
    pub edit: Option<Arrangement>,
    /// dB
    pub voice_gain: f32,
    /// dB
    pub video_gain: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub version: u32,
    pub name: String,
    pub mode: Mode,
    /// Seconds since 1970.
    pub modified: u64,
    pub video: Option<Video>,
    pub next_take: u32,
    /// The edit timeline is shown, played and exported, not the active take.
    #[serde(default)]
    pub editing: bool,
    #[serde(flatten)]
    pub content: Content,
}

/// Notes what is being recorded, so it can be recovered after a crash.
#[derive(Serialize, Deserialize)]
struct Journal {
    file: String,
    take: u32,
    pos: i64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub dir: PathBuf,
    #[serde(flatten)]
    pub project: Project,
    pub can_undo: bool,
    pub can_redo: bool,
    /// Length of the timeline in samples: the video, the edit, or the active take.
    pub len: i64,
    /// End of the voice.
    pub end: i64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recent {
    pub dir: PathBuf,
    pub name: String,
    pub mode: Mode,
    pub modified: u64,
    pub len: i64,
}

pub struct Session {
    pub dir: PathBuf,
    pub project: Project,
    undo: Vec<Content>,
    redo: Vec<Content>,
    /// State before a slider started moving.
    before_drag: Option<Content>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Writes next to the file first, so a crash never leaves half a project.
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    fs::rename(&tmp, path)
}

/// A name that is safe as a file or folder name.
pub fn safe_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c == '/' || c == ':' || c == '\\' || c.is_control() { '-' } else { c })
        .take(80)
        .collect();
    let s = s.trim().trim_start_matches('.').trim();
    if s.is_empty() { "Untitled".into() } else { s.into() }
}

/// `dir/name.ext`, or `dir/name 2.ext` and so on when that exists.
pub fn free_path(dir: &Path, name: &str, ext: &str) -> PathBuf {
    let make = |n: u32| {
        let number = if n == 1 { String::new() } else { format!(" {n}") };
        let dot = if ext.is_empty() { "" } else { "." };
        dir.join(format!("{name}{number}{dot}{ext}"))
    };
    (1..).map(make).find(|p| !p.exists()).unwrap()
}

impl Session {
    /// Creates the folder. For voice-over, `add_video` follows.
    pub fn create(parent: &Path, name: &str, mode: Mode, chain: ChainSettings, preset: &str) -> Result<Self> {
        let name = name.trim();
        let name = if name.is_empty() { "Untitled" } else { name };
        let dir = free_path(parent, &safe_name(name), "");
        fs::create_dir_all(dir.join("audio"))
            .map_err(|e| format!("The project folder could not be created. {e}"))?;
        let mut s = Self {
            dir,
            project: Project {
                version: 1,
                name: name.into(),
                mode,
                modified: now(),
                video: None,
                next_take: 2,
                editing: false,
                content: Content {
                    takes: vec![Take { id: 1, clips: vec![] }],
                    active: 1,
                    chain,
                    preset: preset.into(),
                    video_mode: VideoAudio::Duck,
                    video_parts: vec![],
                    edit: None,
                    voice_gain: 0.0,
                    video_gain: -6.0,
                },
            },
            undo: vec![],
            redo: vec![],
            before_drag: None,
        };
        s.save()?;
        Ok(s)
    }

    /// Opens a project and recovers a recording that a crash interrupted.
    /// Returns true as the second value when something was recovered.
    pub fn open(dir: &Path) -> Result<(Self, bool)> {
        let mut project = read(dir)?;
        if project.version > 1 {
            return Err("This project was made with a newer version of VoiceMe.".into());
        }
        let c = &mut project.content;
        c.chain = c.chain.sanitized();
        for g in [&mut c.voice_gain, &mut c.video_gain] {
            *g = if g.is_finite() { g.clamp(-30.0, 6.0) } else { 0.0 };
        }
        for clips in c.takes.iter_mut().map(|t| &mut t.clips).chain(c.edit.as_mut().map(|e| &mut e.clips)) {
            // Only plain file names: a project must not read other folders.
            clips.retain(|c| {
                c.len > 0 && c.start >= 0 && c.offset >= 0 && Path::new(&c.file).file_name() == Some(c.file.as_ref())
            });
            for c in clips.iter_mut() {
                c.gain = if c.gain.is_finite() { c.gain.clamp(-30.0, 12.0) } else { 0.0 };
            }
            clips.sort_by_key(|c| c.start);
        }
        if let Some(v) = &project.video {
            c.video_parts.retain(|p| p.src >= 0 && p.len > 0 && p.src.saturating_add(p.len) <= v.len);
            if c.video_parts.is_empty() {
                c.video_parts.push(Part { src: 0, len: v.len });
            }
        }
        if c.takes.is_empty() {
            c.takes.push(Take { id: project.next_take, clips: vec![] });
            project.next_take += 1;
        }
        if !c.takes.iter().any(|t| t.id == c.active) {
            c.active = c.takes[c.takes.len() - 1].id;
        }
        project.editing &= c.edit.is_some() && project.mode == Mode::Voice;
        let mut s = Self { dir: dir.into(), project, undo: vec![], redo: vec![], before_drag: None };
        let recovered = s.recover();
        Ok((s, recovered))
    }

    fn recover(&mut self) -> bool {
        let path = self.dir.join(JOURNAL);
        let Some(j) = fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Journal>(&t).ok()) else {
            return false;
        };
        let used = self.project.content.takes.iter().any(|t| t.clips.iter().any(|c| c.file == j.file));
        let len = WavReader::open(&self.audio_dir().join(&j.file)).map_or(0, |r| r.frames);
        let ok = !used && len > 0 && self.place(&j.file, j.take, j.pos, len).is_ok();
        let _ = fs::remove_file(path);
        ok
    }

    pub fn audio_dir(&self) -> PathBuf {
        self.dir.join("audio")
    }

    pub fn video_path(&self) -> Option<PathBuf> {
        self.project.video.as_ref().map(|v| self.dir.join(&v.file))
    }

    pub fn save(&mut self) -> Result<()> {
        self.project.modified = now();
        let text = serde_json::to_string_pretty(&self.project).map_err(|e| e.to_string())?;
        write_atomic(&self.dir.join(FILE), &text).map_err(|e| format!("The project could not be saved. {e}"))
    }

    pub fn take(&self) -> &Take {
        let c = &self.project.content;
        c.takes.iter().find(|t| t.id == c.active).unwrap_or(&c.takes[0])
    }

    /// The clips being worked on: the edit timeline or the active take.
    pub fn clips(&self) -> &[Clip] {
        match &self.project.content.edit {
            Some(e) if self.project.editing => &e.clips,
            _ => &self.take().clips,
        }
    }

    pub fn end(&self) -> i64 {
        edit::end(self.clips())
    }

    pub fn len(&self) -> i64 {
        if self.project.video.is_some() {
            edit::parts_len(&self.project.content.video_parts)
        } else {
            self.end()
        }
    }

    pub fn set_video(&mut self, video: Video) -> Result<()> {
        self.project.content.video_parts = vec![Part { src: 0, len: video.len }];
        self.project.video = Some(video);
        self.save()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            dir: self.dir.clone(),
            project: self.project.clone(),
            can_undo: !self.undo.is_empty(),
            can_redo: !self.redo.is_empty(),
            len: self.len(),
            end: self.end(),
        }
    }

    pub fn program(&self) -> Program {
        let c = &self.project.content;
        Program {
            audio_dir: self.audio_dir(),
            clips: self.clips().to_vec(),
            video_audio: self.project.video.as_ref().and_then(|v| v.audio.as_ref()).map(|a| self.dir.join(a)),
            video_parts: c.video_parts.clone(),
            video_mode: c.video_mode,
            chain: c.chain,
            processed: true,
            voice_gain: c.voice_gain,
            video_gain: c.video_gain,
            hide: None,
        }
    }

    /// Runs an edit, keeps the previous state for undo, and saves.
    pub fn change(&mut self, f: impl FnOnce(&mut Content)) -> Result<()> {
        let before = self.before_drag.take().unwrap_or_else(|| self.project.content.clone());
        f(&mut self.project.content);
        if self.project.content == before {
            return Ok(());
        }
        self.undo.push(before);
        if self.undo.len() > UNDO_STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.save()
    }

    /// Applies a value while a slider moves. The next `change` ends the move
    /// and makes the whole move one undo step.
    pub fn drag(&mut self, f: impl FnOnce(&mut Content)) {
        self.before_drag.get_or_insert_with(|| self.project.content.clone());
        f(&mut self.project.content);
    }

    pub fn undo(&mut self) -> Result<()> {
        if let Some(c) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.project.content, c));
        }
        self.project.editing &= self.project.content.edit.is_some();
        self.save()
    }

    pub fn redo(&mut self) -> Result<()> {
        if let Some(c) = self.redo.pop() {
            let had = self.project.content.edit.is_some();
            self.undo.push(std::mem::replace(&mut self.project.content, c));
            // Redoing "start editing" shows the edit again.
            self.project.editing |= !had && self.project.content.edit.is_some();
        }
        self.save()
    }

    fn edit_clips(&mut self, f: impl FnOnce(&mut Vec<Clip>)) -> Result<()> {
        self.edit_all(|clips, _| f(clips))
    }

    /// Splits the voice, and the video with it.
    pub fn split(&mut self, at: i64) -> Result<()> {
        self.edit_all(|clips, parts| {
            edit::split(clips, at);
            edit::split_parts(parts, at);
        })
    }

    /// Deletes a part of the voice only. `ripple` closes the gap. In voice-over
    /// the rest must stay in step with the video, so there the gap stays.
    pub fn delete(&mut self, from: i64, to: i64, ripple: bool) -> Result<()> {
        let ripple = ripple && self.project.mode == Mode::Voice;
        self.edit_clips(|c| edit::delete(c, from, to, ripple))
    }

    /// Removes a part of the video together with the voice over it, in every
    /// take, so all of them stay in step with the picture.
    pub fn cut(&mut self, from: i64, to: i64) -> Result<()> {
        let len = self.len();
        let (from, to) = (from.clamp(0, len), to.clamp(0, len));
        if len - (to - from) < SAMPLE_RATE as i64 / 2 {
            return Err("That would remove the whole video. Leave at least half a second.".into());
        }
        self.change(|c| {
            for t in &mut c.takes {
                edit::delete(&mut t.clips, from, to, true);
            }
            edit::cut_parts(&mut c.video_parts, from, to);
        })
    }

    /// Keeps only the selected part: of the video and voice, or of the voice.
    pub fn trim(&mut self, from: i64, to: i64) -> Result<()> {
        if self.project.mode == Mode::Voice {
            return self.edit_clips(|c| edit::trim(c, from, to, true));
        }
        let len = self.len();
        let (from, to) = (from.clamp(0, len), to.clamp(0, len));
        if to - from < SAMPLE_RATE as i64 / 2 {
            return Err("Select at least half a second to keep.".into());
        }
        self.change(|c| {
            for t in &mut c.takes {
                edit::trim(&mut t.clips, from, to, true);
            }
            edit::cut_parts(&mut c.video_parts, to, len);
            edit::cut_parts(&mut c.video_parts, 0, from);
        })
    }

    fn edit_all(&mut self, f: impl FnOnce(&mut Vec<Clip>, &mut Vec<Part>)) -> Result<()> {
        let editing = self.project.editing;
        self.change(|c| {
            if let Some(e) = c.edit.as_mut().filter(|_| editing) {
                return f(&mut e.clips, &mut c.video_parts);
            }
            let id = c.active;
            if let Some(t) = c.takes.iter_mut().find(|t| t.id == id) {
                f(&mut t.clips, &mut c.video_parts);
            }
        })
    }

    // -------------------------------------------------------- edit timeline

    /// Shows the edit timeline. What is new in the active take is added at the
    /// end. Returns true when something was added to an existing timeline.
    pub fn open_edit(&mut self) -> Result<bool> {
        if self.project.mode != Mode::Voice {
            return Err("Voice-over is edited on its own timeline.".into());
        }
        let known = self.project.content.edit.as_ref().map(|e| e.known.clone());
        let mut fresh = self.take().clips.clone();
        fresh.retain(|c| !known.as_ref().is_some_and(|k| k.contains(&c.file)));
        if known.is_none() && fresh.is_empty() {
            return Err("Record something first.".into());
        }
        let added = known.is_some() && !fresh.is_empty();
        self.append(fresh)?;
        self.project.editing = true;
        self.save()?;
        Ok(added)
    }

    pub fn close_edit(&mut self) -> Result<()> {
        self.project.editing = false;
        self.save()
    }

    /// Puts a whole take at the end of the timeline.
    pub fn add_take(&mut self, id: u32) -> Result<()> {
        let clips = self.project.content.takes.iter().find(|t| t.id == id).map(|t| t.clips.clone());
        self.append(clips.unwrap_or_default())
    }

    fn append(&mut self, mut clips: Vec<Clip>) -> Result<()> {
        self.change(|c| {
            let e = c.edit.get_or_insert_default();
            let Some(first) = clips.first().map(|c| c.start) else { return };
            let end = edit::end(&e.clips);
            for c in &mut clips {
                c.start += end - first;
                if !e.known.contains(&c.file) {
                    e.known.push(c.file.clone());
                }
            }
            e.clips.append(&mut clips);
        })
    }

    pub fn move_clip(&mut self, i: usize, to: usize, start: i64, ripple: bool) -> Result<()> {
        self.edit_clips(|c| edit::move_clip(c, i, to, start, ripple))
    }

    pub fn resize_clip(&mut self, i: usize, from: i64, to: i64, ripple: bool) -> Result<()> {
        let Some(clip) = self.clips().get(i) else { return Ok(()) };
        let recorded = WavReader::open(&self.audio_dir().join(&clip.file)).map_err(|e| e.to_string())?.frames;
        self.edit_clips(|c| edit::resize_clip(c, i, from, to, recorded, ripple))
    }

    pub fn duplicate_clip(&mut self, i: usize) -> Result<()> {
        self.edit_clips(|c| edit::duplicate(c, i))
    }

    /// Volume in dB and fades in samples of one block.
    pub fn set_clip(&mut self, i: usize, gain: f32, fade_in: i64, fade_out: i64) -> Result<()> {
        self.edit_clips(|c| {
            let Some(c) = c.get_mut(i) else { return };
            c.gain = if gain.is_finite() { gain.clamp(-30.0, 12.0) } else { 0.0 };
            c.fade_in = fade_in.clamp(0, c.len);
            c.fade_out = fade_out.clamp(0, c.len - c.fade_in);
        })
    }

    pub fn close_gaps(&mut self) -> Result<()> {
        self.edit_clips(|c| edit::close_gaps(c))
    }

    /// Takes long silences out. Returns how much shorter the voice became.
    pub fn remove_pauses(&mut self) -> Result<i64> {
        let mut files = std::collections::HashMap::new();
        let mut cuts = vec![];
        for c in self.clips() {
            let found = files.entry(c.file.clone()).or_insert_with(|| {
                let peaks = crate::wav::peaks(&self.audio_dir().join(&c.file)).unwrap_or_default();
                edit::pauses(&peaks, crate::wav::PEAK_BLOCK as i64)
            });
            for (a, b) in found {
                let (a, b) = ((*a).max(c.offset), (*b).min(c.offset + c.len));
                if b > a {
                    cuts.push((a - c.offset + c.start, b - c.offset + c.start));
                }
            }
        }
        self.edit_clips(|c| {
            for (a, b) in cuts.iter().rev() {
                edit::delete(c, *a, *b, true);
            }
        })?;
        Ok(cuts.iter().map(|(a, b)| b - a).sum())
    }

    pub fn fade(&mut self, kind: Fade, from: i64, to: i64) -> Result<()> {
        self.edit_clips(|c| edit::fade(c, kind, from, to))
    }

    /// Adds an empty take, unless the active one is still empty.
    pub fn new_take(&mut self) -> Result<()> {
        self.project.editing = false;
        if self.take().clips.is_empty() {
            return self.save();
        }
        let id = self.project.next_take;
        self.project.next_take += 1;
        self.change(|c| {
            c.takes.push(Take { id, clips: vec![] });
            c.active = id;
        })
    }

    pub fn select_take(&mut self, id: u32) -> Result<()> {
        if self.project.content.takes.iter().any(|t| t.id == id) {
            self.project.content.active = id;
            self.project.editing = false;
        }
        self.save()
    }

    pub fn delete_take(&mut self, id: u32) -> Result<()> {
        let next = self.project.next_take;
        if self.project.content.takes.len() == 1 {
            self.project.next_take += 1;
        }
        self.change(|c| {
            c.takes.retain(|t| t.id != id);
            if c.takes.is_empty() {
                c.takes.push(Take { id: next, clips: vec![] });
            }
            if !c.takes.iter().any(|t| t.id == c.active) {
                c.active = c.takes[c.takes.len() - 1].id;
            }
        })
    }

    // ----------------------------------------------------------- recording

    /// Chooses a file for a new recording and notes it for crash recovery.
    pub fn begin_recording(&self, pos: i64) -> Result<PathBuf> {
        let dir = self.audio_dir();
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let take = self.take().id;
        let path = (1..)
            .map(|n| dir.join(format!("take-{take:02}-{n:03}.wav")))
            .find(|p| !p.exists())
            .unwrap();
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = serde_json::to_string(&Journal { file, take, pos }).map_err(|e| e.to_string())?;
        write_atomic(&self.dir.join(JOURNAL), &text)
            .map_err(|e| format!("The recording could not be started. {e}"))?;
        Ok(path)
    }

    /// Puts the finished recording into the active take.
    pub fn end_recording(&mut self, recording: Option<&crate::engine::Recording>) -> Result<()> {
        if let Some(r) = recording {
            let file = r.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            self.place(&file, self.take().id, r.start, r.len)?;
        }
        let _ = fs::remove_file(self.dir.join(JOURNAL));
        Ok(())
    }

    fn place(&mut self, file: &str, take: u32, pos: i64, len: i64) -> Result<()> {
        // A recording that begins before zero loses the part nobody can see.
        let offset = (-pos).max(0);
        let limit = if self.project.video.is_some() { self.len() } else { i64::MAX };
        let start = pos.max(0);
        let len = (len - offset).min(limit - start);
        if len <= 0 {
            return Ok(());
        }
        let clip = Clip { file: file.into(), offset, start, len, fade_in: 0, fade_out: 0, gain: 0.0 };
        self.change(|c| {
            let id = if c.takes.iter().any(|t| t.id == take) { take } else { c.active };
            if let Some(t) = c.takes.iter_mut().find(|t| t.id == id) {
                edit::place(&mut t.clips, clip);
            }
        })
    }
}

fn read(dir: &Path) -> Result<Project> {
    let text = fs::read_to_string(dir.join(FILE))
        .map_err(|_| "This folder has no VoiceMe project, or it was moved.".to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("The project file is damaged. {e}"))
}

/// Short facts for the list of recent projects.
pub fn recent(dir: &Path) -> Option<Recent> {
    let p = read(dir).ok()?;
    let take = p.content.takes.iter().find(|t| t.id == p.content.active);
    let len = match &p.video {
        Some(v) if p.content.video_parts.is_empty() => v.len,
        Some(_) => edit::parts_len(&p.content.video_parts),
        None => match &p.content.edit {
            Some(e) if p.editing => edit::end(&e.clips),
            _ => take.map_or(0, |t| edit::end(&t.clips)),
        },
    };
    Some(Recent { dir: dir.into(), name: p.name, mode: p.mode, modified: p.modified, len })
}

pub fn seconds(samples: i64) -> f64 {
    samples as f64 / SAMPLE_RATE as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Recording;
    use crate::wav::{Format, WavWriter};

    fn session(mode: Mode) -> (tempfile::TempDir, Session) {
        let dir = tempfile::tempdir().unwrap();
        let s = Session::create(dir.path(), "My: first/try", mode, ChainSettings::default(), "Narration").unwrap();
        (dir, s)
    }

    fn record(s: &mut Session, pos: i64, len: usize) {
        let path = s.begin_recording(pos).unwrap();
        let mut w = WavWriter::create(&path, 1, SAMPLE_RATE, Format::I24).unwrap();
        w.write(&vec![0.1; len]).unwrap();
        w.finish().unwrap();
        s.end_recording(Some(&Recording { path, start: pos, len: len as i64, lost: 0 })).unwrap();
    }

    #[test]
    fn saves_and_opens() {
        let (dir, mut s) = session(Mode::Voice);
        assert_eq!(s.dir, dir.path().join("My- first-try"));
        record(&mut s, 0, 1000);
        let end = s.end();
        record(&mut s, end, 500);
        let (t, recovered) = Session::open(&s.dir).unwrap();
        assert!(!recovered);
        assert_eq!(t.project.name, "My: first/try");
        assert_eq!(t.project.content, s.project.content);
        assert_eq!(t.len(), 1500);
        assert_eq!(recent(&s.dir).unwrap().len, 1500);
        let again = Session::create(dir.path(), "My: first/try", Mode::Voice, Default::default(), "").unwrap();
        assert_eq!(again.dir, dir.path().join("My- first-try 2"));
    }

    #[test]
    fn recovers_a_recording_after_a_crash() {
        let (_d, mut s) = session(Mode::Voice);
        record(&mut s, 0, 1000);
        let path = s.begin_recording(1000).unwrap();
        let mut w = WavWriter::create(&path, 1, SAMPLE_RATE, Format::I24).unwrap();
        w.write(&vec![0.1; 700]).unwrap();
        w.checkpoint().unwrap();
        w.write(&vec![0.1; 77]).unwrap();
        drop(w); // no finish: the app is gone
        let (mut t, recovered) = Session::open(&s.dir).unwrap();
        assert!(recovered);
        assert_eq!(t.len(), 1777);
        t.undo().unwrap();
        assert!(!Session::open(&s.dir).unwrap().1);
    }

    #[test]
    fn a_slider_move_is_one_undo_step() {
        let (_d, mut s) = session(Mode::Voice);
        for g in 1..9 {
            s.drag(|c| c.chain.gain.gain = g as f32);
        }
        s.change(|c| c.chain.gain.gain = 9.0).unwrap();
        s.undo().unwrap();
        assert_eq!(s.project.content.chain.gain.gain, 3.0);
        s.redo().unwrap();
        assert_eq!(s.project.content.chain.gain.gain, 9.0);
        assert!(!s.snapshot().can_redo);
    }

    #[test]
    fn takes() {
        let (_d, mut s) = session(Mode::Voice);
        s.new_take().unwrap();
        assert_eq!(s.project.content.takes.len(), 1);
        record(&mut s, 0, 100);
        s.new_take().unwrap();
        assert_eq!((s.take().id, s.len()), (2, 0));
        s.delete_take(2).unwrap();
        assert_eq!(s.take().id, 1);
        s.delete_take(1).unwrap();
        assert!(s.take().clips.is_empty());
        s.undo().unwrap();
        assert_eq!(s.len(), 100);
    }

    #[test]
    fn the_edit_timeline_combines_takes() {
        let (_d, mut s) = session(Mode::Voice);
        assert!(s.open_edit().is_err());
        record(&mut s, 0, 10_000);
        assert!(!s.open_edit().unwrap());
        assert_eq!((s.project.editing, s.len()), (true, 10_000));
        s.delete(0, 4_000, true).unwrap();
        assert_eq!((s.len(), s.take().clips[0].len), (6_000, 10_000), "the take itself stays whole");

        // A new take is recorded next to the edit and then joins it.
        s.new_take().unwrap();
        assert_eq!((s.project.editing, s.len()), (false, 0));
        record(&mut s, 0, 5_000);
        assert!(s.open_edit().unwrap());
        assert_eq!(s.len(), 11_000);
        assert!(!s.open_edit().unwrap(), "added only once");
        s.move_clip(1, 0, 0, true).unwrap();
        assert_eq!(s.clips()[0].file, "take-02-001.wav");
        s.resize_clip(1, 5_000 - 4_000, 11_000, true).unwrap();
        assert_eq!(s.len(), 15_000, "trimmed audio comes back");
        s.add_take(2).unwrap();
        s.set_clip(2, 99.0, 1_000, 99_999).unwrap();
        let c = s.clips()[2].clone();
        assert_eq!((c.start, c.gain, c.fade_in, c.fade_out), (15_000, 12.0, 1_000, 4_000));

        let (t, _) = Session::open(&s.dir).unwrap();
        assert_eq!((t.project.editing, t.len()), (true, 20_000));
        assert_eq!(recent(&s.dir).unwrap().len, 20_000);
        while s.snapshot().can_undo && s.project.content.edit.is_some() {
            s.undo().unwrap();
        }
        assert!(!s.project.editing);
        assert_eq!(s.len(), 10_000);
        s.redo().unwrap();
        assert_eq!((s.project.editing, s.len()), (true, 10_000));
    }

    #[test]
    fn removes_pauses() {
        let (_d, mut s) = session(Mode::Voice);
        let path = s.begin_recording(0).unwrap();
        let mut w = WavWriter::create(&path, 1, SAMPLE_RATE, Format::I24).unwrap();
        for (level, seconds) in [(0.3, 2), (0.001, 3), (0.3, 2)] {
            w.write(&vec![level; seconds * 48_000]).unwrap();
        }
        w.finish().unwrap();
        s.end_recording(Some(&Recording { path, start: 0, len: 7 * 48_000, lost: 0 })).unwrap();
        s.open_edit().unwrap();
        let gone = s.remove_pauses().unwrap();
        assert!((gone - 124_800).abs() < 6_000, "{gone}");
        assert_eq!(s.len(), 7 * 48_000 - gone);
        assert_eq!(s.remove_pauses().unwrap(), 0);
    }

    #[test]
    fn deleting_keeps_voice_over_in_step() {
        let (_d, mut s) = session(Mode::VoiceOver);
        s.set_video(Video { file: "v.mp4".into(), width: 1, height: 1, len: 5000, audio: None }).unwrap();
        record(&mut s, 0, 1000);
        s.delete(200, 400, true).unwrap();
        assert_eq!(s.end(), 1000);
        record(&mut s, 4900, 1000);
        assert_eq!(s.end(), 5000);
    }

    #[test]
    fn cutting_the_video_keeps_the_voice_in_step() {
        let (_d, mut s) = session(Mode::VoiceOver);
        s.set_video(Video { file: "v.mp4".into(), width: 1, height: 1, len: 200_000, audio: None }).unwrap();
        record(&mut s, 0, 50_000);
        record(&mut s, 100_000, 20_000);
        s.cut(60_000, 80_000).unwrap();
        assert_eq!((s.len(), s.take().clips[1].start), (180_000, 80_000));
        s.split(90_000).unwrap();
        assert_eq!((s.project.content.video_parts.len(), s.take().clips.len()), (3, 3));
        s.trim(70_000, 130_000).unwrap();
        assert_eq!((s.len(), s.take().clips[0].start), (60_000, 10_000));
        assert_eq!(s.project.content.video_parts[0].src, 90_000);
        assert!(s.cut(0, 60_000).is_err());
        let (t, _) = Session::open(&s.dir).unwrap();
        assert_eq!(t.project.content, s.project.content);
        for _ in 0..3 {
            s.undo().unwrap();
        }
        assert_eq!(s.len(), 200_000);
    }

    #[test]
    fn rejects_paths_outside_the_project() {
        let (_d, mut s) = session(Mode::Voice);
        record(&mut s, 0, 100);
        s.project.content.takes[0].clips[0].file = "../../secret.wav".into();
        s.save().unwrap();
        assert_eq!(Session::open(&s.dir).unwrap().0.len(), 0);
    }
}
