use crate::helper;
use crate::state::Shared;
use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;
use voiceme_engine::export::render_wav;
use voiceme_engine::project::{free_path, safe_name};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Mp4,
    Wav,
    Mp3,
    M4a,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    name: String,
    folder: PathBuf,
    kind: Kind,
    /// LUFS, or null to keep the level.
    loudness: Option<f64>,
}

#[derive(Serialize)]
pub struct Exported {
    path: PathBuf,
    lufs: Option<f64>,
}

#[derive(Serialize)]
pub struct Folder {
    name: &'static str,
    path: PathBuf,
}

#[tauri::command(async)]
pub fn export_folders(app: AppHandle) -> Vec<Folder> {
    let p = app.path();
    [("Movies", p.video_dir()), ("Desktop", p.desktop_dir()), ("Documents", p.document_dir()), ("Music", p.audio_dir())]
        .into_iter()
        .filter_map(|(name, path)| Some(Folder { name, path: path.ok()? }))
        .collect()
}

#[tauri::command(async)]
pub fn export(app: AppHandle, s: State<Shared>, options: Options) -> Result<Exported> {
    s.cancel.store(false, Relaxed);
    // Copy what is needed, so the app stays usable while the export runs.
    let (mut program, len, dir, video, processed) = {
        let mut a = s.lock();
        a.engine.stop();
        let processed = a.processed;
        let p = a.session()?;
        (p.program(), p.len(), p.dir.clone(), p.video_path(), processed)
    };
    program.processed = processed;
    if options.kind == Kind::Mp4 && video.is_none() {
        return Err("Only a voice-over project can be exported as video.".into());
    }
    if !options.folder.is_dir() {
        return Err("The folder to save to does not exist any more. Choose another.".into());
    }
    // Everything is made in a private folder, then moved in one step. A
    // cancelled or failed export leaves nothing behind.
    let work = dir.join(format!(".export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir(&work).map_err(|e| format!("The export could not be started. {e}"))?;
    let result = make(&app, &s, &options, program, len, video, &work);
    let _ = std::fs::remove_dir_all(&work);
    result
}

fn make(
    app: &AppHandle, s: &Shared, o: &Options, program: voiceme_engine::render::Program, len: i64,
    video: Option<PathBuf>, work: &std::path::Path,
) -> Result<Exported> {
    let mut shown = -1.0;
    let mut report = |p: f32| {
        if p - shown > 0.004 || p >= 1.0 {
            shown = p;
            let _ = app.emit("exporting", p);
        }
    };
    let share = match o.kind {
        Kind::Wav => 1.0,
        Kind::Mp4 => 0.5,
        _ => 0.7,
    };
    let parts = program.video_parts.clone();
    let wav = work.join("mix.wav");
    let stereo = video.is_some();
    let done = render_wav(program, len, stereo, o.loudness, &work.join("pass1.wav"), &wav, |p| {
        report(p * share);
        !s.cancel.load(Relaxed)
    })?;
    let _ = std::fs::remove_file(work.join("pass1.wav"));

    let ext = match o.kind {
        Kind::Mp4 => "mp4",
        Kind::Wav => "wav",
        Kind::Mp3 => "mp3",
        Kind::M4a => "m4a",
    };
    let file = work.join(format!("out.{ext}"));
    let rest = |p: f32| report(share + p * (1.0 - share));
    let (w, f) = (wav.as_os_str(), file.as_os_str());
    match (o.kind, &video) {
        (Kind::Mp4, Some(v)) => {
            // Pieces of the video that were kept, as "start:length" in samples.
            let mut args: Vec<OsString> = vec!["mux".into(), v.into(), w.into(), f.into()];
            args.extend(parts.iter().map(|p| format!("{}:{}", p.src, p.len).into()));
            let args: Vec<&OsStr> = args.iter().map(|a| a.as_os_str()).collect();
            helper::run("voiceme-media", &args, &s.cancel, rest)?;
        }
        (Kind::M4a, _) => {
            helper::run("voiceme-media", &[OsStr::new("aac"), w, f], &s.cancel, rest)?;
        }
        (Kind::Mp3, _) => {
            helper::run("voiceme-mp3", &[w, f, OsStr::new(if stereo { "256" } else { "192" })], &s.cancel, rest)?;
        }
        _ => std::fs::rename(&wav, &file).map_err(|e| e.to_string())?,
    }
    if s.cancel.load(Relaxed) {
        return Err(helper::CANCELLED.into());
    }
    // Never overwrite: an existing file gets a number instead.
    let to = free_path(&o.folder, &safe_name(&o.name), ext);
    std::fs::rename(&file, &to)
        .or_else(|_| std::fs::copy(&file, &to).map(|_| ())) // another disk
        .map_err(|e| format!("The file could not be saved in that folder. {e}"))?;
    report(1.0);
    Ok(Exported { path: to, lufs: done.lufs })
}

#[tauri::command(async)]
pub fn reveal(app: AppHandle, path: PathBuf) -> Result<()> {
    app.opener().reveal_item_in_dir(path).map_err(|e| e.to_string())
}
