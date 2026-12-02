//! Boots stock firmware to its first screen. Apple's firmware is not part of
//! this repository: set RAINBOW_FIRMWARE to a firmware partition image such as
//! Firmware-4.3.1.1 to run this test.

use std::io::Write;
use std::sync::{Arc, Mutex};

use rainbow_emu::board::Trace;
use rainbow_emu::system::{Config, Stop, System};

#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn boot(fw: &[u8]) -> (Stop, Vec<u8>, Vec<u8>, usize) {
    let mut sys = System::new(&Config::default(), fw, vec![0; 64 << 20]).unwrap();
    sys.ctx.quiet = true;
    let sink = Sink::default();
    sys.board.trace = Some(Trace { out: Box::new(sink.clone()), limit: u64::MAX, count: 0 });
    let stop = sys.run(150_000_000, Some(200_000));
    let trace = sink.0.lock().unwrap().clone();
    let unimplemented = sys.ctx.unimplemented_accesses().count();
    (stop, trace, rainbow_emu::screenshot_png(&sys), unimplemented)
}

#[test]
fn stock_firmware_draws_its_first_screen_the_same_way_twice() {
    let Ok(path) = std::env::var("RAINBOW_FIRMWARE") else {
        eprintln!("skipped: set RAINBOW_FIRMWARE to run");
        return;
    };
    let fw = std::fs::read(path).unwrap();
    let (stop, trace, screen, unimplemented) = boot(&fw);
    assert_eq!(stop, Stop::ScreenDrawn);
    assert_eq!(unimplemented, 0);
    let (_, trace2, screen2, _) = boot(&fw);
    assert!(trace == trace2, "two runs produced different traces");
    assert!(screen == screen2, "two runs produced different screens");
}
