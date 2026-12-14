//! The 4G mono's codec, a Wolfson WM8975 on I2C address 0x1a. Its registers
//! are write-only. Only the headphone gain is modelled, in the shared
//! `headphone` state: a write to R2 or R3 without bit 8, the update bit,
//! only stores its channel's gain in a latch; one with it sets both
//! channels from the latch.
//!
//! R8, the sample rate control, sets the rate the I2S output plays at. Bit 0
//! is USB mode, bits 1 to 5 the rate code and bit 6 halves the master clock;
//! 1.2.1 on the 4G Color writes the values Rockbox's `wm8975.h` names
//! `WM8975_USB24_*` (R): USB mode from a 24 MHz clock halved, as `RATES`
//! lists them. It writes 0x63, 44.1 kHz, and 0x77 for 22.05 kHz audio, which
//! it sends to the I2S unconverted (V, ticket 0264). A value not in the list
//! leaves the rate as it was.

use crate::ctx::{Access, Ctx};
use crate::devices::headphone::{self, Shared, TwoBytes, GAIN_0DB, LEFT, RESET, RIGHT};
use crate::devices::i2c::I2cDevice;

const UPDATE: u16 = 0x100;
const SAMPLE_RATE: u8 = 0x08;

/// R8's values in USB mode with the clock halved, bits 0 to 6, and the rate
/// each sets for both ADC and DAC.
const RATES: [(u16, u32); 11] = [
    (0x4d, 8_000),
    (0x73, 11_025),
    (0x51, 12_000),
    (0x55, 16_000),
    (0x77, 22_050),
    (0x79, 24_000),
    (0x59, 32_000),
    (0x63, 44_100),
    (0x41, 48_000),
    (0x7f, 88_200),
    (0x5d, 96_000),
];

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
            SAMPLE_RATE => {
                if let Some(&(_, hz)) = RATES.iter().find(|&&(v, _)| v == value & 0x7f) {
                    h.set_rate(hz);
                }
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

    #[test]
    fn r8_sets_the_sample_rate_as_1_2_1_writes_it_and_reset_restores_44_1_khz() {
        let h = Shared::default();
        let mut dev = Wm8975::new(h.clone());
        let mut ctx = Ctx::new(80);
        assert_eq!(h.borrow().rate(), 44_100);
        send(&mut dev, &mut ctx, SAMPLE_RATE, 0x077);
        assert_eq!(h.borrow().rate(), 22_050);
        // A value outside the table leaves the rate.
        send(&mut dev, &mut ctx, SAMPLE_RATE, 0x000);
        assert_eq!(h.borrow().rate(), 22_050);
        send(&mut dev, &mut ctx, SAMPLE_RATE, 0x063);
        assert_eq!(h.borrow().rate(), 44_100);
        send(&mut dev, &mut ctx, SAMPLE_RATE, 0x041);
        send(&mut dev, &mut ctx, RESET, 0);
        assert_eq!(h.borrow().rate(), 44_100);
    }
}
