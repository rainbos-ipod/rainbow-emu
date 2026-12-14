//! The whole system: both cores, the board and virtual time, stepped on one
//! thread. A run with the same inputs is the same run every time.

use armv4t_emu::{reg, Cpu, Exception, Memory, Mode};

use crate::board::{Board, Model, Power, Watch, WatchKind, Width};
use crate::ctx::{Core, Ctx, Event, NEVER};
use crate::devices::ide::{DiskKind, DmaWord};
use crate::devices::memcon::{alias_sdram, Kind};

pub struct Config {
    /// Which iPod: the 4G mono unless set.
    pub model: Model,
    /// `boardHwSwInterfaceRev`: 0x00050013 or 0x00050014 on the 4G mono,
    /// 0x0007xxxx on the mini 2G.
    pub board_rev: u32,
    /// Instructions per microsecond of virtual time.
    pub cycles_per_us: u64,
    /// Unix time the PCF50605's clock starts at.
    pub rtc_epoch: u64,
    pub power: Power,
    /// What the drive reports in its IDENTIFY reply.
    pub disk_kind: DiskKind,
    /// `sysinfo`'s `PolicyFlags`; bit 0 caps the volume as on EU players.
    /// Without it the word is RAM's fill, whose bit 0 is set.
    pub policy_flags: Option<u32>,
}

impl Default for Config {
    fn default() -> Config {
        Config::for_model(Model::Mono4g)
    }
}

impl Config {
    /// The defaults for `model`, with its usual board revision.
    pub fn for_model(model: Model) -> Config {
        Config {
            model,
            board_rev: model.default_board_rev(),
            cycles_per_us: 80,
            rtc_epoch: 1_767_225_600, // 2026-01-01 00:00:00 UTC
            power: Power::Battery,
            disk_kind: DiskKind::Hdd,
            policy_flags: None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    /// The firmware asked the device controller for a system reset.
    Reset,
    /// Both cores are asleep with nothing scheduled to wake them.
    Deadlock,
    /// The step limit was reached.
    StepLimit,
    /// The LCD drew a screen and then went quiet.
    ScreenDrawn,
    /// A core is about to execute an instruction at a breakpoint.
    Breakpoint { core: Core, pc: u32 },
    /// A core's last instruction accessed a watched address.
    Watchpoint { core: Core, addr: u32, kind: WatchKind },
}

impl Stop {
    pub fn describe(&self) -> &'static str {
        match self {
            Stop::Reset => "the firmware requested a system reset",
            Stop::Deadlock => "both cores are asleep with nothing to wake them",
            Stop::StepLimit => "step limit",
            Stop::ScreenDrawn => "the LCD drew a screen and went quiet",
            Stop::Breakpoint { .. } => "breakpoint",
            Stop::Watchpoint { .. } => "watchpoint",
        }
    }
}

pub struct System {
    pub cpu: Cpu,
    pub cop: Cpu,
    pub board: Board,
    pub ctx: Ctx,
    pub steps: u64,
    /// Instructions each core has executed, CPU then COP.
    pub retired: [u64; 2],
    breakpoints: Vec<u32>,
    /// The core to run next within the current step: 0 for the CPU, 1 for the
    /// COP. A stop can fall between the two, and the step resumes there.
    next_core: usize,
    /// The core stopped at a breakpoint, which runs its instruction on resume.
    resume_past: Option<Core>,
}

struct Bus<'a> {
    board: &'a mut Board,
    ctx: &'a mut Ctx,
}

impl Memory for Bus<'_> {
    fn r8(&mut self, a: u32) -> u8 {
        self.board.read(self.ctx, a, Width::W8, Kind::Read) as u8
    }
    fn r16(&mut self, a: u32) -> u16 {
        self.board.read(self.ctx, a, Width::W16, Kind::Read) as u16
    }
    fn r32(&mut self, a: u32) -> u32 {
        self.board.read(self.ctx, a, Width::W32, Kind::Read)
    }
    fn w8(&mut self, a: u32, v: u8) {
        self.board.write(self.ctx, a, Width::W8, v as u32)
    }
    fn w16(&mut self, a: u32, v: u16) {
        self.board.write(self.ctx, a, Width::W16, v as u32)
    }
    fn w32(&mut self, a: u32, v: u32) {
        self.board.write(self.ctx, a, Width::W32, v)
    }
    fn x16(&mut self, a: u32) -> u16 {
        self.board.read(self.ctx, a, Width::W16, Kind::Execute) as u16
    }
    fn x32(&mut self, a: u32) -> u32 {
        self.board.read(self.ctx, a, Width::W32, Kind::Execute)
    }
}

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::User => "usr",
        Mode::Fiq => "fiq",
        Mode::Irq => "irq",
        Mode::Supervisor => "svc",
        Mode::Abort => "abt",
        Mode::Undefined => "und",
        Mode::System => "sys",
    }
}

impl System {
    pub fn new(cfg: &Config, firmware: &[u8], disk: Vec<u8>) -> Result<System, String> {
        let mut sys = System {
            cpu: Cpu::new(),
            cop: Cpu::new(),
            board: Board::new(cfg.model, cfg.board_rev, cfg.rtc_epoch, cfg.power, disk),
            ctx: Ctx::new(cfg.cycles_per_us),
            steps: 0,
            retired: [0; 2],
            breakpoints: Vec::new(),
            next_core: 0,
            resume_past: None,
        };
        sys.board.eide.drive.kind = cfg.disk_kind;
        if cfg.model == Model::Color4g {
            sys.board.lcd_frame(&mut sys.ctx);
        }
        crate::hle::boot(firmware, &mut sys.board, &mut sys.ctx, &mut sys.cpu, &mut sys.cop, cfg.board_rev, cfg.policy_flags)?;
        Ok(sys)
    }

    /// Plugs the player into a computer's USB port, or unplugs it: USB power
    /// on GPIO and a host on the USB controller.
    pub fn set_usb(&mut self, plugged: bool) {
        self.board.set_usb_power(plugged);
        self.board.usb.set_plugged(&mut self.ctx, plugged);
    }

    pub fn pc(&self, core: Core) -> u32 {
        let c = match core {
            Core::Cpu => &self.cpu,
            Core::Cop => &self.cop,
        };
        c.reg_get(c.mode(), reg::PC)
    }

    /// Adds a breakpoint. It hits when a core is about to execute at `addr`,
    /// or at the same physical address after the core's memory controller,
    /// so 0xd31b4 and 0x100d31b4 are the same place once 3.1.1 maps SDRAM at 0.
    /// Breakpoints count: adding one twice needs two removals, so a script's
    /// probes and GDB can share an address.
    pub fn add_breakpoint(&mut self, addr: u32) {
        self.breakpoints.push(addr);
    }

    pub fn remove_breakpoint(&mut self, addr: u32) -> bool {
        match self.breakpoints.iter().position(|&b| b == addr) {
            Some(i) => {
                self.breakpoints.remove(i);
                true
            }
            None => false,
        }
    }

    /// Adds a watchpoint on `len` bytes of physical memory from `addr`.
    pub fn add_watchpoint(&mut self, addr: u32, len: u32, kind: WatchKind) {
        self.board.watches.push(Watch { addr, len, kind });
    }

    pub fn remove_watchpoint(&mut self, addr: u32, len: u32, kind: WatchKind) -> bool {
        match self.board.watches.iter().position(|w| w.addr == addr && w.len == len && w.kind == kind) {
            Some(i) => {
                self.board.watches.remove(i);
                true
            }
            None => false,
        }
    }

    /// Runs until `cycles` of virtual time, or until a stop.
    pub fn run_to_cycle(&mut self, cycles: u64) -> Result<(), Stop> {
        while self.ctx.cycles < cycles {
            self.step()?;
        }
        Ok(())
    }

    /// Whether `core` executing at `pc` is at `addr`, by the breakpoint rule.
    pub fn is_at(&self, core: Core, pc: u32, addr: u32) -> bool {
        addr == pc || alias_sdram(addr) == self.board.memcon[core.idx()].translate(pc, Kind::Execute)
    }

    fn at_breakpoint(&self, core: Core, pc: u32) -> bool {
        self.breakpoints.iter().any(|&b| self.is_at(core, pc, b))
    }

    /// Runs one instruction on each running core, then advances devices and
    /// time by one cycle. A breakpoint or watchpoint stops it between cores;
    /// the next call finishes the step.
    pub fn step(&mut self) -> Result<(), Stop> {
        while self.next_core < 2 {
            let core = [Core::Cpu, Core::Cop][self.next_core];
            if !self.board.cpucon.is_running(core) {
                self.next_core += 1;
                continue;
            }
            let cpu = match core {
                Core::Cpu => &mut self.cpu,
                Core::Cop => &mut self.cop,
            };
            let mode = cpu.mode();
            let mut pc = cpu.reg_get(mode, reg::PC);
            // With the local vector table on, the exception vectors come from EVP.
            if self.board.cachecon.local_evt && pc < 0x20 && pc & 3 == 0 {
                pc = self.board.evp.vectors[(pc / 4) as usize];
                cpu.reg_set(mode, reg::PC, pc);
            }
            let resuming = self.resume_past == Some(core);
            if resuming {
                self.resume_past = None;
            }
            if !resuming && !self.breakpoints.is_empty() && self.at_breakpoint(core, pc) {
                self.resume_past = Some(core);
                return Err(Stop::Breakpoint { core, pc });
            }
            let cpu = match core {
                Core::Cpu => &mut self.cpu,
                Core::Cop => &mut self.cop,
            };
            self.ctx.core = core;
            self.ctx.pc = pc;
            self.ctx.mode = mode_name(mode);
            cpu.step(&mut Bus { board: &mut self.board, ctx: &mut self.ctx });
            self.retired[core.idx()] += 1;
            self.next_core += 1;
            if let Some((addr, kind)) = self.board.watch_hit.take() {
                return Err(Stop::Watchpoint { core, addr, kind });
            }
        }
        self.next_core = 0;

        self.board.eide.drive.tick();
        match self.board.eide.next_dma() {
            Some(DmaWord::ToMemory(addr)) => {
                let v = self.board.eide.drive.data_read16(&mut self.ctx);
                self.board.dma_write16(addr, v);
            }
            Some(DmaWord::FromMemory(addr)) => {
                let v = self.board.dma_read16(addr);
                self.board.eide.drive.data_write16(&mut self.ctx, v);
            }
            None => {}
        }

        self.board.tick_audio(&mut self.ctx);
        if self.board.pp5002.wheel.pending() && self.ctx.deadline(Event::Wheel) == NEVER {
            self.ctx.schedule(Event::Wheel, self.ctx.cycles + 1);
        }

        self.steps += 1;
        self.ctx.cycles += 1;
        self.run_events();
        self.deliver_interrupts();

        if self.ctx.reset_requested {
            return Err(Stop::Reset);
        }

        if !self.board.cpucon.is_running(Core::Cpu) && !self.board.cpucon.is_running(Core::Cop) {
            // DMA paced by I2S needs every cycle, so time does not skip while
            // a channel runs.
            let idle = !self.board.eide.drive.dmarq
                && !self.drive_busy()
                && !self.board.apb_dma.busy()
                && !self.board.video_dma.busy()
                && !self.board.i2s.pp5002_running();
            if idle {
                let next = self.ctx.next_deadline();
                if next == NEVER {
                    return Err(Stop::Deadlock);
                }
                // Nothing runs until the next event, so skip to it.
                if next > self.ctx.cycles {
                    self.ctx.cycles = next;
                    self.run_events();
                    self.deliver_interrupts();
                }
            }
        }
        Ok(())
    }

    /// Runs until `max_steps`, a reset or a deadlock. With `quiet_steps`,
    /// also stops once the LCD has taken at least 1000 writes and then none
    /// for that many steps.
    pub fn run(&mut self, max_steps: u64, quiet_steps: Option<u64>) -> Stop {
        let mut last_writes = 0;
        let mut last_change = 0;
        while self.steps < max_steps {
            if let Err(stop) = self.step() {
                return stop;
            }
            if let Some(quiet) = quiet_steps {
                if self.steps & 0xfff == 0 {
                    let w = self.board.lcd_writes();
                    if w != last_writes {
                        last_writes = w;
                        last_change = self.steps;
                    } else if w >= 1000 && self.steps - last_change >= quiet {
                        return Stop::ScreenDrawn;
                    }
                }
            }
        }
        Stop::StepLimit
    }

    /// Runs for `us` microseconds of virtual time, or until a stop.
    pub fn run_for_us(&mut self, us: u64) -> Result<(), Stop> {
        self.run_to_cycle(self.ctx.cycles + us * self.ctx.cycles_per_us)
    }

    fn drive_busy(&self) -> bool {
        self.board.eide.drive.is_busy()
    }

    fn run_events(&mut self) {
        while self.ctx.next_deadline() <= self.ctx.cycles {
            if self.ctx.deadline(Event::Timer1) <= self.ctx.cycles {
                self.board.timer1.fire(&mut self.ctx);
            }
            if self.ctx.deadline(Event::Timer2) <= self.ctx.cycles {
                self.board.timer2.fire(&mut self.ctx);
            }
            if self.ctx.deadline(Event::Usb) <= self.ctx.cycles {
                self.board.usb_fire(&mut self.ctx);
            }
            if self.ctx.deadline(Event::LcdFrame) <= self.ctx.cycles {
                self.board.lcd_frame(&mut self.ctx);
            }
            if self.ctx.deadline(Event::Wheel) <= self.ctx.cycles {
                self.board.wheel_step(&mut self.ctx);
            }
            if self.ctx.deadline(Event::WakeCpu) <= self.ctx.cycles {
                self.ctx.cancel(Event::WakeCpu);
                self.board.cpucon.wake(Core::Cpu);
            }
            if self.ctx.deadline(Event::WakeCop) <= self.ctx.cycles {
                self.ctx.cancel(Event::WakeCop);
                self.board.cpucon.wake(Core::Cop);
            }
        }
    }

    fn deliver_interrupts(&mut self) {
        let lines = self.board.lines();
        let (cpu_status, cop_status) = self.board.intcon.status(lines);
        for (core, status) in [(Core::Cpu, cpu_status), (Core::Cop, cop_status)] {
            let cpu = match core {
                Core::Cpu => &mut self.cpu,
                Core::Cop => &mut self.cop,
            };
            for (pending, exception, vector) in
                [(status.irq, Exception::Interrupt, 6), (status.fiq, Exception::FastInterrupt, 7)]
            {
                if !pending {
                    continue;
                }
                self.board.cpucon.wake_on_interrupt(core);
                let enabled = match exception {
                    Exception::Interrupt => cpu.irq_enable(),
                    _ => cpu.fiq_enable(),
                };
                if enabled {
                    cpu.exception(exception);
                    if self.board.cachecon.local_evt {
                        let mode = cpu.mode();
                        cpu.reg_set(mode, reg::PC, self.board.evp.vectors[vector]);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A firmware partition holding one `osos` that both cores run:
    /// 0x00 mov r0, #1; 0x04 ldr r1, =0x10001000; 0x08 str r0, [r1];
    /// 0x0c add r0, r0, #1; 0x10 b 0x10.
    fn tiny_firmware() -> Vec<u8> {
        let code: [u32; 6] = [0xe3a0_0001, 0xe59f_1008, 0xe581_0000, 0xe280_0001, 0xeaff_fffe, 0x1000_1000];
        let mut fw = vec![0u8; 0x400];
        fw[0x100..0x104].copy_from_slice(b"]ih[");
        fw[0x104..0x108].copy_from_slice(&0u32.to_le_bytes()); // directory at 0x200
        fw[0x10a..0x10c].copy_from_slice(&3u16.to_le_bytes());
        let entry = |o: usize, v: u32, fw: &mut Vec<u8>| fw[0x200 + o..0x204 + o].copy_from_slice(&v.to_le_bytes());
        entry(0, u32::from_be_bytes(*b"!ATA"), &mut fw);
        entry(4, u32::from_be_bytes(*b"osos"), &mut fw);
        entry(12, 0x100, &mut fw); // image at 0x300
        entry(16, 24, &mut fw);
        entry(20, 0x1000_0000, &mut fw);
        for (i, w) in code.iter().enumerate() {
            fw[0x300 + 4 * i..0x304 + 4 * i].copy_from_slice(&w.to_le_bytes());
        }
        fw
    }

    fn tiny_system() -> System {
        let mut sys = System::new(&Config::default(), &tiny_firmware(), vec![0; 1 << 20]).unwrap();
        sys.ctx.quiet = true;
        sys
    }

    fn r0(sys: &System, core: Core) -> u32 {
        let c = if core == Core::Cpu { &sys.cpu } else { &sys.cop };
        c.reg_get(c.mode(), 0)
    }

    #[test]
    fn a_breakpoint_stops_before_the_instruction_at_its_physical_address() {
        let mut sys = tiny_system();
        // The uncached alias of 0x1000000c is the same physical instruction.
        sys.add_breakpoint(0x9000_000c);
        assert_eq!(sys.run(1000, None), Stop::Breakpoint { core: Core::Cpu, pc: 0x1000_000c });
        assert_eq!(r0(&sys, Core::Cpu), 1);
        // Resuming hits the same breakpoint on the other core, then runs on.
        assert_eq!(sys.run(1000, None), Stop::Breakpoint { core: Core::Cop, pc: 0x1000_000c });
        assert_eq!(sys.run(1000, None), Stop::StepLimit);
        assert_eq!((r0(&sys, Core::Cpu), r0(&sys, Core::Cop)), (2, 2));
    }

    #[test]
    fn stopping_at_a_breakpoint_does_not_change_the_run() {
        let mut plain = tiny_system();
        plain.run(3, None);
        let mut stopped = tiny_system();
        stopped.add_breakpoint(0x1000_0008);
        while stopped.steps < 3 {
            let _ = stopped.run(3, None);
        }
        assert_eq!(stopped.pc(Core::Cpu), plain.pc(Core::Cpu));
        assert_eq!(stopped.pc(Core::Cop), plain.pc(Core::Cop));
        assert_eq!(stopped.ctx.cycles, plain.ctx.cycles);
    }

    #[test]
    fn a_breakpoint_added_after_resuming_is_not_skipped() {
        let mut sys = tiny_system();
        sys.add_breakpoint(0x1000_0004);
        assert_eq!(sys.run(1000, None), Stop::Breakpoint { core: Core::Cpu, pc: 0x1000_0004 });
        sys.remove_breakpoint(0x1000_0004);
        sys.step().unwrap();
        sys.add_breakpoint(0x1000_0008);
        assert_eq!(sys.run(1000, None), Stop::Breakpoint { core: Core::Cpu, pc: 0x1000_0008 });
    }

    #[test]
    fn a_write_watchpoint_stops_after_the_store() {
        let mut sys = tiny_system();
        sys.add_watchpoint(0x1000_1000, 4, WatchKind::Write);
        assert_eq!(
            sys.run(1000, None),
            Stop::Watchpoint { core: Core::Cpu, addr: 0x1000_1000, kind: WatchKind::Write }
        );
        assert_eq!(sys.board.sdram[0x1000], 1);
        assert_eq!(sys.pc(Core::Cpu), 0x1000_000c);
    }
}
