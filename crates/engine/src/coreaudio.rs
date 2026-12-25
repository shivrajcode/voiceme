//! The few CoreAudio settings that cpal does not offer: the Mac's own input
//! volume (System Settings > Sound > Input) and exact device delays.

use objc2_core_foundation::CFString;
use std::ffi::c_void;
use std::ptr;

type ObjectId = u32;

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectHasProperty(id: ObjectId, a: *const Address) -> u8;
    fn AudioObjectIsPropertySettable(id: ObjectId, a: *const Address, out: *mut u8) -> i32;
    fn AudioObjectGetPropertyData(
        id: ObjectId, a: *const Address, qsize: u32, q: *const c_void, size: *mut u32, out: *mut c_void,
    ) -> i32;
    fn AudioObjectSetPropertyData(
        id: ObjectId, a: *const Address, qsize: u32, q: *const c_void, size: u32, data: *const c_void,
    ) -> i32;
}

const fn code(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

const SYSTEM: ObjectId = 1;
const GLOBAL: u32 = code(b"glob");
const INPUT: u32 = code(b"inpt");
const OUTPUT: u32 = code(b"outp");
const LATENCY: u32 = code(b"ltnc");
const STREAMS: u32 = code(b"stm#");
const VOLUME: u32 = code(b"volm");
const UID_TO_DEVICE: u32 = code(b"uidd");
const TRANSPORT: u32 = code(b"tran");
const VIRTUAL: u32 = code(b"virt");

fn device(uid: &str) -> Option<ObjectId> {
    let uid = CFString::from_str(uid);
    let uid_ptr: *const CFString = &*uid;
    let address = Address { selector: UID_TO_DEVICE, scope: GLOBAL, element: 0 };
    let mut id: ObjectId = 0;
    let mut size = size_of::<ObjectId>() as u32;
    // SAFETY: the qualifier is a valid CFStringRef for the whole call, and
    // `id` has room for the one AudioObjectID that is returned.
    let status = unsafe {
        AudioObjectGetPropertyData(
            SYSTEM, &address,
            size_of::<*const CFString>() as u32, (&raw const uid_ptr).cast(),
            &mut size, (&raw mut id).cast(),
        )
    };
    (status == 0 && id != 0).then_some(id)
}

/// Some devices have one main volume, others one per channel.
fn controls(id: ObjectId) -> Vec<Address> {
    let settable = |element: u32| {
        let a = Address { selector: VOLUME, scope: INPUT, element };
        let mut yes = 0u8;
        // SAFETY: plain queries with a valid address and output pointer.
        let ok = unsafe {
            AudioObjectHasProperty(id, &a) != 0 && AudioObjectIsPropertySettable(id, &a, &mut yes) == 0
        };
        (ok && yes != 0).then_some(a)
    };
    match settable(0) {
        Some(main) => vec![main],
        None => (1..=2).filter_map(settable).collect(),
    }
}

/// Input volume from 0 to 1, or `None` when the device has no such control.
pub fn get(uid: &str) -> Option<f32> {
    let id = device(uid)?;
    let address = controls(id).into_iter().next()?;
    let mut value = 0f32;
    let mut size = size_of::<f32>() as u32;
    // SAFETY: the property is a Float32 and `value` has room for it.
    let status = unsafe {
        AudioObjectGetPropertyData(id, &address, 0, ptr::null(), &mut size, (&raw mut value).cast())
    };
    (status == 0).then_some(value.clamp(0.0, 1.0))
}

pub fn set(uid: &str, volume: f32) -> bool {
    let Some(id) = device(uid) else { return false };
    let volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { return false };
    let controls = controls(id);
    !controls.is_empty()
        && controls.iter().all(|a| {
            // SAFETY: the property is a settable Float32, checked in `controls`.
            unsafe {
                AudioObjectSetPropertyData(
                    id, a, 0, ptr::null(), size_of::<f32>() as u32, (&raw const volume).cast(),
                ) == 0
            }
        })
}

/// Reads as many `u32` values as the property has, up to `N`.
fn numbers<const N: usize>(id: ObjectId, selector: u32, scope: u32) -> Option<[u32; N]> {
    let address = Address { selector, scope, element: 0 };
    let mut out = [0u32; N];
    let mut size = size_of_val(&out) as u32;
    // SAFETY: `size` is the size of `out` in bytes.
    let status = unsafe {
        AudioObjectGetPropertyData(id, &address, 0, ptr::null(), &mut size, out.as_mut_ptr().cast())
    };
    (status == 0 && size >= 4).then_some(out)
}

/// True for devices that only exist in software, such as BlackHole.
pub fn is_virtual(uid: &str) -> bool {
    device(uid).and_then(|id| numbers::<1>(id, TRANSPORT, GLOBAL)).is_some_and(|v| v[0] == VIRTUAL)
}

/// Frames between the device's timestamps and the real sound in the air, at the
/// device's sample rate. Built-in Mac microphones and speakers report up to
/// 30 ms here because of their own processing, so this must not be ignored.
pub fn latency(uid: &str, input: bool) -> u32 {
    let Some(id) = device(uid) else { return 0 };
    let scope = if input { INPUT } else { OUTPUT };
    let own = numbers::<1>(id, LATENCY, scope).map_or(0, |v| v[0]);
    let stream = numbers::<16>(id, STREAMS, scope)
        .and_then(|streams| numbers::<1>(streams[0], LATENCY, GLOBAL))
        .map_or(0, |v| v[0]);
    // More than a second would be a driver error.
    let total = own.saturating_add(stream);
    if total > 48_000 { 0 } else { total }
}
