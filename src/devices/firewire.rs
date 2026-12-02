//! The FireWire link controller's registers (OHCI-like). No bus is modelled.

use crate::ctx::{Access, Ctx};
use crate::devices::Dev;

const HC_CONTROL_SET: u32 = 0x050;
const HC_CONTROL_CLEAR: u32 = 0x054;
const SELF_ID_BUFFER: u32 = 0x064;
const INT_EVENT_SET: u32 = 0x080;
const INT_EVENT_CLEAR: u32 = 0x084;
const INT_MASK_SET: u32 = 0x088;
const INT_MASK_CLEAR: u32 = 0x08c;
const LINK_CONTROL_SET: u32 = 0x0e0;
const LINK_CONTROL_CLEAR: u32 = 0x0e4;
const PHY_CONTROL: u32 = 0x0ec;
const SOFT_RESET: u32 = 1 << 16;

#[derive(Default, Clone, Copy)]
struct Context {
    control: u32,
    command_ptr: u32,
}

pub struct Firewire {
    hc_control: u32,
    link_control: u32,
    int_event: u32,
    int_mask: u32,
    phy_control: u32,
    self_id_buffer: u32,
    contexts: [Context; 4],
    regs: Vec<u32>,
}

impl Firewire {
    pub fn new() -> Firewire {
        Firewire {
            hc_control: 0,
            link_control: 0,
            int_event: 0,
            int_mask: 0,
            phy_control: 0,
            self_id_buffer: 0,
            contexts: [Context::default(); 4],
            regs: vec![0; 0x80],
        }
    }

    fn context_at(off: u32) -> Option<(usize, u32)> {
        let idx = match off & !0x1f {
            0x180 => 0,
            0x1a0 => 1,
            0x1c0 => 2,
            0x1e0 => 3,
            _ => return None,
        };
        Some((idx, off & 0x1f))
    }
}

impl Dev for Firewire {
    fn name(&self) -> &'static str {
        "firewire"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        let idx = (off / 4) as usize;
        if off & 3 != 0 || idx >= self.regs.len() {
            ctx.unimplemented("firewire", off, Access::Read);
            return 0;
        }
        if let Some((c, o)) = Self::context_at(off) {
            return match o {
                0x00 | 0x04 => self.contexts[c].control,
                0x0c => self.contexts[c].command_ptr,
                _ => self.regs[idx],
            };
        }
        match off {
            HC_CONTROL_SET | HC_CONTROL_CLEAR => self.hc_control,
            SELF_ID_BUFFER => self.self_id_buffer,
            INT_EVENT_SET | INT_EVENT_CLEAR => self.int_event,
            INT_MASK_SET | INT_MASK_CLEAR => self.int_mask,
            LINK_CONTROL_SET | LINK_CONTROL_CLEAR => self.link_control,
            PHY_CONTROL => self.phy_control,
            _ => self.regs[idx],
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        let idx = (off / 4) as usize;
        if off & 3 != 0 || idx >= self.regs.len() {
            return ctx.unimplemented("firewire", off, Access::Write);
        }
        if let Some((c, o)) = Self::context_at(off) {
            match o {
                0x00 => self.contexts[c].control |= val,
                0x04 => self.contexts[c].control &= !val,
                0x0c => self.contexts[c].command_ptr = val,
                _ => self.regs[idx] = val,
            }
            return;
        }
        match off {
            HC_CONTROL_SET => self.hc_control = (self.hc_control | val) & !SOFT_RESET,
            HC_CONTROL_CLEAR => self.hc_control &= !val,
            SELF_ID_BUFFER => self.self_id_buffer = val,
            INT_EVENT_SET => self.int_event |= val,
            INT_EVENT_CLEAR => self.int_event &= !val,
            INT_MASK_SET => self.int_mask |= val,
            INT_MASK_CLEAR => self.int_mask &= !val,
            LINK_CONTROL_SET => self.link_control |= val,
            LINK_CONTROL_CLEAR => self.link_control &= !val,
            PHY_CONTROL => {
                let mut v = val;
                if v & (1 << 15) != 0 {
                    // A PHY register read completes at once and returns 0.
                    let addr = (v >> 8) & 0xf;
                    v &= !(1 << 15);
                    v = (v & !(0x1f << 24) & !(0xff << 16)) | addr << 24 | 1 << 31;
                }
                self.phy_control = v & !(1 << 14);
            }
            _ => self.regs[idx] = val,
        }
    }
}
