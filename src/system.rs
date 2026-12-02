//! The whole system: both cores, the board and virtual time, stepped on one
//! thread. A run with the same inputs is the same run every time.

use armv4t_emu::{reg, Cpu, Exception, Memory, Mode};

use crate::board::{Board, Power, Width};
use crate::ctx::{Core, Ctx, Event, NEVER};
use crate::devices::ide::DmaWord;
use crate::devices::memcon::Kind;

pub struct Config {
    /// `boardHwSwInterfaceRev`: 0x00050013 or 0x00050014 on the 4G mono.
    pub board_rev: u32,
    /// Instructions per microsecond of virtual time.
    pub cycles_per_us: u64,
    /// Unix time the PCF50605's clock starts at.
    pub rtc_epoch: u64,
    pub power: Power,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            board_rev: 0x0005_0014,
            cycles_per_us: 80,
            rtc_epoch: 1_767_225_600, // 2026-01-01 00:00:00 UTC
            power: Power::Battery,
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
}

impl Stop {
    pub fn describe(&self) -> &'static str {
        match self {
            Stop::Reset => "the firmware requested a system reset",
            Stop::Deadlock => "both cores are asleep with nothing to wake them",
            Stop::StepLimit => "step limit",
            Stop::ScreenDrawn => "the LCD drew a screen and went quiet",
        }
    }
}

pub struct System {
    pub cpu: Cpu,
    pub cop: Cpu,
    pub board: Board,
    pub ctx: Ctx,
    pub steps: u64,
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
            board: Board::new(cfg.board_rev, cfg.rtc_epoch, cfg.power, disk),
            ctx: Ctx::new(cfg.cycles_per_us),
            steps: 0,
        };
        crate::hle::boot(firmware, &mut sys.board, &mut sys.ctx, &mut sys.cpu, &mut sys.cop, cfg.board_rev)?;
        Ok(sys)
    }

    pub fn pc(&self, core: Core) -> u32 {
        let c = match core {
            Core::Cpu => &self.cpu,
            Core::Cop => &self.cop,
        };
        c.reg_get(c.mode(), reg::PC)
    }

    /// Runs one instruction on each running core, then advances devices and
    /// time by one cycle.
    pub fn step(&mut self) -> Result<(), Stop> {
        for core in [Core::Cpu, Core::Cop] {
            if !self.board.cpucon.is_running(core) {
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
            self.ctx.core = core;
            self.ctx.pc = pc;
            self.ctx.mode = mode_name(mode);
            cpu.step(&mut Bus { board: &mut self.board, ctx: &mut self.ctx });
        }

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
            let idle = !self.board.eide.drive.dmarq && !self.drive_busy() && !self.board.apb_dma.busy();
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
                    let w = self.board.lcd.writes;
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
        let end = self.ctx.cycles + us * self.ctx.cycles_per_us;
        while self.ctx.cycles < end {
            self.step()?;
        }
        Ok(())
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
