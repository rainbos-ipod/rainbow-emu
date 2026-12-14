//! Boots the Video's stock 1.3 on both of its boards, the 5.5G with 2048-byte disk blocks and the 5G with 512-byte
//! ones, to the Language menu and the main menu, which it draws through the BCM2722, and checks that the wheel and
//! buttons move through the menus and that screenshots are 320 by 240 in colour; then plays a tone library's first
//! song on each and checks what the I2S output recorded and the WM8758's headphone gain. Apple's firmware is not in
//! this repository, so the tests run only with RAINBOW_VIDEO_FIRMWARE (Firmware-25.6.3, the 5.5G's) or
//! RAINBOW_VIDEO5G_FIRMWARE (Firmware-13.6.3, the 5G's) set to your own copy, and the tone tests also need
//! RAINBOW_TONE_LIBRARY, a testlib image made with `--tracks 100 --tone 441`, which `disk::for_video` fits to each
//! board. Each screen is saved under target/tmp/video, video-5g and their -tone folders.

mod common;

use std::path::PathBuf;

use rainbow_emu::board::Model;
use rainbow_emu::devices::opto::Button;
use rainbow_emu::system::{Config, Stop, System};

fn boot(model: Model, fw: &[u8], disk: Vec<u8>) -> System {
    let mut sys = System::new(&Config::for_model(model), fw, disk).unwrap();
    sys.ctx.quiet = true;
    sys
}

fn only_known_gaps(sys: &System) {
    let gaps: Vec<_> = sys.ctx.unimplemented_accesses().collect();
    assert!(gaps.is_empty(), "unmodelled accesses: {gaps:?}");
}

struct Player {
    sys: System,
    shots: PathBuf,
    n: usize,
}

impl Player {
    fn new(sys: System, dir: &str) -> Player {
        let shots = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(dir);
        std::fs::create_dir_all(&shots).unwrap();
        Player { sys, shots, n: 0 }
    }

    fn wait_ms(&mut self, ms: u64) {
        self.sys.run_for_us(ms * 1000).unwrap();
    }

    fn press(&mut self, b: Button) {
        self.sys.board.set_button(b, true);
        self.wait_ms(100);
        self.sys.board.set_button(b, false);
        self.wait_ms(1400);
    }

    fn turn(&mut self, clicks: i32) {
        for _ in 0..clicks.abs() {
            self.sys.board.turn_wheel(clicks.signum());
            self.wait_ms(10);
        }
        self.wait_ms(700);
    }

    /// Saves the screen and returns a hash of its colours.
    fn screen(&mut self, name: &str) -> u64 {
        let png = rainbow_emu::screenshot_png(&self.sys);
        std::fs::write(self.shots.join(format!("{:02}-{name}.png", self.n)), png).unwrap();
        self.n += 1;
        let (_, _, rgb) = self.sys.board.screen_rgb().unwrap();
        rgb.iter().fold(0xcbf2_9ce4_8422_2325, |h, &p| (h ^ p as u64).wrapping_mul(0x100_0000_01b3))
    }

    fn px(&self, x: usize, y: usize) -> [u8; 3] {
        let (w, _, rgb) = self.sys.board.screen_rgb().unwrap();
        rgb[3 * (y * w + x)..][..3].try_into().unwrap()
    }

    /// The list row, counting from 0 below the title bar, that the blue highlight covers.
    fn highlighted_row(&self) -> Option<usize> {
        // Rows are 24 pixels tall from y = 24.
        (0..9).find(|r| {
            let [red, _, blue] = self.px(3, 24 + r * 24 + 12);
            blue as i32 > red as i32 + 60
        })
    }
}

/// Boots to the Language menu, opens the main menu, turns to Extras, opens it and goes back. Returns the hashes
/// of the four screens.
fn menus(model: Model, fw: &str, dir: &str) -> [u64; 4] {
    let fw = std::fs::read(fw).unwrap();
    let disk = rainbow_emu::disk::video_blocks(&fw, 256 << 20, model.disk_block().unwrap()).unwrap();
    let mut sys = boot(model, &fw, disk);
    assert_eq!(sys.run(400_000_000, Some(5_000_000)), Stop::ScreenDrawn);
    let bcm = &sys.board.bcm;
    assert!(bcm.booted(), "1.3 started the chip's program");
    assert_eq!(bcm.counts.surfaces, 2, "a front and a back buffer");
    assert!(bcm.counts.presents >= 1);
    assert!(bcm.log.iter().any(|c| c.starts_with("set_vll_dir")), "general commands: {:?}", bcm.log);
    let mut p = Player::new(sys, dir);

    let (w, h, rgb) = p.sys.board.screen_rgb().unwrap();
    assert_eq!((w, h, rgb.len()), (320, 240, 320 * 240 * 3));
    let [r, g, b] = p.px(60, 4);
    assert!(r > 0xb0 && g > 0xb0 && b > 0xb0, "a grey title bar: {:?}", (r, g, b));
    assert_eq!(p.px(250, 100), [0xff; 3], "a white list");
    let language = p.screen("language");
    assert_eq!(p.highlighted_row(), Some(0), "English");
    p.press(Button::Select);
    let main_menu = p.screen("main-menu");
    assert_eq!(p.highlighted_row(), Some(0), "Music");
    // The first four positions after boot do nothing; then five move a row.
    p.turn(14);
    assert_eq!(p.highlighted_row(), Some(2), "Videos");
    p.turn(5);
    assert_eq!(p.highlighted_row(), Some(3), "Extras");
    p.press(Button::Select);
    let extras = p.screen("extras");
    assert_eq!(p.highlighted_row(), Some(0), "Clock");
    p.press(Button::Menu);
    let back = p.screen("back");
    assert_eq!(p.highlighted_row(), Some(3), "Extras again");
    only_known_gaps(&p.sys);
    [language, main_menu, extras, back]
}

/// Opens Music > Songs on a tone library, plays the first song and checks the recording and the codec's gain.
fn tone(model: Model, fw: &str, lib: &str, dir: &str) {
    let fw = std::fs::read(fw).unwrap();
    let lib = std::fs::read(lib).unwrap();
    let (disk, _) = rainbow_emu::disk::for_video(lib, &fw, model.disk_block().unwrap()).unwrap();
    let mut p = Player::new(boot(model, &fw, disk), dir);

    p.wait_ms(5_000);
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
    // The press plays a quiet click first (peaks of about 12), then silence. The tone's first sample is 0 and its
    // second 1,029.
    let start = words.iter().position(|&w| (w as i16).unsigned_abs() >= 1000).expect("no tone in the recording");
    let tone = &words[start..];
    assert!(tone.len() >= 2 * 44_100, "only {} frames of tone", tone.len());
    assert!(tone.iter().all(|&w| w >> 16 == w & 0xffff), "the tone is the same in both channels");
    // 441 Hz is 100 frames a cycle, so 39,600 frames inside the first track are 396 whole cycles.
    let left: Vec<i32> = tone[..39_600].iter().map(|&w| w as i16 as i32).collect();
    let rising = left.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
    assert_eq!(rising, 396, "rising zero crossings in 396 cycles");
    assert_eq!(left.iter().map(|v| v.abs()).max().unwrap(), 16_384);

    // 1.3 sets the headphone gain through the WM8758's LOUT1VOL and ROUT1VOL, the right with HPVU; at the
    // first-boot volume that is 0x19, -32 dB, which the shared state holds as 0x59.
    let codec = p.sys.board.codec.borrow();
    let last = |reg: u8| codec.writes.iter().rev().find(|w| w.register == reg).map(|w| w.value);
    assert_eq!((last(0x34), last(0x35)), (Some(0x099), Some(0x199)), "{}", codec.log());
    assert_eq!(codec.headphone(), 0x0059_0059);
    drop(codec);
    only_known_gaps(&p.sys);
}

/// Hashes of screens checked by eye against the saved PNGs, 2026-12-14, the same on both boards: the Language
/// menu with English highlighted, the main menu titled "iPod" with Music highlighted, Extras with Clock
/// highlighted, and the main menu again with Extras highlighted; a green battery in each title bar.
const SCREENS: [u64; 4] = [9542756006527338462, 2345813760617106674, 4743679863088384784, 17384183926338667553];

#[test]
fn stock_video_5_5g_firmware_boots_to_its_main_menu_through_the_bcm2722() {
    let Some([fw]) = common::inputs([common::VIDEO_FIRMWARE]) else { return };
    let hashes = menus(Model::Video, &fw, "video");
    assert_eq!(hashes, SCREENS, "screens changed; compare target/tmp/video");
}

#[test]
fn stock_video_5g_firmware_boots_to_its_main_menu_on_512_byte_blocks() {
    let Some([fw]) = common::inputs([common::VIDEO5G_FIRMWARE]) else { return };
    let hashes = menus(Model::Video5g, &fw, "video-5g");
    assert_eq!(hashes, SCREENS, "screens changed; compare target/tmp/video-5g");
}

#[test]
fn stock_video_5_5g_firmware_plays_a_tone_that_the_i2s_output_records() {
    let Some([fw, lib]) = common::inputs([common::VIDEO_FIRMWARE, common::TONE_LIBRARY]) else { return };
    tone(Model::Video, &fw, &lib, "video-tone");
}

#[test]
fn stock_video_5g_firmware_plays_a_tone_that_the_i2s_output_records() {
    let Some([fw, lib]) = common::inputs([common::VIDEO5G_FIRMWARE, common::TONE_LIBRARY]) else { return };
    tone(Model::Video5g, &fw, &lib, "video-5g-tone");
}
