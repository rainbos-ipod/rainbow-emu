//! The I2C controller with the PCF50605 power manager. The WM8975 codec on
//! the same bus is in `wm8975.rs`.

use crate::ctx::{Access, Ctx};
use crate::devices::Dev;

pub trait I2cDevice {
    fn name(&self) -> &'static str;
    fn read(&mut self, ctx: &mut Ctx) -> u8;
    fn write(&mut self, ctx: &mut Ctx, data: u8);
    fn write_done(&mut self) {}
}

#[derive(Default, Clone, Copy)]
struct Txn {
    addr_read: Option<bool>,
    addr: Option<u8>,
    addr1_read: Option<bool>,
    addr1: Option<u8>,
    read: Option<bool>,
    read1: Option<bool>,
    len: Option<u8>,
    slave2: bool,
}

pub struct I2c {
    devices: Vec<(u8, Box<dyn I2cDevice>)>,
    txn: Txn,
    data: [u8; 4],
    /// +0x20 to +0x3c, which the 3G's 2.3 sets up (`osos+0x125548`) and the
    /// 4G's 3.1.1 never touches. They keep what is written.
    extra: [u8; 8],
}

impl I2c {
    pub fn new() -> I2c {
        I2c {
            devices: Vec::new(),
            txn: Txn::default(),
            data: [0; 4],
            extra: [0; 8],
        }
    }

    pub fn attach(&mut self, addr: u8, dev: Box<dyn I2cDevice>) {
        self.devices.push((addr, dev));
    }

    fn xfer(&mut self, ctx: &mut Ctx, read: bool, addr: u8, start: usize, len: usize) {
        let Some((_, dev)) = self.devices.iter_mut().find(|(a, _)| *a == addr) else {
            ctx.unimplemented("i2c: no device", addr as u32, if read { Access::Read } else { Access::Write });
            return;
        };
        for b in self.data.iter_mut().skip(start).take(len) {
            if read {
                *b = dev.read(ctx);
            } else {
                dev.write(ctx, *b);
            }
        }
        if !read {
            dev.write_done();
        }
    }

    fn run(&mut self, ctx: &mut Ctx) {
        let t = std::mem::take(&mut self.txn);
        let (Some(read), Some(addr), Some(len)) = (t.read, t.addr, t.len) else {
            return ctx.unimplemented("i2c: incomplete transaction", 0, Access::Write);
        };
        if t.addr_read != t.read {
            return ctx.unimplemented("i2c: direction mismatch", 0, Access::Write);
        }
        let len = len as usize + 1;
        self.xfer(ctx, read, addr, 0, len);
        if t.slave2 {
            match (t.read1, t.addr1) {
                (Some(read1), Some(addr1)) if len * 2 <= 4 => self.xfer(ctx, read1, addr1, len, len),
                _ => ctx.unimplemented("i2c: second slave", 0, Access::Write),
            }
        }
    }
}

impl Dev for I2c {
    fn name(&self) -> &'static str {
        "i2c"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        let t = &self.txn;
        match off {
            0x00 => {
                ((t.len.unwrap_or(0) as u32) << 1)
                    | (t.slave2 as u32) << 3
                    | (t.read.unwrap_or(false) as u32) << 5
                    | (t.read1.unwrap_or(false) as u32) << 6
            }
            0x04 => t.addr_read.unwrap_or(false) as u32 | (t.addr.unwrap_or(0) as u32) << 1,
            0x08 => t.addr1_read.unwrap_or(false) as u32 | (t.addr1.unwrap_or(0) as u32) << 1,
            0x0c => self.data[0] as u32,
            0x10 => self.data[1] as u32,
            0x14 => self.data[2] as u32,
            0x18 => self.data[3] as u32,
            // Transfers finish at once, so the busy bit (6) never shows.
            0x1c => 0,
            0x20..=0x3c if off & 3 == 0 => self.extra[(off as usize - 0x20) / 4] as u32,
            _ => {
                ctx.unimplemented("i2c", off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        // 3.1.1 packs up to four bytes of a write into one word at 0x0c, the
        // first in the low byte (0x1609a4 to 0x1609c8); its WM8975 writes
        // depend on it.
        if off == 0x0c {
            self.data = val.to_le_bytes();
            return;
        }
        let val = val as u8;
        match off {
            0x00 => {
                self.txn.len = Some((val >> 1) & 3);
                self.txn.read = Some(val & (1 << 5) != 0);
                self.txn.read1 = Some(val & (1 << 6) != 0);
                self.txn.slave2 = val & (1 << 3) != 0;
                if val & 0x80 != 0 {
                    self.run(ctx);
                }
            }
            0x04 => {
                self.txn.addr_read = Some(val & 1 != 0);
                self.txn.addr = Some(val >> 1);
            }
            0x08 => {
                self.txn.addr1_read = Some(val & 1 != 0);
                self.txn.addr1 = Some(val >> 1);
            }
            0x10 => self.data[1] = val,
            0x14 => self.data[2] = val,
            0x18 => self.data[3] = val,
            0x20..=0x3c if off & 3 == 0 => self.extra[(off as usize - 0x20) / 4] = val,
            _ => ctx.unimplemented("i2c", off, Access::Write),
        }
    }
}

/// Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

/// NXP PCF50605 power manager. Its clock starts at a fixed time and runs on
/// virtual time, so runs repeat.
pub struct Pcf50605 {
    register: Option<u8>,
    last_was_write: bool,
    epoch_secs: u64,
    int_mask: [u8; 3],
    oocc: [u8; 2],
    lpregc: [u8; 2],
    dxregc1: [u8; 3],
    dcdc: [u8; 4],
    mbcc2: u8,
    rtc_alarm: [u8; 7],
    bvmc: u8,
    gpoc1: u8,
    gpoc3: u8,
    /// GPOC2, GPOC4 and GPOC5 (0x39, 0x3b and 0x3c), which the 3G's 2.3
    /// writes.
    gpoc_more: [u8; 3],
    adcc1: u8,
    adcc2: u8,
    acdc1: u8,
}

impl Pcf50605 {
    pub fn new(epoch_secs: u64) -> Pcf50605 {
        Pcf50605 {
            register: None,
            last_was_write: false,
            epoch_secs,
            int_mask: [0; 3],
            oocc: [0; 2],
            lpregc: [0; 2],
            dxregc1: [0; 3],
            dcdc: [0; 4],
            mbcc2: 0,
            rtc_alarm: [0; 7],
            bvmc: 0,
            gpoc1: 0x04,
            gpoc3: 0,
            gpoc_more: [0; 3],
            adcc1: 0,
            adcc2: 0,
            acdc1: 0,
        }
    }

    fn clock(&self, ctx: &Ctx, reg: u8) -> u8 {
        let secs = self.epoch_secs + ctx.now_us() / 1_000_000;
        let days = (secs / 86400) as i64;
        let (y, m, d) = civil_from_days(days);
        let tod = secs % 86400;
        // Monday is 1 and Sunday 7, as in clicky. 1970-01-01 was a Thursday.
        let weekday = ((days + 3).rem_euclid(7) + 1) as u64;
        let val = match reg {
            0x0a => tod % 60,
            0x0b => tod / 60 % 60,
            0x0c => tod / 3600,
            0x0d => weekday,
            0x0e => d as u64,
            0x0f => m as u64,
            _ => (y % 100) as u64,
        } as u8;
        ((val / 10) << 4) | (val % 10)
    }

    fn adc(&self, ctx: &mut Ctx, reg: u8) -> u8 {
        let readout: u32 = match (self.adcc2 >> 1) & 0xf {
            0 | 2 | 3 => 621,
            1 => 232,
            4 => 385,
            7 => 255,
            other => {
                ctx.unimplemented("pcf50605 adc mux", other as u32, Access::Read);
                return 0;
            }
        };
        match reg {
            0x30 => ((readout >> 2) & 0xff) as u8,
            0x31 => 0x80 | (readout & 3) as u8,
            _ => 0,
        }
    }

    fn read_reg(&mut self, ctx: &mut Ctx, reg: u8) -> u8 {
        match reg {
            0x00 => 74,
            0x02..=0x04 => 0,
            0x05..=0x07 => self.int_mask[(reg - 0x05) as usize],
            0x08 | 0x09 => self.oocc[(reg - 0x08) as usize],
            0x0a..=0x10 => self.clock(ctx, reg),
            0x11..=0x17 => self.rtc_alarm[(reg - 0x11) as usize],
            0x1b..=0x1e => self.dcdc[(reg - 0x1b) as usize],
            0x24..=0x26 => self.dxregc1[(reg - 0x24) as usize],
            0x27 | 0x28 => self.lpregc[(reg - 0x27) as usize],
            0x2a => self.mbcc2,
            0x2e => self.adcc1,
            0x2f => self.adcc2 & 0xfe,
            0x30..=0x32 => self.adc(ctx, reg),
            0x33 => self.acdc1,
            0x34 => self.bvmc,
            0x38 => self.gpoc1,
            0x3a => self.gpoc3,
            0x39 => self.gpoc_more[0],
            0x3b | 0x3c => self.gpoc_more[(reg - 0x3a) as usize],
            _ => {
                ctx.unimplemented("pcf50605", reg as u32, Access::Read);
                0
            }
        }
    }

    fn write_reg(&mut self, ctx: &mut Ctx, reg: u8, data: u8) {
        match reg {
            0x05..=0x07 => self.int_mask[(reg - 0x05) as usize] = data,
            0x08 | 0x09 => self.oocc[(reg - 0x08) as usize] = data,
            // Setting the clock is not modelled; clicky ignores it too.
            0x0a..=0x10 => {}
            0x11..=0x17 => self.rtc_alarm[(reg - 0x11) as usize] = data,
            0x1b..=0x1e => self.dcdc[(reg - 0x1b) as usize] = data,
            0x1f | 0x21 | 0x22 | 0x23 => {}
            0x24..=0x26 => self.dxregc1[(reg - 0x24) as usize] = data,
            0x27 | 0x28 => self.lpregc[(reg - 0x27) as usize] = data,
            0x2a => self.mbcc2 = data,
            0x2e => self.adcc1 = data & 0x7f,
            0x2f => self.adcc2 = data,
            0x33 => self.acdc1 = data & 0x9e,
            0x34 => self.bvmc = data,
            0x38 => self.gpoc1 = data,
            0x3a => self.gpoc3 = data,
            0x39 => self.gpoc_more[0] = data,
            0x3b | 0x3c => self.gpoc_more[(reg - 0x3a) as usize] = data,
            _ => ctx.unimplemented("pcf50605", reg as u32, Access::Write),
        }
    }
}

impl I2cDevice for Pcf50605 {
    fn name(&self) -> &'static str {
        "pcf50605"
    }

    fn read(&mut self, ctx: &mut Ctx) -> u8 {
        self.last_was_write = false;
        match self.register {
            Some(reg) => {
                self.register = Some(reg.wrapping_add(1));
                self.read_reg(ctx, reg)
            }
            None => {
                ctx.unimplemented("pcf50605 read without register", 0, Access::Read);
                0
            }
        }
    }

    fn write(&mut self, ctx: &mut Ctx, data: u8) {
        if !self.last_was_write {
            self.register = None;
        }
        self.last_was_write = true;
        match self.register {
            None => self.register = Some(data),
            Some(reg) => {
                self.register = Some(reg.wrapping_add(1));
                self.write_reg(ctx, reg, data);
            }
        }
    }

    fn write_done(&mut self) {
        self.last_was_write = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Sink(Rc<RefCell<Vec<u8>>>);

    impl I2cDevice for Sink {
        fn name(&self) -> &'static str {
            "sink"
        }
        fn read(&mut self, _: &mut Ctx) -> u8 {
            0
        }
        fn write(&mut self, _: &mut Ctx, data: u8) {
            self.0.borrow_mut().push(data);
        }
    }

    #[test]
    fn a_word_at_0x0c_carries_up_to_four_bytes_of_a_write() {
        let got = Rc::new(RefCell::new(Vec::new()));
        let mut i2c = I2c::new();
        i2c.attach(0x1a, Box::new(Sink(got.clone())));
        let mut ctx = Ctx::new(80);
        // As 0x160478 writes R3 = 0x1d8: address, two bytes packed in one word, then go with a length of 2.
        i2c.w32(&mut ctx, 0x04, 0x1a << 1);
        i2c.w32(&mut ctx, 0x0c, 0xd807);
        i2c.w32(&mut ctx, 0x00, 0x80 | 1 << 1);
        assert_eq!(*got.borrow(), [0x07, 0xd8]);
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20454), (2026, 1, 1));
        assert_eq!(civil_from_days(11016), (2000, 2, 29));
    }
}
