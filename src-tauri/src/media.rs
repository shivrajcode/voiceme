//! Serves the open project's video to the player in small pieces, so a long
//! video never has to be loaded whole.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use tauri::http::{header, Response, StatusCode};

const MAX: u64 = 4 << 20;

/// Parses `bytes=a-b`, `bytes=a-` and `bytes=-n`.
fn range(text: &str, len: u64) -> Option<(u64, u64)> {
    let (a, b) = text.trim().strip_prefix("bytes=")?.split(',').next()?.split_once('-')?;
    let (a, b) = (a.trim(), b.trim());
    let (from, to) = if a.is_empty() {
        (len.saturating_sub(b.parse().ok()?), len.checked_sub(1)?)
    } else {
        (a.parse().ok()?, if b.is_empty() { u64::MAX } else { b.parse().ok()? })
    };
    let to = to.min(len.checked_sub(1)?).min(from.saturating_add(MAX - 1));
    (from <= to).then_some((from, to))
}

fn kind(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("mov" | "qt") => "video/quicktime",
        Some("m4v") => "video/x-m4v",
        _ => "video/mp4",
    }
}

fn empty(status: StatusCode) -> Response<Vec<u8>> {
    let mut r = Response::new(Vec::new());
    *r.status_mut() = status;
    r
}

pub fn respond(path: &Path, wanted: Option<&str>) -> Response<Vec<u8>> {
    let Ok(mut file) = File::open(path) else { return empty(StatusCode::NOT_FOUND) };
    let len = file.metadata().map_or(0, |m| m.len());
    let Some((from, to)) = range(wanted.unwrap_or("bytes=0-"), len) else {
        return empty(StatusCode::RANGE_NOT_SATISFIABLE);
    };
    let mut body = Vec::with_capacity((to - from + 1) as usize);
    let read = file
        .seek(SeekFrom::Start(from))
        .and_then(|_| file.take(to - from + 1).read_to_end(&mut body));
    if read.is_err() {
        return empty(StatusCode::INTERNAL_SERVER_ERROR);
    }
    Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_TYPE, kind(path))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, body.len())
        .header(header::CONTENT_RANGE, format!("bytes {from}-{to}/{len}"))
        .body(body)
        .unwrap_or_else(|_| empty(StatusCode::INTERNAL_SERVER_ERROR))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(range("bytes=0-1", 100), Some((0, 1)));
        assert_eq!(range("bytes=90-", 100), Some((90, 99)));
        assert_eq!(range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(range("bytes=0-", MAX * 3), Some((0, MAX - 1)));
        assert_eq!(range("bytes=100-", 100), None);
        assert_eq!(range("bytes=5-2", 100), None);
        assert_eq!(range("bytes=0-", 0), None);
        assert_eq!(range("lines=0-1", 100), None);
    }
}
