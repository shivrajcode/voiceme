#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
#[cfg(debug_assertions)]
mod dev;
mod export;
mod helper;
mod media;
mod permission;
mod state;

use serde::Serialize;
use state::{App, Shared};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::menu::{AboutMetadata, MenuBuilder, MenuItem, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use voiceme_engine::engine::{
    input_devices, input_volume, output_devices, Event, InputDevice, OutputDevice, Telemetry,
};
use voiceme_engine::project::Snapshot;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Tick {
    #[serde(flatten)]
    t: Telemetry,
    /// New waveform blocks of the current recording and where they belong.
    peaks_at: usize,
    peaks: Vec<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spectrum: Option<Vec<f32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    noise: Option<f32>,
}

/// Something changed that the interface did not ask for.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Stopped {
    reason: &'static str,
    position: i64,
    project: Option<Snapshot>,
    message: Option<String>,
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Devices {
    list: Vec<InputDevice>,
    /// The microphone in use.
    current: Option<String>,
    /// Mac input volume from 0 to 1, or null when the device has none.
    volume: Option<f32>,
    outputs: Vec<OutputDevice>,
    /// The chosen output, or null for headphones first.
    output: Option<String>,
}

/// Lists devices without holding the lock, because that can take a while.
pub fn devices(shared: &Shared) -> Devices {
    let (list, outputs) = (input_devices(), output_devices());
    let (current, output) = {
        let a = shared.lock();
        (a.engine.device().map(String::from), a.settings.output.clone())
    };
    let output = output.filter(|o| outputs.iter().any(|d| d.id == *o));
    let volume = current.as_deref().and_then(input_volume);
    Devices { list, current, volume, outputs, output }
}

fn meters(app: AppHandle, shared: Shared) {
    let step = Duration::from_millis(33);
    let mut next = Instant::now();
    loop {
        next += step;
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        if next.elapsed() > step * 10 {
            next = Instant::now(); // the Mac was asleep
        }
        let mut a = shared.lock();
        if !a.engine.is_open() {
            continue;
        }
        let (t, event) = a.engine.tick();
        let peaks_at = a.peaks_sent;
        let peaks = a.engine.live_peaks(peaks_at);
        a.peaks_sent = if a.engine.is_recording() { peaks_at + peaks.len() } else { 0 };
        let spectrum = a.spectrum.then(|| a.engine.spectrum());
        let noise = a.engine.noise_result();
        let position = t.position;
        let _ = app.emit("tick", Tick { t, peaks_at, peaks, spectrum, noise });

        let mut stopped = None;
        let mut stop = |a: &mut App, reason, fallback: Option<&str>| {
            let was = a.engine.is_recording();
            let result = a.finish_recording();
            let position = a.engine.stop().unwrap_or(position);
            stopped = Some(Stopped {
                reason,
                position,
                project: a.session.as_ref().filter(|_| was).map(|s| s.snapshot()),
                message: result.err().or(fallback.map(String::from)),
            });
        };
        match event {
            Some(Event::Ended) => stop(&mut a, "ended", None),
            Some(Event::SectionDone) => stop(&mut a, "sectionDone", None),
            Some(Event::MicLost) => {
                let text = if a.engine.is_recording() {
                    "The microphone was disconnected. What you recorded until then is saved."
                } else {
                    "The microphone was disconnected."
                };
                stop(&mut a, "micLost", Some(text));
                let _ = a.engine.open(None);
            }
            Some(Event::OutputLost) => {
                stop(&mut a, "outputLost", Some("The speakers or headphones were disconnected."));
                let _ = a.listen();
            }
            None => {}
        }
        drop(a);
        if let Some(s) = stopped {
            let _ = app.emit("stopped", s);
        }
    }
}

/// Follows microphones being plugged in and the volume changing in System
/// Settings.
fn watch_devices(app: AppHandle, shared: Shared) {
    let mut last: Option<Devices> = None;
    let mut list_at = Instant::now() - Duration::from_secs(9);
    loop {
        std::thread::sleep(Duration::from_millis(400));
        if !shared.lock().engine.is_open() {
            last = None;
            continue;
        }
        let now = match &last {
            Some(known) if list_at.elapsed() < Duration::from_secs(2) => {
                let current = shared.lock().engine.device().map(String::from);
                let volume = current.as_deref().and_then(input_volume);
                Devices { current, volume, ..known.clone() }
            }
            _ => {
                list_at = Instant::now();
                {
                    let mut a = shared.lock();
                    if a.engine.output_changed() {
                        let _ = a.listen();
                    }
                }
                devices(&shared)
            }
        };
        if last.as_ref() != Some(&now) {
            let _ = app.emit("devices", &now);
            last = Some(now);
        }
    }
}

fn menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    let item = |id: &str, text: &str, key: Option<&str>| MenuItem::with_id(app, id, text, true, key);
    let about = AboutMetadata { version: Some(env!("CARGO_PKG_VERSION").into()), ..Default::default() };
    MenuBuilder::new(app)
        .item(
            &SubmenuBuilder::new(app, "VoiceMe")
                .about(Some(about))
                .separator()
                .hide()
                .hide_others()
                .show_all()
                .separator()
                .quit()
                .build()?,
        )
        .item(
            &SubmenuBuilder::new(app, "File")
                .item(&item("new", "New Project…", Some("Cmd+N"))?)
                .item(&item("open", "Open Project…", Some("Cmd+O"))?)
                .separator()
                .item(&item("reveal", "Show Project in Finder", None)?)
                .item(&item("export", "Export…", Some("Cmd+E"))?)
                .separator()
                .close_window()
                .build()?,
        )
        .item(
            &SubmenuBuilder::new(app, "Edit")
                .item(&item("undo", "Undo", Some("Cmd+Z"))?)
                .item(&item("redo", "Redo", Some("Cmd+Shift+Z"))?)
                .separator()
                .cut()
                .copy()
                .paste()
                .select_all()
                .separator()
                .item(&item("edit", "Switch Between Record and Edit", Some("Cmd+Shift+E"))?)
                .separator()
                .item(&item("trim", "Trim to Selection", Some("Cmd+T"))?)
                .item(&item("split", "Split at Playhead", Some("Cmd+B"))?)
                .item(&item("cut", "Cut Selection Out of Video", Some("Cmd+Shift+X"))?)
                .item(&item("fade", "Fade", None)?)
                .item(&item("duplicate", "Duplicate Block", Some("Cmd+D"))?)
                .item(&item("pauses", "Remove Long Pauses", None)?)
                .item(&item("closeGaps", "Close All Gaps", None)?)
                .build()?,
        )
        .item(
            &SubmenuBuilder::new(app, "Record")
                .item(&item("record", "Start or Pause Recording", Some("Cmd+R"))?)
                .item(&item("preview", "Preview Last Recording", Some("Cmd+P"))?)
                .item(&item("newTake", "New Take", Some("Cmd+Shift+N"))?)
                .separator()
                .item(&item("monitor", "Monitor On or Off", Some("Cmd+Shift+M"))?)
                .item(&item("compare", "Original or Processed", Some("Cmd+Shift+P"))?)
                .build()?,
        )
        .item(&SubmenuBuilder::new(app, "Window").minimize().maximize().fullscreen().build()?)
        .build()
}

fn main() {
    let video: Arc<Mutex<Option<std::path::PathBuf>>> = Arc::default();
    let served = video.clone();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .register_asynchronous_uri_scheme_protocol("media", move |_, request, responder| {
            let path = served.lock().ok().and_then(|v| v.clone());
            // Reading a large file must not block the interface.
            tauri::async_runtime::spawn_blocking(move || {
                let range = request.headers().get("range").and_then(|r| r.to_str().ok());
                responder.respond(media::respond(path.as_deref().unwrap_or("".as_ref()), range));
            });
        })
        .setup(move |app| {
            let shared = Shared {
                app: Arc::new(Mutex::new(App::load(&app.path().app_data_dir()?))),
                cancel: Arc::new(AtomicBool::new(false)),
                video,
            };
            app.manage(shared.clone());
            app.set_menu(menu(app.handle())?)?;
            app.on_menu_event(|app, e| {
                let _ = app.emit("menu", e.id().0.as_str());
            });
            let (a, b) = (app.handle().clone(), app.handle().clone());
            let s = shared.clone();
            std::thread::Builder::new().name("voiceme-meters".into()).spawn(move || meters(a, s))?;
            std::thread::Builder::new().name("voiceme-devices".into()).spawn(move || watch_devices(b, shared))?;
            #[cfg(debug_assertions)]
            dev::remote(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { .. } = event {
                window.state::<Shared>().lock().close();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::boot,
            commands::create_project,
            commands::open_project,
            commands::close_project,
            commands::rename_project,
            commands::reveal_project,
            commands::forget_recent,
            commands::list_devices,
            commands::set_mic,
            commands::set_output,
            commands::set_input_volume,
            commands::set_monitor,
            commands::set_countdown,
            commands::set_processed,
            commands::set_chain,
            commands::set_video_mode,
            commands::set_mix,
            commands::watch_spectrum,
            commands::sample_noise,
            commands::save_preset,
            commands::delete_preset,
            commands::play,
            commands::stop,
            commands::record,
            commands::record_section,
            commands::finish_recording,
            commands::new_take,
            commands::select_take,
            commands::delete_take,
            commands::open_edit,
            commands::close_edit,
            commands::add_take,
            commands::move_clip,
            commands::resize_clip,
            commands::duplicate_clip,
            commands::set_clip,
            commands::close_gaps,
            commands::remove_pauses,
            commands::split,
            commands::trim,
            commands::delete_range,
            commands::cut,
            commands::fade,
            commands::undo,
            commands::redo,
            commands::peaks,
            commands::cancel,
            commands::open_mic_settings,
            export::export,
            export::export_folders,
            export::reveal,
        ])
        .build(tauri::generate_context!())
        .expect("VoiceMe could not start");
    app.run(|app, event| {
        if let RunEvent::Exit = event {
            app.state::<Shared>().lock().close();
        }
    });
}
