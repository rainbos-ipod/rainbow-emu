//! The click wheel ("opto") controller. Its interrupt shares line 40 with
//! I2C. E0 reports an idle wheel with no buttons held.

use crate::ctx::{Access, Ctx};
use crate::devices::Dev;

pub struct Opto {
    status: u32,
    pending_cmd: Option<u32>,
    pub irq: bool,
    /// False when the Hold switch is engaged.
    pub hold_off: bool,
    pub buttons: u32,
    pub wheel: u32,
}

impl Opto {
    pub fn new() -> Opto {
        Opto {
            status: 0,
            pending_cmd: None,
            irq: false,
            hold_off: true,
            buttons: 0,
            wheel: 0,
        }
    }

    fn read_status(&self, cmd: Option<u32>) -> u32 {
        if matches!(cmd, Some(c) if c & 0xffff == 0x023a) {
            return 0x8000_023a | (self.buttons << 16);
        }
        (if self.hold_off { 0x1a } else { 0 })
            | (self.buttons & 0x1f) << 8
            | (self.wheel & 0x7f) << 16
            | 1 << 30
            | (self.hold_off as u32) << 31
    }
}

impl Dev for Opto {
    fn name(&self) -> &'static str {
        "opto"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            0x00 => 0,
            // Never busy.
            0x04 => self.status | 0x0400_0000,
            0x40 => {
                let cmd = self.pending_cmd.take();
                self.read_status(cmd)
            }
            _ => {
                ctx.unimplemented("opto", off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        match off {
            0x00 => self.irq = false,
            0x04 => self.status = val,
            0x20 => {
                if val & (1 << 31) != 0 {
                    self.pending_cmd = Some(val);
                    self.irq = true;
                }
            }
            0x24 => {}
            0x40 => {
                self.pending_cmd = None;
                self.irq = false;
            }
            _ => ctx.unimplemented("opto", off, Access::Write),
        }
    }
}
