//! Boots the Video 5.5G's stock 1.3 to its first screen, the Language menu, which it draws through the BCM2722.
//! Apple's firmware is not in this repository, so the test runs only with RAINBOW_VIDEO_FIRMWARE set to your own
//! copy of Firmware-25.6.3. The screen is saved under target/tmp/video.

mod common;

use rainbow_emu::board::Model;
use rainbow_emu::system::{Config, Stop, System};

#[test]
fn stock_video_5_5g_firmware_draws_its_language_menu_through_the_bcm2722() {
    let Some([fw]) = common::inputs([common::VIDEO_FIRMWARE]) else { return };
    let fw = std::fs::read(fw).unwrap();
    let disk = rainbow_emu::disk::video(&fw, 256 << 20).unwrap();
    let mut sys = System::new(&Config::for_model(Model::Video), &fw, disk).unwrap();
    sys.ctx.quiet = true;
    assert_eq!(sys.run(400_000_000, Some(5_000_000)), Stop::ScreenDrawn);

    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("video");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("language.png"), rainbow_emu::screenshot_png(&sys)).unwrap();

    let bcm = &sys.board.bcm;
    assert!(bcm.booted(), "1.3 started the chip's program");
    assert_eq!(bcm.counts.surfaces, 2, "a front and a back buffer");
    assert!(bcm.counts.presents >= 1);
    assert!(bcm.log.iter().any(|c| c.starts_with("set_vll_dir")), "general commands: {:?}", bcm.log);

    let (w, h, rgb) = sys.board.screen_rgb().unwrap();
    assert_eq!((w, h), (320, 240));
    let px = |x: usize, y: usize| <[u8; 3]>::try_from(&rgb[3 * (y * w + x)..3 * (y * w + x) + 3]).unwrap();
    let [r, g, b] = px(60, 4);
    assert!(r > 0xb0 && g > 0xb0 && b > 0xb0, "a grey title bar: {:?}", (r, g, b));
    let [r, _, b] = px(250, 36);
    assert!(b > 0xc0 && r < 0x80, "English highlighted in blue: {:?}", (r, b));
    assert_eq!(px(250, 70), [0xff; 3], "a white list below it");
}
