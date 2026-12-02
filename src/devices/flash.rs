//! The 1 MiB flash ROM. Without a dump, only the words RetailOS and
//! ipodloader read are answered, as in clicky's simulated mode.

use crate::ctx::{Access, Ctx};
use crate::devices::Dev;

#[derive(Clone, Copy, PartialEq)]
enum Cfi {
    Array,
    PreambleAa,
    Preamble55,
    SoftwareId,
}

pub struct Flash {
    board_rev: u32,
    state: Cfi,
}

impl Flash {
    pub fn new(board_rev: u32) -> Flash {
        Flash {
            board_rev,
            state: Cfi::Array,
        }
    }
}

impl Dev for Flash {
    fn name(&self) -> &'static str {
        "flash"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            0x2000 => u32::from_le_bytes(*b"gfCS"),
            // Hardware revision, see https://www.rockbox.org/wiki/IpodHardwareInfo
            0x2084 => self.board_rev,
            _ => {
                ctx.unimplemented("flash", off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, _: u32) {
        ctx.unimplemented("flash", off, Access::Write)
    }

    fn r16(&mut self, ctx: &mut Ctx, off: u32) -> u16 {
        match (self.state, off >> 1) {
            (Cfi::SoftwareId, 0) => 0x00bf,
            (Cfi::SoftwareId, 1) => 0x273f,
            _ => {
                ctx.unimplemented("flash", off, Access::Read);
                0
            }
        }
    }

    fn r8(&mut self, ctx: &mut Ctx, off: u32) -> u8 {
        ctx.unimplemented("flash", off, Access::Read);
        0
    }

    fn w16(&mut self, _: &mut Ctx, off: u32, val: u16) {
        self.state = match (off, val & 0xff, self.state) {
            (0xaaaa, 0xaa, Cfi::Array) => Cfi::PreambleAa,
            (0x5554, 0x55, Cfi::PreambleAa) => Cfi::Preamble55,
            (0xaaaa, 0x90, Cfi::Preamble55) => Cfi::SoftwareId,
            _ => Cfi::Array,
        };
    }
}
