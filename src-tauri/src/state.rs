use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use voiceme_engine::dsp::params::{builtin_presets, ChainSettings};
use voiceme_engine::engine::Engine;
use voiceme_engine::project::{self, Session};

#[derive(Clone, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub chain: ChainSettings,
    #[serde(default)]
    pub builtin: bool,
}

/// What the app remembers between launches.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub mic: Option<String>,
    /// Headphones or speakers, or `None` for headphones when there are any.
    pub output: Option<String>,
    pub monitor: bool,
    /// Monitor with a shorter delay and weaker noise suppression.
    pub monitor_fast: bool,
    /// Seconds
    pub countdown: u32,
    pub presets: Vec<Preset>,
    pub recents: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        // Monitoring starts off: with speakers it would howl.
        Self { mic: None, output: None, monitor: false, monitor_fast: false, countdown: 3, presets: vec![], recents: vec![] }
    }
}

pub struct App {
    pub engine: Engine,
    pub session: Option<Session>,
    pub settings: Settings,
    pub file: PathBuf,
    pub processed: bool,
    /// The interface wants the spectrum for the equalizer.
    pub spectrum: bool,
    /// Waveform blocks of the current recording already sent.
    pub peaks_sent: usize,
}

impl App {
    pub fn load(dir: &Path) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let file = dir.join("settings.json");
        let mut settings: Settings = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        for p in &mut settings.presets {
            p.chain = p.chain.sanitized();
            p.builtin = false;
        }
        Self {
            engine: Engine::new(),
            session: None,
            settings,
            file,
            processed: true,
            spectrum: false,
            peaks_sent: 0,
        }
    }

    pub fn save_settings(&self) {
        if let Ok(text) = serde_json::to_string_pretty(&self.settings) {
            let _ = project::write_atomic(&self.file, &text);
        }
    }

    pub fn session(&mut self) -> Result<&mut Session, String> {
        self.session.as_mut().ok_or_else(|| "No project is open.".into())
    }

    pub fn presets(&self) -> Vec<Preset> {
        builtin_presets()
            .into_iter()
            .map(|(name, chain)| Preset { name: name.into(), chain, builtin: true })
            .chain(self.settings.presets.iter().cloned())
            .collect()
    }

    /// Opens the chosen microphone and output.
    pub fn listen(&mut self) -> Result<(), String> {
        self.engine.use_output(self.settings.output.as_deref());
        self.engine.open(self.settings.mic.as_deref())
    }

    pub fn remember(&mut self, dir: &Path) {
        self.settings.recents.retain(|d| d != dir);
        self.settings.recents.insert(0, dir.into());
        self.settings.recents.truncate(30);
        self.save_settings();
    }

    /// Ends a running recording and puts it into the project.
    pub fn finish_recording(&mut self) -> Result<(), String> {
        if !self.engine.is_recording() {
            return Ok(());
        }
        let done = self.engine.finish_recording();
        self.peaks_sent = 0;
        let session = self.session()?;
        match done {
            Ok(r) => {
                session.end_recording(r.as_ref())?;
                match r {
                    Some(r) if r.lost > 0 => Err(format!(
                        "The disk was too slow and {:.1} seconds were lost. Listen to this part again.",
                        project::seconds(r.lost)
                    )),
                    _ => Ok(()),
                }
            }
            Err(e) => {
                // The journal is still there, so opening again recovers the file.
                let dir = session.dir.clone();
                let (fresh, _) = Session::open(&dir)?;
                self.session = Some(fresh);
                Err(e)
            }
        }
    }

    pub fn close(&mut self) {
        let _ = self.finish_recording();
        self.engine.close();
        self.session = None;
    }
}

#[derive(Clone)]
pub struct Shared {
    pub app: Arc<Mutex<App>>,
    pub cancel: Arc<AtomicBool>,
    /// Folder and file the media protocol may read. Kept apart from `app`, so
    /// the player never waits for the audio engine.
    pub video: Arc<Mutex<Option<PathBuf>>>,
}

impl Shared {
    pub fn lock(&self) -> MutexGuard<'_, App> {
        self.app.lock().unwrap_or_else(|e| e.into_inner())
    }
}
