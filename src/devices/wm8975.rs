//! The 4G mono's codec, a Wolfson WM8975 on I2C address 0x1a. Its registers
//! are write-only. Only the headphone gain is modelled, in the shared
//! `headphone` state: a write to R2 or R3 without bit 8, the update bit,
//! only stores its channel's gain in a latch; one with it sets both
//! channels from the latch.

use crate::ctx::{Access, Ctx};
use crate::devices::headphone::{self, Shared, TwoBytes, GAIN_0DB, LEFT, RESET, RIGHT};
use crate::devices::i2c::I2cDevice;

const UPDATE: u16 = 0x100;

pub struct Wm8975 {
    headphone: Shared,
    bytes: TwoBytes,
    /// The gain each channel has been written, applied or not.
    latch: [u16; 2],
}

impl Wm8975 {
    pub fn new(headphone: Shared) -> Wm8975 {
        Wm8975 { headphone, bytes: TwoBytes::default(), latch: [GAIN_0DB; 2] }
    }

    fn write_reg(&mut self, us: u64, register: u8, value: u16) {
        let mut h = self.headphone.borrow_mut();
        h.log_write(us, register, value);
        match register {
            LEFT | RIGHT => {
                self.latch[(register - LEFT) as usize] = value & headphone::GAIN_BITS;
                if value & UPDATE != 0 {
                    h.set(self.latch[0], self.latch[1]);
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

impl I2cDevice for Wm8975 {
    fn name(&self) -> &'static str {
        "wm8975"
    }

    fn read(&mut self, ctx: &mut Ctx) -> u8 {
        ctx.unimplemented("wm8975 read", 0, Access::Read);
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

    fn send(dev: &mut Wm8975, ctx: &mut Ctx, register: u8, value: u16) {
        dev.write(ctx, register << 1 | (value >> 8) as u8);
        dev.write(ctx, value as u8);
        dev.write_done();
    }

    #[test]
    fn the_left_gain_waits_in_its_latch_until_a_write_with_the_update_bit() {
        let h = Shared::default();
        let mut dev = Wm8975::new(h.clone());
        let mut ctx = Ctx::new(80);
        assert_eq!(h.borrow().headphone(), 0x0079_0079);
        // As 3.1.1 writes the volume: the left alone, then the right with update and zero cross.
        send(&mut dev, &mut ctx, LEFT, 0x058);
        assert_eq!(h.borrow().headphone(), 0x0079_0079);
        send(&mut dev, &mut ctx, RIGHT, 0x180 | 0x57);
        assert_eq!(h.borrow().headphone(), 0x0057_0058);
        // A left write with update sets both from what is written and latched.
        send(&mut dev, &mut ctx, LEFT, 0x100 | 0x7f);
        assert_eq!(h.borrow().headphone(), 0x0057_007f);
    }

    #[test]
    fn other_registers_leave_the_gain_and_reset_restores_0_db() {
        let h = Shared::default();
        let mut dev = Wm8975::new(h.clone());
        let mut ctx = Ctx::new(80);
        send(&mut dev, &mut ctx, RIGHT, 0x120);
        send(&mut dev, &mut ctx, 0x28, 0x179);
        assert_eq!(h.borrow().headphone(), 0x0020_0079);
        send(&mut dev, &mut ctx, RESET, 0);
        assert_eq!(h.borrow().headphone(), 0x0079_0079);
        // The latch resets too: an update after the reset does not bring back the old right gain.
        send(&mut dev, &mut ctx, LEFT, 0x150);
        assert_eq!(h.borrow().headphone(), 0x0079_0050);
        assert_eq!(h.borrow().writes.len(), 4);
    }
}
