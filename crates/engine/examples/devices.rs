//! Lists the microphones and outputs that the app offers. `*` is the default.
//! In a debug build, VOICEME_VIRTUAL=1 also lists devices such as BlackHole.
use voiceme_engine::engine::{input_devices, output_devices};

fn main() {
    let star = |d| if d { "*" } else { "" };
    for d in input_devices() {
        println!("in   {}{} [{}] {}", d.name, star(d.is_default), d.kind, d.id);
    }
    for d in output_devices() {
        println!("out  {}{} [{}] {}", d.name, star(d.is_default), d.kind, d.id);
    }
}
