//! Runs a model and prints the last PCs each core executed before a stop: a breakpoint (`--until`), a reset or the
//! step limit. For finding how the firmware got somewhere it should not be.
//!
//! cargo run --release --example pc_trail -- --model 3g --firmware <file> --until 0x0 [--steps n] [--keep n]
//!     [--disk <img>] [--skip n] [--watch <addr>]
//!
//! `--press <us>` presses Select for 100 ms at that virtual time, and `--turn <us>:<steps>` turns the wheel then;
//! both can repeat.
//! `--watch` logs each write to a word of physical memory, with the core, PC and new value, and runs on.

use std::collections::VecDeque;

use armv4t_emu::reg;
use rainbow_emu::board::{Model, WatchKind, Width};
use rainbow_emu::ctx::Core;
use rainbow_emu::system::{Config, Stop, System};

fn num(s: &str) -> u64 {
    match s.strip_prefix("0x") {
        Some(h) => u64::from_str_radix(h, 16),
        None => s.replace('_', "").parse(),
    }
    .unwrap_or_else(|_| panic!("not a number: {s}"))
}

fn main() {
    let (mut firmware, mut disk, mut until, mut model) = (None, None, Vec::new(), Model::Mono4g);
    let (mut steps, mut keep, mut skip) = (300_000_000u64, 64usize, 0u64);
    let mut watches = Vec::new();
    let mut presses: Vec<u64> = Vec::new();
    let mut turns: Vec<(u64, i32)> = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut val = || it.next().expect("option needs a value");
        match a.as_str() {
            "--firmware" => firmware = Some(val()),
            "--disk" => disk = Some(val()),
            "--model" => model = Model::parse(&val()).expect("unknown model"),
            "--until" => until.push(num(&val()) as u32),
            "--steps" => steps = num(&val()),
            "--keep" => keep = num(&val()) as usize,
            "--skip" => skip = num(&val()),
            "--watch" => watches.push(num(&val()) as u32),
            "--press" => presses.push(num(&val())),
            "--turn" => {
                let v = val();
                let (at, n) = v.split_once(':').expect("--turn <us>:<steps>");
                turns.push((num(at), n.parse().expect("steps")));
            }
            _ => panic!("unknown option {a}"),
        }
    }
    let fw = std::fs::read(firmware.expect("--firmware")).unwrap();
    let disk = disk.map_or(vec![0; 64 << 20], |d| std::fs::read(d).unwrap());
    let mut sys = System::new(&Config::for_model(model), &fw, disk).unwrap();
    sys.ctx.quiet = true;
    for &u in &until {
        sys.add_breakpoint(u);
    }
    for &w in &watches {
        sys.add_watchpoint(w, 4, WatchKind::Write);
    }
    let mut trail: [VecDeque<(u64, u32, u32)>; 2] = [VecDeque::new(), VecDeque::new()];
    let stop = loop {
        if sys.steps >= steps {
            break Stop::StepLimit;
        }
        let now = sys.ctx.now_us();
        if let Some(&at) = presses.first() {
            if now >= at && now < at + 100_000 {
                sys.board.set_button(rainbow_emu::devices::opto::Button::Select, true);
            } else if now >= at + 100_000 {
                sys.board.set_button(rainbow_emu::devices::opto::Button::Select, false);
                presses.remove(0);
            }
        }
        if let Some(&(at, n)) = turns.first() {
            if now >= at {
                sys.board.turn_wheel(n);
                turns.remove(0);
            }
        }
        for core in [Core::Cpu, Core::Cop] {
            if sys.board.cpucon.is_running(core) {
                let c = if core == Core::Cpu { &sys.cpu } else { &sys.cop };
                let t = &mut trail[core.idx()];
                if t.back().map(|b| b.1) != Some(sys.pc(core)) {
                    t.push_back((sys.steps, sys.pc(core), c.reg_get(c.mode(), reg::LR)));
                    if t.len() > keep {
                        t.pop_front();
                    }
                }
            }
        }
        match sys.step() {
            Ok(()) => {}
            Err(Stop::Breakpoint { .. }) if sys.steps < skip => {}
            Err(Stop::Watchpoint { core, addr, .. }) => {
                let v = sys.board.peek(addr, Width::W32).unwrap_or(0);
                println!("{:>10} {} {:08x} wrote {addr:08x} = {v:08x}", sys.steps, core.name(), trail[core.idx()].back().map_or(0, |t| t.1));
            }
            Err(s) => break s,
        }
    };
    println!("stop: {stop:?} after {} steps, {} us", sys.steps, sys.ctx.now_us());
    for core in [Core::Cpu, Core::Cop] {
        let c = if core == Core::Cpu { &sys.cpu } else { &sys.cop };
        println!("{} regs:", core.name());
        for r in 0..16 {
            print!(" r{r}={:08x}", c.reg_get(c.mode(), r));
        }
        println!(" cpsr={:08x}", c.reg_get(c.mode(), reg::CPSR));
        for (s, pc, lr) in &trail[core.idx()] {
            println!("  {s:>10} {pc:08x} lr={lr:08x}");
        }
    }
    let mut un: Vec<_> = sys.ctx.unimplemented_accesses().collect();
    un.truncate(40);
    for u in un {
        println!("unimplemented: {u:?}");
    }
}
