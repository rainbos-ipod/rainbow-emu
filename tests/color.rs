//! Boots the 4G Color's stock 1.2.1 on a blank disk to its Language menu and its main menu, and checks that the
//! wheel and buttons move through the menus and that screenshots are 220 by 176 in colour; then plays a tone
//! library's first song and checks what the I2S output recorded, and plays the same library with every song made
//! a 22.05 kHz WAV and checks the first song plays for as long as it lasts. Apple's firmware is not in this
//! repository, so the tests run only with RAINBOW_COLOR_FIRMWARE set to your own copy of Firmware-11.4.2.1, and the
//! tone tests also need RAINBOW_TONE_LIBRARY, a testlib image made with `--tracks 100 --tone 441`. Each screen is
//! saved under target/tmp/color.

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

/// Makes every song's WAV on `disk` a 22.05 kHz one of 1 s, as the library says it is: the rate in its header and
/// the data cut to its first 22,050 frames, which keep their 441-cycle sine. Returns how many it changed.
fn wavs_at_22_khz(disk: &mut [u8]) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i + 44 <= disk.len() {
        let h = &mut disk[i..i + 44];
        if &h[..4] == b"RIFF" && &h[8..16] == b"WAVEfmt " && h[24..28] == 44_100u32.to_le_bytes() {
            h[4..8].copy_from_slice(&(36 + 88_200u32).to_le_bytes());
            h[24..28].copy_from_slice(&22_050u32.to_le_bytes());
            h[28..32].copy_from_slice(&88_200u32.to_le_bytes());
            h[40..44].copy_from_slice(&88_200u32.to_le_bytes());
            n += 1;
        }
        i += 512;
    }
    n
}

/// 1.2.1 sends a 22.05 kHz file to the I2S as it is and sets the codec's R8 to 22.05 kHz (ticket 0264). The first
/// song, 22,050 frames, must play for its own second, not half of it, and its WAV must say 22.05 kHz.
#[test]
fn stock_4g_color_firmware_plays_a_22_khz_song_for_its_own_length() {
    let Some([fw, lib]) = common::inputs([common::COLOR_FIRMWARE, common::TONE_LIBRARY]) else { return };
    let shots = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("color-22khz");
    std::fs::create_dir_all(&shots).unwrap();
    let mut disk = std::fs::read(lib).unwrap();
    assert_eq!(wavs_at_22_khz(&mut disk), 100);
    let mut p = Player { sys: boot(&fw, disk), shots, n: 0 };

    p.wait_ms(12_000);
    p.press(Button::Select);
    p.press(Button::Select);
    p.turn(14);
    p.turn(5);
    assert_eq!(p.highlighted_row(), Some(3), "Songs");
    p.press(Button::Select);
    p.sys.board.i2s.recording = Some(Vec::new());
    // Press Select and note, every 10 ms of virtual time, how many frames have played.
    let mut played = Vec::new();
    for step in 0..250 {
        p.sys.board.set_button(Button::Select, step < 10);
        p.wait_ms(10);
        played.push((p.sys.ctx.now_us(), p.sys.board.i2s.recording.as_ref().unwrap().len()));
    }
    p.screen("now-playing");

    let words = p.sys.board.i2s.recording.as_ref().unwrap();
    let start = words.iter().position(|&w| w != 0).expect("the recording is silent");
    // The first song is its tone up to the first silence between songs; the WAV early stop drops a few hundred frames.
    let len = words[start..].windows(64).position(|w| w.iter().all(|&f| f == 0)).expect("the first song never ends");
    assert!((21_000..=22_050).contains(&len), "the first song is {len} frames");
    let left: Vec<i32> = words[start..start + 20_000].iter().map(|&w| w as i16 as i32).collect();
    assert_eq!(left.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count(), 200, "100 frames a cycle, as in the file");

    // When the song's first and last frames played, to 10 ms.
    let at = |frame: usize| played.iter().find(|&&(_, n)| n > frame).expect("the song is still playing").0;
    let us = at(start + len - 1) - at(start);
    let expected = len as u64 * 1_000_000 / 22_050;
    assert!(us.abs_diff(expected) <= 20_000, "{len} frames played in {us} us, not {expected}");
    assert_eq!(p.sys.board.i2s.recording_rate(start), 22_050);
    let wav = p.sys.board.i2s.recording_wav(start).unwrap();
    assert_eq!(wav[24..28], 22_050u32.to_le_bytes());
    only_known_gaps(&p.sys);
}
