//! The APB DMA controller at 0x6000a000: four channels that move words between
//! memory and APB devices. Global registers repeat every 16 bytes below 0x1000;
//! the channels sit at 0x1000, 0x20 bytes apart. The register layout is
//! clicky's, which follows the Tegra 2's APB DMA. 3.1.1 uses channel 0 to feed
//! the I2S FIFO while it plays.

use crate::ctx::{Access, Ctx};
use crate::devices::Dev;

const CSR_ENB: u32 = 1 << 31;
const CSR_IE_EOC: u32 = 1 << 30;
/// fl_btwn and hold do not stick.
const CSR_READ_ONLY: u32 = 1 << 29 | 1 << 28;
const CSR_AHB_TO_APB: u32 = 1 << 27;
const CSR_ONCE: u32 = 1 << 26;
const CSR_FLOW: u32 = 1 << 24;

const STA_BSY: u32 = 1 << 31;
const STA_IS_EOC: u32 = 1 << 30;

/// ahb_burst, dbl_buf and ahb_addr_wrap; the rest does not stick.
const AHB_SEQ_KEPT: u32 = 0x070f_0000;
const AHB_SEQ_DBL_BUF: u32 = 1 << 19;
/// apb_bus_width and apb_addr_wrap.
const APB_SEQ_KEPT: u32 = 0x7007_0000;
/// 32-bit bus, wrap on one word.
const APB_SEQ_RESET: u32 = 0x2001_0000;

/// Request line 2 is the I2S output FIFO.
pub const REQ_IIS: u32 = 2;
/// Request line 11 is the 4G Color's LCD bridge (LCD2).
pub const REQ_LCD: u32 = 11;
/// Request lines that read as asserted when no device drives them: LCD2, 4,
/// 3 and IIS, as clicky's defaults.
const REQ_DEFAULT: u32 = 1 << 11 | 1 << 4 | 1 << 3 | 1 << REQ_IIS;

#[derive(Clone, Copy)]
struct Channel {
    csr: u32,
    is_eoc: bool,
    ahb_ptr: u32,
    ahb_seq: u32,
    apb_ptr: u32,
    apb_seq: u32,
    ahb_cursor: u32,
    apb_cursor: u32,
    remaining: u32,
    width: u32,
}

impl Channel {
    fn new() -> Channel {
        Channel {
            csr: 0,
            is_eoc: false,
            ahb_ptr: 0,
            ahb_seq: 0,
            apb_ptr: 0x7000_0000,
            apb_seq: APB_SEQ_RESET,
            ahb_cursor: 0,
            apb_cursor: 0,
            remaining: 0,
            width: 4,
        }
    }

    fn enabled(&self) -> bool {
        self.csr & CSR_ENB != 0
    }

    fn latch(&mut self) {
        self.ahb_cursor = self.ahb_ptr;
        self.apb_cursor = self.apb_ptr;
        self.remaining = ((self.csr >> 2 & 0x3fff) + 1) * 4;
    }

    fn req_sel(&self) -> u32 {
        self.csr >> 16 & 0xf
    }

    /// Advances past one transfer. Returns true when the block ends with its
    /// interrupt enabled.
    fn advance(&mut self) -> bool {
        let step = self.width;
        let ahb_wrap = match self.ahb_seq >> 16 & 7 {
            0 => None,
            n => Some(16u32 << n),
        };
        self.ahb_cursor = wrap(self.ahb_ptr, self.ahb_cursor, step, ahb_wrap);
        let apb_wrap = match self.apb_seq >> 16 & 7 {
            0 => None,
            n => Some(1u32 << (n - 1)),
        };
        self.apb_cursor = wrap(self.apb_ptr, self.apb_cursor, step, apb_wrap);

        self.remaining = self.remaining.saturating_sub(step);
        if self.remaining != 0 {
            return false;
        }
        if self.csr & CSR_ONCE != 0 {
            self.csr &= !CSR_ENB;
        } else {
            self.latch();
        }
        if self.csr & CSR_IE_EOC != 0 {
            self.is_eoc = true;
        }
        self.csr & CSR_IE_EOC != 0
    }
}

fn wrap(base: u32, cursor: u32, step: u32, words: Option<u32>) -> u32 {
    match words {
        None => cursor.wrapping_add(step),
        Some(w) => base.wrapping_add((cursor.wrapping_sub(base) + step) % (w * 4)),
    }
}

/// One word the system must move for a channel.
pub struct Transfer {
    channel: usize,
    pub src: u32,
    pub dst: u32,
    /// Bytes: 1, 2 or 4.
    pub width: u32,
}

pub struct ApbDma {
    command: u32,
    /// The I2S output FIFO's request line, as the board last set it.
    pub i2s_request: bool,
    /// The 4G Color's LCD bridge's request line, as the board last set it.
    /// `None` on the other models, where the line reads as asserted.
    pub lcd_request: Option<bool>,
    channels: [Channel; 4],
    pub irq: bool,
}

impl ApbDma {
    pub fn new() -> ApbDma {
        ApbDma {
            command: 0,
            i2s_request: false,
            lcd_request: None,
            channels: [Channel::new(); 4],
            irq: false,
        }
    }

    pub fn busy(&self) -> bool {
        self.channels.iter().any(Channel::enabled)
    }

    fn requests(&self) -> u32 {
        let mut req = (REQ_DEFAULT & !(1 << REQ_IIS)) | (self.i2s_request as u32) << REQ_IIS;
        if let Some(lcd) = self.lcd_request {
            req = (req & !(1 << REQ_LCD)) | (lcd as u32) << REQ_LCD;
        }
        req
    }

    /// The next word to move, from the first channel that can move one.
    pub fn next_transfer(&self) -> Option<Transfer> {
        let requests = self.requests();
        self.channels.iter().enumerate().find_map(|(channel, ch)| {
            if !ch.enabled() || ch.remaining == 0 {
                return None;
            }
            if ch.csr & CSR_FLOW != 0 && requests & (1 << ch.req_sel()) == 0 {
                return None;
            }
            let (src, dst) = if ch.csr & CSR_AHB_TO_APB != 0 {
                (ch.ahb_cursor, ch.apb_cursor)
            } else {
                (ch.apb_cursor, ch.ahb_cursor)
            };
            Some(Transfer { channel, src, dst, width: ch.width })
        })
    }

    pub fn complete(&mut self, t: &Transfer) {
        if self.channels[t.channel].advance() {
            self.irq = true;
        }
    }

    fn start(&mut self, ctx: &mut Ctx, c: usize) {
        let ch = &mut self.channels[c];
        if ch.ahb_seq & AHB_SEQ_DBL_BUF != 0 {
            ctx.unimplemented("apb-dma double buffering", c as u32, Access::Write);
        }
        ch.width = match ch.apb_seq >> 28 & 7 {
            0 => 1,
            1 => 2,
            2 => 4,
            other => {
                ctx.unimplemented("apb-dma bus width", other, Access::Write);
                4
            }
        };
        ch.latch();
    }
}

impl Dev for ApbDma {
    fn name(&self) -> &'static str {
        "apb-dma"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            0x0000..=0x0fff => match off % 0x10 {
                0x0 => self.command,
                0x4 => self
                    .channels
                    .iter()
                    .enumerate()
                    .fold(0, |s, (i, ch)| s | (ch.enabled() as u32) << (24 + i)),
                0x8 => self.requests(),
                _ => {
                    ctx.unimplemented("apb-dma", off, Access::Read);
                    0
                }
            },
            0x1000..=0x1fff => {
                let o = (off - 0x1000) % 0x80;
                let ch = &mut self.channels[(o / 0x20) as usize];
                let val = match o % 0x20 {
                    0x00 => ch.csr,
                    0x04 => {
                        let v = (ch.enabled() as u32) * STA_BSY
                            | (ch.is_eoc as u32) * STA_IS_EOC
                            | (ch.remaining / 4 & 0x3fff) << 2;
                        // Reading STA acknowledges the end-of-block interrupt.
                        ch.is_eoc = false;
                        v
                    }
                    0x08 | 0x0c | 0x1c => ch.apb_seq,
                    0x10 => ch.ahb_ptr,
                    0x14 => ch.ahb_seq,
                    0x18 => ch.apb_ptr,
                    _ => unreachable!(),
                };
                if !self.channels.iter().any(|c| c.is_eoc) {
                    self.irq = false;
                }
                val
            }
            _ => {
                ctx.unimplemented("apb-dma", off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        match off {
            0x0000..=0x0fff => match off % 0x10 {
                0x0 => self.command = val & 1 << 31,
                _ => ctx.unimplemented("apb-dma", off, Access::Write),
            },
            0x1000..=0x1fff => {
                let o = (off - 0x1000) % 0x80;
                let c = (o / 0x20) as usize;
                let ch = &mut self.channels[c];
                match o % 0x20 {
                    0x00 => {
                        let was_enabled = ch.enabled();
                        ch.csr = val & !CSR_READ_ONLY;
                        if ch.enabled() && !was_enabled {
                            self.start(ctx, c);
                        }
                    }
                    0x04 => {}
                    0x08 | 0x0c | 0x1c => ch.apb_seq = val & APB_SEQ_KEPT,
                    0x10 => ch.ahb_ptr = val & !3,
                    0x14 => ch.ahb_seq = val & AHB_SEQ_KEPT,
                    0x18 => ch.apb_ptr = (val & 0xfffc) | 0x7000_0000,
                    _ => unreachable!(),
                }
            }
            _ => ctx.unimplemented("apb-dma", off, Access::Write),
        }
    }
}
