//! Counts how often instructions at chosen addresses execute, on either core. A script's `probe-at` logs each hit
//! instead, which suits a few; this suits millions, such as the track records the 3.1.1 importer accepts.
//!
//! The firmware runs from the alias at address 0, so give image offsets (`0xb6930`), not `0x100b6930`.
//!
//! cargo run --release --example pc_count -- --firmware <file> --disk <img> --pc 0x100b6930 [--pc ...]
//!     [--steps n] [--every n] [--screenshot out.png] [--dump-disk out.img]

use rainbow_emu::ctx::Core;
use rainbow_emu::system::{Config, System};

fn num(s: &str) -> u64 {
    match s.strip_prefix("0x") {
        Some(h) => u64::from_str_radix(h, 16),
        None => s.replace('_', "").parse(),
    }
    .unwrap_or_else(|_| panic!("not a number: {s}"))
}

fn main() {
    let (mut firmware, mut disk, mut shot, mut dump) = (None, None, None, None);
    let (mut pcs, mut steps, mut every) = (Vec::new(), 400_000_000u64, 50_000_000u64);
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut val = || it.next().expect("option needs a value");
        match a.as_str() {
            "--firmware" => firmware = Some(val()),
            "--disk" => disk = Some(val()),
            "--pc" => pcs.push(num(&val()) as u32),
            "--steps" => steps = num(&val()),
            "--every" => every = num(&val()),
            "--screenshot" => shot = Some(val()),
            "--dump-disk" => dump = Some(val()),
            _ => panic!("unknown option {a}"),
        }
    }
    let firmware = std::fs::read(firmware.expect("--firmware")).unwrap();
    let disk = std::fs::read(disk.expect("--disk")).unwrap();
    let mut sys = System::new(&Config::default(), &firmware, disk).unwrap();
    sys.ctx.quiet = true;

    let mut counts = vec![0u64; pcs.len()];
    let report = |sys: &System, counts: &[u64]| {
        let shown: Vec<String> = pcs.iter().zip(counts).map(|(p, c)| format!("{p:#010x}={c}")).collect();
        println!("step {:>11}  {}", sys.steps, shown.join("  "));
    };
    let stop = loop {
        for core in [Core::Cpu, Core::Cop] {
            if sys.board.cpucon.is_running(core) {
                let pc = sys.pc(core);
                for (i, p) in pcs.iter().enumerate() {
                    counts[i] += (pc == *p) as u64;
                }
            }
        }
        if let Err(stop) = sys.step() {
            break stop.describe();
        }
        if sys.steps % every == 0 {
            report(&sys, &counts);
        }
        if sys.steps >= steps {
            break "step limit";
        }
    };
    report(&sys, &counts);
    println!("stopped: {stop}");
    if let Some(path) = shot {
        std::fs::write(&path, rainbow_emu::screenshot_png(&sys)).unwrap();
    }
    if let Some(path) = dump {
        std::fs::write(&path, &sys.board.eide.drive.image).unwrap();
    }
}
