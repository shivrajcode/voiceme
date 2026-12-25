//! Asks macOS for permission to use the microphone.

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
use std::sync::mpsc;

/// True once allowed. Shows the system question the first time and waits for
/// the answer, so never call this on the main thread.
pub fn microphone() -> bool {
    // SAFETY: a constant string provided by the framework.
    let Some(audio) = (unsafe { AVMediaTypeAudio }) else { return false };
    // SAFETY: may be called from any thread.
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) };
    match status {
        AVAuthorizationStatus::Authorized => true,
        AVAuthorizationStatus::NotDetermined => {
            let (tx, rx) = mpsc::channel();
            let answer = RcBlock::new(move |ok: Bool| {
                let _ = tx.send(ok.as_bool());
            });
            // SAFETY: the block only sends on a channel, and is copied by the callee.
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &answer) };
            rx.recv().unwrap_or(false)
        }
        _ => false,
    }
}
