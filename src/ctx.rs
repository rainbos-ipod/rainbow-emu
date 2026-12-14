//! State shared by every device during an access: the virtual clock, the
//! accessing core, scheduled events and the log of unimplemented accesses.

use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Core {
    Cpu,
    Cop,
}

impl Core {
    pub fn name(self) -> &'static str {
        match self {
            Core::Cpu => "CPU",
            Core::Cop => "COP",
        }
    }

    pub fn idx(self) -> usize {
        self as usize
    }
}

/// Things that happen at a point in virtual time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Timer1 = 0,
    Timer2 = 1,
    WakeCpu = 2,
    WakeCop = 3,
    Usb = 4,
    /// The 4G Color's LCD controller changes its frame signal.
    LcdFrame = 5,
    /// The 3G's touch wheel makes its next queued step.
    Wheel = 6,
}

pub const EVENT_COUNT: usize = 7;
pub const NEVER: u64 = u64::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    Read,
    Write,
}

pub struct Ctx {
    /// Virtual time in CPU cycles. One step of the system is one cycle.
    pub cycles: u64,
    pub cycles_per_us: u64,
    /// The core whose access is being handled.
    pub core: Core,
    /// Address of the instruction making the access.
    pub pc: u32,
    /// Processor mode of the accessing core, for the trace.
    pub mode: &'static str,
    deadlines: [u64; EVENT_COUNT],
    pub reset_requested: bool,
    unimplemented: BTreeSet<(&'static str, u32, Access)>,
    pub quiet: bool,
}

impl Ctx {
    pub fn new(cycles_per_us: u64) -> Ctx {
        Ctx {
            cycles: 0,
            cycles_per_us,
            core: Core::Cpu,
            pc: 0,
            mode: "svc",
            deadlines: [NEVER; EVENT_COUNT],
            reset_requested: false,
            unimplemented: BTreeSet::new(),
            quiet: false,
        }
    }

    pub fn now_us(&self) -> u64 {
        self.cycles / self.cycles_per_us
    }

    pub fn us_to_cycles(&self, us: u64) -> u64 {
        us.saturating_mul(self.cycles_per_us)
    }

    pub fn schedule(&mut self, ev: Event, at: u64) {
        self.deadlines[ev as usize] = at;
    }

    pub fn cancel(&mut self, ev: Event) {
        self.deadlines[ev as usize] = NEVER;
    }

    pub fn deadline(&self, ev: Event) -> u64 {
        self.deadlines[ev as usize]
    }

    pub fn next_deadline(&self) -> u64 {
        *self.deadlines.iter().min().unwrap()
    }

    /// Records an access the emulator does not model. Each distinct
    /// (device, offset, kind) is reported once.
    pub fn unimplemented(&mut self, device: &'static str, offset: u32, access: Access) {
        if self.unimplemented.insert((device, offset, access)) && !self.quiet {
            eprintln!(
                "unimplemented: {} {:?} {} +{:#x} (pc {:#010x})",
                self.core.name(),
                access,
                device,
                offset,
                self.pc
            );
        }
    }

    pub fn unimplemented_accesses(&self) -> impl Iterator<Item = &(&'static str, u32, Access)> {
        self.unimplemented.iter()
    }
}
