//! Runs scripts/tone.txt twice through the command line with `--wav`, and
//! checks the recordings: the same bytes both times, and the 441 Hz tone the
//! library holds at the level it holds it. Set RAINBOW_FIRMWARE to
//! Firmware-4.3.1.1 and RAINBOW_TONE_LIBRARY to an image from rainbos-4g's
//! testlib made with `--tracks 100 --tone 441`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn run(fw: &str, disk: &str, out: &Path) {
    let _ = std::fs::remove_dir_all(out);
    let status = Command::new(env!("CARGO_BIN_EXE_rainbow-emu"))
        .args(["--firmware", fw, "--disk", disk, "--board", "0x50013", "--quiet"])
        .args(["--script", concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/tone.txt")])
        .arg("--out")
        .arg(out)
        .arg("--wav")
        .arg(out.join("whole.wav"))
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

/// The left and right samples of a 16-bit stereo PCM WAV at 44.1 kHz.
fn samples(wav: &[u8]) -> Vec<(i16, i16)> {
    let u16_at = |at: usize| u16::from_le_bytes(wav[at..at + 2].try_into().unwrap());
    let u32_at = |at: usize| u32::from_le_bytes(wav[at..at + 4].try_into().unwrap());
    assert_eq!((&wav[0..4], &wav[8..16], &wav[36..40]), (&b"RIFF"[..], &b"WAVEfmt "[..], &b"data"[..]));
    assert_eq!(u32_at(4) as usize, wav.len() - 8);
    assert_eq!(u32_at(40) as usize, wav.len() - 44);
    // PCM, two channels, 44,100 frames a second, four bytes a frame, 16 bits.
    assert_eq!((u16_at(20), u16_at(22), u32_at(24), u32_at(28), u16_at(32), u16_at(34)), (1, 2, 44_100, 176_400, 4, 16));
    wav[44..]
        .chunks_exact(4)
        .map(|f| (i16::from_le_bytes([f[0], f[1]]), i16::from_le_bytes([f[2], f[3]])))
        .collect()
}

#[test]
fn a_played_tone_is_recorded_at_its_frequency_and_level_the_same_every_run() {
    let (Ok(fw), Ok(lib)) = (std::env::var("RAINBOW_FIRMWARE"), std::env::var("RAINBOW_TONE_LIBRARY")) else {
        eprintln!("skipped: set RAINBOW_FIRMWARE and RAINBOW_TONE_LIBRARY to run");
        return;
    };
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let (a, b) = (tmp.join("wav-a"), tmp.join("wav-b"));
    run(&fw, &lib, &a);
    run(&fw, &lib, &b);

    let tone = std::fs::read(a.join("tone.wav")).unwrap();
    let whole = std::fs::read(a.join("whole.wav")).unwrap();
    assert!(tone == std::fs::read(b.join("tone.wav")).unwrap(), "the script's recordings differ");
    assert!(whole == std::fs::read(b.join("whole.wav")).unwrap(), "the --wav recordings differ");
    // The script stops recording at its end, so its recording is the end of the whole run's.
    assert!(whole.ends_with(&tone[44..]));

    let s = samples(&tone);
    // Three seconds pass after the press; at least two of them are the tone.
    let start = s.iter().position(|&f| f != (0, 0)).expect("the recording is silent");
    let tone = &s[start..];
    assert!(tone.len() >= 2 * 44_100, "only {} frames of tone", tone.len());
    assert!(tone.iter().all(|&(l, r)| l == r), "the tone is the same in both channels");
    // Measure inside the first track: 3.1.1 puts silence between tracks.
    // 441 Hz is 100 frames a cycle, so 39,600 frames are 396 whole cycles
    // with a rising zero crossing every 100 frames.
    let left: Vec<i32> = tone[..39_600].iter().map(|&(l, _)| l as i32).collect();
    let rising = left.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
    assert_eq!(rising, 396, "rising zero crossings in 396 cycles");
    // testlib writes the tone at half of full scale, -6.02 dBFS, and at the
    // first-boot volume the samples arrive as written.
    let peak = left.iter().map(|v| v.abs()).max().unwrap();
    assert_eq!(peak, 16_384);
    let rms = (left.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / left.len() as f64).sqrt();
    assert!((rms - 16_384.0 / 2f64.sqrt()).abs() < 20.0, "RMS {rms}");
}
