//! Small PP5020 blocks: CPU ID, cache controller, exception vectors, mailbox,
//! device controller, PP controller and the UARTs.

use crate::ctx::{Access, Core, Ctx};
use crate::devices::Dev;

pub struct CpuIdReg;

impl Dev for CpuIdReg {
    fn name(&self) -> &'static str {
        "cpuid"
    }
    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        if off != 0 {
            ctx.unimplemented("cpuid", off, Access::Read);
        }
        match ctx.core {
            Core::Cpu => 0x5555_5555,
            Core::Cop => 0xaaaa_aaaa,
        }
    }
    fn w32(&mut self, ctx: &mut Ctx, off: u32, _: u32) {
        ctx.unimplemented("cpuid", off, Access::Write)
    }
}

/// Cache controller. Bit 4 of the control register enables the exception
/// vector table in the EVP block.
#[derive(Default)]
pub struct CacheCon {
    pub local_evt: bool,
    cache_enable: bool,
}

impl Dev for CacheCon {
    fn name(&self) -> &'static str {
        "cachecon"
    }
    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            0x00 => ((self.local_evt as u32) << 4) | ((self.cache_enable as u32) << 1),
            _ => {
                ctx.unimplemented("cachecon", off, Access::Read);
                0
            }
        }
    }
    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        match off {
            0x00 => {
                self.local_evt = val & (1 << 4) != 0;
                self.cache_enable = val & (1 << 1) != 0;
            }
            0x10 | 0x34 => {}
            _ => ctx.unimplemented("cachecon", off, Access::Write),
        }
    }
}

/// Exception vector addresses, used when the cache controller's local
/// vector table bit is set.
pub struct Evp {
    pub vectors: [u32; 8],
}

impl Evp {
    pub fn new() -> Evp {
        Evp {
            vectors: [0x00, 0x04, 0x08, 0x0c, 0x10, 0x14, 0x18, 0x1c],
        }
    }
}

impl Dev for Evp {
    fn name(&self) -> &'static str {
        "evp"
    }
    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match self.vectors.get((off / 4) as usize) {
            Some(v) if off & 3 == 0 => *v,
            _ => {
                ctx.unimplemented("evp", off, Access::Read);
                0
            }
        }
    }
    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        match self.vectors.get_mut((off / 4) as usize) {
            Some(v) if off & 3 == 0 => *v = val,
            _ => ctx.unimplemented("evp", off, Access::Write),
        }
    }
    fn r16(&mut self, ctx: &mut Ctx, off: u32) -> u16 {
        (self.r32(ctx, off & !3) >> ((off & 2) * 8)) as u16
    }
    fn r8(&mut self, ctx: &mut Ctx, off: u32) -> u8 {
        (self.r32(ctx, off & !3) >> ((off & 3) * 8)) as u8
    }
}

/// Inter-processor mailbox. Writing the set register interrupts the other
/// core, and writing a queue's first word interrupts its owner; reading status
/// or that word acknowledges the reader's interrupt. Clearing bits interrupts
/// no one: 3.1.1's COP clears the bit the CPU set to wake it, and the CPU's
/// handler (0x114abc) posts the event in CPU_QUEUE each time it is interrupted,
/// so an interrupt there posts the COP's last event again.
#[derive(Default)]
pub struct Mailbox {
    shared: u32,
    cpu_queue: [u32; 4],
    cop_queue: [u32; 4],
    pub cpu_irq: bool,
    pub cop_irq: bool,
}

impl Mailbox {
    fn irq_of(&mut self, core: Core) -> &mut bool {
        match core {
            Core::Cpu => &mut self.cpu_irq,
            Core::Cop => &mut self.cop_irq,
        }
    }
}

impl Dev for Mailbox {
    fn name(&self) -> &'static str {
        "mailbox"
    }
    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            0x00 => {
                *self.irq_of(ctx.core) = false;
                self.shared
            }
            0x10..=0x1f => {
                let i = ((off & 0xf) / 4) as usize;
                if i == 0 {
                    self.cpu_irq = false;
                }
                self.cpu_queue[i]
            }
            0x20..=0x2f => {
                let i = ((off & 0xf) / 4) as usize;
                if i == 0 {
                    self.cop_irq = false;
                }
                self.cop_queue[i]
            }
            _ => {
                ctx.unimplemented("mailbox", off, Access::Read);
                0
            }
        }
    }
    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        let other = match ctx.core {
            Core::Cpu => Core::Cop,
            Core::Cop => Core::Cpu,
        };
        match off {
            0x04 => {
                self.shared |= val;
                *self.irq_of(other) = true;
            }
            0x08 => self.shared &= !val,
            0x10..=0x1f => {
                let i = ((off & 0xf) / 4) as usize;
                self.cpu_queue[i] = val;
                if i == 0 {
                    self.cpu_irq = true;
                }
            }
            0x20..=0x2f => {
                let i = ((off & 0xf) / 4) as usize;
                self.cop_queue[i] = val;
                if i == 0 {
                    self.cop_irq = true;
                }
            }
            _ => ctx.unimplemented("mailbox", off, Access::Write),
        }
    }
}

/// Device controller: device resets and enables, clocks and the PLL.
#[derive(Default)]
pub struct DevCon {
    reset: [u32; 2],
    enable: [u32; 2],
    clock_source: u32,
    pll_control: u32,
    pll_status: u32,
    cache_priority: u32,
    mystery_i2c: u32,
    mystery_c8: u32,
}

const DEV_SYSTEM: u32 = 1 << 2;

impl Dev for DevCon {
    fn name(&self) -> &'static str {
        "devcon"
    }
    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            0x04 => self.reset[0],
            0x08 => self.reset[1],
            0x0c => self.enable[0],
            0x10 => self.enable[1],
            0x20 => self.clock_source,
            0x2c => 0,
            0x34 => self.pll_control,
            // clicky returns a random number here; a free-running count
            // keeps runs repeatable.
            0x38 => (ctx.cycles & 0xffff) as u32,
            0x3c => self.pll_status,
            0x44 => self.cache_priority,
            0x4c | 0xa0 => 0,
            0xa4 => self.mystery_i2c,
            0xc8 => self.mystery_c8,
            _ => {
                ctx.unimplemented("devcon", off, Access::Read);
                0
            }
        }
    }
    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        match off {
            0x04 => {
                self.reset[0] = val;
                if val & DEV_SYSTEM != 0 {
                    ctx.reset_requested = true;
                }
            }
            0x08 => self.reset[1] = val,
            0x0c => self.enable[0] = val,
            0x10 => self.enable[1] = val,
            0x20 => self.clock_source = val,
            0x34 => self.pll_control = val,
            0x3c => self.pll_status = val,
            0x44 => self.cache_priority = val & 0xff,
            0xa4 => self.mystery_i2c = val,
            0xc8 => self.mystery_c8 = val,
            0x2c | 0x38 | 0x4c | 0x84 | 0xa0 | 0xb0 | 0xc0 | 0xc4 => {}
            _ => ctx.unimplemented("devcon", off, Access::Write),
        }
    }
}

/// The PP controller: chip ID, device init and timing registers, and GPO32.
#[derive(Default)]
pub struct PpCon {
    dev_init: [u32; 8],
    dev_timing: [u32; 3],
    bootstrap: [u32; 2],
    unknown_38: u32,
    unknown_40: u32,
    unknown_44: u32,
    gpo_val: u32,
    gpo_enable: u32,
    gpo_input_enable: u32,
}

impl Dev for PpCon {
    fn name(&self) -> &'static str {
        "ppcon"
    }
    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            0x00 => u32::from_be_bytes(*b"20D "),
            0x04 => u32::from_be_bytes(*b"PP50"),
            0x08 => self.bootstrap[0],
            0x0c => self.bootstrap[1],
            0x10..=0x2c if off & 3 == 0 => {
                let v = self.dev_init[((off - 0x10) / 4) as usize];
                // clicky: Rockbox's USB init waits for this bit.
                if off == 0x28 {
                    v | 0x80
                } else {
                    v
                }
            }
            // clicky: the nano 1G polls this bit during boot.
            0x30 => self.dev_timing[0] | 0x0800_0000,
            0x34 => self.dev_timing[1],
            0x3c => self.dev_timing[2],
            0x38 => self.unknown_38,
            0x40 => self.unknown_40,
            0x44 => self.unknown_44,
            0x60 | 0x88 => 0,
            0x80 => self.gpo_val,
            0x84 => self.gpo_enable,
            0x8c => self.gpo_input_enable,
            _ => {
                ctx.unimplemented("ppcon", off, Access::Read);
                0
            }
        }
    }
    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        match off {
            0x08 => self.bootstrap[0] = val,
            0x0c => self.bootstrap[1] = val,
            0x10..=0x2c if off & 3 == 0 => self.dev_init[((off - 0x10) / 4) as usize] = val,
            0x30 => self.dev_timing[0] = val,
            0x34 => self.dev_timing[1] = val,
            // clicky: the flash boot loader waits for this bit.
            0x3c => self.dev_timing[2] = val | 0x8000_0000,
            0x38 => self.unknown_38 = val,
            0x40 => self.unknown_40 = val,
            0x44 => self.unknown_44 = val & 0xffff,
            0x60 | 0x88 => {}
            0x80 => self.gpo_val = val,
            0x84 => self.gpo_enable = val,
            0x8c => self.gpo_input_enable = val,
            _ => ctx.unimplemented("ppcon", off, Access::Write),
        }
    }
}

/// A 16550-style UART. Transmitted bytes are kept, not printed.
#[derive(Default)]
pub struct Serial {
    ier: u8,
    fcr: u8,
    lcr: u8,
    mcr: u8,
    asr: u8,
    pub output: Vec<u8>,
}

impl Dev for Serial {
    fn name(&self) -> &'static str {
        "serial"
    }
    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            0x00 => 0,
            0x04 => self.ier as u32,
            0x08 => self.fcr as u32,
            0x0c => self.lcr as u32,
            0x10 => self.mcr as u32,
            0x14 => 0x60,
            0x3c => self.asr as u32,
            _ => {
                ctx.unimplemented("serial", off, Access::Read);
                0
            }
        }
    }
    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        let val = val as u8;
        match off {
            0x00 => self.output.push(val),
            0x04 => self.ier = val,
            0x08 => self.fcr = val,
            0x0c => self.lcr = val,
            0x10 => self.mcr = val,
            0x3c => self.asr = val,
            _ => ctx.unimplemented("serial", off, Access::Write),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_a_mailbox_bit_does_not_interrupt_the_other_core_again() {
        // 3.1.1's CPU handler (0x114abc) reads CPU_QUEUE and posts the event in it whenever the mailbox interrupts
        // it. The COP clears the bit the CPU set to wake it; if that interrupted the CPU, the CPU posted the COP's
        // last event again: a second "stop" that stopped the next track as it started.
        let mut ctx = Ctx::new(80);
        let mut m = Mailbox::default();
        ctx.core = Core::Cop;
        m.w32(&mut ctx, 0x10, 0xa650_0000);
        ctx.core = Core::Cpu;
        assert!(m.cpu_irq);
        assert_eq!(m.r32(&mut ctx, 0x10) >> 20 & 0xff, 0x65);
        assert!(!m.cpu_irq);
        m.w32(&mut ctx, 0x04, 1);
        assert!(m.cop_irq);
        ctx.core = Core::Cop;
        assert_eq!(m.r32(&mut ctx, 0x00), 1);
        m.w32(&mut ctx, 0x08, 1);
        assert!(!m.cpu_irq);
        assert_eq!(m.r32(&mut ctx, 0x00), 0);
    }
}
