//! Prints the level of each microphone for a moment. Nothing is saved.
use voiceme_engine::engine::*;
fn main() {
    for d in input_devices() {
        let mut e = Engine::new();
        let r = e.open(Some(&d.id));
        let mut top = -200f32;
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(33));
            top = top.max(e.tick().0.mic);
        }
        println!("{:40} volume {:?} peak {top:.1} dB {r:?}", d.name, input_volume(&d.id));
    }
}
