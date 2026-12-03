//! Runs scripts/library-songs.txt twice and compares the output directories
//! byte for byte. Set RAINBOW_FIRMWARE to Firmware-4.3.1.1 and RAINBOW_LIBRARY
//! to a 100-track image from rainbos-4g's testlib made with `--audio`.

use std::path::{Path, PathBuf};

use rainbow_emu::board::Power;
use rainbow_emu::runner::Runner;
use rainbow_emu::system::{Config, System};

fn run(fw: &[u8], disk: &[u8], out: &Path) {
    let script = rainbow_emu::script::parse(include_str!("../scripts/library-songs.txt")).unwrap();
    let cfg = Config { board_rev: 0x0005_0013, power: Power::Battery, ..Config::default() };
    let mut sys = System::new(&cfg, fw, disk.to_vec()).unwrap();
    sys.ctx.quiet = true;
    let _ = std::fs::remove_dir_all(out);
    std::fs::create_dir_all(out).unwrap();
    Runner::new(&mut sys, out, 2_000_000_000).run(&script).unwrap();
}

fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (e.file_name().into_string().unwrap(), std::fs::read(e.path()).unwrap())
        })
        .collect();
    v.sort();
    v
}

/// The value of each `probe heap` line, in order.
fn heap_values(log: &str) -> Vec<u32> {
    log.lines()
        .filter_map(|l| l.split("probe heap 0x103ca088 = ").nth(1))
        .map(|v| u32::from_str_radix(v.split_whitespace().next().unwrap().trim_start_matches("0x"), 16).unwrap())
        .collect()
}

#[test]
fn a_script_browses_to_songs_records_heap_and_repeats_byte_for_byte() {
    let (Ok(fw), Ok(lib)) = (std::env::var("RAINBOW_FIRMWARE"), std::env::var("RAINBOW_LIBRARY")) else {
        eprintln!("skipped: set RAINBOW_FIRMWARE and RAINBOW_LIBRARY to run");
        return;
    };
    let fw = std::fs::read(fw).unwrap();
    let disk = std::fs::read(lib).unwrap();
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let (a, b) = (tmp.join("script-a"), tmp.join("script-b"));
    run(&fw, &disk, &a);
    run(&fw, &disk, &b);

    let first = files(&a);
    let names: Vec<_> = first.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["language.png", "main-menu.png", "run.log", "songs.png"]);
    assert!(first == files(&b), "the two runs wrote different output");

    let log = String::from_utf8(first[2].1.clone()).unwrap();
    assert!(log.contains("run-until 0x100d31b4: CPU at 0x000d31b4"), "{log}");
    assert!(log.contains("CPU at 0x000b6f2c: probe heap"), "{log}");
    assert!(log.contains("CPU at 0x000b7420: probe heap"), "{log}");
    // Before boot, at the parse driver, at the two importer exits, after the
    // library loads, and on the Songs screen.
    let heap = heap_values(&log);
    assert_eq!(heap.len(), 6, "{log}");
    assert!(heap[1] > heap[3], "the import takes heap: {heap:x?}");
    assert!(heap[3] > heap[4], "something takes heap after the import: {heap:x?}");
}
