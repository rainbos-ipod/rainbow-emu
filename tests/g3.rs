//! Boots the 3G's stock 2.3 to its Language menu and its main menu, and checks that the touch wheel and the buttons
//! move through the menus; then plays a tone library's songs and checks what the I2S output recorded. Apple's
//! firmware is not in this repository, so the tests run only with RAINBOW_3G_FIRMWARE set to your own copy of
//! Firmware-2.2.3, and the second also needs RAINBOW_TONE_LIBRARY, a testlib image made with
//! `--tracks 100 --tone 441`. Each screen is saved under target/tmp/3g.

mod common;

use std::path::PathBuf;

use rainbow_emu::board::Model;
use rainbow_emu::devices::opto::Button;
use rainbow_emu::system::{Config, Stop, System};

/// A disk as a Windows-formatted 3G has it: the firmware partition holding `fw` and an empty FAT32 volume. 2.3 does
/// not get to its first screen on a disk without a partition table.
fn formatted_disk(fw: &str) -> Vec<u8> {
    rainbow_emu::disk::video_blocks(&std::fs::read(fw).unwrap(), 128 << 20, 512).unwrap()
}

fn boot(fw: &str, disk: Vec<u8>) -> System {
    let fw = std::fs::read(fw).unwrap();
    let mut sys = System::new(&Config::for_model(Model::G3), &fw, disk).unwrap();
    sys.ctx.quiet = true;
    sys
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

    /// Turns the wheel `steps` of its 96 a turn, one every 10 ms; 2.3 moves a row every six.
    fn turn(&mut self, steps: i32) {
        for _ in 0..steps.abs() {
            self.sys.board.turn_wheel(steps.signum());
            self.wait_ms(10);
        }
        self.wait_ms(500);
    }

    /// Saves the screen and returns a hash of its pixels.
    fn screen(&mut self, name: &str) -> u64 {
        let png = rainbow_emu::screenshot_png(&self.sys);
        std::fs::write(self.shots.join(format!("{:02}-{name}.png", self.n)), png).unwrap();
        self.n += 1;
        let (_, _, px) = self.sys.board.screen();
        px.iter().fold(0xcbf2_9ce4_8422_2325, |h, &p| (h ^ p as u64).wrapping_mul(0x100_0000_01b3))
    }

    /// The list row, counting from 0 below the title bar, that is highlighted.
    fn highlighted_row(&self) -> Option<usize> {
        let (w, _, px) = self.sys.board.screen();
        // Rows are 18 pixels tall from y = 18.
        (0..6).find(|r| px[(18 + r * 18 + 8) * w + 3] == 0)
    }
}

#[test]
fn stock_3g_firmware_boots_to_its_main_menu_and_follows_the_wheel_and_buttons() {
    let Some([fw]) = common::inputs([common::G3_FIRMWARE]) else { return };
    let shots = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("3g");
    std::fs::create_dir_all(&shots).unwrap();
    let mut sys = boot(&fw, formatted_disk(&fw));
    assert_eq!(sys.run(150_000_000, Some(200_000)), Stop::ScreenDrawn);
    let mut p = Player { sys, shots, n: 0 };

    let (w, h, _) = p.sys.board.screen();
    assert_eq!((w, h), (160, 128));
    let language = p.screen("language");
    assert_eq!(p.highlighted_row(), Some(0), "English");
    p.press(Button::Select);
    let main_menu = p.screen("main-menu");
    assert_eq!(p.highlighted_row(), Some(0), "Music");
    p.turn(12);
    assert_eq!(p.highlighted_row(), Some(2), "Settings");
    p.press(Button::Select);
    let settings = p.screen("settings");
    assert_eq!(p.highlighted_row(), Some(0), "About");
    p.press(Button::Menu);
    let back = p.screen("back");
    assert_eq!(p.highlighted_row(), Some(2), "Settings again");
    p.sys.board.set_hold(true);
    p.turn(6);
    assert_eq!(p.highlighted_row(), Some(2), "Hold keeps the wheel from moving the list");
    p.sys.board.set_hold(false);
    p.wait_ms(500);
    // After a pause the first row takes eight steps.
    p.turn(8);
    assert_eq!(p.highlighted_row(), Some(3), "Shuffle Songs once Hold is off");

    // Hashes of screens checked by eye against the saved PNGs, 2026-12-14: the Language menu with English
    // highlighted, the main menu titled "iPod" with Music highlighted, Settings with About highlighted, and the main
    // menu again with Settings highlighted.
    assert_eq!(
        [language, main_menu, settings, back],
        [0xaf00_508b_022c_d057, 0x05e8_2fa3_e1fc_ed5d, 0xddb8_47f3_ec23_a6e1, 0xb5db_e6de_dda9_408d],
        "screens changed; compare target/tmp/3g"
    );
    assert_eq!(p.sys.ctx.unimplemented_accesses().count(), 0);
}

#[test]
fn stock_3g_firmware_plays_a_tone_that_the_i2s_output_records() {
    let Some([fw, lib]) = common::inputs([common::G3_FIRMWARE, common::TONE_LIBRARY]) else { return };
    let shots = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("3g-tone");
    std::fs::create_dir_all(&shots).unwrap();
    let sys = boot(&fw, std::fs::read(lib).unwrap());
    let mut p = Player { sys, shots, n: 0 };

    p.wait_ms(3000);
    p.press(Button::Select);
    p.turn(18);
    assert_eq!(p.highlighted_row(), Some(3), "Shuffle Songs");
    p.sys.board.i2s.recording = Some(Vec::new());
    p.press(Button::Select);
    p.wait_ms(2000);
    p.screen("now-playing");

    let words = p.sys.board.i2s.recording.take().unwrap();
    let start = words.iter().position(|&w| w != 0).expect("the recording is silent");
    let tone = &words[start..];
    // Three seconds pass after the press; at least two of them are the tone.
    assert!(tone.len() >= 2 * 44_100, "only {} frames of tone", tone.len());
    assert!(tone.iter().all(|&w| w >> 16 == w & 0xffff), "the tone is the same in both channels");
    // 441 Hz is 100 frames a cycle, so 39,600 frames inside the first track are 396 whole cycles.
    let left: Vec<i32> = tone[..39_600].iter().map(|&w| w as i16 as i32).collect();
    let rising = left.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
    assert_eq!(rising, 396, "rising zero crossings in 396 cycles");
    assert_eq!(left.iter().map(|v| v.abs()).max().unwrap(), 16_384);
    assert_eq!(p.sys.ctx.unimplemented_accesses().count(), 0);
}
