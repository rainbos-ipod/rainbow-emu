//! Processor control: running, sleeping and timed waits for each core.

use crate::ctx::{Access, Core, Ctx, Event};
use crate::devices::Dev;

const FLOW_MASK: u32 = 0b111 << 29;
const PROC_SLEEP: u32 = 1 << 31;
const PROC_WAIT_CNT: u32 = 1 << 30;
const PROC_WAKE_INT: u32 = 1 << 29;
const PROC_CNT_CLKS: u32 = 1 << 27;
const PROC_CNT_USEC: u32 = 1 << 25;
const PROC_CNT_MSEC: u32 = 1 << 24;
const PROC_CNT_SEC: u32 = 1 << 23;
const PROC_CNT_MASK: u32 = 0b11111 << 23;

#[derive(Default)]
pub struct CpuCon {
    ctl: [u32; 2],
    /// The PP5002's registers instead: see `pp5002_r32`.
    pp5002: bool,
    /// `PROC_STAT`'s other bits, which keep what is written.
    pp5002_stat: u32,
}

/// The PP5002's `CPU_CTL` and `COP_CTL` values (Rockbox's `pp5002.h`).
const PP5002_SLEEP: u32 = 0xca;
const PP5002_WAKE: u32 = 0xce;

impl CpuCon {
    /// Processor control as the PP5002 has it, at 0xcf004050: `PROC_STAT`
    /// at +0, `CPU_CTL` at +4 and `COP_CTL` at +8.
    pub fn new_pp5002() -> CpuCon {
        CpuCon { pp5002: true, ..CpuCon::default() }
    }

    /// `PROC_STAT` has bit 15 set while the CPU sleeps and bit 14 while the
    /// COP sleeps. Writing 0xca to a core's control byte puts it to sleep
    /// until an interrupt or a write of 0xce wakes it.
    fn pp5002_r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            0x0 => {
                self.pp5002_stat
                    | (!self.is_running(Core::Cpu) as u32) << 15
                    | (!self.is_running(Core::Cop) as u32) << 14
            }
            0x4 | 0x8 => {
                let core = if off == 0x4 { Core::Cpu } else { Core::Cop };
                if self.is_running(core) {
                    PP5002_WAKE
                } else {
                    PP5002_SLEEP
                }
            }
            _ => {
                ctx.unimplemented("cpucon", off, Access::Read);
                0
            }
        }
    }

    fn pp5002_w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        let core = match off {
            0x0 => return self.pp5002_stat = val & !0xc000,
            0x4 => Core::Cpu,
            0x8 => Core::Cop,
            _ => return ctx.unimplemented("cpucon", off, Access::Write),
        };
        match val & 0xff {
            PP5002_SLEEP => self.ctl[core.idx()] = PROC_SLEEP,
            PP5002_WAKE => self.wake(core),
            _ => ctx.unimplemented("cpucon pp5002 value", val, Access::Write),
        }
    }

    pub fn is_running(&self, core: Core) -> bool {
        self.ctl[core.idx()] & FLOW_MASK == 0
    }

    /// An interrupt wakes a core that is sleeping until one arrives.
    pub fn wake_on_interrupt(&mut self, core: Core) {
        let ctl = &mut self.ctl[core.idx()];
        if *ctl & PROC_SLEEP != 0 {
            *ctl &= !FLOW_MASK;
        }
    }

    /// The end of a timed wait.
    pub fn wake(&mut self, core: Core) {
        self.ctl[core.idx()] &= !FLOW_MASK;
    }

    fn update(&mut self, ctx: &mut Ctx, core: Core, val: u32) {
        let event = match core {
            Core::Cpu => Event::WakeCpu,
            Core::Cop => Event::WakeCop,
        };
        if val & PROC_WAIT_CNT != 0 {
            match (val & PROC_CNT_MASK).count_ones() {
                0 => return,
                1 => {}
                _ => return ctx.unimplemented("cpucon", core.idx() as u32 * 4, Access::Write),
            }
            let count = (val & 0xff) as u64;
            let cycles = if val & PROC_CNT_CLKS != 0 {
                // clicky ends a cycle-counted wait at once; so does this.
                self.wake(core);
                return;
            } else if val & PROC_CNT_USEC != 0 {
                ctx.us_to_cycles(count)
            } else if val & PROC_CNT_MSEC != 0 {
                ctx.us_to_cycles(count * 1000)
            } else if val & PROC_CNT_SEC != 0 {
                ctx.us_to_cycles(count * 1_000_000)
            } else {
                return ctx.unimplemented("cpucon", core.idx() as u32 * 4, Access::Write);
            };
            ctx.schedule(event, ctx.cycles + cycles.max(1));
        }
        if val & PROC_WAKE_INT != 0 {
            ctx.unimplemented("cpucon wake-interrupt", core.idx() as u32 * 4, Access::Write);
        }
    }
}

impl Dev for CpuCon {
    fn name(&self) -> &'static str {
        "cpucon"
    }
    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        if self.pp5002 {
            return self.pp5002_r32(ctx, off);
        }
        match off {
            0x0 => self.ctl[0],
            0x4 => self.ctl[1],
            _ => {
                ctx.unimplemented("cpucon", off, Access::Read);
                0
            }
        }
    }
    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        if self.pp5002 {
            return self.pp5002_w32(ctx, off, val);
        }
        let core = match off {
            0x0 => Core::Cpu,
            0x4 => Core::Cop,
            _ => return ctx.unimplemented("cpucon", off, Access::Write),
        };
        self.ctl[core.idx()] = val;
        self.update(ctx, core, val);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pp5002_core_sleeps_on_0xca_until_an_interrupt_or_0xce() {
        let mut ctx = Ctx::new(80);
        let mut c = CpuCon::new_pp5002();
        c.w8(&mut ctx, 0x8, 0xca);
        assert!(!c.is_running(Core::Cop));
        assert_eq!(c.r32(&mut ctx, 0x0), 1 << 14);
        c.w8(&mut ctx, 0x8, 0xce);
        assert!(c.is_running(Core::Cop));
        c.w8(&mut ctx, 0x4, 0xca);
        c.wake_on_interrupt(Core::Cpu);
        assert!(c.is_running(Core::Cpu));
    }
}
