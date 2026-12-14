//! Drives the player through a sequence of steps and logs the registers each time a breakpoint hits, for tracing
//! firmware paths such as a menu selection. Breakpoints count only after the `arm` step, so navigation before it
//! is not logged.
//!
//! cargo run --release --example break_log -- --firmware <file> --disk <img> [--model mini2g|color] --break 0x951e0 [--break ...]
//!     [--mem r8:0:8] [--max 200] [--shot out.png] --do wait:10000 --do press:select --do turn:9 --do arm
//!     --do press:select --do wait:2000
//!
//! Steps: `wait:<ms>`, `press:<button>`, `hold:<button>:<ms>` (holds a button that long, then waits 900 ms),
//! `turn:<clicks>`, `arm`, `disarm`, `poke:<addr>:<hex bytes>`, `load:<addr>:<file>` (writes a file's bytes at an
//! address), `shot:<file.png>` (saves the screen now) and `peek:<addr>:<words>` (prints words of RAM) and
//! `usb:plug` and `usb:unplug` (plug a computer into USB and unplug it), and
//! `chain:<addr>:<max>` (follows a singly linked list whose head is the word at `addr` and whose next pointer is
//! each node's first word, and prints its length, up to `max`).
//! `--mem reg:offset:words` also prints `words` words read at the register's value plus `offset` at each hit.
//! `--set <pc>:<reg>:<offset>:<value>[:<reg>:<match>]` writes a 32-bit value at the register's value plus `offset`
//! each time `<pc>` hits, optionally only while a second register equals `<match>`.
//! `--watch <addr>` logs each write to the word at a physical address, once armed, with the core, PC and LR.

use armv4t_emu::{reg, Cpu};
use rainbow_emu::ctx::Core;
use rainbow_emu::devices::opto::Button;
use rainbow_emu::system::{Config, Stop, System};
use rainbow_emu::board::{Model, WatchKind, Width};

fn num(s: &str) -> u64 {
    match s.strip_prefix("0x") {
        Some(h) => u64::from_str_radix(h, 16),
        None => s.replace('_', "").parse(),
    }
    .unwrap_or_else(|_| panic!("not a number: {s}"))
}

fn button(s: &str) -> Button {
    match s {
        "select" => Button::Select,
        "menu" => Button::Menu,
        "play" => Button::Play,
        "next" => Button::Next,
        "previous" => Button::Previous,
        _ => panic!("unknown button {s}"),
    }
}

struct Tracer {
    sys: System,
    breaks: Vec<u32>,
    watches: Vec<u32>,
    armed: bool,
    mem: Vec<(u8, u32, u32)>,
    hits: u64,
    max: u64,
    sets: Vec<Set>,
}

struct Set {
    pc: u32,
    reg: u8,
    off: u32,
    val: u32,
    when: Option<(u8, u32)>,
}

fn poke(sys: &mut System, addr: u32, bytes: &[u8]) {
    for (i, b) in bytes.iter().enumerate() {
        assert!(sys.board.poke8(addr + i as u32, *b), "cannot write {:#x}", addr + i as u32);
    }
}

impl Tracer {
    fn log_hit(&mut self) {
        for core in [Core::Cpu, Core::Cop] {
            let pc = self.sys.pc(core);
            if !self.breaks.iter().any(|&b| self.sys.is_at(core, pc, b)) {
                continue;
            }
            let cpu: &Cpu = if core == Core::Cpu { &self.sys.cpu } else { &self.sys.cop };
            let m = cpu.mode();
            let r: Vec<u32> = (0..16).map(|i| cpu.reg_get(m, i)).collect();
            let regs: Vec<String> = (0..13).map(|i| format!("r{i}={:08x}", r[i])).collect();
            println!(
                "hit {:?} pc={pc:08x} {} sp={:08x} lr={:08x} cpsr={:08x} step={}",
                core,
                regs.join(" "),
                r[reg::SP as usize],
                r[reg::LR as usize],
                cpu.reg_get(m, reg::CPSR),
                self.sys.steps
            );
            for &(ri, off, n) in &self.mem {
                let base = r[ri as usize].wrapping_add(off);
                let words: Vec<String> = (0..n)
                    .map(|k| match self.sys.board.peek(base.wrapping_add(4 * k), Width::W32) {
                        Some(v) => format!("{v:08x}"),
                        None => "--------".into(),
                    })
                    .collect();
                println!("  [r{ri}+{off:#x}] @{base:08x}: {}", words.join(" "));
            }
            for s in &self.sets {
                let applies = self.sys.is_at(core, pc, s.pc) && s.when.map_or(true, |(ri, v)| r[ri as usize] == v);
                if applies {
                    let addr = r[s.reg as usize].wrapping_add(s.off);
                    poke(&mut self.sys, addr, &s.val.to_le_bytes());
                    println!("  set {addr:08x} = {:08x}", s.val);
                }
            }
            self.hits += 1;
        }
    }

    fn run_us(&mut self, us: u64) {
        let end = self.sys.ctx.cycles + us * self.sys.ctx.cycles_per_us;
        loop {
            match self.sys.run_to_cycle(end) {
                Ok(()) => return,
                Err(Stop::Breakpoint { .. }) => {
                    self.log_hit();
                    if self.hits >= self.max {
                        println!("hit limit");
                        self.disarm();
                    }
                }
                Err(Stop::Watchpoint { core, addr, .. }) => {
                    let cpu: &Cpu = if core == Core::Cpu { &self.sys.cpu } else { &self.sys.cop };
                    let m = cpu.mode();
                    let word = self.sys.board.peek(addr & !3, Width::W32).unwrap_or(0);
                    println!(
                        "write {core:?} pc={:08x} lr={:08x} @{addr:08x} word={word:08x} step={}",
                        self.sys.pc(core),
                        cpu.reg_get(m, reg::LR),
                        self.sys.steps
                    );
                    self.hits += 1;
                    if self.hits >= self.max {
                        println!("hit limit");
                        self.disarm();
                    }
                }
                Err(s) => panic!("stopped: {}", s.describe()),
            }
        }
    }

    fn arm(&mut self) {
        if !self.armed {
            for &b in &self.breaks {
                self.sys.add_breakpoint(b);
            }
            for &w in &self.watches {
                self.sys.add_watchpoint(w, 4, WatchKind::Write);
            }
            self.armed = true;
        }
    }

    fn disarm(&mut self) {
        if self.armed {
            for &b in &self.breaks {
                self.sys.remove_breakpoint(b);
            }
            for &w in &self.watches {
                self.sys.remove_watchpoint(w, 4, WatchKind::Write);
            }
            self.armed = false;
        }
    }
}

fn main() {
    let (mut firmware, mut disk, mut shot) = (None, None, None);
    let mut model = Model::Mono4g;
    let (mut breaks, mut steps, mut mem, mut max) = (Vec::new(), Vec::new(), Vec::new(), 500u64);
    let (mut sets, mut watches) = (Vec::new(), Vec::new());
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut val = || it.next().expect("option needs a value");
        match a.as_str() {
            "--firmware" => firmware = Some(val()),
            "--disk" => disk = Some(val()),
            "--model" => model = Model::parse(&val()).expect("model: 4g, mini2g or color"),
            "--break" => breaks.push(num(&val()) as u32),
            "--watch" => watches.push(num(&val()) as u32),
            "--do" => steps.push(val()),
            "--max" => max = num(&val()),
            "--shot" => shot = Some(val()),
            "--set" => {
                let v = val();
                let p: Vec<&str> = v.split(':').collect();
                let reg = |x: &str| x.trim_start_matches('r').parse::<u8>().expect("register");
                let when = (p.len() == 6).then(|| (reg(p[4]), num(p[5]) as u32));
                sets.push(Set { pc: num(p[0]) as u32, reg: reg(p[1]), off: num(p[2]) as u32, val: num(p[3]) as u32, when });
            }
            "--mem" => {
                let v = val();
                let p: Vec<&str> = v.split(':').collect();
                let ri = p[0].trim_start_matches('r').parse::<u8>().expect("register");
                mem.push((ri, num(p[1]) as u32, num(p[2]) as u32));
            }
            _ => panic!("unknown option {a}"),
        }
    }
    let firmware = std::fs::read(firmware.expect("--firmware")).unwrap();
    let disk = std::fs::read(disk.expect("--disk")).unwrap();
    let cfg = match model {
        Model::Mono4g => Config { board_rev: 0x0005_0013, ..Config::default() },
        m => Config::for_model(m),
    };
    let mut sys = System::new(&cfg, &firmware, disk).unwrap();
    sys.ctx.quiet = true;
    let mut t = Tracer { sys, breaks, watches, armed: false, mem, hits: 0, max, sets };

    for s in &steps {
        let (cmd, arg) = s.split_once(':').unwrap_or((s, ""));
        println!("-- {s} (step {})", t.sys.steps);
        match cmd {
            "wait" => t.run_us(num(arg) * 1000),
            "press" => {
                t.sys.board.set_button(button(arg), true);
                t.run_us(100_000);
                t.sys.board.set_button(button(arg), false);
                t.run_us(900_000);
            }
            "hold" => {
                let (b, ms) = arg.split_once(':').expect("hold:<button>:<ms>");
                t.sys.board.set_button(button(b), true);
                t.run_us(num(ms) * 1000);
                t.sys.board.set_button(button(b), false);
                t.run_us(900_000);
            }
            "turn" => {
                let n = num(arg.trim_start_matches('-')) as i32 * if arg.starts_with('-') { -1 } else { 1 };
                for _ in 0..n.abs() {
                    t.sys.board.turn_wheel(n.signum());
                    t.run_us(10_000);
                }
                t.run_us(500_000);
            }
            "arm" => t.arm(),
            "disarm" => t.disarm(),
            "poke" => {
                let (addr, hex) = arg.split_once(':').expect("poke:<addr>:<hex>");
                let bytes: Vec<u8> =
                    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
                poke(&mut t.sys, num(addr) as u32, &bytes);
            }
            "load" => {
                let (addr, path) = arg.split_once(':').expect("load:<addr>:<file>");
                let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
                poke(&mut t.sys, num(addr) as u32, &bytes);
            }
            "peek" => {
                let (addr, n) = arg.split_once(':').expect("peek:<addr>:<words>");
                let base = num(addr) as u32;
                let words: Vec<String> = (0..num(n) as u32)
                    .map(|k| match t.sys.board.peek(base + 4 * k, Width::W32) {
                        Some(v) => format!("{v:08x}"),
                        None => "--------".into(),
                    })
                    .collect();
                println!("  @{base:08x}: {}", words.join(" "));
            }
            "chain" => {
                let (addr, max) = arg.split_once(':').expect("chain:<addr>:<max>");
                let (addr, max) = (num(addr) as u32, num(max));
                let mut node = t.sys.board.peek(addr, Width::W32).unwrap_or(0) as u32;
                let mut n = 0u64;
                while node != 0 && n < max {
                    n += 1;
                    node = t.sys.board.peek(node, Width::W32).unwrap_or(0) as u32;
                }
                println!("  chain @{addr:08x}: {n}{}", if node != 0 { "+" } else { "" });
            }
            "shot" => std::fs::write(arg, rainbow_emu::screenshot_png(&t.sys)).unwrap(),
            "usb" => t.sys.set_usb(match arg {
                "plug" => true,
                "unplug" => false,
                _ => panic!("usb:plug or usb:unplug"),
            }),
            _ => panic!("unknown step {s}"),
        }
    }
    if let Some(path) = shot {
        std::fs::write(&path, rainbow_emu::screenshot_png(&t.sys)).unwrap();
    }
}
