//! Runs the two helper programs that ship next to the app.

use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub const CANCELLED: &str = "cancelled";

fn path(name: &str) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let path = exe.with_file_name(name);
    if path.exists() { Ok(path) } else { Err(format!("A part of VoiceMe is missing ({name}). Reinstall the app.")) }
}

/// Runs a helper and returns the last line it printed that is not progress.
pub fn run(
    name: &str, args: &[&std::ffi::OsStr], cancel: &AtomicBool, mut progress: impl FnMut(f32),
) -> Result<String, String> {
    let mut child = Command::new(path(name)?)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stderr = child.stderr.take().unwrap();
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let stdout = child.stdout.take().unwrap();
    let mut answer = String::new();
    // Lines arrive several times a second while a helper works, so checking
    // here is quick enough to stop it.
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if cancel.load(Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CANCELLED.into());
        }
        match line.strip_prefix("progress ").and_then(|p| p.parse().ok()) {
            Some(p) => progress(p),
            None if !line.trim().is_empty() => answer = line,
            None => {}
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let text = errors.join().unwrap_or_default();
    if status.success() {
        Ok(answer)
    } else {
        Err(text.lines().last().unwrap_or("The helper program failed.").trim().to_string())
    }
}
