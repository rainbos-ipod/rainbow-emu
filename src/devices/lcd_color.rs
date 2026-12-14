//! The 4G Color's colour LCD bridge at 0x70008a00 and the controller behind it.
//!
//! Register names are Rockbox's (`pp5020.h`): the port at +0x0c takes
//! controller commands and data, the block control register at +0x20 and the
//! block config register at +0x24 set up a block of pixels, and pixels arrive
//! at the block data port, +0x100 to +0x1ff. 1.2.1 feeds the data port from APB
//! DMA on request line 11.

use crate::ctx::{Access, Ctx};
use crate::devices::Dev;

pub const WIDTH: usize = 220;
pub const HEIGHT: usize = 176;
/// Microseconds between changes of the frame signal: a 60 Hz square wave.
pub const FRAME_SIGNAL_US: u64 = 8_333;

/// Port words with this top byte carry a 16-bit command or data word.
const PORT_CMD: u32 = 0x8000_0000;
/// Block control: start a block.
pub const BLOCK_START: u32 = 1 << 29;
/// Block control: the bridge can take a new block.
const BLOCK_READY: u32 = 1 << 26;
/// Block control: the last block has gone to the controller.
const BLOCK_TXOK: u32 = 1 << 24;

pub struct ColorLcd {
    regs: [u32; 0x40],
    block_ctrl: u32,
    block_config: u32,
    /// The controller register the next port data word goes to.
    index: Option<u16>,
    /// The controller's registers, as written through the port.
    pub ctl: [u16; 0x100],
    /// The panel, RGB565, row-major, 220 by 176.
    pub frame: Vec<u16>,
    cursor: usize,
    /// Bytes left in the current block.
    remaining: u32,
    /// Accesses to the port and the data port, for the quiet-screen test.
    pub writes: u64,
    /// The level of the controller's frame signal, on GPIO A0.
    pub frame_signal: bool,
}

impl ColorLcd {
    pub fn new() -> ColorLcd {
        ColorLcd {
            regs: [0; 0x40],
            block_ctrl: 0,
            block_config: 0,
            index: None,
            ctl: [0; 0x100],
            frame: vec![0; WIDTH * HEIGHT],
            cursor: 0,
            remaining: 0,
            writes: 0,
            frame_signal: false,
        }
    }

    /// Whether a block is running and wants data: the bridge's DMA request.
    pub fn drq(&self) -> bool {
        self.block_ctrl & BLOCK_START != 0 && self.remaining != 0
    }

    /// The window in the controller's coordinates as (first line, top,
    /// last line, bottom). The controller's lines run down the panel and
    /// count from its right edge: registers 0x13 and 0x16 bound the lines
    /// (0 to 219) and 0x12 and 0x15 the pixels in a line (0 to 175). 1.2.1
    /// sends each window line by line, top to bottom within a line.
    fn window(&self) -> (usize, usize, usize, usize) {
        let clamp = |v: u16, max: usize| (v as usize).min(max - 1);
        let (t, b) = (clamp(self.ctl[0x12], HEIGHT), clamp(self.ctl[0x15], HEIGHT));
        let (l, r) = (clamp(self.ctl[0x13], WIDTH), clamp(self.ctl[0x16], WIDTH));
        let (l, r) = if l <= r { (l, r) } else { (0, WIDTH - 1) };
        let (t, b) = if t <= b { (t, b) } else { (0, HEIGHT - 1) };
        (l, t, r, b)
    }

    fn pixel(&mut self, px: u16) {
        let (l, t, r, b) = self.window();
        let h = b - t + 1;
        let i = self.cursor % ((r - l + 1) * h);
        let (x, y) = (WIDTH - 1 - (l + i / h), t + i % h);
        self.frame[y * WIDTH + x] = px;
        self.cursor += 1;
    }

    fn port(&mut self, val: u32) {
        self.writes += 1;
        if val & 0xff00_0000 != PORT_CMD {
            return;
        }
        match self.index.take() {
            None => self.index = Some(val as u16),
            Some(reg) => {
                self.ctl[reg as usize & 0xff] = val as u16;
                self.cursor = 0;
            }
        }
    }

    fn data(&mut self, val: u32) {
        self.writes += 1;
        if self.remaining == 0 {
            return;
        }
        self.pixel(val as u16);
        self.pixel((val >> 16) as u16);
        self.remaining = self.remaining.saturating_sub(4);
        if self.remaining == 0 {
            self.block_ctrl &= !BLOCK_START;
        }
    }

    /// The frame as 8-bit RGB triples.
    pub fn render_rgb(&self) -> Vec<u8> {
        self.frame
            .iter()
            .flat_map(|&p| {
                let p = p.swap_bytes();
                let r = (p >> 11 & 0x1f) as u32;
                let g = (p >> 5 & 0x3f) as u32;
                let b = (p & 0x1f) as u32;
                [(r * 255 / 31) as u8, (g * 255 / 63) as u8, (b * 255 / 31) as u8]
            })
            .collect()
    }
}

impl Dev for ColorLcd {
    fn name(&self) -> &'static str {
        "color-lcd"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            // Bit 31 of the port is busy; never.
            0x0c => 0,
            0x20 => self.block_ctrl | BLOCK_READY | if self.remaining == 0 { BLOCK_TXOK } else { 0 },
            0x24 => self.block_config,
            0x00..=0xff if off & 3 == 0 => self.regs[(off / 4) as usize],
            _ => {
                ctx.unimplemented("color-lcd", off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        match off {
            0x0c => self.port(val),
            0x20 => self.block_ctrl = val,
            0x24 => {
                self.block_config = val;
                self.remaining = if val == 0 { 0 } else { (val & 0xffff) + 1 };
            }
            0x100..=0x1ff => self.data(val),
            0x00..=0xff if off & 3 == 0 => self.regs[(off / 4) as usize] = val,
            _ => ctx.unimplemented("color-lcd", off, Access::Write),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(lcd: &mut ColorLcd, ctx: &mut Ctx, reg: u32, val: u32) {
        lcd.w32(ctx, 0x0c, PORT_CMD | reg);
        lcd.w32(ctx, 0x0c, PORT_CMD | val);
    }

    #[test]
    fn a_block_fills_its_window_line_by_line_from_the_right_edge_and_then_ends() {
        let mut ctx = Ctx::new(80);
        let mut lcd = ColorLcd::new();
        // Lines 0 and 1, pixels 10 and 11 of each: the right two columns of the panel, rows 10 and 11.
        for (reg, val) in [(0x12, 10), (0x15, 11), (0x13, 0), (0x16, 1)] {
            set(&mut lcd, &mut ctx, reg, val);
        }
        lcd.w32(&mut ctx, 0x24, 0xc001_0000 | (8 - 1));
        lcd.w32(&mut ctx, 0x20, BLOCK_START);
        assert!(lcd.drq());
        // Pixels are RGB565 with their bytes swapped: 0x00f8 is red, 0xe007 green, 0x1f00 blue, 0xffff white.
        lcd.w32(&mut ctx, 0x100, 0xe007_00f8);
        assert!(lcd.drq());
        lcd.w32(&mut ctx, 0x100, 0xffff_1f00);
        assert!(!lcd.drq());
        assert_eq!(lcd.r32(&mut ctx, 0x20) & (BLOCK_START | BLOCK_TXOK), BLOCK_TXOK);
        let rgb = lcd.render_rgb();
        let at = |x: usize, y: usize| &rgb[(y * WIDTH + x) * 3..][..3];
        assert_eq!(at(219, 10), [255, 0, 0]);
        assert_eq!(at(219, 11), [0, 255, 0]);
        assert_eq!(at(218, 10), [0, 0, 255]);
        assert_eq!(at(218, 11), [255, 255, 255]);
        assert_eq!(at(217, 10), [0, 0, 0]);
    }
}
