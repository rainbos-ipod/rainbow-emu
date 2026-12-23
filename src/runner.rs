//! Runs a script headless: each command on virtual time, screenshots and a
//! log into one output directory. The same script, firmware and disk give a
//! byte-identical directory every time.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::board::Width;
use crate::ctx::Core;
use crate::devices::opto::Button;
use crate::script::{Command, Line};
use crate::system::{Stop, System};

/// Free heap in bytes, from the research on 3.1.1's allocator.
pub const HEAP_FREE: u32 = 0x103c_a088;

struct Probe {
    addr: u32,
    width: Width,
}

/// Serves GDB on a port. The callback takes breakpoints GDB did not set.
pub type GdbServer<'a> =
    Box<dyn FnMut(&mut System, u16, &mut dyn FnMut(&mut System, Core, u32)) -> Result<(), String> + 'a>;

pub struct Runner<'a> {
    pub sys: &'a mut System,
    out: PathBuf,
    /// Stop with an error after this many steps.
    step_limit: u64,
    log: String,
    probes: BTreeMap<String, Probe>,
    /// Addresses that record a probe each time they execute.
    probe_at: Vec<(u32, String)>,
    /// Runs GDB on a port when a script asks; the runner goes on when it returns.
    pub gdb: Option<GdbServer<'a>>,
    record: Option<Recording>,
}

/// A `record` in progress: its file names, where it starts in the I2S
/// recording, and whether it turned that recording on.
struct Recording {
    name: String,
    headphone: Option<String>,
    start: usize,
    started_it: bool,
}

impl<'a> Runner<'a> {
    pub fn new(sys: &'a mut System, out: &Path, step_limit: u64) -> Runner<'a> {
        let mut probes = BTreeMap::new();
        probes.insert("heap".to_string(), Probe { addr: HEAP_FREE, width: Width::W32 });
        Runner {
            sys,
            out: out.to_path_buf(),
            step_limit,
            log: String::new(),
            probes,
            probe_at: Vec::new(),
            gdb: None,
            record: None,
        }
    }

    pub fn log(&self) -> &str {
        &self.log
    }

    fn note(&mut self, text: &str) {
        note(&mut self.log, self.sys, text);
    }

    /// The 3G's dock serial port.
    fn serial_port(&mut self) -> Result<&mut crate::devices::pp5002::Uart, String> {
        if self.sys.board.model != crate::board::Model::G3 {
            return Err("`serial`, `iap` and `serial-log` work on the 3G only".into());
        }
        Ok(&mut self.sys.board.pp5002.serial[0])
    }

    fn record(&mut self, name: &str, why: &str) -> Result<(), String> {
        record(&mut self.log, self.sys, &self.probes, name, why)
    }

    /// Runs to `cycles` of virtual time, recording probes as their addresses
    /// execute. With `until`, also stops when that address is about to run and
    /// returns the core.
    fn run_to(&mut self, cycles: u64, until: Option<u32>) -> Result<Option<(Core, u32)>, String> {
        loop {
            let stop = loop {
                if self.sys.steps >= self.step_limit {
                    break Stop::StepLimit;
                }
                if self.sys.ctx.cycles >= cycles && until.is_none() {
                    return Ok(None);
                }
                let result = self.sys.step();
                if !self.sys.board.usb.log.is_empty() {
                    for line in std::mem::take(&mut self.sys.board.usb.log) {
                        self.note(&format!("usb: {line}"));
                    }
                }
                if let Err(stop) = result {
                    break stop;
                }
            };
            match stop {
                Stop::Breakpoint { core, pc } => {
                    let names: Vec<String> = self
                        .probe_at
                        .iter()
                        .filter(|(a, _)| self.sys.is_at(core, pc, *a))
                        .map(|(_, n)| n.clone())
                        .collect();
                    for name in names {
                        self.record(&name, &format!("{} at {pc:#010x}: ", core.name()))?;
                    }
                    if let Some(target) = until {
                        if self.sys.is_at(core, pc, target) {
                            return Ok(Some((core, pc)));
                        }
                    }
                }
                Stop::StepLimit => return Err(format!("the step limit, {}, was reached", self.step_limit)),
                other => return Err(other.describe().to_string()),
            }
        }
    }

    fn wait_us(&mut self, us: u64) -> Result<(), String> {
        let end = self.sys.ctx.cycles + us * self.sys.ctx.cycles_per_us;
        self.run_to(end, None).map(|_| ())
    }

    /// Writes the recording in progress to its files and ends it.
    fn record_stop(&mut self) -> Result<(), String> {
        let r = self.record.take().ok_or("nothing is recording")?;
        let i2s = &mut self.sys.board.i2s;
        let n = i2s.recording.as_ref().map_or(0, |f| f.len() - r.start);
        let wav = i2s.recording_wav(r.start).unwrap_or_else(|| crate::wav::encode(&[], i2s.recording_rate(0)));
        let mut files = vec![(r.name.clone(), wav)];
        if let Some(name) = &r.headphone {
            files.push((name.clone(), i2s.headphone_wav(r.start).unwrap_or_default()));
        }
        if r.started_it {
            i2s.stop_recording();
        }
        for (name, wav) in files {
            let path = self.out.join(name);
            std::fs::write(&path, wav).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        let names = [Some(&r.name), r.headphone.as_ref()].into_iter().flatten().cloned().collect::<Vec<_>>();
        self.note(&format!("record-stop: {n} frames to {}", names.join(" and ")));
        Ok(())
    }

    /// Runs the script, then writes run.log to the output directory, with
    /// the error last if a command failed. A recording still going at the end
    /// is written too.
    pub fn run(&mut self, script: &[Line]) -> Result<(), String> {
        let mut result = script
            .iter()
            .try_for_each(|l| self.command(&l.cmd).map_err(|e| format!("line {}: {e}", l.line)));
        if self.record.is_some() {
            let stopped = self.record_stop();
            result = result.and(stopped);
        }
        match &result {
            Ok(()) => self.note("end of script"),
            Err(e) => self.note(&format!("error: {e}")),
        }
        let path = self.out.join("run.log");
        std::fs::write(&path, &self.log).map_err(|e| format!("{}: {e}", path.display()))?;
        result
    }

    fn command(&mut self, cmd: &Command) -> Result<(), String> {
        match cmd {
            Command::Wait { us } => self.wait_us(*us)?,
            Command::RunCycles(n) => {
                let end = self.sys.ctx.cycles + n;
                self.run_to(end, None)?;
            }
            Command::Press { button, us } => {
                self.note(&format!("press {}", button_name(*button)));
                self.sys.board.set_button(*button, true);
                self.wait_us(*us)?;
                self.sys.board.set_button(*button, false);
            }
            Command::Button { button, down } => {
                self.note(&format!("{} {}", if *down { "down" } else { "up" }, button_name(*button)));
                self.sys.board.set_button(*button, *down);
            }
            Command::Turn { positions, per_event, every_us } => {
                self.note(&format!("turn {positions}"));
                let mut left = positions.unsigned_abs();
                while left > 0 {
                    let n = left.min(*per_event);
                    self.sys.board.turn_wheel(positions.signum() * n as i32);
                    left -= n;
                    self.wait_us(*every_us)?;
                }
            }
            Command::HoldSwitch(on) => {
                self.note(&format!("hold-switch {}", if *on { "on" } else { "off" }));
                self.sys.board.set_hold(*on);
            }
            Command::Usb(plugged) => {
                self.note(&format!("usb {}", if *plugged { "plug" } else { "unplug" }));
                self.sys.set_usb(*plugged);
            }
            Command::RunUntil(addr) => {
                self.sys.add_breakpoint(*addr);
                let hit = self.run_to(u64::MAX, Some(*addr));
                self.sys.remove_breakpoint(*addr);
                let (core, pc) = hit?.expect("run_to with a target returns a hit or an error");
                self.note(&format!("run-until {addr:#010x}: {} at {pc:#010x}", core.name()));
            }
            Command::Screenshot(name) => {
                let path = self.out.join(name);
                std::fs::write(&path, crate::screenshot_png(self.sys)).map_err(|e| format!("{}: {e}", path.display()))?;
                self.note(&format!("screenshot {name}"));
            }
            Command::Record { name, headphone } => {
                if let Some(r) = &self.record {
                    return Err(format!("already recording to {}", r.name));
                }
                let (start, started_it) = self.sys.board.i2s.start_recording();
                self.record = Some(Recording { name: name.clone(), headphone: headphone.clone(), start, started_it });
                match headphone {
                    Some(h) => self.note(&format!("record {name} {h}")),
                    None => self.note(&format!("record {name}")),
                }
            }
            Command::RecordStop => self.record_stop()?,
            Command::CodecLog(name) => {
                let path = self.out.join(name);
                let log = self.sys.board.codec.borrow().log();
                std::fs::write(&path, log).map_err(|e| format!("{}: {e}", path.display()))?;
                self.note(&format!("codec-log {name}"));
            }
            Command::ProbeDefine { name, addr, width } => {
                self.probes.insert(name.clone(), Probe { addr: *addr, width: *width });
            }
            Command::Probe(name) => self.record(name, "")?,
            Command::ProbeAt { addr, name } => {
                if !self.probes.contains_key(name) {
                    return Err(format!("no probe named `{name}`"));
                }
                self.sys.add_breakpoint(*addr);
                self.probe_at.push((*addr, name.clone()));
            }
            Command::Log(text) => self.note(text),
            Command::Serial(bytes) | Command::Iap(bytes) => {
                self.serial_port()?.receive(bytes);
                self.note(&format!("serial rx {}", hex_bytes(bytes)));
            }
            Command::SerialLog => {
                let tx = self.serial_port()?.take_tx();
                self.note(&format!("serial tx {}", if tx.is_empty() { "(nothing)".into() } else { hex_bytes(&tx) }));
            }
            Command::Gdb(port) => {
                self.note(&format!("gdb waiting on port {port}"));
                let gdb = self.gdb.as_mut().ok_or("this runner has no GDB server")?;
                let (log, probes, probe_at) = (&mut self.log, &self.probes, &self.probe_at);
                let mut on_probe_point = |sys: &mut System, core: Core, pc: u32| {
                    let names: Vec<&String> =
                        probe_at.iter().filter(|(a, _)| sys.is_at(core, pc, *a)).map(|(_, n)| n).collect();
                    for name in names {
                        // probe-at checked the name when the script set it.
                        let _ = record(log, sys, probes, name, &format!("{} at {pc:#010x}: ", core.name()));
                    }
                };
                gdb(self.sys, *port, &mut on_probe_point)?;
                self.note("gdb detached");
            }
        }
        Ok(())
    }
}

fn hex_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
}

fn note(log: &mut String, sys: &System, text: &str) {
    let us = sys.ctx.cycles / sys.ctx.cycles_per_us;
    let _ = writeln!(log, "[{:>12} steps {:>5}.{:06} s] {text}", sys.steps, us / 1_000_000, us % 1_000_000);
}

fn record(log: &mut String, sys: &mut System, probes: &BTreeMap<String, Probe>, name: &str, why: &str) -> Result<(), String> {
    let p = probes.get(name).ok_or(format!("no probe named `{name}`"))?;
    let addr = p.addr;
    let text = match sys.board.peek(addr, p.width) {
        Some(v) => format!("{why}probe {name} {addr:#010x} = {v:#x} ({v})"),
        None => format!("{why}probe {name} {addr:#010x} is not in RAM"),
    };
    note(log, sys, &text);
    Ok(())
}

fn button_name(b: Button) -> &'static str {
    match b {
        Button::Select => "select",
        Button::Next => "next",
        Button::Previous => "previous",
        Button::Play => "play",
        Button::Menu => "menu",
    }
}
