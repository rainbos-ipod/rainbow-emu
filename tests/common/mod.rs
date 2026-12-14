//! What the tests that run Apple's firmware need from the environment. rainbow-emu
//! never bundles Apple's firmware or a disk image, so each such test reads the
//! paths from variables and, without them, skips and names the ones missing.
//! With RAINBOW_REQUIRE_INPUTS=1 a missing input fails the test instead, so a run
//! that should cover every model cannot pass with some of them unrun.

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

/// Set to 1 to make a missing input fail the test rather than skip it.
pub const REQUIRE_INPUTS: &str = "RAINBOW_REQUIRE_INPUTS";

/// Whether RAINBOW_REQUIRE_INPUTS asks for every input to be present.
pub fn inputs_required() -> bool {
    std::env::var(REQUIRE_INPUTS).is_ok_and(|v| v == "1")
}

/// Skips the test with `reason`, or fails it with `reason` under RAINBOW_REQUIRE_INPUTS=1.
/// The skip line goes straight to stderr, past the test harness's capture, so a
/// passing run still shows what it did not cover.
pub fn skip(reason: &str) {
    if inputs_required() {
        panic!("{reason} ({REQUIRE_INPUTS}=1 makes a missing input fail)");
    }
    use std::io::Write;
    let test = std::thread::current().name().unwrap_or("a test").to_owned();
    let _ = std::io::stderr().write_all(format!("SKIPPED: {test} {reason}\n").as_bytes());
}

/// The value of each input's variable, or `None` after reporting which are missing.
/// Under RAINBOW_REQUIRE_INPUTS=1 a missing variable fails the test and names it.
pub fn inputs<const N: usize>(needed: [Input; N]) -> Option<[String; N]> {
    let values = needed.each_ref().map(|i| std::env::var(i.var).ok());
    if values.iter().all(Option::is_some) {
        return Some(values.map(Option::unwrap));
    }
    let missing: Vec<String> = needed
        .iter()
        .zip(&values)
        .filter(|(_, v)| v.is_none())
        .map(|(i, _)| format!("{} ({})", i.var, i.what))
        .collect();
    skip(&format!("needs {}", missing.join(" and ")));
    None
}
