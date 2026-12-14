//! The DMA controller at 0x60008000, as the Video's 1.3 uses it to move the
//! BCM2722's program and screen data from RAM to the chip's host port.
//!
//! The registers follow Rockbox's `pp5020.h` names for the PP5020's DMA
//! controller (`DMA_MASTER_CONTROL`, `DMAn_CMD`, `DMAn_STATUS`, ...), placed
//! here with the master block at 0x60008000 and the channels at 0x60009000,
//! 0x20 apart. siggifly/ipod-emulator's research/10 (Addendum 9) identified the
//! block; 1.3's code agrees: its driver at 0x1da160 builds this controller and
//! the one at 0x6000a000 with the same channel arithmetic, 0x28dff8 writes
//! `size - 4` into the command, and its interrupt handler at 0x1d9be0 reads a
//! channel's status and never writes it back, so reading clears the interrupt.
//! The completion interrupt is line 27.
//!
//! A started channel moves its whole block when its event comes due, a fixed
//! time per byte later. The CPU never waits on the bus.

use crate::ctx::{Access, Ctx};
use crate::devices::Dev;

pub const IRQ_LINE: u32 = 27;

const CMD_START: u32 = 1 << 31;
const CMD_INTR: u32 = 1 << 30;
const CMD_RAM_TO_PER: u32 = 1 << 27;
const STATUS_BUSY: u32 = 1 << 31;
const STATUS_INTR: u32 = 1 << 30;
/// 1.3's driver walks two channels here (0x1da214) and four at 0x6000a000;
/// its start-up code at 0x1244 stops four here.
const CHANNELS: usize = 4;

/// Virtual time a block takes: one microsecond per 32 bytes, about the
/// 16-bit host port's rate at a few tens of MHz. A guess; nothing on the
/// Video has been timed.
const BYTES_PER_US: u64 = 32;

#[derive(Clone, Copy, Default)]
struct Channel {
    cmd: u32,
    busy: bool,
    intr: bool,
    ram_addr: u32,
    ram_config: u32,
    per_addr: u32,
    per_config: u32,
    /// The cycle the running block completes at.
    due: u64,
}

/// One block the board must move now.
pub struct Block {
    pub ram: u32,
    pub peripheral: u32,
    pub len: u32,
    /// Bytes per peripheral access: 1, 2 or 4.
    pub width: u32,
    pub to_peripheral: bool,
}

#[derive(Default)]
pub struct AhbDma {
    master: u32,
    channels: [Channel; CHANNELS],
    /// The next cycle a channel completes at, or `u64::MAX`.
    pub next_due: u64,
}

impl AhbDma {
    pub fn new() -> AhbDma {
        AhbDma { next_due: u64::MAX, ..AhbDma::default() }
    }

    pub fn irq(&self) -> bool {
        self.channels.iter().any(|c| c.intr)
    }

    pub fn busy(&self) -> bool {
        self.channels.iter().any(|c| c.busy)
    }

    fn update_due(&mut self) {
        self.next_due = self.channels.iter().filter(|c| c.busy).map(|c| c.due).min().unwrap_or(u64::MAX);
    }

    /// The blocks whose time has come, each taken off its channel. The board
    /// moves the bytes.
    pub fn take_due(&mut self, now: u64) -> Vec<Block> {
        let mut out = Vec::new();
        for ch in self.channels.iter_mut().filter(|c| c.busy && c.due <= now) {
            ch.busy = false;
            ch.cmd &= !CMD_START;
            if ch.cmd & CMD_INTR != 0 {
                ch.intr = true;
            }
            let width = |cfg: u32| match cfg >> 28 & 7 {
                0 => 1,
                1 => 2,
                _ => 4,
            };
            out.push(Block {
                ram: ch.ram_addr,
                peripheral: ch.per_addr,
                len: (ch.cmd & 0xffff) + 4,
                width: width(ch.per_config),
                to_peripheral: ch.cmd & CMD_RAM_TO_PER != 0,
            });
        }
        self.update_due();
        out
    }
}

impl Dev for AhbDma {
    fn name(&self) -> &'static str {
        "ahb-dma"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            0x0000 => self.master,
            0x0004 => self.channels.iter().enumerate().fold(0, |s, (i, c)| s | (c.busy as u32) << (24 + i)),
            0x1000..=0x107f => {
                let ch = &mut self.channels[((off - 0x1000) / 0x20) as usize];
                match off % 0x20 {
                    0x00 => ch.cmd,
                    0x04 => {
                        let len = (ch.cmd & 0xffff) + 4;
                        let left = if ch.busy { len } else { 0 };
                        let v = (ch.busy as u32) * STATUS_BUSY | (ch.intr as u32) * STATUS_INTR | left;
                        ch.intr = false;
                        v
                    }
                    0x10 => ch.ram_addr,
                    0x14 => ch.ram_config,
                    0x18 => ch.per_addr,
                    0x1c => ch.per_config,
                    _ => {
                        ctx.unimplemented("ahb-dma", off, Access::Read);
                        0
                    }
                }
            }
            _ => {
                ctx.unimplemented("ahb-dma", off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        match off {
            0x0000 => self.master = val,
            0x1000..=0x107f => {
                let ch = &mut self.channels[((off - 0x1000) / 0x20) as usize];
                match off % 0x20 {
                    0x00 => {
                        ch.cmd = val;
                        if val & CMD_START != 0 && !ch.busy {
                            let len = (val & 0xffff) as u64 + 4;
                            ch.busy = true;
                            ch.due = ctx.cycles + ctx.us_to_cycles(len.div_ceil(BYTES_PER_US).max(1));
                        } else if val & CMD_START == 0 {
                            ch.busy = false;
                        }
                        self.update_due();
                    }
                    0x04 => {}
                    0x10 => ch.ram_addr = val,
                    0x14 => ch.ram_config = val,
                    0x18 => ch.per_addr = val,
                    0x1c => ch.per_config = val,
                    _ => ctx.unimplemented("ahb-dma", off, Access::Write),
                }
            }
            _ => ctx.unimplemented("ahb-dma", off, Access::Write),
        }
    }
}
