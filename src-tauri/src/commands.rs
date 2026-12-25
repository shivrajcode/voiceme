//! Everything the interface can ask for. All commands run off the main thread.

use crate::state::{Preset, Shared};
use crate::{devices, helper, permission, Devices};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;
use voiceme_engine::dsp::params::ChainSettings;
use voiceme_engine::dsp::SAMPLE_RATE;
use voiceme_engine::edit::Fade;
use voiceme_engine::project::{self, Mode, Recent, Session, Snapshot, Video};
use voiceme_engine::render::VideoAudio;
use voiceme_engine::wav;

type Result<T> = std::result::Result<T, String>;
type S<'a> = State<'a, Shared>;

/// Seconds played before a section that is recorded again.
const PRE_ROLL: i64 = 3 * SAMPLE_RATE as i64;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Boot {
    presets: Vec<Preset>,
    recents: Vec<Recent>,
    monitor: bool,
    monitor_fast: bool,
    countdown: u32,
    folder: PathBuf,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    project: Snapshot,
    recovered: bool,
    mic_allowed: bool,
    /// Why there is no working microphone, if so.
    mic_problem: Option<String>,
}

fn folder(app: &AppHandle) -> Result<PathBuf> {
    let base = app.path().video_dir().or_else(|_| app.path().home_dir()).map_err(|e| e.to_string())?;
    Ok(base.join("VoiceMe"))
}

#[tauri::command(async)]
pub fn boot(app: AppHandle, s: S) -> Result<Boot> {
    let a = s.lock();
    Ok(Boot {
        presets: a.presets(),
        recents: a.settings.recents.iter().filter_map(|d| project::recent(d)).collect(),
        monitor: a.settings.monitor,
        monitor_fast: a.settings.monitor_fast,
        countdown: a.settings.countdown,
        folder: folder(&app)?,
    })
}

/// Shows the session in the app and starts listening.
fn enter(s: &Shared, session: Session, recovered: bool) -> Opened {
    *s.video.lock().unwrap() = session.video_path();
    let mic_allowed = permission::microphone();
    let mut a = s.lock();
    a.remember(&session.dir);
    let snapshot = session.snapshot();
    let c = &session.project.content;
    let (chain, mode) = (c.chain, c.video_mode);
    a.session = Some(session);
    a.processed = true;
    a.engine.set_chain(chain, true);
    a.engine.set_video_mode(mode);
    let (monitor, fast) = (a.settings.monitor, a.settings.monitor_fast);
    a.engine.set_monitor(monitor, fast);
    let mic_problem = a.listen().err();
    Opened { project: snapshot, recovered, mic_allowed, mic_problem }
}

#[tauri::command(async)]
pub fn create_project(app: AppHandle, s: S, name: String, mode: Mode, video: Option<PathBuf>) -> Result<Opened> {
    s.cancel.store(false, Relaxed);
    s.lock().close();
    let parent = folder(&app)?;
    std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
    let video = match (mode, video) {
        (Mode::Voice, _) => None,
        (Mode::VoiceOver, Some(v)) => {
            let info = helper::run("voiceme-media", &["probe".as_ref(), v.as_os_str()], &s.cancel, |_| {})?;
            let info: Probe = serde_json::from_str(&info).map_err(|e| e.to_string())?;
            Some((v, info))
        }
        (Mode::VoiceOver, None) => return Err("Choose a video first.".into()),
    };
    let mut session = Session::create(&parent, &name, mode, ChainSettings::default(), "Narration")?;
    if let Some((from, info)) = video {
        if let Err(e) = import(&app, &s, &mut session, &from, info) {
            // Only the folder that was created a moment ago.
            let _ = std::fs::remove_dir_all(&session.dir);
            return Err(e);
        }
    }
    Ok(enter(&s, session, false))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Probe {
    duration: f64,
    width: u32,
    height: u32,
    has_audio: bool,
}

fn import(app: &AppHandle, s: &Shared, session: &mut Session, from: &Path, info: Probe) -> Result<()> {
    let _ = app.emit("importing", 0.0);
    let ext = from.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_ascii_lowercase();
    let file = format!("video.{ext}");
    let to = session.dir.join(&file);
    // On a Mac disk this makes an instant copy that takes no extra space.
    std::fs::copy(from, &to).map_err(|e| format!("The video could not be copied into the project. {e}"))?;
    let audio = if info.has_audio {
        let name = "video-sound.wav";
        let wav = session.dir.join(name);
        helper::run("voiceme-media", &["audio".as_ref(), to.as_os_str(), wav.as_os_str()], &s.cancel, |p| {
            let _ = app.emit("importing", p);
        })?;
        Some(name.into())
    } else {
        None
    };
    let len = (info.duration * SAMPLE_RATE as f64).round() as i64;
    session.set_video(Video { file, width: info.width, height: info.height, len, audio })
}

#[tauri::command(async)]
pub fn open_project(s: S, dir: PathBuf) -> Result<Opened> {
    s.lock().close();
    let (session, recovered) = Session::open(&dir)?;
    if let Some(v) = session.video_path().filter(|v| !v.exists()) {
        return Err(format!("The project's video is missing: {}", v.display()));
    }
    Ok(enter(&s, session, recovered))
}

#[tauri::command(async)]
pub fn close_project(s: S) {
    s.lock().close();
    *s.video.lock().unwrap() = None;
}

#[tauri::command(async)]
pub fn rename_project(s: S, name: String) -> Result<Snapshot> {
    let mut a = s.lock();
    let session = a.session()?;
    if !name.trim().is_empty() {
        session.project.name = name.trim().chars().take(120).collect();
        session.save()?;
    }
    Ok(session.snapshot())
}

#[tauri::command(async)]
pub fn reveal_project(app: AppHandle, s: S) -> Result<()> {
    let dir = s.lock().session()?.dir.clone();
    app.opener().reveal_item_in_dir(dir).map_err(|e| e.to_string())
}

/// Removes a project from the list. The files stay where they are.
#[tauri::command(async)]
pub fn forget_recent(s: S, dir: PathBuf) {
    let mut a = s.lock();
    a.settings.recents.retain(|d| *d != dir);
    a.save_settings();
}

// ------------------------------------------------------------- microphone

#[tauri::command(async)]
pub fn list_devices(s: S) -> Devices {
    devices(&s)
}

#[tauri::command(async)]
pub fn set_mic(s: S, id: String) -> Result<Devices> {
    {
        let mut a = s.lock();
        if a.engine.is_recording() {
            return Err("Stop recording before changing the microphone.".into());
        }
        a.settings.mic = Some(id);
        a.save_settings();
        a.listen()?;
    }
    Ok(devices(&s))
}

/// Chooses headphones or speakers. `None` uses headphones when there are any.
#[tauri::command(async)]
pub fn set_output(s: S, id: Option<String>) -> Result<Devices> {
    {
        let mut a = s.lock();
        if a.engine.is_recording() {
            return Err("Stop recording before changing the output.".into());
        }
        a.settings.output = id;
        a.save_settings();
        a.listen()?;
    }
    Ok(devices(&s))
}

#[tauri::command(async)]
pub fn set_input_volume(s: S, volume: f32) -> bool {
    let id = s.lock().engine.device().map(String::from);
    id.is_some_and(|id| voiceme_engine::engine::set_input_volume(&id, volume))
}

#[tauri::command(async)]
pub fn set_monitor(s: S, on: bool, fast: bool) {
    let mut a = s.lock();
    a.engine.set_monitor(on, fast);
    (a.settings.monitor, a.settings.monitor_fast) = (on, fast);
    a.save_settings();
}

#[tauri::command(async)]
pub fn set_countdown(s: S, seconds: u32) {
    let mut a = s.lock();
    a.settings.countdown = seconds.min(30);
    a.save_settings();
}

#[tauri::command(async)]
pub fn sample_noise(s: S) {
    s.lock().engine.start_noise_sample();
}

#[tauri::command(async)]
pub fn open_mic_settings(app: AppHandle) -> Result<()> {
    app.opener()
        .open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone", None::<&str>)
        .map_err(|e| e.to_string())
}

// ------------------------------------------------------------ voice chain

#[tauri::command(async)]
pub fn set_processed(s: S, on: bool) -> Result<()> {
    let mut a = s.lock();
    let chain = a.session()?.project.content.chain;
    a.processed = on;
    a.engine.set_chain(chain, on);
    Ok(())
}

/// `done` is false while a slider is moving.
#[tauri::command(async)]
pub fn set_chain(s: S, chain: ChainSettings, preset: String, done: bool) -> Result<Snapshot> {
    let mut a = s.lock();
    let chain = chain.sanitized();
    let processed = a.processed;
    a.engine.set_chain(chain, processed);
    let session = a.session()?;
    let apply = |c: &mut project::Content| {
        c.chain = chain;
        c.preset = preset;
    };
    if done {
        session.change(apply)?;
    } else {
        session.drag(apply);
    }
    Ok(session.snapshot())
}

#[tauri::command(async)]
pub fn save_preset(s: S, name: String, chain: ChainSettings) -> Result<Vec<Preset>> {
    let name: String = name.trim().chars().take(40).collect();
    let mut a = s.lock();
    if name.is_empty() {
        return Err("Give the preset a name.".into());
    }
    if a.presets().iter().any(|p| p.builtin && p.name.eq_ignore_ascii_case(&name)) {
        return Err(format!("“{name}” is a built-in preset. Choose another name."));
    }
    a.settings.presets.retain(|p| !p.name.eq_ignore_ascii_case(&name));
    a.settings.presets.push(Preset { name, chain: chain.sanitized(), builtin: false });
    a.save_settings();
    Ok(a.presets())
}

#[tauri::command(async)]
pub fn delete_preset(s: S, name: String) -> Vec<Preset> {
    let mut a = s.lock();
    a.settings.presets.retain(|p| p.name != name);
    a.save_settings();
    a.presets()
}

#[tauri::command(async)]
pub fn watch_spectrum(s: S, on: bool) {
    s.lock().spectrum = on;
}

#[tauri::command(async)]
pub fn set_video_mode(s: S, mode: VideoAudio) -> Result<Snapshot> {
    let mut a = s.lock();
    a.engine.set_video_mode(mode);
    let session = a.session()?;
    session.change(|c| c.video_mode = mode)?;
    Ok(session.snapshot())
}

#[tauri::command(async)]
pub fn set_mix(s: S, voice: f32, video: f32) -> Result<Snapshot> {
    let mut a = s.lock();
    let session = a.session()?;
    let ok = |v: f32| if v.is_finite() { v.clamp(-30.0, 6.0) } else { 0.0 };
    session.change(|c| (c.voice_gain, c.video_gain) = (ok(voice), ok(video)))?;
    Ok(session.snapshot())
}

// --------------------------------------------------- playing and recording

/// Plays until `to`, or to the end.
#[tauri::command(async)]
pub fn play(s: S, from: i64, to: Option<i64>) -> Result<()> {
    let mut a = s.lock();
    if a.engine.is_recording() {
        return Ok(());
    }
    let session = a.session()?;
    let end = to.unwrap_or(i64::MAX).clamp(0, session.len());
    let program = session.program();
    a.engine.play(program, from.clamp(0, end), end)
}

/// Stops playback and returns the position last heard.
#[tauri::command(async)]
pub fn stop(s: S) -> Option<i64> {
    let mut a = s.lock();
    if a.engine.is_recording() { None } else { a.engine.stop() }
}

/// Voice recording continues at the end of the take. Voice-over records from
/// `at` while the video plays.
#[tauri::command(async)]
pub fn record(s: S, at: i64) -> Result<()> {
    let mut a = s.lock();
    let session = a.session()?;
    session.project.editing = false; // recordings go into the active take
    let len = session.len();
    if session.project.mode == Mode::VoiceOver {
        if at >= len {
            return Err("This is the end of the video. Move the playhead back to record.".into());
        }
        let at = at.max(0);
        let path = session.begin_recording(at)?;
        let program = session.program();
        let r = a.engine.record_synced(program, &path, at, at, None, len);
        started(&mut a, r)
    } else {
        let end = session.end();
        let path = session.begin_recording(end)?;
        let r = a.engine.record(&path, end);
        started(&mut a, r)
    }
}

/// Plays a little before the section, then records exactly that section.
#[tauri::command(async)]
pub fn record_section(s: S, from: i64, to: i64) -> Result<()> {
    let mut a = s.lock();
    let session = a.session()?;
    let len = session.len();
    let (from, to) = (from.clamp(0, len), to.clamp(0, len));
    if to - from < SAMPLE_RATE as i64 / 4 {
        return Err("Select a longer section to record again.".into());
    }
    let path = session.begin_recording(from)?;
    let program = session.program();
    let r = a.engine.record_synced(program, &path, (from - PRE_ROLL).max(0), from, Some(to), len);
    started(&mut a, r)
}

fn started(a: &mut crate::state::App, r: Result<()>) -> Result<()> {
    a.peaks_sent = 0;
    if r.is_err() {
        let _ = a.session()?.end_recording(None);
    }
    r
}

#[derive(Serialize)]
pub struct Finished {
    project: Snapshot,
    position: i64,
    warning: Option<String>,
}

#[tauri::command(async)]
pub fn finish_recording(s: S) -> Result<Finished> {
    let mut a = s.lock();
    let before = a.engine.position();
    let warning = a.finish_recording().err();
    let session = a.session()?;
    // Continue exactly where the voice stops, so nothing is skipped.
    let clips = session.clips();
    let position = match (session.project.mode, before) {
        (Mode::Voice, _) | (_, None) => session.end(),
        (Mode::VoiceOver, Some(p)) => clips
            .iter()
            .map(|c| c.end())
            .min_by_key(|e| (e - p).abs())
            .filter(|e| (e - p).abs() < SAMPLE_RATE as i64)
            .unwrap_or(p),
    };
    Ok(Finished { project: session.snapshot(), position, warning })
}

// ---------------------------------------------------------------- editing

fn edit(s: &Shared, f: impl FnOnce(&mut Session) -> Result<()>) -> Result<Snapshot> {
    let mut a = s.lock();
    if a.engine.is_recording() {
        return Err("Stop recording first.".into());
    }
    let session = a.session()?;
    f(session)?;
    let c = &session.project.content;
    let (chain, mode, snapshot) = (c.chain, c.video_mode, session.snapshot());
    // Undo can bring back other effects.
    let processed = a.processed;
    a.engine.set_chain(chain, processed);
    a.engine.set_video_mode(mode);
    Ok(snapshot)
}

#[tauri::command(async)]
pub fn new_take(s: S) -> Result<Snapshot> {
    edit(&s, |p| p.new_take())
}

#[tauri::command(async)]
pub fn select_take(s: S, id: u32) -> Result<Snapshot> {
    edit(&s, |p| p.select_take(id))
}

#[tauri::command(async)]
pub fn delete_take(s: S, id: u32) -> Result<Snapshot> {
    edit(&s, |p| p.delete_take(id))
}

#[tauri::command(async)]
pub fn split(s: S, at: i64) -> Result<Snapshot> {
    edit(&s, |p| p.split(at))
}

#[tauri::command(async)]
pub fn trim(s: S, from: i64, to: i64) -> Result<Snapshot> {
    edit(&s, |p| p.trim(from, to))
}

#[tauri::command(async)]
pub fn delete_range(s: S, from: i64, to: i64, ripple: Option<bool>) -> Result<Snapshot> {
    edit(&s, |p| p.delete(from, to, ripple.unwrap_or(true)))
}

/// Opens the edit timeline of a voice recording.
#[tauri::command(async)]
pub fn open_edit(s: S) -> Result<(Snapshot, bool)> {
    let mut added = false;
    let snapshot = edit(&s, |p| p.open_edit().map(|x| added = x))?;
    Ok((snapshot, added))
}

#[tauri::command(async)]
pub fn close_edit(s: S) -> Result<Snapshot> {
    edit(&s, |p| p.close_edit())
}

#[tauri::command(async)]
pub fn add_take(s: S, id: u32) -> Result<Snapshot> {
    edit(&s, |p| p.add_take(id))
}

#[tauri::command(async)]
pub fn move_clip(s: S, index: usize, to: usize, start: i64, ripple: bool) -> Result<Snapshot> {
    edit(&s, |p| p.move_clip(index, to, start, ripple))
}

#[tauri::command(async)]
pub fn resize_clip(s: S, index: usize, from: i64, to: i64, ripple: bool) -> Result<Snapshot> {
    edit(&s, |p| p.resize_clip(index, from, to, ripple))
}

#[tauri::command(async)]
pub fn duplicate_clip(s: S, index: usize) -> Result<Snapshot> {
    edit(&s, |p| p.duplicate_clip(index))
}

#[tauri::command(async)]
pub fn set_clip(s: S, index: usize, gain: f32, fade_in: i64, fade_out: i64) -> Result<Snapshot> {
    edit(&s, |p| p.set_clip(index, gain, fade_in, fade_out))
}

#[tauri::command(async)]
pub fn close_gaps(s: S) -> Result<Snapshot> {
    edit(&s, |p| p.close_gaps())
}

/// Also returns how many samples were taken out.
#[tauri::command(async)]
pub fn remove_pauses(s: S) -> Result<(Snapshot, i64)> {
    let mut removed = 0;
    let snapshot = edit(&s, |p| p.remove_pauses().map(|x| removed = x))?;
    Ok((snapshot, removed))
}

/// Removes a part of the video and the voice over it.
#[tauri::command(async)]
pub fn cut(s: S, from: i64, to: i64) -> Result<Snapshot> {
    edit(&s, |p| p.cut(from, to))
}

#[tauri::command(async)]
pub fn fade(s: S, kind: Fade, from: i64, to: i64) -> Result<Snapshot> {
    edit(&s, |p| p.fade(kind, from, to))
}

#[tauri::command(async)]
pub fn undo(s: S) -> Result<Snapshot> {
    edit(&s, |p| p.undo())
}

#[tauri::command(async)]
pub fn redo(s: S) -> Result<Snapshot> {
    edit(&s, |p| p.redo())
}

/// Waveform of a recording, or of the video's sound when `file` is empty, as
/// little-endian f32 values, one per `PEAK_BLOCK` samples.
#[tauri::command(async)]
pub fn peaks(s: S, file: String) -> Result<Response> {
    let path = {
        let mut a = s.lock();
        let session = a.session()?;
        if file.is_empty() {
            let audio = session.project.video.as_ref().and_then(|v| v.audio.clone());
            session.dir.join(audio.ok_or("This video has no sound.")?)
        } else if Path::new(&file).file_name() == Some(file.as_ref()) {
            session.audio_dir().join(file)
        } else {
            return Err("Not a recording of this project.".into());
        }
    };
    let peaks = wav::peaks(&path).map_err(|e| e.to_string())?;
    Ok(Response::new(peaks.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>()))
}

/// Cancels an import or export.
#[tauri::command(async)]
pub fn cancel(s: S) {
    s.cancel.store(true, Relaxed);
}
