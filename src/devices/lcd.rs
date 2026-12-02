//! The mono LCD bridge and the Hitachi HD66753 controller it drives.

use crate::ctx::{Access, Ctx};
use crate::devices::Dev;

const CGRAM_WIDTH: usize = 168;
const CGRAM_HEIGHT: usize = 132;
// The HD66753's RAM is addressed in rows of 0x20 words with only 0x15 used.
// Allocating the unused words keeps the address counter a direct index.
const EMU_CGRAM_WIDTH: usize = 256;
const EMU_CGRAM_LEN: usize = EMU_CGRAM_WIDTH * CGRAM_HEIGHT * 2 / 8 / 2;
const EMU_CGRAM_OVF: usize = 0x1080;

#[derive(Default, Clone, Copy)]
struct Regs {
    sgs: bool,
    nl: u8,
    i_d: bool,
    am: u8,
    lg: u8,
    rt: u8,
    rev: bool,
    display_on: bool,
    contrast: u8,
    wm: u16,
}

pub struct Hd66753 {
    ir: u16,
    ac: usize,
    cgram: Vec<u16>,
    regs: Regs,
}

impl Hd66753 {
    pub fn new() -> Hd66753 {
        Hd66753 {
            ir: 0,
            ac: 0,
            cgram: vec![0; EMU_CGRAM_LEN],
            regs: Regs {
                nl: 0b11111,
                ..Regs::default()
            },
        }
    }

    fn write_data(&mut self, ctx: &mut Ctx, val: u16) {
        let r = &mut self.regs;
        match self.ir {
            0x00 | 0x02 | 0x03 | 0x08 | 0x09 | 0x0a | 0x0b | 0x0c | 0x0d | 0x0e => {}
            0x01 => {
                r.sgs = val & (1 << 8) != 0;
                r.nl = (val & 0x1f) as u8;
            }
            0x04 => r.contrast = (val & 0x7f) as u8,
            0x05 => {
                r.i_d = val & (1 << 4) != 0;
                r.am = ((val >> 2) & 3) as u8;
                r.lg = (val & 3) as u8;
            }
            0x06 => r.rt = (val & 7) as u8,
            0x07 => {
                r.rev = val & (1 << 1) != 0;
                r.display_on = val & 1 != 0;
            }
            0x10 => r.wm = val,
            0x11 => self.ac = val as usize % EMU_CGRAM_OVF,
            0x12 => self.write_cgram(ctx, val),
            _ => ctx.unimplemented("hd66753 register", self.ir as u32, Access::Write),
        }
    }

    fn write_cgram(&mut self, ctx: &mut Ctx, val: u16) {
        let r = self.regs;
        let val = val.rotate_left(r.rt as u32 * 2);
        let old = self.cgram[self.ac];
        let val = match r.lg {
            0 => val,
            1 => old | val,
            2 => old & val,
            _ => old ^ val,
        };
        self.cgram[self.ac] = (old & r.wm) | (val & !r.wm);
        match r.am {
            0 => {
                let next = if r.i_d { self.ac.wrapping_add(1) } else { self.ac.wrapping_sub(1) };
                self.ac = next % EMU_CGRAM_OVF;
                if self.ac & 0x1f > 0x14 {
                    self.ac = if r.i_d { (self.ac & !0x1f) + 0x20 } else { (self.ac & !0x1f) + 0x14 };
                }
                self.ac %= EMU_CGRAM_OVF;
            }
            1 => {
                let next = self.ac + 0x20;
                self.ac = if next < EMU_CGRAM_OVF {
                    next
                } else {
                    let col = self.ac & 0x1f;
                    match (r.i_d, col) {
                        (true, c) if c >= 0x14 => 0,
                        (true, c) => c + 1,
                        (false, 0) => 0x14,
                        (false, c) => c - 1,
                    }
                };
            }
            _ => ctx.unimplemented("hd66753 entry mode", r.am as u32, Access::Write),
        }
    }

    /// The panel image as 2-bit levels, 0 black to 3 white, 168 pixels wide.
    pub fn render(&self) -> (usize, usize, Vec<u8>) {
        let r = self.regs;
        let height = if r.nl == 0b11111 { CGRAM_HEIGHT } else { (r.nl as usize + 1) * 8 };
        let words_per_row = CGRAM_WIDTH * 2 / 8 / 2;
        let mut out = Vec::with_capacity(CGRAM_WIDTH * height);
        for row in self.cgram.chunks_exact(EMU_CGRAM_WIDTH * 2 / 8 / 2).take(height) {
            let row = &row[..words_per_row];
            let mut emit = |w: u16| {
                for i in 0..8 {
                    let i = if r.sgs { i } else { 7 - i };
                    let px = ((w >> (i * 2)) & 3) as u8;
                    out.push(if r.rev { px } else { 3 - px });
                }
            };
            if r.sgs {
                row.iter().for_each(|w| emit(*w));
            } else {
                row.iter().rev().for_each(|w| emit(*w));
            }
        }
        (CGRAM_WIDTH, height, out)
    }
}

/// The bridge talks to the controller over an 8-bit bus: each 16-bit value
/// is two accesses, high byte first.
pub struct MonoLcd {
    write_latch: Option<u8>,
    read_latch: Option<u8>,
    pub lcd: Hd66753,
    /// Number of completed command and data writes, for detecting activity.
    pub writes: u64,
}

impl MonoLcd {
    pub fn new() -> MonoLcd {
        MonoLcd {
            write_latch: None,
            read_latch: None,
            lcd: Hd66753::new(),
            writes: 0,
        }
    }
}

impl Dev for MonoLcd {
    fn name(&self) -> &'static str {
        "mono-lcd"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        if off == 0 {
            // Bit 15 is busy; transfers finish at once.
            return 0;
        }
        if let Some(v) = self.read_latch.take() {
            return v as u32;
        }
        let val: u16 = match off {
            0x08 => self.lcd.regs.contrast as u16,
            0x10 => match self.lcd.ir {
                0x00 => 0b0000_0111_0101_0011,
                ir => {
                    ctx.unimplemented("hd66753 register", ir as u32, Access::Read);
                    0
                }
            },
            _ => {
                ctx.unimplemented("mono-lcd", off, Access::Read);
                return 0;
            }
        };
        self.read_latch = Some(val as u8);
        (val >> 8) as u32
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        if off == 0 {
            return;
        }
        let Some(hi) = self.write_latch.take() else {
            self.write_latch = Some(val as u8);
            return;
        };
        let val = (hi as u16) << 8 | (val as u8) as u16;
        self.writes += 1;
        match off {
            0x08 => {
                self.lcd.ir = val;
                if val > 0x12 {
                    ctx.unimplemented("hd66753 register", val as u32, Access::Write);
                }
            }
            0x10 => self.lcd.write_data(ctx, val),
            _ => ctx.unimplemented("mono-lcd", off, Access::Write),
        }
    }
}
