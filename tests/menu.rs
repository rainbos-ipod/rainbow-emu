//! Drives stock 3.1.1 through the click wheel from a generated library: to the
//! main menu, down Music to Songs, and into a playing track. Then writes the
//! disk back and checks the volume. Apple's firmware is not in this
//! repository, so the test runs only with RAINBOW_FIRMWARE set to your own
//! copy of Firmware-4.3.1.1 and RAINBOW_LIBRARY set to a testlib image made
//! with `--tracks 100 --audio`. The volume check needs macOS's fsck_msdos;
//! without it the test skips. Each screen is saved under target/tmp/menu.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use rainbow_emu::board::Power;
use rainbow_emu::devices::opto::Button;
use rainbow_emu::system::{Config, System};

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

    /// Turns the wheel one position every 10 ms, then waits for the screen.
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
        let (_, _, px) = self.sys.board.lcd.lcd.render();
        px.iter().fold(0xcbf2_9ce4_8422_2325, |h, &p| (h ^ p as u64).wrapping_mul(0x100_0000_01b3))
    }

    /// The list row, counting from 0 below the title bar, that is highlighted.
    fn highlighted_row(&self) -> Option<usize> {
        let (w, _, px) = self.sys.board.lcd.lcd.render();
        // Rows are 18 pixels tall from y = 20; the highlight is black (level 0)
        // at the left margin.
        (0..6).find(|r| px[(20 + r * 18 + 8) * w + 3] == 0)
    }
}

/// Files fsck_msdos counts on the FAT32 partition in MBR entry 1 of `image`.
fn fsck_file_count(image: &Path) -> usize {
    let disk = std::fs::read(image).unwrap();
    let lba = u32::from_le_bytes(disk[0x1d6..0x1da].try_into().unwrap()) as usize;
    let part = image.with_extension("part");
    std::fs::write(&part, &disk[lba * 512..]).unwrap();
    let out = Command::new("fsck_msdos").arg("-n").arg(&part).output().expect("fsck_msdos");
    std::fs::remove_file(&part).unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "fsck_msdos failed:\n{text}");
    let files = text.split_whitespace().zip(text.split_whitespace().skip(1)).find(|(_, w)| w.starts_with("files"));
    files.expect("fsck_msdos printed no file count").0.parse().unwrap()
}

#[test]
fn stock_firmware_browses_a_library_plays_a_track_and_writes_back_a_clean_volume() {
    let Some([fw, lib]) = common::inputs([common::FIRMWARE, common::LIBRARY]) else { return };
    if Command::new("fsck_msdos").arg("-h").output().is_err() {
        eprintln!("skipped: needs fsck_msdos, which macOS has, to check the volume");
        return;
    }
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let shots = tmp.join("menu");
    std::fs::create_dir_all(&shots).unwrap();
    let image = tmp.join("menu-disk.img");
    std::fs::copy(&lib, &image).unwrap();
    let files_before = fsck_file_count(&image);

    let fw = std::fs::read(fw).unwrap();
    let cfg = Config { board_rev: 0x0005_0013, power: Power::Battery, ..Config::default() };
    let mut sys = System::new(&cfg, &fw, std::fs::read(&image).unwrap()).unwrap();
    sys.ctx.quiet = true;
    let mut p = Player { sys, shots, n: 0 };

    // First boot asks for a language; English is highlighted.
    p.wait_ms(10_000);
    p.screen("language");
    p.press(Button::Select);
    let main_menu = p.screen("main-menu");
    p.press(Button::Select);
    let music = p.screen("music");
    assert_eq!(p.highlighted_row(), Some(0), "Playlists");
    // The first four positions after boot do nothing; then five move a row.
    p.turn(14);
    assert_eq!(p.highlighted_row(), Some(2), "Albums");
    p.turn(5);
    assert_eq!(p.highlighted_row(), Some(3), "Songs");
    p.screen("on-songs");
    p.press(Button::Select);
    let songs = p.screen("songs");
    assert_eq!(p.highlighted_row(), Some(0));

    let frames_before = p.sys.board.i2s.frames_played;
    p.press(Button::Select);
    p.wait_ms(3000);
    let now_playing = p.screen("now-playing");
    let frames = p.sys.board.i2s.frames_played - frames_before;
    // Four seconds pass after the press; at least three of them are audio.
    assert!(frames >= 3 * 44_100, "only {frames} frames played");

    // Hashes of screens checked by eye against the saved PNGs, 2026-12-02, and again 2026-12-06: once a write
    // stopped raising an interrupt at its start, a few pixels in the line below the screen, row 128, changed. They
    // changed there again on Now Playing, two pixels, once a mailbox clear stopped interrupting the other core.
    // Now Playing shows track 4 of 100, because each track lasts one second.
    assert_eq!(
        [main_menu, music, songs, now_playing],
        [0xed21_dfbb_0b55_2a11, 0xe8dd_c998_a8cb_1e0f, 0x4884_c79e_9bd5_4001, 0x8ca2_09c6_b90d_1cef],
        "screens changed; compare target/tmp/menu with the descriptions in the README"
    );
    assert_eq!(p.sys.ctx.unimplemented_accesses().count(), 0);

    let mut file = std::fs::OpenOptions::new().write(true).open(&image).unwrap();
    assert!(p.sys.board.eide.drive.write_back(&mut file).unwrap() > 0);
    drop(file);
    assert!(std::fs::read(&image).unwrap() == p.sys.board.eide.drive.image);
    // First boot adds SysInfo, Contacts, Calendars and Notes.
    assert!(fsck_file_count(&image) > files_before);
}
