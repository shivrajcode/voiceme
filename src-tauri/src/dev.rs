//! Lets automated checks drive a development build. Not part of a release.
//!
//! With VOICEME_REMOTE=<folder>, every `<n>.js` that appears there runs in the
//! window. The script calls `done(value)`, which arrives as `<n>.json`.

use std::path::PathBuf;
use std::time::Duration;
use tauri::{AppHandle, Listener, Manager};

pub fn remote(app: AppHandle) {
    let Some(dir) = std::env::var_os("VOICEME_REMOTE").map(PathBuf::from) else { return };
    // Checks play into a loopback device, never through the user's speakers.
    if let Ok(name) = std::env::var("VOICEME_OUTPUT") {
        app.state::<crate::state::Shared>().lock().settings.output = Some(name);
    }
    // VOICEME_SIZE=1120x660 checks the layout at a given window size.
    if let Some((w, h)) = std::env::var("VOICEME_SIZE").ok().as_deref().and_then(|s| s.split_once('x')) {
        if let (Ok(w), Ok(h), Some(window)) = (w.parse::<f64>(), h.parse::<f64>(), app.get_webview_window("main")) {
            let _ = window.set_size(tauri::LogicalSize::new(w, h));
        }
    }
    let out = dir.clone();
    app.listen_any("remote", move |e| {
        let value: serde_json::Value = serde_json::from_str(e.payload()).unwrap_or_default();
        let name = value["id"].as_str().unwrap_or("x").to_string();
        let _ = std::fs::write(out.join(format!("{name}.tmp")), value["value"].to_string());
        let _ = std::fs::rename(out.join(format!("{name}.tmp")), out.join(format!("{name}.json")));
    });
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(50));
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = f.path();
            if path.extension().is_some_and(|e| e == "js") {
                let id = path.file_stem().unwrap().to_string_lossy().into_owned();
                let code = std::fs::read_to_string(&path).unwrap_or_default();
                let _ = std::fs::remove_file(&path);
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.eval(format!(
                        "(async () => {{ const done = value => window.__TAURI_INTERNALS__.invoke('plugin:event|emit', \
                         {{ event: 'remote', payload: {{ id: '{id}', value: value ?? null }} }}); \
                         try {{ {code} }} catch (e) {{ done('ERROR ' + e + (e?.stack ?? '')) }} }})()"
                    ));
                }
            }
        }
    });
}
