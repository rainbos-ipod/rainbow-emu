//! What the tests that run Apple's firmware need from the environment. rainbow-emu
//! never bundles Apple's firmware or a disk image, so each such test reads the
//! paths from variables and, without them, skips and names the ones missing.

#![allow(dead_code)]

pub struct Input {
    pub var: &'static str,
    pub what: &'static str,
}

pub const FIRMWARE: Input = Input {
    var: "RAINBOW_FIRMWARE",
    what: "your own copy of Apple's firmware partition image, Firmware-4.3.1.1 from iPod_4.3.1.1.ipsw",
};

pub const MINI2G_FIRMWARE: Input = Input {
    var: "RAINBOW_MINI2G_FIRMWARE",
    what: "your own copy of the mini 2G's firmware partition image, Firmware-7.2.6.1 from iPod_7.1.4.1.ipsw",
};

pub const COLOR_FIRMWARE: Input = Input {
    var: "RAINBOW_COLOR_FIRMWARE",
    what: "your own copy of the 4G Color's firmware partition image, Firmware-11.4.2.1 from iPod_11.1.2.1.ipsw",
};

pub const VIDEO_FIRMWARE: Input = Input {
    var: "RAINBOW_VIDEO_FIRMWARE",
    what: "your own copy of the Video 5.5G's firmware partition image, Firmware-25.6.3 from iPod_25.1.3.ipsw",
};

pub const VIDEO5G_FIRMWARE: Input = Input {
    var: "RAINBOW_VIDEO5G_FIRMWARE",
    what: "your own copy of the Video 5G's firmware partition image, Firmware-13.6.3 from iPod_13.1.3.ipsw \
           or the same file, Firmware-20.6.3, from iPod_20.1.3.ipsw",
};

pub const G3_FIRMWARE: Input = Input {
    var: "RAINBOW_3G_FIRMWARE",
    what: "your own copy of the 3G's firmware partition image, Firmware-2.2.3 from iPod_2.2.3.ipsw",
};

pub const LIBRARY: Input =
    Input { var: "RAINBOW_LIBRARY", what: "a disk image made with `testlib --tracks 100 --audio`" };

pub const TONE_LIBRARY: Input =
    Input { var: "RAINBOW_TONE_LIBRARY", what: "a disk image made with `testlib --tracks 100 --tone 441`" };

/// The value of each input's variable, or `None` after printing which are missing.
pub fn inputs<const N: usize>(needed: [Input; N]) -> Option<[String; N]> {
    let values = needed.each_ref().map(|i| std::env::var(i.var).ok());
    if values.iter().all(Option::is_some) {
        return Some(values.map(Option::unwrap));
    }
    for (i, v) in needed.iter().zip(&values) {
        if v.is_none() {
            eprintln!("skipped: set {} to {}", i.var, i.what);
        }
    }
    None
}
