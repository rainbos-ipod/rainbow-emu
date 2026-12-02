//! The PP5020 interrupt controller: two banks of 32 sources. Source 30 of
//! the low bank is the summary of the high bank. Described in the Nvidia
//! Tegra 2 TRM 3.2 and patent US6952749B2; behaviour follows clicky.

use crate::ctx::{Access, Ctx};

/// Which sources are asserting, for each core.
#[derive(Clone, Copy, Default)]
pub struct Lines {
    pub cpu: u64,
    pub cop: u64,
}

#[derive(Default, Clone, Copy)]
struct CoreRegs {
    irq_stat: u32,
    fiq_stat: u32,
    enabled: u32,
    priority: u32,
}

#[derive(Default)]
struct Bank {
    cpu: CoreRegs,
    cop: CoreRegs,
    int_stat: u32,
    forced: u32,
}

impl Bank {
    fn update(&mut self, cpu_lines: u32, cop_lines: u32) {
        self.int_stat = cpu_lines | cop_lines;
        for (regs, lines) in [(&mut self.cpu, cpu_lines), (&mut self.cop, cop_lines)] {
            let pending = (lines | self.forced) & regs.enabled;
            regs.fiq_stat = pending & regs.priority;
            regs.irq_stat = pending & !regs.priority;
        }
    }

    fn status(&self) -> ((bool, bool), (bool, bool)) {
        let s = |r: &CoreRegs| (r.enabled & r.irq_stat != 0, r.enabled & r.fiq_stat != 0);
        (s(&self.cpu), s(&self.cop))
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32, lines: (u32, u32)) -> u32 {
        match off {
            0x00 => self.cpu.irq_stat,
            0x04 => self.cop.irq_stat,
            0x08 => self.cpu.fiq_stat,
            0x0c => self.cop.fiq_stat,
            0x10 => {
                self.update(lines.0, lines.1);
                self.int_stat
            }
            0x14 => self.forced,
            // RetailOS reads the enable and disable registers too; clicky
            // returns the enable state for all three.
            0x20 | 0x24 | 0x28 => self.cpu.enabled,
            0x2c => self.cpu.priority,
            0x30 | 0x34 | 0x38 => self.cop.enabled,
            0x3c => self.cop.priority,
            0x4c => 0,
            _ => {
                ctx.unimplemented("intcon", off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        match off {
            0x18 => self.forced |= val,
            0x1c => self.forced &= !val,
            0x24 => self.cpu.enabled |= val,
            0x28 => self.cpu.enabled &= !val,
            0x2c => self.cpu.priority = val,
            0x34 => self.cop.enabled |= val,
            0x38 => self.cop.enabled &= !val,
            0x3c => self.cop.priority = val,
            0x44 | 0x4c => {}
            _ => ctx.unimplemented("intcon", off, Access::Write),
        }
    }
}

#[derive(Default)]
pub struct IntCon {
    lo: Bank,
    hi: Bank,
}

pub struct Status {
    pub irq: bool,
    pub fiq: bool,
}

impl IntCon {
    fn split(lines: Lines) -> ((u32, u32), (u32, u32)) {
        (
            (lines.cpu as u32, lines.cop as u32),
            ((lines.cpu >> 32) as u32, (lines.cop >> 32) as u32),
        )
    }

    fn hi_enabled(&self) -> (bool, bool) {
        (self.lo.cpu.enabled & (1 << 30) != 0, self.lo.cop.enabled & (1 << 30) != 0)
    }

    fn update_hi_summary(&mut self) {
        let (cpu_en, cop_en) = self.hi_enabled();
        for (lo, hi, en) in [(&mut self.lo.cpu, &self.hi.cpu, cpu_en), (&mut self.lo.cop, &self.hi.cop, cop_en)] {
            let pending = en && (hi.irq_stat != 0 || hi.fiq_stat != 0);
            let as_fiq = lo.priority & (1 << 30) != 0;
            lo.irq_stat |= ((pending && !as_fiq) as u32) << 30;
            lo.fiq_stat |= ((pending && as_fiq) as u32) << 30;
        }
    }

    /// Whether each core has an IRQ or FIQ pending.
    pub fn status(&mut self, lines: Lines) -> (Status, Status) {
        let (lo, hi) = Self::split(lines);
        self.lo.update(lo.0, lo.1);
        self.hi.update(hi.0, hi.1);
        let (lo_cpu, lo_cop) = self.lo.status();
        let (hi_cpu, hi_cop) = self.hi.status();
        let (en_cpu, en_cop) = self.hi_enabled();
        (
            Status { irq: lo_cpu.0 || (hi_cpu.0 && en_cpu), fiq: lo_cpu.1 || (hi_cpu.1 && en_cpu) },
            Status { irq: lo_cop.0 || (hi_cop.0 && en_cop), fiq: lo_cop.1 || (hi_cop.1 && en_cop) },
        )
    }

    pub fn r32(&mut self, ctx: &mut Ctx, off: u32, lines: Lines) -> u32 {
        let (lo, hi) = Self::split(lines);
        match off {
            0x000..=0x0ff => {
                self.hi.update(hi.0, hi.1);
                self.update_hi_summary();
                self.lo.r32(ctx, off, lo)
            }
            0x100..=0x1ff => self.hi.r32(ctx, off - 0x100, hi),
            _ => {
                ctx.unimplemented("intcon", off, Access::Read);
                0
            }
        }
    }

    pub fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        match off {
            0x000..=0x0ff => self.lo.w32(ctx, off, val),
            0x100..=0x1ff => self.hi.w32(ctx, off - 0x100, val),
            _ => ctx.unimplemented("intcon", off, Access::Write),
        }
    }
}
