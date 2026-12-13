//! The mini 2G's codec, a Wolfson WM8711 on I2C address 0x1a (Rockbox's
//! `ipodmini2g.h`). It takes two-byte writes: a 7-bit register number and a
//! 9-bit value. It has no read path. The registers are kept so a run can see
//! how the firmware set the codec up, and the headphone gain is modelled in
//! the shared `headphone` state: unlike the WM8975, a write to `LHPVOL` (R2)
//! or `RHPVOL` (R3) applies at once, and its bit 8, `LRHPBOTH` or
//! `RLHPBOTH`, writes the same gain to the other channel as well.

use crate::ctx::Ctx;
use crate::devices::headphone::{Shared, TwoBytes, GAIN_BITS, LEFT, RESET, RIGHT};
use crate::devices::i2c::I2cDevice;

const BOTH: u16 = 0x100;

pub struct Wm8711 {
    headphone: Shared,
    bytes: TwoBytes,
    /// The last value written to each register.
    pub regs: [u16; 16],
}

impl Wm8711 {
    pub fn new(headphone: Shared) -> Wm8711 {
        Wm8711 { headphone, bytes: TwoBytes::default(), regs: [0; 16] }
    }

    fn write_reg(&mut self, us: u64, register: u8, value: u16) {
        let mut h = self.headphone.borrow_mut();
        h.log_write(us, register, value);
        if let Some(r) = self.regs.get_mut(register as usize) {
            *r = value;
        }
        match register {
            LEFT | RIGHT => {
                let [mut left, mut right] = [h.headphone() as u16, (h.headphone() >> 16) as u16];
                let gain = value & GAIN_BITS;
                if register == LEFT || value & BOTH != 0 {
                    left = gain;
                }
                if register == RIGHT || value & BOTH != 0 {
                    right = gain;
                }
                h.set(left, right);
            }
            RESET => h.reset(),
            _ => {}
        }
    }
}

impl I2cDevice for Wm8711 {
    fn name(&self) -> &'static str {
        "wm8711"
    }
    fn read(&mut self, _: &mut Ctx) -> u8 {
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

    fn send(c: &mut Wm8711, ctx: &mut Ctx, register: u8, value: u16) {
        c.write(ctx, register << 1 | (value >> 8) as u8);
        c.write(ctx, value as u8);
        c.write_done();
    }

    #[test]
    fn a_write_is_a_7_bit_register_and_a_9_bit_value() {
        let mut ctx = Ctx::new(80);
        let mut c = Wm8711::new(Shared::default());
        // Register 0x09 (active) = 1, then register 0x02 (left headphone) = 0x179.
        for (a, b) in [(0x12, 0x01), (0x05, 0x79)] {
            c.write(&mut ctx, a);
            c.write(&mut ctx, b);
            c.write_done();
        }
        assert_eq!(c.regs[0x09], 0x001);
        assert_eq!(c.regs[0x02], 0x179);
    }

    #[test]
    fn a_headphone_write_applies_at_once_and_bit_8_writes_both_channels() {
        let h = Shared::default();
        let mut c = Wm8711::new(h.clone());
        let mut ctx = Ctx::new(80);
        send(&mut c, &mut ctx, LEFT, 0x058);
        assert_eq!(h.borrow().headphone(), 0x0079_0058);
        send(&mut c, &mut ctx, RIGHT, 0x0d7);
        assert_eq!(h.borrow().headphone(), 0x0057_0058);
        send(&mut c, &mut ctx, LEFT, 0x100 | 0x60);
        assert_eq!(h.borrow().headphone(), 0x0060_0060);
        send(&mut c, &mut ctx, RIGHT, 0x100 | 0x2f);
        assert_eq!(h.borrow().headphone(), 0x002f_002f);
        send(&mut c, &mut ctx, RESET, 0);
        assert_eq!(h.borrow().headphone(), 0x0079_0079);
        assert_eq!(h.borrow().log().lines().count(), 5);
    }
}
