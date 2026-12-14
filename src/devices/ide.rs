//! The PP5020 EIDE controller with one ATA drive backed by a disk image held
//! in memory. PIO and the controller's DMA engine are modelled; the drive
//! takes a fixed number of steps per sector, as in clicky.

use std::collections::BTreeSet;
use std::io::{Seek, SeekFrom, Write};

use crate::ctx::{Access, Ctx};
use crate::devices::Dev;

const MEDIA_LATENCY_STEPS: u32 = 128;
const NUM_HEADS: u64 = 16;
const NUM_SECTORS: u64 = 63;

mod status {
    pub const BSY: u8 = 1 << 7;
    pub const DRDY: u8 = 1 << 6;
    pub const DSC: u8 = 1 << 4;
    pub const DRQ: u8 = 1 << 3;
    pub const ERR: u8 = 1 << 0;
}
const ERROR_ABRT: u8 = 1 << 2;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Read,
    Write,
    Done,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Idle,
    Busy { steps: u32, next: Phase },
    ReadReady,
    WriteReady,
}

/// What the drive says it is in its IDENTIFY reply. Firmware that tells flash
/// adapters from hard disks reads the model, the firmware revision and word 217,
/// the rotation rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiskKind {
    /// The stock 4G's Toshiba MK2004GAL, which leaves the rotation rate unreported.
    #[default]
    Hdd,
    /// An iFlash SD adapter, as in a player moved to flash storage: non-rotating.
    Flash,
}

impl DiskKind {
    pub fn parse(s: &str) -> Option<DiskKind> {
        match s {
            "hdd" => Some(DiskKind::Hdd),
            "flash" => Some(DiskKind::Flash),
            _ => None,
        }
    }
}

pub struct Drive {
    pub image: Vec<u8>,
    pub kind: DiskKind,
    /// Sectors written since the last write-back.
    dirty: BTreeSet<u64>,
    state: State,
    pos: u64,
    remaining: usize,
    dma: bool,
    buf: [u8; 512],
    idx: usize,
    error: u8,
    feature: u8,
    sector_count: u8,
    lba: [u8; 4],
    status: u8,
    nien: bool,
    eightbit: bool,
    multi_sect: u8,
    dma_mode_set: bool,
    pub irq: bool,
    pub dmarq: bool,
    /// Whether SET MULTIPLE MODE ends with an interrupt, as ATA says it
    /// does. clicky's drive does not interrupt, and the 4G's 3.1.1 polls;
    /// the 3G's 2.3 waits for the interrupt.
    pub irq_on_set_multiple: bool,
}

impl Drive {
    pub fn new(image: Vec<u8>) -> Drive {
        Drive {
            image,
            kind: DiskKind::Hdd,
            dirty: BTreeSet::new(),
            state: State::Idle,
            pos: 0,
            remaining: 0,
            dma: false,
            buf: [0; 512],
            idx: 0,
            error: 0,
            feature: 0,
            sector_count: 0,
            lba: [0; 4],
            status: status::DRDY,
            nien: false,
            eightbit: false,
            multi_sect: 0,
            dma_mode_set: false,
            irq: false,
            dmarq: false,
            irq_on_set_multiple: false,
        }
    }

    /// Writes the sectors written since the last write-back into `out` at
    /// their own offsets, one contiguous run at a time, and returns how many
    /// there were. After an error, every sector stays due for the next one.
    pub fn write_back<W: Write + Seek>(&mut self, out: &mut W) -> std::io::Result<usize> {
        let count = self.dirty.len();
        let mut sectors = self.dirty.iter().copied().peekable();
        while let Some(first) = sectors.next() {
            let mut last = first;
            while sectors.peek() == Some(&(last + 1)) {
                last = sectors.next().unwrap();
            }
            out.seek(SeekFrom::Start(first * 512))?;
            out.write_all(&self.image[(first * 512) as usize..((last + 1) * 512) as usize])?;
        }
        out.flush()?;
        self.dirty.clear();
        Ok(count)
    }

    fn sectors(&self) -> u64 {
        self.image.len() as u64 / 512
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.state, State::Busy { .. })
    }

    fn assert_irq(&mut self) {
        if !self.nien {
            self.irq = true;
        }
    }

    fn sector_offset(&self) -> Option<u64> {
        if self.lba[3] & (1 << 6) != 0 {
            Some(
                ((self.lba[3] & 0xf) as u64) << 24
                    | (self.lba[2] as u64) << 16
                    | (self.lba[1] as u64) << 8
                    | self.lba[0] as u64,
            )
        } else {
            let sector = self.lba[0] as u64;
            let cyl = ((self.lba[2] as u64) << 8) | self.lba[1] as u64;
            let head = (self.lba[3] & 0xf) as u64;
            if sector == 0 || sector > NUM_SECTORS {
                return None;
            }
            Some((cyl * NUM_HEADS + head) * NUM_SECTORS + sector - 1)
        }
    }

    fn load_sector(&mut self) {
        let start = (self.pos * 512) as usize;
        match self.image.get(start..start + 512) {
            Some(s) => self.buf.copy_from_slice(s),
            None => self.buf = [0; 512],
        }
        self.pos += 1;
    }

    fn store_sector(&mut self) {
        let start = (self.pos * 512) as usize;
        if let Some(s) = self.image.get_mut(start..start + 512) {
            s.copy_from_slice(&self.buf);
            self.dirty.insert(self.pos);
        }
        self.pos += 1;
    }

    fn go_busy(&mut self, next: Phase) {
        self.state = State::Busy { steps: MEDIA_LATENCY_STEPS, next };
        self.status = (self.status | status::BSY) & !status::DRQ;
        self.dmarq = false;
    }

    fn enter_data_phase(&mut self, state: State, interrupt: bool) {
        self.idx = 0;
        self.state = state;
        self.status = (self.status & !status::BSY) | status::DSC | status::DRDY | status::DRQ;
        if self.dma {
            self.dmarq = true;
        }
        if interrupt {
            self.assert_irq();
        }
    }

    fn finish(&mut self) {
        self.state = State::Idle;
        self.status = (self.status & !(status::BSY | status::DRQ)) | status::DSC | status::DRDY;
        self.assert_irq();
        self.dmarq = false;
    }

    pub fn tick(&mut self) {
        let next = match &mut self.state {
            State::Busy { steps: 0, next } => *next,
            State::Busy { steps, .. } => {
                *steps -= 1;
                return;
            }
            _ => return,
        };
        let interrupt = !self.dma;
        match next {
            Phase::Read => self.enter_data_phase(State::ReadReady, interrupt),
            Phase::Write => self.enter_data_phase(State::WriteReady, interrupt),
            Phase::Done => self.finish(),
        }
    }

    fn begin(&mut self, ctx: &mut Ctx, dma: bool) -> bool {
        let Some(offset) = self.sector_offset() else {
            ctx.unimplemented("ide: CHS address", 0, Access::Write);
            return false;
        };
        self.pos = offset;
        self.remaining = match self.sector_count {
            0 => 256,
            n => n as usize,
        };
        self.dma = dma;
        true
    }

    fn start_read(&mut self, ctx: &mut Ctx, dma: bool) {
        if self.begin(ctx, dma) {
            self.load_sector();
            self.go_busy(Phase::Read);
        }
    }

    fn start_write(&mut self, ctx: &mut Ctx, dma: bool) {
        if self.begin(ctx, dma) {
            // ATA asserts no interrupt for a write's first block: the host polls DRQ in PIO, and a DMA write
            // interrupts only when done.
            self.enter_data_phase(State::WriteReady, false);
        }
    }

    fn abort(&mut self) {
        self.status = (self.status & !(status::BSY | status::DRQ)) | status::DRDY | status::ERR;
        self.error = ERROR_ABRT;
        self.assert_irq();
    }

    fn identify(&mut self) {
        let mut w = [0u16; 256];
        let total = self.sectors();
        let cyls = (total / (NUM_HEADS * NUM_SECTORS)).min(0xffff) as u16;
        let chs = cyls as u32 * NUM_HEADS as u32 * NUM_SECTORS as u32;
        w[0] = 0x0040;
        w[1] = cyls;
        w[3] = NUM_HEADS as u16;
        w[4] = (NUM_SECTORS * 512) as u16;
        w[5] = 512;
        w[6] = NUM_SECTORS as u16;
        let ascii = |w: &mut [u16], s: &[u8]| {
            for (i, word) in w.iter_mut().enumerate() {
                let hi = *s.get(2 * i).unwrap_or(&b' ') as u16;
                let lo = *s.get(2 * i + 1).unwrap_or(&b' ') as u16;
                *word = hi << 8 | lo;
            }
        };
        ascii(&mut w[10..20], b"RAINBOWEMU0001");
        let (firmware, model, rotation): (&[u8], &[u8], u16) = match self.kind {
            DiskKind::Hdd => (b"JC102A", b"TOSHIBA MK2004GAL", 0),
            DiskKind::Flash => (b"iFlash85", b"iFlash SD", 0x0001),
        };
        ascii(&mut w[23..27], firmware);
        ascii(&mut w[27..47], model);
        w[217] = rotation;
        w[22] = 4;
        w[47] = 1;
        w[49] = 0x0b00;
        w[50] = 0x4000;
        w[51] = 0x0200;
        w[52] = 0x0200;
        w[53] = 0x0003;
        w[54] = cyls;
        w[55] = NUM_HEADS as u16;
        w[56] = NUM_SECTORS as u16;
        w[57] = chs as u16;
        w[58] = (chs >> 16) as u16;
        w[60] = total as u16;
        w[61] = (total >> 16) as u16;
        w[62] = 0x0007;
        w[63] = 0x0007;
        w[64] = 0x0007;
        w[65] = 120;
        w[66] = 120;
        w[67] = 120;
        w[68] = 120;
        w[80] = 0x003e;
        w[81] = 0x0015;
        w[82] = 1 | 1 << 3 | 1 << 5;
        w[83] = 1 << 14 | 1 << 12;
        w[85] = 1 | 1 << 3 | 1 << 5;
        w[86] = 1 << 14 | 1 << 12;
        w[87] = 1 << 14;
        for (i, word) in w.iter().enumerate() {
            self.buf[2 * i..2 * i + 2].copy_from_slice(&word.to_le_bytes());
        }
        self.idx = 0;
        self.state = State::ReadReady;
        self.remaining = 1;
        self.dma = false;
        self.status = (self.status & !status::BSY) | status::DRQ;
        self.assert_irq();
    }

    fn exec(&mut self, ctx: &mut Ctx, cmd: u8) {
        if self.status & status::BSY != 0 {
            return ctx.unimplemented("ide: command while busy", cmd as u32, Access::Write);
        }
        self.status = status::BSY | status::DRDY;
        self.error = 0;
        self.dma = false;

        let done = |d: &mut Drive, irq: bool| {
            d.status &= !status::BSY;
            if irq {
                d.assert_irq();
            }
        };

        match cmd {
            0x10..=0x1f => done(self, true),
            0xec => self.identify(),
            0x20 | 0x21 => self.start_read(ctx, false),
            0xc4 if self.multi_sect == 1 => self.start_read(ctx, false),
            0xc8 | 0xc9 if self.dma_mode_set => self.start_read(ctx, true),
            0x30 | 0x31 => self.start_write(ctx, false),
            0xc5 if self.multi_sect == 1 => self.start_write(ctx, false),
            0xca | 0xcb if self.dma_mode_set => self.start_write(ctx, true),
            0xc6 if self.sector_count <= 1 => {
                self.multi_sect = self.sector_count;
                let irq = self.irq_on_set_multiple;
                done(self, irq);
            }
            0xef => {
                match self.feature {
                    0x01 => self.eightbit = true,
                    0x81 => self.eightbit = false,
                    0x03 => {
                        // Modes with a leading 001, 01 or 1 bit are DMA modes.
                        if self.sector_count.leading_zeros() <= 3 {
                            self.dma_mode_set = true;
                        }
                    }
                    0x02 | 0x82 | 0xaa | 0x55 | 0xcc | 0x66 | 0x05 | 0x85 | 0x0a | 0x8a | 0x42 | 0xc2 => {}
                    f => ctx.unimplemented("ide: set features", f as u32, Access::Write),
                }
                self.status = (self.status & !status::BSY) | status::DRDY;
                self.assert_irq();
            }
            0xe7 => self.status = (self.status & !(status::BSY | status::DRQ)) | status::DRDY,
            // EXECUTE DEVICE DIAGNOSTIC, which the 3G's 2.3 sends: device 0
            // passed, with an ATA device's signature.
            0x90 => {
                self.error = 0x01;
                self.sector_count = 1;
                self.lba[..3].copy_from_slice(&[1, 0, 0]);
                done(self, true);
            }
            0xe0 | 0x94 | 0x99 | 0xe6 => done(self, true),
            0x91 | 0xf8 => self.go_busy(Phase::Done),
            _ => {
                ctx.unimplemented("ide: command", cmd as u32, Access::Write);
                self.abort();
            }
        }
    }

    fn data_read8(&mut self, ctx: &mut Ctx) -> u8 {
        if self.state != State::ReadReady || self.idx >= 512 {
            ctx.unimplemented("ide: data read outside a read", 0, Access::Read);
            return 0;
        }
        let v = self.buf[self.idx];
        self.idx += 1;
        if self.idx == 512 {
            self.remaining -= 1;
            if self.remaining == 0 {
                // A DMA read interrupts when done; a PIO read already interrupted when its last block was ready.
                if self.dma {
                    self.finish();
                } else {
                    self.state = State::Idle;
                    self.status = (self.status & !(status::BSY | status::DRQ)) | status::DSC | status::DRDY;
                }
            } else {
                self.load_sector();
                self.go_busy(Phase::Read);
            }
        }
        v
    }

    fn data_write8(&mut self, ctx: &mut Ctx, v: u8) {
        if self.state != State::WriteReady || self.idx >= 512 {
            return ctx.unimplemented("ide: data write outside a write", 0, Access::Write);
        }
        self.buf[self.idx] = v;
        self.idx += 1;
        if self.idx == 512 {
            self.store_sector();
            self.remaining -= 1;
            self.go_busy(if self.remaining == 0 { Phase::Done } else { Phase::Write });
        }
    }

    pub fn data_read16(&mut self, ctx: &mut Ctx) -> u16 {
        let lo = self.data_read8(ctx) as u16;
        if self.eightbit {
            lo
        } else {
            lo | (self.data_read8(ctx) as u16) << 8
        }
    }

    pub fn data_write16(&mut self, ctx: &mut Ctx, v: u16) {
        self.data_write8(ctx, v as u8);
        if !self.eightbit {
            self.data_write8(ctx, (v >> 8) as u8);
        }
    }
}

const DMA_START: u32 = 1 << 0;
const DMA_READ: u32 = 1 << 3;
const DMA_DONE: u32 = 1 << 31;
const DMA_RO: u32 = 1 << 31 | 1 << 30;
/// Bits that hold what is written: start, read, and two unknown fields at
/// 6-7 and 16-18. clicky's register keeps only these.
const DMA_WRITABLE: u32 = DMA_START | DMA_READ | 0b11 << 6 | 0b111 << 16;

pub struct Eide {
    timing: [u32; 8],
    config: u32,
    /// The PP5002's `IDE_CFG_STATUS` (Rockbox's `pp5002.h`). Its bit 6 says
    /// a register write has gone through, which here is always. Bit 4 is the
    /// drive's interrupt: 2.3's handler checks it (`osos+0x128740`), and its
    /// writes never set bits 4, 5 and 7 (`osos+0xdd550`), as if writing 1
    /// cleared them.
    cfg_status: u32,
    pub drive: Drive,
    dma_control: u32,
    dma_length: u32,
    dma_addr: u32,
    dma_cursor: u32,
    dma_remaining: u32,
    unknown_410: u32,
}

/// One 16-bit DMA transfer the system must carry out.
pub enum DmaWord {
    /// Drive to memory.
    ToMemory(u32),
    /// Memory to drive.
    FromMemory(u32),
}

impl Eide {
    pub fn new(image: Vec<u8>) -> Eide {
        Eide {
            timing: [0; 8],
            config: 0,
            cfg_status: 0,
            drive: Drive::new(image),
            dma_control: 0,
            dma_length: 0,
            dma_addr: 0,
            dma_cursor: 0,
            dma_remaining: 0,
            unknown_410: 0,
        }
    }

    /// The next DMA word, if the drive is asking and the engine is running.
    pub fn next_dma(&mut self) -> Option<DmaWord> {
        if !(self.drive.dmarq && self.dma_control & DMA_START != 0) {
            return None;
        }
        let addr = self.dma_cursor;
        self.dma_cursor += 2;
        self.dma_remaining = self.dma_remaining.saturating_sub(2);
        if self.dma_remaining == 0 {
            self.dma_control = (self.dma_control & !DMA_START) | DMA_DONE;
        }
        Some(if self.dma_control & DMA_READ != 0 {
            DmaWord::ToMemory(addr)
        } else {
            DmaWord::FromMemory(addr)
        })
    }
}

impl Dev for Eide {
    fn name(&self) -> &'static str {
        "eide"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        let d = &mut self.drive;
        match off {
            0x000..=0x01c => self.timing[(off / 4) as usize],
            0x024 => (self.cfg_status & !0xb0) | 0x40 | (d.irq as u32) << 4,
            0x028 => (self.config & !0x18) | (d.irq as u32) << 3 | (d.irq as u32) << 4,
            0x1e0 => d.data_read16(ctx) as u32,
            0x1e4 => d.error as u32,
            0x1e8 => d.sector_count as u32,
            0x1ec..=0x1f8 => d.lba[((off - 0x1ec) / 4) as usize] as u32,
            0x1fc => {
                d.irq = false;
                d.status as u32
            }
            0x3f8 => d.status as u32,
            0x400 => {
                let v = self.dma_control;
                self.dma_control &= !DMA_DONE;
                v
            }
            0x404 => 0,
            0x408 => self.dma_length,
            0x40c => self.dma_addr,
            0x410 => self.unknown_410,
            _ => {
                ctx.unimplemented("eide", off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        let d = &mut self.drive;
        match off {
            0x000..=0x01c => self.timing[(off / 4) as usize] = val,
            0x024 => {
                if val & 0x10 != 0 {
                    d.irq = false;
                }
                self.cfg_status = val & !0xb0;
            }
            0x028 => self.config = val,
            0x1e0 => d.data_write16(ctx, val as u16),
            0x1e4 => d.feature = val as u8,
            0x1e8 => d.sector_count = val as u8,
            // Only drive 0 exists; selecting drive 1 is not modelled.
            0x1ec..=0x1f8 => d.lba[((off - 0x1ec) / 4) as usize] = val as u8,
            0x1fc => d.exec(ctx, val as u8),
            0x3f8 => d.nien = val & 2 != 0,
            0x400 => {
                let was_started = self.dma_control & DMA_START != 0;
                self.dma_control = (self.dma_control & DMA_RO) | (val & DMA_WRITABLE);
                if self.dma_control & DMA_START != 0 && !was_started {
                    self.dma_cursor = self.dma_addr;
                    self.dma_remaining = self.dma_length + 4;
                }
            }
            0x408 => self.dma_length = val,
            0x40c => self.dma_addr = val,
            0x410 => self.unknown_410 = val,
            _ => ctx.unimplemented("eide", off, Access::Write),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identify_words(kind: DiskKind) -> Vec<u16> {
        let mut ctx = Ctx::new(80);
        let mut e = Eide::new(vec![0; 64 << 20]);
        e.drive.kind = kind;
        e.w32(&mut ctx, 0x1fc, 0xec);
        (0..256).map(|_| e.drive.data_read16(&mut ctx)).collect()
    }

    fn ata_string(words: &[u16]) -> String {
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
        String::from_utf8(bytes).unwrap().trim_end().to_string()
    }

    #[test]
    fn identify_reports_the_disk_kind() {
        let hdd = identify_words(DiskKind::Hdd);
        let flash = identify_words(DiskKind::Flash);
        assert_eq!(ata_string(&hdd[27..47]), "TOSHIBA MK2004GAL");
        assert_eq!(ata_string(&hdd[23..27]), "JC102A");
        assert_eq!(hdd[217], 0);
        assert_eq!(hdd[0], 0x0040);
        assert_eq!(hdd[83] & 1 << 2, 0);
        assert_eq!([hdd[163], hdd[168], hdd[169]], [0, 0, 0]);
        assert_eq!(ata_string(&flash[27..47]), "iFlash SD");
        assert_eq!(ata_string(&flash[23..27]), "iFlash85");
        assert_eq!(flash[217], 0x0001);
        for i in [1, 3, 4, 5, 6, 54, 55, 56, 57, 58, 60, 61] {
            assert_eq!(hdd[i], flash[i], "word {i}");
        }
        assert_eq!(hdd[60] as u32 | (hdd[61] as u32) << 16, 64 << 11);
    }

    #[test]
    fn dma_control_keeps_only_known_bits() {
        let mut ctx = Ctx::new(80);
        let mut e = Eide::new(vec![0; 512]);
        e.w32(&mut ctx, 0x400, 2);
        assert_eq!(e.r32(&mut ctx, 0x400), 0);
        e.w32(&mut ctx, 0x400, 0x5000a);
        assert_eq!(e.r32(&mut ctx, 0x400), 0x50008);
    }

    #[test]
    fn dma_read_of_one_sector_completes() {
        let mut ctx = Ctx::new(80);
        let mut image = vec![0; 1024];
        image[512..1024].fill(0xab);
        let mut e = Eide::new(image);
        // Select a DMA mode, then READ DMA of LBA 1.
        e.w32(&mut ctx, 0x1e4, 0x03);
        e.w32(&mut ctx, 0x1e8, 0x22);
        e.w32(&mut ctx, 0x1fc, 0xef);
        e.w32(&mut ctx, 0x1e8, 1);
        e.w32(&mut ctx, 0x1ec, 1);
        e.w32(&mut ctx, 0x1f8, 0x40);
        e.w32(&mut ctx, 0x408, 0x1fc);
        e.w32(&mut ctx, 0x40c, 0x1000_0000);
        e.w32(&mut ctx, 0x400, 0x50009);
        e.w32(&mut ctx, 0x1fc, 0xc8);
        let mut words = 0;
        for _ in 0..10_000 {
            e.drive.tick();
            if let Some(DmaWord::ToMemory(_)) = e.next_dma() {
                assert_eq!(e.drive.data_read16(&mut ctx), 0xabab);
                words += 1;
            }
        }
        assert_eq!(words, 256);
        assert_eq!(e.r32(&mut ctx, 0x400) & DMA_DONE, DMA_DONE);
        assert!(e.drive.irq);
    }

    #[test]
    fn dma_write_of_several_sectors_interrupts_only_when_done() {
        // 3.1.1's driver takes any interrupt during a WRITE DMA as its end and stops the engine, so an interrupt
        // at the start left a five-sector write half done and the drive stuck with DRQ set.
        let mut ctx = Ctx::new(80);
        let mut e = Eide::new(vec![0; 8 * 512]);
        e.w32(&mut ctx, 0x1e4, 0x03);
        e.w32(&mut ctx, 0x1e8, 0x22);
        e.w32(&mut ctx, 0x1fc, 0xef);
        e.r32(&mut ctx, 0x1fc);
        e.w32(&mut ctx, 0x1e8, 5);
        e.w32(&mut ctx, 0x1ec, 1);
        e.w32(&mut ctx, 0x1f8, 0x40);
        e.w32(&mut ctx, 0x408, 5 * 512 - 4);
        e.w32(&mut ctx, 0x40c, 0x1000_0000);
        e.w32(&mut ctx, 0x400, 0x50001);
        e.w32(&mut ctx, 0x1fc, 0xca);
        let mut words = 0;
        for _ in 0..20_000 {
            e.drive.tick();
            if let Some(DmaWord::FromMemory(_)) = e.next_dma() {
                assert!(!e.drive.irq, "interrupt after {words} words");
                e.drive.data_write16(&mut ctx, 0x5a5a);
                words += 1;
            }
        }
        assert_eq!(words, 5 * 256);
        assert!(e.drive.irq);
        assert_eq!(e.r32(&mut ctx, 0x3f8) & 0x88, 0);
    }

    #[test]
    fn pio_read_interrupts_once_per_sector_and_not_after_the_last() {
        // ATA's PIO data-in protocol interrupts when each block is ready and not after the last one is read.
        // 3.1.1 counts IDE interrupts, so an extra one ended its next READ DMA before the data came.
        let mut ctx = Ctx::new(80);
        let mut e = Eide::new(vec![0; 8 * 512]);
        // READ SECTORS, three sectors from LBA 1.
        e.w32(&mut ctx, 0x1e8, 3);
        e.w32(&mut ctx, 0x1ec, 1);
        e.w32(&mut ctx, 0x1f8, 0x40);
        e.w32(&mut ctx, 0x1fc, 0x20);
        let mut interrupts = 0;
        for _ in 0..3 {
            for _ in 0..10_000 {
                e.drive.tick();
            }
            if e.drive.irq {
                interrupts += 1;
            }
            assert_eq!(e.r32(&mut ctx, 0x1fc) & 0x88, 0x08);
            for _ in 0..256 {
                e.r32(&mut ctx, 0x1e0);
            }
        }
        for _ in 0..10_000 {
            e.drive.tick();
        }
        assert_eq!(interrupts, 3);
        assert!(!e.drive.irq);
        assert_eq!(e.r32(&mut ctx, 0x3f8) & 0x88, 0);
    }

    #[test]
    fn write_back_writes_only_the_sectors_the_firmware_wrote() {
        let mut ctx = Ctx::new(80);
        let mut e = Eide::new(vec![0; 4 * 512]);
        // WRITE SECTORS, one sector at LBA 2, by PIO.
        e.w32(&mut ctx, 0x1e8, 1);
        e.w32(&mut ctx, 0x1ec, 2);
        e.w32(&mut ctx, 0x1f8, 0x40);
        e.w32(&mut ctx, 0x1fc, 0x30);
        for _ in 0..10_000 {
            e.drive.tick();
        }
        for _ in 0..256 {
            e.w32(&mut ctx, 0x1e0, 0x5a5a);
        }
        for _ in 0..10_000 {
            e.drive.tick();
        }

        let mut file = std::io::Cursor::new(vec![0x11; 4 * 512]);
        assert_eq!(e.drive.write_back(&mut file).unwrap(), 1);
        let file = file.into_inner();
        assert!(file[..1024].iter().all(|&b| b == 0x11));
        assert!(file[1024..1536].iter().all(|&b| b == 0x5a));
        assert!(file[1536..].iter().all(|&b| b == 0x11));
        assert_eq!(e.drive.write_back(&mut std::io::Cursor::new(vec![])).unwrap(), 0);
    }
}
