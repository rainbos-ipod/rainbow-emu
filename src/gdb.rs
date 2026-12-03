//! A GDB server over TCP, through gdbstub. The CPU is thread 1 and the COP
//! thread 2. The cores run in lockstep, so continuing or stepping one runs
//! both: a step on a thread runs until that core has executed one instruction,
//! and scheduler locking is accepted but cannot hold the other core still.
//! Breakpoints match like `System::add_breakpoint`, so 0x100d31b4 also stops
//! at 0xd31b4. Memory goes through the thread's memory controller and reaches
//! only RAM; device registers read as an error.

use std::net::TcpListener;

use armv4t_emu::reg;
use gdbstub::common::{Signal, Tid};
use gdbstub::conn::{Connection, ConnectionExt};
use gdbstub::stub::run_blocking::{self, BlockingEventLoop};
use gdbstub::stub::{DisconnectReason, GdbStub, MultiThreadStopReason};
use gdbstub::target::ext::base::multithread::{
    MultiThreadBase, MultiThreadResume, MultiThreadResumeOps, MultiThreadSchedulerLocking,
    MultiThreadSchedulerLockingOps, MultiThreadSingleStep, MultiThreadSingleStepOps,
};
use gdbstub::target::ext::base::BaseOps;
use gdbstub::target::ext::breakpoints::{
    self, Breakpoints, BreakpointsOps, HwWatchpoint, HwWatchpointOps, SwBreakpoint, SwBreakpointOps,
};
use gdbstub::target::{Target, TargetError, TargetResult};
use gdbstub_arch::arm::reg::ArmCoreRegs;
use gdbstub_arch::arm::{ArmBreakpointKind, Armv4t};

use crate::board::{WatchKind, Width};
use crate::ctx::Core;
use crate::devices::memcon::Kind;
use crate::system::{Stop, System};

/// Steps between checks for an interrupt from GDB.
const POLL_STEPS: u64 = 4096;

struct GdbTarget<'a> {
    sys: &'a mut System,
    /// Called at breakpoints GDB did not set, such as a script's probe
    /// points; the run then goes on.
    other_breakpoint: &'a mut dyn FnMut(&mut System, Core, u32),
    /// GDB's breakpoints and watchpoints, also set in `sys`.
    breakpoints: Vec<u32>,
    watchpoints: Vec<(u32, u32, WatchKind)>,
    /// The core to single-step, or None to continue.
    stepping: Option<Core>,
}

fn tid(core: Core) -> Tid {
    Tid::new(core.idx() + 1).unwrap()
}

fn core_of(tid: Tid) -> Result<Core, String> {
    match tid.get() {
        1 => Ok(Core::Cpu),
        2 => Ok(Core::Cop),
        n => Err(format!("no thread {n}")),
    }
}

enum RunEvent {
    IncomingData,
    Stopped(MultiThreadStopReason<u32>),
}

impl GdbTarget<'_> {
    fn cpu(&mut self, core: Core) -> &mut armv4t_emu::Cpu {
        match core {
            Core::Cpu => &mut self.sys.cpu,
            Core::Cop => &mut self.sys.cop,
        }
    }

    fn run(&mut self, mut incoming: impl FnMut() -> bool) -> RunEvent {
        let target = self.stepping.map(|c| (c, self.sys.retired[c.idx()] + 1));
        let mut n = 0u64;
        loop {
            if let Some((core, count)) = target {
                if self.sys.retired[core.idx()] >= count {
                    return RunEvent::Stopped(MultiThreadStopReason::DoneStep);
                }
            }
            n += 1;
            if n % POLL_STEPS == 0 && incoming() {
                return RunEvent::IncomingData;
            }
            let stop = match self.sys.step() {
                Ok(()) => continue,
                Err(stop) => stop,
            };
            let reason = match stop {
                Stop::Breakpoint { core, pc } => {
                    if !self.breakpoints.iter().any(|&b| self.sys.is_at(core, pc, b)) {
                        (self.other_breakpoint)(self.sys, core, pc);
                        continue;
                    }
                    MultiThreadStopReason::SwBreak(tid(core))
                }
                Stop::Watchpoint { core, addr, kind } => MultiThreadStopReason::Watch {
                    tid: tid(core),
                    kind: match kind {
                        WatchKind::Read => breakpoints::WatchKind::Read,
                        WatchKind::Write => breakpoints::WatchKind::Write,
                        WatchKind::Access => breakpoints::WatchKind::ReadWrite,
                    },
                    addr,
                },
                // A reset or both cores asleep for good: stop so GDB can look.
                _ => MultiThreadStopReason::Signal(Signal::SIGSTOP),
            };
            return RunEvent::Stopped(reason);
        }
    }

    fn translate(&self, core: Core, addr: u32, kind: Kind) -> u32 {
        self.sys.board.memcon[core.idx()].translate(addr, kind)
    }
}

impl Target for GdbTarget<'_> {
    type Arch = Armv4t;
    type Error = String;

    fn base_ops(&mut self) -> BaseOps<'_, Self::Arch, Self::Error> {
        BaseOps::MultiThread(self)
    }

    fn support_breakpoints(&mut self) -> Option<BreakpointsOps<'_, Self>> {
        Some(self)
    }
}

impl MultiThreadBase for GdbTarget<'_> {
    fn read_registers(&mut self, regs: &mut ArmCoreRegs, tid: Tid) -> TargetResult<(), Self> {
        let cpu = self.cpu(core_of(tid).map_err(TargetError::Fatal)?);
        let mode = cpu.mode();
        for i in 0..13 {
            regs.r[i] = cpu.reg_get(mode, i as u8);
        }
        regs.sp = cpu.reg_get(mode, reg::SP);
        regs.lr = cpu.reg_get(mode, reg::LR);
        regs.pc = cpu.reg_get(mode, reg::PC);
        regs.cpsr = cpu.reg_get(mode, reg::CPSR);
        Ok(())
    }

    fn write_registers(&mut self, regs: &ArmCoreRegs, tid: Tid) -> TargetResult<(), Self> {
        let cpu = self.cpu(core_of(tid).map_err(TargetError::Fatal)?);
        let mode = cpu.mode();
        for i in 0..13 {
            cpu.reg_set(mode, i as u8, regs.r[i]);
        }
        cpu.reg_set(mode, reg::SP, regs.sp);
        cpu.reg_set(mode, reg::LR, regs.lr);
        cpu.reg_set(mode, reg::PC, regs.pc);
        // CPSR last: it can change the mode the others belong to.
        cpu.reg_set(mode, reg::CPSR, regs.cpsr);
        Ok(())
    }

    fn read_addrs(&mut self, start: u32, data: &mut [u8], tid: Tid) -> TargetResult<usize, Self> {
        let core = core_of(tid).map_err(TargetError::Fatal)?;
        for (i, byte) in data.iter_mut().enumerate() {
            let phys = self.translate(core, start.wrapping_add(i as u32), Kind::Read);
            match self.sys.board.peek(phys, Width::W8) {
                Some(v) => *byte = v as u8,
                None if i == 0 => return Err(TargetError::NonFatal),
                None => return Ok(i),
            }
        }
        Ok(data.len())
    }

    fn write_addrs(&mut self, start: u32, data: &[u8], tid: Tid) -> TargetResult<(), Self> {
        let core = core_of(tid).map_err(TargetError::Fatal)?;
        for (i, &byte) in data.iter().enumerate() {
            let phys = self.translate(core, start.wrapping_add(i as u32), Kind::Write);
            if !self.sys.board.poke8(phys, byte) {
                return Err(TargetError::NonFatal);
            }
        }
        Ok(())
    }

    fn list_active_threads(&mut self, register_thread: &mut dyn FnMut(Tid)) -> Result<(), Self::Error> {
        register_thread(tid(Core::Cpu));
        register_thread(tid(Core::Cop));
        Ok(())
    }

    fn support_resume(&mut self) -> Option<MultiThreadResumeOps<'_, Self>> {
        Some(self)
    }
}

impl MultiThreadResume for GdbTarget<'_> {
    fn resume(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }

    fn clear_resume_actions(&mut self) -> Result<(), Self::Error> {
        self.stepping = None;
        Ok(())
    }

    fn set_resume_action_continue(&mut self, _tid: Tid, signal: Option<Signal>) -> Result<(), Self::Error> {
        match signal {
            Some(_) => Err("signals are not supported".into()),
            None => Ok(()),
        }
    }

    fn support_single_step(&mut self) -> Option<MultiThreadSingleStepOps<'_, Self>> {
        Some(self)
    }

    fn support_scheduler_locking(&mut self) -> Option<MultiThreadSchedulerLockingOps<'_, Self>> {
        Some(self)
    }
}

impl MultiThreadSchedulerLocking for GdbTarget<'_> {
    /// Accepted but not honoured: the cores run in lockstep, so the other core
    /// runs while one steps.
    fn set_resume_action_scheduler_lock(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl MultiThreadSingleStep for GdbTarget<'_> {
    fn set_resume_action_step(&mut self, tid: Tid, signal: Option<Signal>) -> Result<(), Self::Error> {
        if signal.is_some() {
            return Err("signals are not supported".into());
        }
        self.stepping = Some(core_of(tid)?);
        Ok(())
    }
}

impl Breakpoints for GdbTarget<'_> {
    fn support_sw_breakpoint(&mut self) -> Option<SwBreakpointOps<'_, Self>> {
        Some(self)
    }

    fn support_hw_watchpoint(&mut self) -> Option<HwWatchpointOps<'_, Self>> {
        Some(self)
    }
}

impl SwBreakpoint for GdbTarget<'_> {
    fn add_sw_breakpoint(&mut self, addr: u32, _kind: ArmBreakpointKind) -> TargetResult<bool, Self> {
        self.breakpoints.push(addr);
        self.sys.add_breakpoint(addr);
        Ok(true)
    }

    fn remove_sw_breakpoint(&mut self, addr: u32, _kind: ArmBreakpointKind) -> TargetResult<bool, Self> {
        let Some(i) = self.breakpoints.iter().position(|&b| b == addr) else {
            return Ok(false);
        };
        self.breakpoints.remove(i);
        Ok(self.sys.remove_breakpoint(addr))
    }
}

fn watch_kind(kind: breakpoints::WatchKind) -> WatchKind {
    match kind {
        breakpoints::WatchKind::Read => WatchKind::Read,
        breakpoints::WatchKind::Write => WatchKind::Write,
        breakpoints::WatchKind::ReadWrite => WatchKind::Access,
    }
}

impl HwWatchpoint for GdbTarget<'_> {
    fn add_hw_watchpoint(&mut self, addr: u32, len: u32, kind: breakpoints::WatchKind) -> TargetResult<bool, Self> {
        let kind = watch_kind(kind);
        self.watchpoints.push((addr, len, kind));
        self.sys.add_watchpoint(addr, len, kind);
        Ok(true)
    }

    fn remove_hw_watchpoint(&mut self, addr: u32, len: u32, kind: breakpoints::WatchKind) -> TargetResult<bool, Self> {
        let kind = watch_kind(kind);
        let Some(i) = self.watchpoints.iter().position(|&w| w == (addr, len, kind)) else {
            return Ok(false);
        };
        self.watchpoints.remove(i);
        Ok(self.sys.remove_watchpoint(addr, len, kind))
    }
}

struct EventLoop<'a>(std::marker::PhantomData<&'a ()>);

impl<'a> BlockingEventLoop for EventLoop<'a> {
    type Target = GdbTarget<'a>;
    type Connection = Box<dyn ConnectionExt<Error = std::io::Error>>;
    type StopReason = MultiThreadStopReason<u32>;

    #[allow(clippy::type_complexity)]
    fn wait_for_stop_reason(
        target: &mut Self::Target,
        conn: &mut Self::Connection,
    ) -> Result<
        run_blocking::Event<Self::StopReason>,
        run_blocking::WaitForStopReasonError<<Self::Target as Target>::Error, <Self::Connection as Connection>::Error>,
    > {
        match target.run(|| conn.peek().map(|b| b.is_some()).unwrap_or(true)) {
            RunEvent::IncomingData => {
                let byte = conn.read().map_err(run_blocking::WaitForStopReasonError::Connection)?;
                Ok(run_blocking::Event::IncomingData(byte))
            }
            RunEvent::Stopped(reason) => Ok(run_blocking::Event::TargetStopped(reason)),
        }
    }

    fn on_interrupt(_target: &mut Self::Target) -> Result<Option<Self::StopReason>, <Self::Target as Target>::Error> {
        Ok(Some(MultiThreadStopReason::Signal(Signal::SIGINT)))
    }
}

/// Waits for GDB on `127.0.0.1:port` and serves it until it detaches. GDB's
/// breakpoints and watchpoints are removed when it goes. Breakpoints GDB did
/// not set go to `other_breakpoint`. Returns an error if GDB kills the target
/// or the connection fails.
pub fn serve(
    sys: &mut System,
    port: u16,
    other_breakpoint: &mut dyn FnMut(&mut System, Core, u32),
) -> Result<(), String> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("port {port}: {e}"))?;
    eprintln!("waiting for GDB on 127.0.0.1:{port}");
    let (stream, _) = listener.accept().map_err(|e| format!("port {port}: {e}"))?;
    let conn: Box<dyn ConnectionExt<Error = std::io::Error>> = Box::new(stream);
    let mut target = GdbTarget {
        sys,
        other_breakpoint,
        breakpoints: Vec::new(),
        watchpoints: Vec::new(),
        stepping: None,
    };
    let result = GdbStub::new(conn).run_blocking::<EventLoop<'_>>(&mut target);
    for b in std::mem::take(&mut target.breakpoints) {
        target.sys.remove_breakpoint(b);
    }
    for (addr, len, kind) in std::mem::take(&mut target.watchpoints) {
        target.sys.remove_watchpoint(addr, len, kind);
    }
    match result {
        Ok(DisconnectReason::Disconnect) => Ok(()),
        Ok(DisconnectReason::Kill) => Err("GDB killed the run".into()),
        Ok(other) => Err(format!("GDB session ended: {other:?}")),
        Err(e) => Err(format!("GDB: {e}")),
    }
}
