//! Boots the 4G Color's stock 1.2.1 on a blank disk to its Language menu and its main menu, and checks that the
//! wheel and buttons move through the menus and that screenshots are 220 by 176 in colour; then plays a tone
//! library's first song and checks what the I2S output recorded. Apple's firmware is not in this repository, so the
//! tests run only with RAINBOW_COLOR_FIRMWARE set to your own copy of Firmware-11.4.2.1, and the second also needs
//! RAINBOW_TONE_LIBRARY, a testlib image made with `--tracks 100 --tone 441`. Each screen is saved under
//! target/tmp/color.

mod common;

use std::path::PathBuf;

use rainbow_emu::board::Model;
use rainbow_emu::devices::opto::Button;
use rainbow_emu::system::{Config, Stop, System};

fn boot(fw: &str, disk: Vec<u8>) -> System {
    let fw = std::fs::read(fw).unwrap();
    let mut sys = System::new(&Config::for_model(Model::Color4g), &fw, disk).unwrap();
    sys.ctx.quiet = true;
    sys
}

/// The accesses 1.2.1 makes that rainbow-emu does not model: an I2C device at 0x2a that the 4G mono does not have.
/// The firmware gets no acknowledgement and carries on.
fn only_known_gaps(sys: &System) {
    let gaps: Vec<_> = sys.ctx.unimplemented_accesses().filter(|(dev, addr, _)| (*dev, *addr) != ("i2c: no device", 0x2a)).collect();
    assert!(gaps.is_empty(), "unmodelled accesses: {gaps:?}");
}

struct Player {
    sys: System,
    shots: PathBuf,
    n: usize,
}

impl Player {
    fn wait_ms(&mut self, ms: u64) {
        self.sys.run_for_us(ms * 1000).unwrap();
    }

    fn press(&mut self, b: Button) {
        self.sys.board.set_button(b, true);
        self.wait_ms(100);
        self.sys.board.set_button(b, false);
        self.wait_ms(900);
    }

    fn turn(&mut self, clicks: i32) {
        for _ in 0..clicks.abs() {
            self.sys.board.turn_wheel(clicks.signum());
            self.wait_ms(10);
        }
        self.wait_ms(500);
    }

    /// Saves the screen and returns a hash of its colours.
    fn screen(&mut self, name: &str) -> u64 {
        let png = rainbow_emu::screenshot_png(&self.sys);
        std::fs::write(self.shots.join(format!("{:02}-{name}.png", self.n)), png).unwrap();
        self.n += 1;
        let (_, _, rgb) = self.sys.board.screen_rgb().unwrap();
        rgb.iter().fold(0xcbf2_9ce4_8422_2325, |h, &p| (h ^ p as u64).wrapping_mul(0x100_0000_01b3))
    }

    /// The list row, counting from 0 below the title bar, that the blue highlight covers.
    fn highlighted_row(&self) -> Option<usize> {
        let (w, _, rgb) = self.sys.board.screen_rgb().unwrap();
        // Rows are 22 pixels tall from y = 22.
        (0..7).find(|r| {
            let p = &rgb[((22 + r * 22 + 11) * w + 3) * 3..][..3];
            p[2] as i32 > p[0] as i32 + 60
        })
    }
}

#[test]
fn stock_4g_color_firmware_boots_to_its_main_menu_in_colour_and_follows_the_wheel_and_buttons() {
    let Some([fw]) = common::inputs([common::COLOR_FIRMWARE]) else { return };
    let shots = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("color");
    std::fs::create_dir_all(&shots).unwrap();
    let mut sys = boot(&fw, vec![0; 64 << 20]);
    // A frame goes in two blocks, each started on a change of the frame signal 8.3 ms apart, so quiet means
    // longer than that.
    assert_eq!(sys.run(150_000_000, Some(2_000_000)), Stop::ScreenDrawn);
    let mut p = Player { sys, shots, n: 0 };

    let (w, h, rgb) = p.sys.board.screen_rgb().unwrap();
    assert_eq!((w, h, rgb.len()), (220, 176, 220 * 176 * 3));
    assert_eq!(&rgb[(100 * w + 100) * 3..][..3], [255, 255, 255], "white list background");
    let language = p.screen("language");
    assert_eq!(p.highlighted_row(), Some(0), "English");
    p.press(Button::Select);
    let main_menu = p.screen("main-menu");
    assert_eq!(p.highlighted_row(), Some(0), "Music");
    // The first four positions after boot do nothing; then five move a row.
    p.turn(14);
    assert_eq!(p.highlighted_row(), Some(2), "Extras");
    p.press(Button::Select);
    let extras = p.screen("extras");
    assert_eq!(p.highlighted_row(), Some(0), "Clock");
    p.press(Button::Menu);
    let back = p.screen("back");
    assert_eq!(p.highlighted_row(), Some(2), "Extras again");

    // Hashes of screens checked by eye against the saved PNGs, 2026-12-14: the Language menu with English
    // highlighted in blue and a blue scroll bar, the main menu titled "iPod" with Music highlighted, Extras with
    // Clock highlighted, and the main menu again with Extras highlighted; a green battery in each title bar.
    assert_eq!(
        [language, main_menu, extras, back],
        [0xa54d_e0d1_c3e3_6941, 0xcece_4980_cac7_d23b, 0x752f_b4c4_9e4f_0b6e, 0x69b0_f8ca_4f2a_259c],
        "screens changed; compare target/tmp/color"
    );
    only_known_gaps(&p.sys);
}

#[test]
fn stock_4g_color_firmware_plays_a_tone_that_the_i2s_output_records() {
    let Some([fw, lib]) = common::inputs([common::COLOR_FIRMWARE, common::TONE_LIBRARY]) else { return };
    let shots = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("color-tone");
    std::fs::create_dir_all(&shots).unwrap();
    let sys = boot(&fw, std::fs::read(lib).unwrap());
    let mut p = Player { sys, shots, n: 0 };

    p.wait_ms(12_000);
    p.press(Button::Select);
    p.press(Button::Select);
    p.turn(14);
    p.turn(5);
    assert_eq!(p.highlighted_row(), Some(3), "Songs");
    p.press(Button::Select);
    p.sys.board.i2s.recording = Some(Vec::new());
    p.press(Button::Select);
    p.wait_ms(2000);
    p.screen("now-playing");

    let words = p.sys.board.i2s.recording.take().unwrap();
    let start = words.iter().position(|&w| w != 0).expect("the recording is silent");
    let tone = &words[start..];
    // Three seconds pass after the press; at least two of them are the tone.
    assert!(tone.len() >= 2 * 44_100, "only {} frames of tone", tone.len());
    // A FIFO word is a frame: the left sample in the low half, the right in the high.
    assert!(tone.iter().all(|&w| w >> 16 == w & 0xffff), "the tone is the same in both channels");
    // 441 Hz is 100 frames a cycle, so 39,600 frames inside the first track are 396 whole cycles.
    let left: Vec<i32> = tone[..39_600].iter().map(|&w| w as i16 as i32).collect();
    let rising = left.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
    assert_eq!(rising, 396, "rising zero crossings in 396 cycles");
    assert_eq!(left.iter().map(|v| v.abs()).max().unwrap(), 16_384);
    only_known_gaps(&p.sys);
}
