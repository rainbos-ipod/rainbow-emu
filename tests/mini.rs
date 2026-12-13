//! Boots the mini 2G's stock 1.4.1 on a blank disk to its Language menu and its main menu, and checks that the
//! wheel and buttons move through the menus; then plays a tone library's first song and checks what the I2S
//! output recorded. Apple's firmware is not in this repository, so the tests run only with RAINBOW_MINI2G_FIRMWARE
//! set to your own copy of Firmware-7.2.6.1, and the second also needs RAINBOW_TONE_LIBRARY, a testlib image made
//! with `--tracks 100 --tone 441`. Each screen is saved under target/tmp/mini.

mod common;

use std::path::PathBuf;

use rainbow_emu::board::Model;
use rainbow_emu::devices::opto::Button;
use rainbow_emu::system::{Config, Stop, System};

fn boot(fw: &str, disk: Vec<u8>) -> System {
    let fw = std::fs::read(fw).unwrap();
    let mut sys = System::new(&Config::for_model(Model::Mini2g), &fw, disk).unwrap();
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

    fn turn(&mut self, clicks: i32) {
        for _ in 0..clicks.abs() {
            self.sys.board.turn_wheel(clicks.signum());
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
        // Rows are 18 pixels tall from y = 20, as on the 4G mono.
        (0..5).find(|r| px[(20 + r * 18 + 8) * w + 3] == 0)
    }
}

#[test]
fn stock_mini_2g_firmware_boots_to_its_main_menu_and_follows_the_wheel_and_buttons() {
    let Some([fw]) = common::inputs([common::MINI2G_FIRMWARE]) else { return };
    let shots = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mini");
    std::fs::create_dir_all(&shots).unwrap();
    let mut sys = boot(&fw, vec![0; 64 << 20]);
    assert_eq!(sys.run(150_000_000, Some(200_000)), Stop::ScreenDrawn);
    let mut p = Player { sys, shots, n: 0 };

    let (w, h, _) = p.sys.board.screen();
    assert_eq!((w, h), (138, 110));
    let language = p.screen("language");
    assert_eq!(p.highlighted_row(), Some(0), "English");
    p.press(Button::Select);
    let main_menu = p.screen("main-menu");
    assert_eq!(p.highlighted_row(), Some(0), "Music");
    // The first four positions after boot do nothing; then five move a row.
    p.turn(14);
    assert_eq!(p.highlighted_row(), Some(2), "Settings");
    p.press(Button::Select);
    let settings = p.screen("settings");
    assert_eq!(p.highlighted_row(), Some(0), "About");
    p.press(Button::Menu);
    let back = p.screen("back");
    assert_eq!(p.highlighted_row(), Some(2), "Settings again");

    // Hashes of screens checked by eye against the saved PNGs, 2026-12-13: the Language menu with English
    // highlighted, the main menu titled "iPod mini" with Music highlighted, Settings with About highlighted, and the
    // main menu again with Settings highlighted.
    assert_eq!(
        [language, main_menu, settings, back],
        [0xdae0_6e4b_bdca_5d6a, 0x17ed_9bef_fc1f_8983, 0x6cfc_f0bf_2a20_458e, 0x81ac_ed63_24d5_c61f],
        "screens changed; compare target/tmp/mini"
    );
    assert_eq!(p.sys.ctx.unimplemented_accesses().count(), 0);
}

#[test]
fn stock_mini_2g_firmware_plays_a_tone_that_the_i2s_output_records() {
    let Some([fw, lib]) = common::inputs([common::MINI2G_FIRMWARE, common::TONE_LIBRARY]) else { return };
    let shots = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mini-tone");
    std::fs::create_dir_all(&shots).unwrap();
    let sys = boot(&fw, std::fs::read(lib).unwrap());
    let mut p = Player { sys, shots, n: 0 };

    p.wait_ms(10_000);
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
    // 1.4.1 mutes the WM8711's headphones at boot, writing R2 with both channels' bit, and sets the first-boot
    // volume, 0x58 (-33 dB), to both as the song starts.
    let codec = p.sys.board.codec.borrow();
    let gain: Vec<(u8, u16)> = codec.writes.iter().filter(|w| w.register == 2 || w.register == 3).map(|w| (w.register, w.value)).collect();
    assert_eq!(gain, [(2, 0x180), (2, 0x1d8)]);
    assert_eq!(codec.headphone(), 0x0058_0058);
    drop(codec);
    assert_eq!(p.sys.ctx.unimplemented_accesses().count(), 0);
}
