//! The headphone gain both codecs share, the 4G mono's WM8975 and the mini
//! 2G's WM8711: `LOUT1VOL`/`LHPVOL` (R2) and `ROUT1VOL`/`RHPVOL` (R3), as
//! Wolfson's register descriptions give them. Bits 0 to 6 are the gain in
//! 1 dB steps, `0x79` 0 dB and `0x7f` +6 dB; below `0x30` is mute. R15
//! resets the codec, both gains to `0x79`. How a write reaches the gain
//! differs by chip and is in each chip's module. A change applies from the
//! next frame the FIFO plays: the zero-cross bit, bit 7, is not modelled.
//! Every register write is logged here too, and the sample rate a codec
//! has been set to, which the I2S output drains at.

use std::cell::RefCell;
use std::rc::Rc;

pub const LEFT: u8 = 0x02;
pub const RIGHT: u8 = 0x03;
pub const RESET: u8 = 0x0f;
/// The headphone gain's reset value, 0 dB.
pub const GAIN_0DB: u16 = 0x79;
/// The lowest gain that is not mute, -73 dB.
pub const GAIN_MIN: u16 = 0x30;
pub const GAIN_BITS: u16 = 0x7f;
/// The rate the I2S output plays at until a codec model sets another.
pub const DEFAULT_RATE: u32 = 44_100;

/// One register write, at a time in microseconds of virtual time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Write {
    pub us: u64,
    pub register: u8,
    pub value: u16,
}

/// The gain each channel plays at, and the codec's register writes. The
/// I2S output reads the gain for the headphone recording.
#[derive(Debug, Clone)]
pub struct Headphone {
    applied: [u16; 2],
    rate: u32,
    pub writes: Vec<Write>,
}

impl Default for Headphone {
    fn default() -> Headphone {
        Headphone { applied: [GAIN_0DB; 2], rate: DEFAULT_RATE, writes: Vec::new() }
    }
}

impl Headphone {
    pub fn log_write(&mut self, us: u64, register: u8, value: u16) {
        self.writes.push(Write { us, register, value });
    }

    /// Sets the gain the channels play at, left and right.
    pub fn set(&mut self, left: u16, right: u16) {
        self.applied = [left & GAIN_BITS, right & GAIN_BITS];
    }

    /// A codec reset: both gains back to 0 dB and the rate to the default.
    pub fn reset(&mut self) {
        self.applied = [GAIN_0DB; 2];
        self.rate = DEFAULT_RATE;
    }

    /// The sample rate in hertz the codec's DAC is set to.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn set_rate(&mut self, hz: u32) {
        self.rate = hz;
    }

    /// The gains in play, left in the low half and right in the high half.
    pub fn headphone(&self) -> u32 {
        self.applied[0] as u32 | (self.applied[1] as u32) << 16
    }

    /// The log as text: one write a line, the time in microseconds, the
    /// register and the 9-bit value, such as `12345678 R02 0x158`.
    pub fn log(&self) -> String {
        self.writes.iter().map(|w| format!("{} R{:02x} {:#05x}\n", w.us, w.register, w.value)).collect()
    }
}

/// The amplitude a headphone gain register scales a sample by: 1.0 at `0x79`,
/// 1 dB a step, and 0 for mute.
pub fn amplitude(gain: u16) -> f32 {
    let gain = gain & GAIN_BITS;
    if gain < GAIN_MIN {
        return 0.0;
    }
    10f32.powf((gain as f32 - GAIN_0DB as f32) / 20.0)
}

pub type Shared = Rc<RefCell<Headphone>>;

/// Collects a codec write's two bytes: a 7-bit register shifted left by one
/// with bit 8 of the value below it, then the value's low eight bits.
#[derive(Default)]
pub struct TwoBytes(Option<u8>);

impl TwoBytes {
    /// The register and 9-bit value once both bytes are in.
    pub fn push(&mut self, data: u8) -> Option<(u8, u16)> {
        match self.0.take() {
            None => {
                self.0 = Some(data);
                None
            }
            Some(first) => Some((first >> 1, (first as u16 & 1) << 8 | data as u16)),
        }
    }

    pub fn clear(&mut self) {
        self.0 = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gain_register_is_1_db_a_step_from_0x79_and_mute_below_0x30() {
        let db = |g: u16| 20.0 * amplitude(g).log10();
        assert_eq!(amplitude(0x79), 1.0);
        assert!((db(0x7f) - 6.0).abs() < 1e-4);
        assert!((db(0x5d) + 28.0).abs() < 1e-4);
        assert!((db(0x30) + 73.0).abs() < 1e-4);
        assert_eq!(amplitude(0x2f), 0.0);
        assert_eq!(amplitude(0), 0.0);
        // The update and zero-cross bits are not gain.
        assert_eq!(amplitude(0x179), 1.0);
    }

    #[test]
    fn writes_are_logged_with_their_time() {
        let mut h = Headphone::default();
        h.log_write(0, LEFT, 0x058);
        h.log_write(1_500_000, RIGHT, 0x1d8);
        assert_eq!(h.log(), "0 R02 0x058\n1500000 R03 0x1d8\n");
    }
}
