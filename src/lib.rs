//! rainbow-emu: a deterministic emulator for the iPod 4th generation (mono) and
//! the iPod mini 2nd generation.
//!
//! The PP5020 and its devices follow [clicky](https://github.com/daniel5151/clicky),
//! which is the reference for how the hardware behaves. Unlike clicky, everything
//! runs on one thread against a cycle-counted clock.

pub mod board;
pub mod ctx;
pub mod devices;
pub mod gdb;
pub mod hle;
pub mod png;
pub mod runner;
pub mod script;
pub mod system;
pub mod wav;

/// The panel as a PNG, scaled from 2-bit levels to 8-bit grey.
pub fn screenshot_png(sys: &system::System) -> Vec<u8> {
    let (w, h, px) = sys.board.screen();
    let grey: Vec<u8> = px.iter().map(|p| [0x00, 0x68, 0xb8, 0xff][*p as usize]).collect();
    png::encode_grey(w, h, &grey)
}
