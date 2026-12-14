//! The PP5020 memory controller: per-core address remapping and the cache
//! registers. Remapping follows MrH's notes
//! (https://daniel.haxx.se/sansa/memory_controller.txt) as clicky implements them.

use crate::ctx::{Access, Ctx};
use crate::devices::Dev;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Read,
    Write,
    Execute,
}

/// SDRAM repeats every 32 MiB above `0x10000000`.
pub fn alias_sdram(addr: u32) -> u32 {
    if addr & 0x7000_0000 == 0x1000_0000 {
        0x1000_0000 | (addr & 0x01ff_ffff)
    } else {
        addr
    }
}

pub struct MemCon {
    mmap: [(u32, u32); 8],
    cache_data: Vec<u32>,
    cache_status: Vec<u32>,
    cache_mask: u32,
    cache_control: u32,
    /// The PP5002 has four mappings and its cache mask and operation at
    /// +0xf020 and +0xf024 (Rockbox's `pp5002.h`).
    pp5002: bool,
}

impl MemCon {
    pub fn new() -> MemCon {
        MemCon {
            mmap: [(0, 0); 8],
            cache_data: vec![0; 0x2000],
            cache_status: vec![0; 0x2000],
            cache_mask: 0,
            cache_control: 0,
            pp5002: false,
        }
    }

    pub fn new_pp5002() -> MemCon {
        MemCon { pp5002: true, ..MemCon::new() }
    }

    fn pp5002_cache_reg(&mut self, off: u32) -> Option<&mut u32> {
        match (self.pp5002, off) {
            (true, 0xf020) => Some(&mut self.cache_mask),
            (true, 0xf024) => Some(&mut self.cache_control),
            _ => None,
        }
    }

    /// Translates a virtual address. A mapping whose permission bits forbid
    /// the access is skipped, so an access always resolves.
    #[inline]
    pub fn translate(&self, addr: u32, kind: Kind) -> u32 {
        if addr >= 0x4000_0000 {
            return alias_sdram(addr);
        }
        for &(logical, physical) in self.mmap.iter() {
            if logical == 0 || physical == 0 {
                continue;
            }
            let mask = (logical & 0x3fff) << 16;
            let r = physical & (1 << 8) != 0;
            let w = physical & (1 << 9) != 0;
            let d = physical & (1 << 10) != 0;
            let x = physical & (1 << 11) != 0;
            let applies = match kind {
                Kind::Read => r && d,
                Kind::Write => w && d,
                Kind::Execute => r && x,
            };
            if !applies || (addr & mask) != (logical & mask) {
                continue;
            }
            let target = ((physical >> 16) & 0x3fff) << 16;
            return alias_sdram((addr & !mask) | (target & mask));
        }
        alias_sdram(addr)
    }
}

impl Dev for MemCon {
    fn name(&self) -> &'static str {
        "memcon"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        if let Some(r) = self.pp5002_cache_reg(off) {
            return *r;
        }
        match off {
            0x0000..=0x1fff => self.cache_data[off as usize],
            0x4000..=0x5fff => self.cache_status[(off - 0x4000) as usize],
            0xf000..=0xf03f if off & 4 == 0 => self.mmap[((off - 0xf000) / 8) as usize].0,
            0xf000..=0xf03f => self.mmap[((off - 0xf000) / 8) as usize].1,
            0xf040 => self.cache_mask,
            0xf044 => self.cache_control,
            0x8000..=0xdfff => 0,
            _ => {
                ctx.unimplemented("memcon", off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        if let Some(r) = self.pp5002_cache_reg(off) {
            *r = val;
            return;
        }
        match off {
            0x0000..=0x1fff => self.cache_data[off as usize] = val,
            0x4000..=0x5fff => self.cache_status[(off - 0x4000) as usize] = val,
            0x8000..=0xdfff => {}
            0xf000..=0xf03f if off & 4 == 0 => self.mmap[((off - 0xf000) / 8) as usize].0 = val,
            0xf000..=0xf03f => self.mmap[((off - 0xf000) / 8) as usize].1 = val,
            0xf040 => self.cache_mask = val,
            0xf044 => self.cache_control = val,
            _ => ctx.unimplemented("memcon", off, Access::Write),
        }
    }

    fn w16(&mut self, ctx: &mut Ctx, off: u32, val: u16) {
        match off {
            0xf000..=0xf03f if off & 4 != 0 => {
                let e = &mut self.mmap[((off - 0xf000) / 8) as usize].1;
                *e = (*e & !0xffff) | val as u32;
            }
            _ => ctx.unimplemented("memcon", off, Access::Write),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_low_memory_to_sdram_and_aliases() {
        let mut m = MemCon::new();
        let mut ctx = Ctx::new(80);
        // RetailOS's own mapping: 0x0000_0000/32 MiB to SDRAM, read, write, data and execute.
        m.w32(&mut ctx, 0xf008, 0x3a00);
        m.w32(&mut ctx, 0xf00c, 0x1000_0f84);
        assert_eq!(m.translate(0x0000_1234, Kind::Read), 0x1000_1234);
        assert_eq!(m.translate(0x0000_1234, Kind::Execute), 0x1000_1234);
        // SDRAM repeats every 32 MiB, cached or not.
        assert_eq!(m.translate(0x1446_6f80, Kind::Read), 0x1046_6f80);
        assert_eq!(m.translate(0x91f9_f118, Kind::Write), 0x11f9_f118);
        assert_eq!(m.translate(0x6000_5010, Kind::Read), 0x6000_5010);
    }

    #[test]
    fn skips_a_mapping_that_forbids_the_access() {
        let mut m = MemCon::new();
        let mut ctx = Ctx::new(80);
        // Write permission without the data bit: reads and writes fall through.
        m.w32(&mut ctx, 0xf000, 0x3bf0);
        m.w32(&mut ctx, 0xf004, 0x3a88);
        assert_eq!(m.translate(0x0000_0010, Kind::Write), 0x0000_0010);
    }
}
