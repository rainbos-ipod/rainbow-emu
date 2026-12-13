//! The mini 2G's codec, a Wolfson WM8711 on I2C address 0x1a (Rockbox's
//! `ipodmini2g.h`). It takes two-byte writes: a 7-bit register number and a
//! 9-bit value. It has no read path. The registers are kept so a run can see
//! how the firmware set the codec up; the sound itself is what the I2S
//! controller plays.

use crate::ctx::Ctx;
use crate::devices::i2c::I2cDevice;

#[derive(Default)]
pub struct Wm8711 {
    pending: Option<u8>,
    /// The last value written to each register.
    pub regs: [u16; 16],
}

impl I2cDevice for Wm8711 {
    fn name(&self) -> &'static str {
        "wm8711"
    }
    fn read(&mut self, _: &mut Ctx) -> u8 {
        0
    }
    fn write(&mut self, _: &mut Ctx, data: u8) {
        match self.pending.take() {
            None => self.pending = Some(data),
            Some(first) => {
                let reg = (first >> 1) as usize;
                let val = ((first as u16 & 1) << 8) | data as u16;
                if let Some(r) = self.regs.get_mut(reg) {
                    *r = val;
                }
            }
        }
    }
    fn write_done(&mut self) {
        self.pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_is_a_7_bit_register_and_a_9_bit_value() {
        let mut ctx = Ctx::new(80);
        let mut c = Wm8711::default();
        // Register 0x09 (active) = 1, then register 0x02 (left headphone) = 0x179.
        for (a, b) in [(0x12, 0x01), (0x05, 0x79)] {
            c.write(&mut ctx, a);
            c.write(&mut ctx, b);
            c.write_done();
        }
        assert_eq!(c.regs[0x09], 0x001);
        assert_eq!(c.regs[0x02], 0x179);
    }
}
