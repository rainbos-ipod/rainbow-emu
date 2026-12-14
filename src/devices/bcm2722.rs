//! The Broadcom BCM2722 ("VideoCore") that drives the iPod Video's screen,
//! modelled at its host interface and at the protocol the Video's 1.3 speaks
//! over it. The chip's own program (`vmcs.bin`, which 1.3 uploads from
//! `rsrc`) is stored but never run; what it would answer is answered here.
//!
//! **Host port.** The chip sits at 0x30000000 with its three address lines on
//! the PP5022's address bits 16 to 18, so the low 16 bits are not decoded
//! (Rockbox's `lcd-video.c`, R). Two ports of four registers each:
//!
//! | Offset | Register | Here |
//! | --- | --- | --- |
//! | 0x00000 | data | reads and writes the chip's memory at the port's address, which then moves on |
//! | 0x10000 | write address | 32 bits, written whole or as two halfwords, low half first (1.3 at 0x287c28) |
//! | 0x20000 | read address | the same; reads return bit 0 set: ready for an address (0x287ab8) |
//! | 0x30000 | control | reads: bit 1 write ready, bit 4 read ready, bit 6 set and bit 7 clear (0x2876d0); 0x31 starts a command |
//! | 0x40000 to 0x70000 | the second port, the same four | |
//!
//! **Start-up**, as 1.3's uploader at 0x287698 does it (V): eight bootstrap
//! bytes to both control registers, `vmcs.bin` to address 0, 8 bytes to
//! 0x200, 0 to 0x1f8, 0xc0000000 to 0x10000c00 and a wait for bit 0 there, 0
//! to 0x10000c00, then 0xa5a50002 to 0x10000400, which starts the program,
//! and a wait for 0x1f8 to read non-zero. Here the program "runs" when
//! 0x10000400 is written: 0x1f8 becomes 1 and 0x1fc the address of the
//! channel directory, after [`BOOT_US`].
//!
//! **Channels.** 1.3 reads the 16 bytes at 0x1f0 (0x288058) and requires word 2
//! to be 1 and word 3 to be a non-zero, 4-aligned address. Word 3 is the base
//! of a directory of eight `u16` slots, each 0 or the offset from the base to
//! a 0x50-byte record; a slot's index is the channel number. A record holds a
//! service tag at +4 (1 general commands, 2 display, 7 not identified), the
//! host-to-chip ring's start and end at +6 and +8, the chip-to-host ring's at
//! +0xa and +0xc, and four `u16` ring pointers, each alone in a 16-byte block:
//! +0x10 host-to-chip read (the chip's), +0x20 host-to-chip write (the host's),
//! +0x30 chip-to-host read (the host's) and +0x40 chip-to-host write (the
//! chip's). Ring offsets are from the directory's base. A message is a 16-byte
//! header (0xf1a55a1f, a sequence number, an opcode, the payload's length in
//! the low half of word 3) and the payload padded to 16 bytes; a reply has the
//! same shape. The layout is siggifly/ipod-emulator's research/10 (Addendum 29)
//! and research/12 (R), checked against 1.3's readers at 0x2882c0, 0x2883d4
//! and 0x2872fc (V). The base, ring sizes, handles and surface addresses below
//! are our choice; the firmware does not constrain them.
//!
//! **Display.** Opcode 8 creates a surface (type, width, height, pitch) and
//! answers a handle and the chip address 1.3 uploads its pixels to; opcode 1
//! starts an update; opcode 3 shows a surface; opcode 2 ends the update, and
//! here copies the shown surface to the panel, 320 by 240 RGB565. Other display opcodes, and every
//! general command, are answered with a result of 0.
//!
//! **Command interface.** The boot loader and Rockbox draw by writing a frame
//! at 0xe0000 and command 0 (`BCM_CMD(0)`) to 0x1f8; control 0x31 copies it to
//! the panel and clears 0x1f8.

use std::collections::BTreeMap;

use crate::ctx::{Access, Ctx};
use crate::devices::Dev;

pub const WIDTH: usize = 320;
pub const HEIGHT: usize = 240;

/// Time from the start write to the program's first answer. A guess.
pub const BOOT_US: u64 = 2_000;

const COMMAND: u32 = 0x1f8;
const STATUS: u32 = 0x1fc;
const CMDPARAM: u32 = 0xe0000;
const RESET_HOLD: u32 = 0x1000_0c00;
const START: u32 = 0x1000_0400;
const MAGIC: u32 = 0xf1a5_5a1f;

/// Where the channel directory lives: past `vmcs.bin`'s 201,376 bytes.
const DIR_BASE: u32 = 0x0004_0000;
const RECORDS: u32 = 0x40;
const RECORD_LEN: u32 = 0x50;
const RINGS: u32 = 0x1000;
const RING_LEN: u32 = 0x2000;
/// Surfaces are placed from here up, in the chip's SDRAM, clear of the TV-out
/// frame Rockbox names at 0xc0000000.
const SURFACES: u32 = 0xc040_0000;

/// The services this model offers, in directory order: (tag, name). 1.3 also
/// looks for tag 7 (0x288978), which is not identified; it draws its menus
/// without it.
const SERVICES: [(u16, &str); 2] = [(2, "display"), (1, "general commands")];

#[derive(Clone, Copy, Default)]
struct Port {
    wr_addr: u32,
    rd_addr: u32,
    /// The low half of an address written as two halfwords.
    wr_low: Option<u16>,
    rd_low: Option<u16>,
    /// A byte written alone, waiting for the other half of its halfword.
    wr_byte: Option<u8>,
}

#[derive(Clone, Copy)]
struct Surface {
    handle: u32,
    addr: u32,
    width: u32,
    height: u32,
    pitch: u32,
}

/// What the host asked of each service, for tests and the run's report.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Counts {
    pub bytes_written: u64,
    pub messages: u64,
    pub general_commands: u64,
    pub surfaces: u64,
    pub presents: u64,
    pub commands: u64,
}

pub struct Bcm2722 {
    mem: BTreeMap<u32, Box<[u8]>>,
    ports: [Port; 2],
    /// The cycle the program answers at, once started.
    boot_at: Option<u64>,
    booted: bool,
    surfaces: Vec<Surface>,
    shown: Option<u32>,
    next_surface: u32,
    /// Update and element handles, counted from 0x100 so they never meet a
    /// surface's.
    next_handle: u32,
    /// The panel, RGB565, row by row.
    pub panel: Vec<u16>,
    /// Pixels copied to the panel so far; a run's "screen drawn" test reads it.
    pub panel_writes: u64,
    pub counts: Counts,
    /// The general commands' text, as sent.
    pub log: Vec<String>,
}

impl Default for Bcm2722 {
    fn default() -> Bcm2722 {
        Bcm2722::new()
    }
}

impl Bcm2722 {
    pub fn new() -> Bcm2722 {
        Bcm2722 {
            mem: BTreeMap::new(),
            ports: [Port::default(); 2],
            boot_at: None,
            booted: false,
            surfaces: Vec::new(),
            shown: None,
            next_surface: SURFACES,
            next_handle: 0x100,
            panel: vec![0; WIDTH * HEIGHT],
            panel_writes: 0,
            counts: Counts::default(),
            log: Vec::new(),
        }
    }

    pub fn booted(&self) -> bool {
        self.booted
    }

    pub fn peek8(&self, addr: u32) -> u8 {
        self.mem.get(&(addr >> 16)).map_or(0, |p| p[(addr & 0xffff) as usize])
    }

    pub fn poke8(&mut self, addr: u32, v: u8) {
        self.mem.entry(addr >> 16).or_insert_with(|| vec![0; 0x10000].into_boxed_slice())[(addr & 0xffff) as usize] = v;
    }

    pub fn peek16(&self, addr: u32) -> u16 {
        u16::from_le_bytes([self.peek8(addr), self.peek8(addr.wrapping_add(1))])
    }

    pub fn peek32(&self, addr: u32) -> u32 {
        self.peek16(addr) as u32 | (self.peek16(addr.wrapping_add(2)) as u32) << 16
    }

    fn poke16(&mut self, addr: u32, v: u16) {
        for (i, b) in v.to_le_bytes().into_iter().enumerate() {
            self.poke8(addr.wrapping_add(i as u32), b);
        }
    }

    fn poke32(&mut self, addr: u32, v: u32) {
        for (i, b) in v.to_le_bytes().into_iter().enumerate() {
            self.poke8(addr.wrapping_add(i as u32), b);
        }
    }

    /// The panel as 8-bit RGB, row by row.
    pub fn panel_rgb(&self) -> Vec<u8> {
        self.panel
            .iter()
            .flat_map(|&p| {
                let (r, g, b) = ((p >> 11) & 0x1f, (p >> 5) & 0x3f, p & 0x1f);
                [(r << 3 | r >> 2) as u8, (g << 2 | g >> 4) as u8, (b << 3 | b >> 2) as u8]
            })
            .collect()
    }

    /// Starts the program's answers once their time has come.
    fn catch_up(&mut self, ctx: &Ctx) {
        if let Some(at) = self.boot_at {
            if ctx.cycles >= at {
                self.boot_at = None;
                self.boot();
            }
        }
    }

    fn boot(&mut self) {
        self.booted = true;
        let mut slots = [0u16; 8];
        for (i, &(tag, _)) in SERVICES.iter().enumerate() {
            let rec = RECORDS + i as u32 * RECORD_LEN;
            slots[i] = rec as u16;
            let tx = RINGS + 2 * i as u32 * RING_LEN;
            let rx = tx + RING_LEN;
            let r = DIR_BASE + rec;
            self.poke16(r + 4, tag);
            self.poke16(r + 6, tx as u16);
            self.poke16(r + 8, (tx + RING_LEN) as u16);
            self.poke16(r + 0xa, rx as u16);
            self.poke16(r + 0xc, (rx + RING_LEN) as u16);
            self.poke16(r + 0x10, tx as u16);
            self.poke16(r + 0x20, tx as u16);
            self.poke16(r + 0x30, rx as u16);
            self.poke16(r + 0x40, rx as u16);
        }
        for (i, s) in slots.iter().enumerate() {
            self.poke16(DIR_BASE + 2 * i as u32, *s);
        }
        self.poke32(COMMAND, 1);
        self.poke32(STATUS, DIR_BASE);
    }

    /// Called after the host wrote `len` bytes at `addr`.
    fn written(&mut self, ctx: &Ctx, addr: u32, len: u32) {
        self.counts.bytes_written += len as u64;
        let touches = |a: u32| addr < a + 4 && a < addr.wrapping_add(len);
        if touches(START) && self.peek32(START) >> 16 == 0xa5a5 && !self.booted && self.boot_at.is_none() {
            self.boot_at = Some(ctx.cycles + ctx.us_to_cycles(BOOT_US));
        }
        if touches(RESET_HOLD) {
            // Bit 0 answers that the core is held, while the host asks.
            let v = self.peek32(RESET_HOLD);
            self.poke32(RESET_HOLD, if v & 1 << 31 != 0 { v | 1 } else { v & !1 });
        }
        if !self.booted {
            return;
        }
        for i in 0..SERVICES.len() as u32 {
            let door = DIR_BASE + RECORDS + i * RECORD_LEN + 0x20;
            if addr <= door + 1 && door < addr + len {
                self.serve(i as usize);
            }
        }
    }

    /// Reads every complete message the host has put on channel `ch`'s ring
    /// and puts a reply on the other.
    fn serve(&mut self, ch: usize) {
        let r = DIR_BASE + RECORDS + ch as u32 * RECORD_LEN;
        let (tx_lo, tx_hi) = (self.peek16(r + 6) as u32, self.peek16(r + 8) as u32);
        let mut rd = self.peek16(r + 0x10) as u32;
        let wr = self.peek16(r + 0x20) as u32;
        while used(tx_lo, tx_hi, rd, wr) >= 16 {
            let mut head = [0u8; 16];
            rd = self.ring_read(tx_lo, tx_hi, rd, &mut head);
            let word = |i: usize| u32::from_le_bytes(head[4 * i..4 * i + 4].try_into().unwrap());
            let len = word(3) & 0xffff;
            let padded = (len + 15) & !15;
            if word(0) != MAGIC || used(tx_lo, tx_hi, rd, wr) < padded {
                // Not a message we understand: drop what is there.
                rd = wr;
                break;
            }
            let mut payload = vec![0u8; padded as usize];
            rd = self.ring_read(tx_lo, tx_hi, rd, &mut payload);
            payload.truncate(len as usize);
            self.counts.messages += 1;
            let reply = self.answer(SERVICES[ch].0, word(2), &payload);
            self.reply(r, word(1), word(2), &reply);
        }
        self.poke16(r + 0x10, rd as u16);
    }

    fn ring_read(&self, lo: u32, hi: u32, mut at: u32, out: &mut [u8]) -> u32 {
        for b in out.iter_mut() {
            *b = self.peek8(DIR_BASE + at);
            at += 1;
            if at == hi {
                at = lo;
            }
        }
        at
    }

    fn reply(&mut self, r: u32, seq: u32, op: u32, payload: &[u8]) {
        let (lo, hi) = (self.peek16(r + 0xa) as u32, self.peek16(r + 0xc) as u32);
        let mut wr = self.peek16(r + 0x40) as u32;
        let mut msg = Vec::with_capacity(16 + payload.len() + 15);
        msg.extend_from_slice(&MAGIC.to_le_bytes());
        msg.extend_from_slice(&seq.to_le_bytes());
        msg.extend_from_slice(&op.to_le_bytes());
        msg.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        msg.extend_from_slice(payload);
        msg.resize((msg.len() + 15) & !15, 0);
        for b in msg {
            self.poke8(DIR_BASE + wr, b);
            wr += 1;
            if wr == hi {
                wr = lo;
            }
        }
        self.poke16(r + 0x40, wr as u16);
    }

    /// The reply payload for one request.
    fn answer(&mut self, tag: u16, op: u32, payload: &[u8]) -> Vec<u8> {
        let word = |i: usize| payload.get(4 * i..4 * i + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
        let mut out = [0u32; 4];
        match (tag, op) {
            (1, _) => {
                self.counts.general_commands += 1;
                let text = payload.split(|&b| b == 0).next().unwrap_or(&[]);
                self.log.push(String::from_utf8_lossy(text).into_owned());
                return vec![0; 16];
            }
            (2, 8) => {
                let (width, height, pitch) = (word(2), word(3), word(4));
                let pitch = if pitch == 0 { width * 2 } else { pitch };
                let handle = self.surfaces.len() as u32 + 1;
                let addr = self.next_surface;
                self.next_surface = (addr + pitch * height + 0xfff) & !0xfff;
                self.surfaces.push(Surface { handle, addr, width, height, pitch });
                self.counts.surfaces += 1;
                out[0] = handle;
                out[1] = addr;
            }
            (2, 1) => {
                self.next_handle += 1;
                out[0] = self.next_handle;
            }
            (2, 3) => {
                // Word 3 is the surface; word 1 the layer (-50 for the menus),
                // word 6 the size, 240 << 16 | 320.
                if self.surfaces.iter().any(|s| s.handle == word(3)) {
                    self.shown = Some(word(3));
                }
                self.next_handle += 1;
                out[0] = self.next_handle;
            }
            (2, 2) => self.present(),
            _ => {}
        }
        out.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    fn present(&mut self) {
        let Some(s) = self.shown.and_then(|h| self.surfaces.iter().find(|s| s.handle == h).copied()) else {
            return;
        };
        self.counts.presents += 1;
        let (w, h) = ((s.width as usize).min(WIDTH), (s.height as usize).min(HEIGHT));
        for y in 0..h {
            for x in 0..w {
                self.panel[y * WIDTH + x] = self.peek16(s.addr + y as u32 * s.pitch + 2 * x as u32);
            }
        }
        self.panel_writes += (w * h) as u64;
    }

    /// Control 0x31: runs the command at 0x1f8. Command 0 copies the frame at
    /// 0xe0000 to the panel.
    fn command(&mut self) {
        let cmd = self.peek32(COMMAND);
        if cmd & 0xffff != !cmd >> 16 {
            return;
        }
        self.counts.commands += 1;
        if cmd & 0xffff == 0 {
            for (i, p) in self.panel.iter_mut().enumerate() {
                let a = CMDPARAM + 2 * i as u32;
                *p = u16::from_le_bytes([
                    self.mem.get(&(a >> 16)).map_or(0, |pg| pg[(a & 0xffff) as usize]),
                    self.mem.get(&((a + 1) >> 16)).map_or(0, |pg| pg[((a + 1) & 0xffff) as usize]),
                ]);
            }
            self.panel_writes += (WIDTH * HEIGHT) as u64;
        }
        self.poke32(COMMAND, 0);
    }

    fn write_data(&mut self, ctx: &Ctx, p: usize, bytes: &[u8]) {
        let addr = self.ports[p].wr_addr;
        for (i, b) in bytes.iter().enumerate() {
            self.poke8(addr.wrapping_add(i as u32), *b);
        }
        self.ports[p].wr_addr = addr.wrapping_add(bytes.len() as u32);
        self.written(ctx, addr, bytes.len() as u32);
    }

    fn read_data(&mut self, p: usize, n: u32) -> u32 {
        let addr = self.ports[p].rd_addr;
        self.ports[p].rd_addr = addr.wrapping_add(n);
        (0..n).fold(0, |v, i| v | (self.peek8(addr.wrapping_add(i)) as u32) << (8 * i))
    }

    fn control(&self) -> u32 {
        0x02 | 0x10 | 0x40
    }

    fn reg(off: u32) -> (usize, u32) {
        let r = (off >> 16) & 7;
        ((r / 4) as usize, r % 4)
    }
}

/// Bytes waiting in a ring from `rd` to `wr`.
fn used(lo: u32, hi: u32, rd: u32, wr: u32) -> u32 {
    if wr >= rd {
        wr - rd
    } else {
        (hi - rd) + (wr - lo)
    }
}

impl Dev for Bcm2722 {
    fn name(&self) -> &'static str {
        "bcm2722"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        self.catch_up(ctx);
        let (p, r) = Bcm2722::reg(off);
        match r {
            0 => self.read_data(p, 4),
            // 1.3 reads both write-address registers once after the
            // bootstrap (0x287a18) and drops the value.
            1 => 0,
            2 => 1,
            _ => self.control(),
        }
    }

    fn r16(&mut self, ctx: &mut Ctx, off: u32) -> u16 {
        self.catch_up(ctx);
        let (p, r) = Bcm2722::reg(off);
        match r {
            0 => self.read_data(p, 2) as u16,
            _ => self.r32(ctx, off) as u16,
        }
    }

    fn r8(&mut self, ctx: &mut Ctx, off: u32) -> u8 {
        self.catch_up(ctx);
        let (p, r) = Bcm2722::reg(off);
        match r {
            0 => self.read_data(p, 1) as u8,
            _ => self.r32(ctx, off) as u8,
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        self.catch_up(ctx);
        let (p, r) = Bcm2722::reg(off);
        match r {
            0 => self.write_data(ctx, p, &val.to_le_bytes()),
            1 => {
                self.ports[p].wr_addr = val;
                self.ports[p].wr_low = None;
            }
            2 => {
                self.ports[p].rd_addr = val;
                self.ports[p].rd_low = None;
            }
            _ => self.w16(ctx, off, val as u16),
        }
    }

    fn w16(&mut self, ctx: &mut Ctx, off: u32, val: u16) {
        self.catch_up(ctx);
        let (p, r) = Bcm2722::reg(off);
        let port = &mut self.ports[p];
        match r {
            0 => self.write_data(ctx, p, &val.to_le_bytes()),
            1 => match port.wr_low.take() {
                Some(low) => port.wr_addr = low as u32 | (val as u32) << 16,
                None => port.wr_low = Some(val),
            },
            2 => match port.rd_low.take() {
                Some(low) => port.rd_addr = low as u32 | (val as u32) << 16,
                None => port.rd_low = Some(val),
            },
            _ => {
                if val == 0x31 {
                    self.command();
                }
            }
        }
    }

    fn w8(&mut self, ctx: &mut Ctx, off: u32, val: u8) {
        self.catch_up(ctx);
        let (p, r) = Bcm2722::reg(off);
        if r != 0 {
            return ctx.unimplemented("bcm2722", off, Access::Write);
        }
        match self.ports[p].wr_byte.take() {
            Some(low) => self.write_data(ctx, p, &[low, val]),
            None => self.ports[p].wr_byte = Some(val),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write32(bcm: &mut Bcm2722, ctx: &mut Ctx, addr: u32, val: u32) {
        bcm.w16(ctx, 0x10000, addr as u16);
        bcm.w16(ctx, 0x10000, (addr >> 16) as u16);
        bcm.w32(ctx, 0, val);
    }

    fn read32(bcm: &mut Bcm2722, ctx: &mut Ctx, addr: u32) -> u32 {
        bcm.w16(ctx, 0x20000, addr as u16);
        bcm.w16(ctx, 0x20000, (addr >> 16) as u16);
        bcm.r16(ctx, 0) as u32 | (bcm.r16(ctx, 0) as u32) << 16
    }

    fn booted() -> (Bcm2722, Ctx) {
        let mut bcm = Bcm2722::new();
        let mut ctx = Ctx::new(80);
        write32(&mut bcm, &mut ctx, START, 0xa5a5_0002);
        assert_eq!(read32(&mut bcm, &mut ctx, COMMAND), 0);
        ctx.cycles += ctx.us_to_cycles(BOOT_US);
        (bcm, ctx)
    }

    /// Sends one message on the channel with `tag` and returns the reply's
    /// header and payload words.
    fn call(bcm: &mut Bcm2722, ctx: &mut Ctx, tag: u16, op: u32, payload: &[u32]) -> Vec<u32> {
        let base = read32(bcm, ctx, STATUS);
        let slot = SERVICES.iter().position(|s| s.0 == tag).unwrap() as u32;
        let rec = base + (read32(bcm, ctx, base + 2 * (slot & !1)) >> (16 * (slot & 1)) & 0xffff);
        let wr = read32(bcm, ctx, rec + 0x20) & 0xffff;
        let mut msg = vec![MAGIC, 7, op, 4 * payload.len() as u32];
        msg.extend_from_slice(payload);
        msg.resize((msg.len() + 3) & !3, 0);
        for (i, w) in msg.iter().enumerate() {
            write32(bcm, ctx, base + wr + 4 * i as u32, *w);
        }
        let rx = read32(bcm, ctx, rec + 0x30) & 0xffff;
        write32(bcm, ctx, rec + 0x20, wr + 4 * msg.len() as u32);
        assert_eq!(read32(bcm, ctx, rec + 0x10) & 0xffff, wr + 4 * msg.len() as u32);
        (0..8).map(|i| read32(bcm, ctx, base + rx + 4 * i)).collect()
    }

    #[test]
    fn the_program_answers_after_the_start_write() {
        let (mut bcm, mut ctx) = booted();
        assert_eq!(read32(&mut bcm, &mut ctx, COMMAND), 1);
        let base = read32(&mut bcm, &mut ctx, STATUS);
        assert!(base != 0 && base & 3 == 0);
        let rec = base + (read32(&mut bcm, &mut ctx, base) & 0xffff);
        assert_eq!(read32(&mut bcm, &mut ctx, rec + 4) & 0xffff, 2);
    }

    #[test]
    fn a_shown_surface_reaches_the_panel_when_the_update_ends() {
        let (mut bcm, mut ctx) = booted();
        let reply = call(&mut bcm, &mut ctx, 2, 8, &[0, 1, 320, 240, 640]);
        assert_eq!(reply[..3], [MAGIC, 7, 8]);
        let (handle, addr) = (reply[4], reply[5]);
        write32(&mut bcm, &mut ctx, addr + 640 * 2 + 4 * 2, 0xf800_07e0);
        call(&mut bcm, &mut ctx, 2, 3, &[0, 0xffff_ffce, 0, handle, 0, 0, 240 << 16 | 320, 0]);
        assert_eq!(bcm.panel_writes, 0);
        call(&mut bcm, &mut ctx, 2, 2, &[]);
        assert_eq!(&bcm.panel[2 * WIDTH + 4..2 * WIDTH + 6], &[0x07e0, 0xf800]);
        assert_eq!(bcm.counts.presents, 1);
    }
}
