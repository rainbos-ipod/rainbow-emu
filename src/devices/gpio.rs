//! GPIO: three blocks of four 8-bit ports, plus the masked-write mirrors at
//! 0x6000d800.

use crate::ctx::{Access, Ctx};
use crate::devices::Dev;

#[derive(Default, Clone, Copy)]
struct Port {
    enable: u8,
    output_enable: u8,
    output_val: u8,
    input_val: u8,
    int_status: u8,
    int_enable: u8,
    int_level: u8,
    /// External level on each pin, for pins wired to an input.
    inputs: u8,
    wired: u8,
}

impl Port {
    fn update(&mut self) {
        let sample = self.enable & self.wired;
        self.input_val = (self.input_val & !sample) | (self.inputs & sample);
        self.int_status |= self.int_enable & !(self.input_val ^ self.int_level);
    }

    fn irq(&self) -> bool {
        self.int_status & self.int_enable != 0
    }
}

pub struct GpioBlock {
    name: &'static str,
    ports: [Port; 4],
}

impl GpioBlock {
    pub fn new(name: &'static str) -> GpioBlock {
        GpioBlock {
            name,
            ports: [Port::default(); 4],
        }
    }

    /// Connects pin `idx` (0-31) to an external signal at `level`.
    pub fn set_input(&mut self, idx: usize, level: bool) {
        let port = &mut self.ports[idx / 8];
        let bit = 1 << (idx % 8);
        port.wired |= bit;
        if level {
            port.inputs |= bit;
        } else {
            port.inputs &= !bit;
        }
        port.update();
    }

    pub fn irq(&self) -> bool {
        self.ports.iter().any(Port::irq)
    }

    fn split(off: u32) -> (usize, u32) {
        let port = (off / 4) % 4;
        (port as usize, off - 4 * port)
    }
}

impl Dev for GpioBlock {
    fn name(&self) -> &'static str {
        self.name
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        let (p, reg) = Self::split(off);
        let port = &self.ports[p];
        (match reg {
            0x00 => port.enable,
            0x10 => port.output_enable,
            0x20 => port.output_val,
            0x30 => port.input_val,
            0x40 => port.int_status,
            0x50 => port.int_enable,
            0x60 => port.int_level,
            _ => {
                ctx.unimplemented(self.name, off, Access::Read);
                0
            }
        }) as u32
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        let (p, reg) = Self::split(off);
        let port = &mut self.ports[p];
        let val = val as u8;
        match reg {
            0x00 => port.enable = val,
            0x10 => port.output_enable = val,
            0x20 => port.output_val = val,
            0x50 => port.int_enable = val,
            0x60 => port.int_level = val,
            0x70 => port.int_status &= !val,
            _ => return ctx.unimplemented(self.name, off, Access::Write),
        }
        port.update();
    }
}

/// Writes to the mirror carry a mask in bits 8-15 and values in bits 0-7, so
/// one write changes chosen bits of a register.
pub fn mirror_write(block: &mut GpioBlock, ctx: &mut Ctx, off: u32, val: u32) {
    if off & 3 != 0 || off > 0x7f {
        return ctx.unimplemented("gpio-mirror", off, Access::Write);
    }
    let mask = (val >> 8) as u8 as u32;
    let bits = val as u8 as u32;
    let old = block.r32(ctx, off) & 0xff;
    block.w32(ctx, off, (old & !mask) | (bits & mask));
}
