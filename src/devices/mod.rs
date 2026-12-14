//! Emulated devices. Register behaviour follows clicky's models unless a
//! comment says otherwise.

use crate::ctx::{Access, Ctx};

pub mod ahb_dma;
pub mod apb_dma;
pub mod bcm2722;
pub mod cpucon;
pub mod firewire;
pub mod flash;
pub mod gpio;
pub mod i2c;
pub mod i2s;
pub mod ide;
pub mod intcon;
pub mod lcd;
pub mod lcd_color;
pub mod memcon;
pub mod misc;
pub mod opto;
pub mod pp5002;
pub mod timers;
pub mod usb;
pub mod headphone;
pub mod wm8711;
pub mod wm8758;
pub mod wm8975;

/// A memory-mapped device. Offsets are relative to the device's base.
///
/// 8- and 16-bit accesses default to a 32-bit access at the same offset when
/// the offset is word aligned, and are logged as unimplemented otherwise.
pub trait Dev {
    fn name(&self) -> &'static str;
    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32;
    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32);

    fn r16(&mut self, ctx: &mut Ctx, off: u32) -> u16 {
        if off & 3 != 0 {
            ctx.unimplemented(self.name(), off, Access::Read);
            return 0;
        }
        self.r32(ctx, off) as u16
    }

    fn r8(&mut self, ctx: &mut Ctx, off: u32) -> u8 {
        if off & 3 != 0 {
            ctx.unimplemented(self.name(), off, Access::Read);
            return 0;
        }
        self.r32(ctx, off) as u8
    }

    fn w16(&mut self, ctx: &mut Ctx, off: u32, val: u16) {
        if off & 3 != 0 {
            return ctx.unimplemented(self.name(), off, Access::Write);
        }
        self.w32(ctx, off, val as u32)
    }

    fn w8(&mut self, ctx: &mut Ctx, off: u32, val: u8) {
        if off & 3 != 0 {
            return ctx.unimplemented(self.name(), off, Access::Write);
        }
        self.w32(ctx, off, val as u32)
    }
}

/// A block of registers that keeps what is written and returns it. Used for
/// devices the firmware only configures before its first screen.
pub struct RegFile {
    name: &'static str,
    regs: Vec<u32>,
}

impl RegFile {
    pub fn new(name: &'static str, size: usize) -> RegFile {
        RegFile {
            name,
            regs: vec![0; size / 4],
        }
    }
}

impl Dev for RegFile {
    fn name(&self) -> &'static str {
        self.name
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match self.regs.get((off / 4) as usize) {
            Some(v) => *v,
            None => {
                ctx.unimplemented(self.name, off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        match self.regs.get_mut((off / 4) as usize) {
            Some(v) => *v = val,
            None => ctx.unimplemented(self.name, off, Access::Write),
        }
    }
}

/// Registers whose purpose is unknown. Reads return 0 and writes are dropped,
/// as in clicky.
pub struct Zero(pub &'static str);

impl Dev for Zero {
    fn name(&self) -> &'static str {
        self.0
    }
    fn r32(&mut self, _: &mut Ctx, _: u32) -> u32 {
        0
    }
    fn w32(&mut self, _: &mut Ctx, _: u32, _: u32) {}
    fn r16(&mut self, _: &mut Ctx, _: u32) -> u16 {
        0
    }
    fn r8(&mut self, _: &mut Ctx, _: u32) -> u8 {
        0
    }
    fn w16(&mut self, _: &mut Ctx, _: u32, _: u16) {}
    fn w8(&mut self, _: &mut Ctx, _: u32, _: u8) {}
}
