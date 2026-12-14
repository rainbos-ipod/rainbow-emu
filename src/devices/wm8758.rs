//! The Video's codec, a Wolfson WM8758 on I2C address 0x1a (R: Rockbox's
//! `ipodvideo.h`). Its registers are write-only. Only the headphone gain is
//! modelled, in the shared `headphone` state, as Wolfson's datasheet gives
//! it (R): `LOUT1VOL` (R52) and `ROUT1VOL` (R53) hold the gain in bits 0 to
//! 5, 1 dB steps from -57 dB at 0 to +6 dB at `0x3f`, with 0 dB at `0x39`;
//! bit 6 mutes the channel and bit 8, `HPVU`, sets both channels from what
//! was written to them. A write without it waits in the codec's latch, as
//! on the WM8975. R0 resets the codec, both gains to 0 dB. The shared state
//! counts gain in the WM8975's steps, so a gain is stored 0x40 higher and a
//! muted channel as 0.

use crate::ctx::{Access, Ctx};
use crate::devices::headphone::{Shared, TwoBytes};
use crate::devices::i2c::I2cDevice;

pub const RESET: u8 = 0x00;
pub const LOUT1VOL: u8 = 0x34;
pub const ROUT1VOL: u8 = 0x35;
const GAIN_0DB: u16 = 0x39;
const GAIN_BITS: u16 = 0x3f;
const MUTE: u16 = 0x40;
const HPVU: u16 = 0x100;
/// The WM8758's 0 dB is the shared state's `0x79`.
const TO_SHARED: u16 = 0x40;

pub struct Wm8758 {
    headphone: Shared,
    bytes: TwoBytes,
    /// What each channel's register holds, applied or not.
    latch: [u16; 2],
}

impl Wm8758 {
    pub fn new(headphone: Shared) -> Wm8758 {
        Wm8758 { headphone, bytes: TwoBytes::default(), latch: [GAIN_0DB; 2] }
    }

    fn shared(reg: u16) -> u16 {
        if reg & MUTE != 0 {
            0
        } else {
            (reg & GAIN_BITS) + TO_SHARED
        }
    }

    fn write_reg(&mut self, us: u64, register: u8, value: u16) {
        let mut h = self.headphone.borrow_mut();
        h.log_write(us, register, value);
        match register {
            LOUT1VOL | ROUT1VOL => {
                self.latch[(register - LOUT1VOL) as usize] = value & (MUTE | GAIN_BITS);
                if value & HPVU != 0 {
                    h.set(Self::shared(self.latch[0]), Self::shared(self.latch[1]));
                }
            }
            RESET => {
                self.latch = [GAIN_0DB; 2];
                h.reset();
            }
            _ => {}
        }
    }
}

impl I2cDevice for Wm8758 {
    fn name(&self) -> &'static str {
        "wm8758"
    }

    fn read(&mut self, ctx: &mut Ctx) -> u8 {
        ctx.unimplemented("wm8758 read", 0, Access::Read);
        0
    }

    fn write(&mut self, ctx: &mut Ctx, data: u8) {
        if let Some((register, value)) = self.bytes.push(data) {
            self.write_reg(ctx.now_us(), register, value);
        }
    }

    fn write_done(&mut self) {
        self.bytes.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(dev: &mut Wm8758, ctx: &mut Ctx, register: u8, value: u16) {
        dev.write(ctx, register << 1 | (value >> 8) as u8);
        dev.write(ctx, value as u8);
        dev.write_done();
    }

    #[test]
    fn the_gain_applies_on_hpvu_in_the_shared_steps_and_mute_silences() {
        let h = Shared::default();
        let mut dev = Wm8758::new(h.clone());
        let mut ctx = Ctx::new(80);
        send(&mut dev, &mut ctx, LOUT1VOL, 0x20);
        assert_eq!(h.borrow().headphone(), 0x0079_0079, "latched until HPVU");
        send(&mut dev, &mut ctx, ROUT1VOL, HPVU | 0x3f);
        assert_eq!(h.borrow().headphone(), 0x007f_0060, "-25 dB left, +6 dB right");
        send(&mut dev, &mut ctx, LOUT1VOL, HPVU | MUTE | 0x39);
        assert_eq!(h.borrow().headphone(), 0x007f_0000);
        send(&mut dev, &mut ctx, RESET, 0);
        assert_eq!(h.borrow().headphone(), 0x0079_0079);
        assert_eq!(h.borrow().writes.len(), 4);
    }
}
