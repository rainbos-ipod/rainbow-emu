//! The I2S controller's output side. Its 16-slot FIFO drains one frame per
//! sample period of virtual time at 44.1 kHz, as in clicky, and asks APB DMA
//! for more when enough slots are free. The samples are counted, and kept
//! while `recording` is set, each with the codec's headphone gain as it
//! played, for the headphone recording.

use std::collections::VecDeque;

use crate::ctx::{Access, Ctx};
use crate::devices::headphone;
use crate::devices::Dev;

const FIFO_SLOTS: usize = 16;
pub const SAMPLE_RATE: u64 = 44_100;

const CONTROL_RESET: u32 = 1 << 31;
const CONTROL_FIFO1_TX: u32 = 1 << 29;
/// The two FIFO full/empty counts in the FIFO control register do not stick.
const FIFO_SCR_READ_ONLY: u32 = 0x3f << 24 | 0x3f << 16;

pub struct I2s {
    control: u32,
    timing: u32,
    fifo_scr: u32,
    fifo: VecDeque<u32>,
    /// Cycle the drain clock counts from, and frames drained since then.
    drain_epoch: u64,
    drained_since_epoch: u64,
    /// The DMA request line: enough slots are free.
    pub drq: bool,
    /// Frames the FIFO has played out since start-up.
    pub frames_played: u64,
    /// While set, every FIFO word played, in order.
    pub recording: Option<Vec<u32>>,
    /// For each frame in `recording`, the headphone gain registers it played
    /// at, as `headphone::Headphone::headphone` gives them.
    pub recording_gain: Vec<u32>,
    codec: headphone::Shared,
    /// The PP5002's registers instead of the PP5020's: see `Pp5002`.
    pp5002: Option<Pp5002>,
}

/// The PP5002's I2S output, as the 3G's 2.3 drives it (V, from the run, with
/// Rockbox's `pp5002.h` for the names, R). Offsets are from 0xc0002400:
///
/// - +0x000: a clock and format register 2.3 sets for the sample rate
///   (`osos+0x13908c`); it keeps what is written.
/// - +0x100, `IISCONFIG`: bit 0 enables the output. 2.3 writes 0xd to start.
/// - +0x11c, `IISFIFO_CFG`: the transmit FIFO's state in bits 0 to 3 (empty,
///   at most a quarter full, at least three quarters full, full) and its free
///   slots in bits 23 to 26; writing bit 16 empties it.
/// - +0x120: interrupt enables, one for each state bit in bits 16 to 19.
///   2.3 sets bit 17 (`osos+0x1257d0`) and takes the interrupt, line 5, as a
///   FIQ on the COP.
/// - +0x140, `IISFIFO_WR`: each write is one 16-bit sample, left then right,
///   in the high half (2.3 writes words, V); a half-word write, as Rockbox
///   makes, puts the same 16 bits on both halves of the bus. The FIFO holds
///   16.
///
/// 2.3 starts the output on an edge of the word clock, which it reads on GPIO
/// D6 (`osos+0x1258b8`); `pp5002::Gpio` provides it.
#[derive(Default)]
struct Pp5002 {
    clock: u32,
    config: u32,
    fifo_cfg: u32,
    irq_enable: u32,
    /// A left sample waiting for its right one.
    half: Option<u16>,
    irq: bool,
}

const PP5002_SLOTS: usize = 16;
const PP5002_CLEAR_TX: u32 = 1 << 16;

impl I2s {
    /// The output, scaling its headphone recording by `codec`'s gain.
    pub fn new(codec: headphone::Shared) -> I2s {
        let mut i2s = I2s {
            control: 0,
            // clicky's reset value: channel_bit_cnt 0x1f.
            timing: 0x1f,
            fifo_scr: 0,
            fifo: VecDeque::with_capacity(FIFO_SLOTS),
            drain_epoch: 0,
            drained_since_epoch: 0,
            drq: false,
            frames_played: 0,
            recording: None,
            recording_gain: Vec::new(),
            codec,
            pp5002: None,
        };
        i2s.update_drq();
        i2s
    }

    /// The PP5002's output, at 0xc0002400.
    pub fn new_pp5002(codec: headphone::Shared) -> I2s {
        I2s { pp5002: Some(Pp5002::default()), ..I2s::new(codec) }
    }

    /// The PP5002's transmit interrupt, line 5.
    pub fn pp5002_irq(&self) -> bool {
        self.pp5002.as_ref().is_some_and(|p| p.irq)
    }

    /// Whether a PP5002 output is playing, so virtual time must not skip.
    pub fn pp5002_running(&self) -> bool {
        self.pp5002.as_ref().is_some_and(|p| p.config & 1 != 0)
    }

    fn pp5002_slots(&self) -> usize {
        let half = self.pp5002.as_ref().is_some_and(|p| p.half.is_some());
        2 * self.fifo.len() + half as usize
    }

    fn pp5002_status(&self) -> u32 {
        let used = self.pp5002_slots();
        let free = (PP5002_SLOTS - used).min(15) as u32;
        (used == 0) as u32
            | ((used <= PP5002_SLOTS / 4) as u32) << 1
            | ((used >= PP5002_SLOTS * 3 / 4) as u32) << 2
            | ((used == PP5002_SLOTS) as u32) << 3
            | free << 23
    }

    fn pp5002_update_irq(&mut self) {
        let status = self.pp5002_status() & 0xf;
        if let Some(p) = self.pp5002.as_mut() {
            p.irq = status & (p.irq_enable >> 16) & 0xf != 0;
        }
    }

    fn pp5002_r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        let status = self.pp5002_status();
        let p = self.pp5002.as_ref().unwrap();
        match off {
            0x000 => p.clock,
            0x100 => p.config,
            0x11c => (p.fifo_cfg & !0x0780_000f) | status,
            0x120 => p.irq_enable,
            _ => {
                ctx.unimplemented("i2s", off, Access::Read);
                0
            }
        }
    }

    fn pp5002_w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        let p = self.pp5002.as_mut().unwrap();
        match off {
            0x000 => p.clock = val,
            0x100 => p.config = val,
            0x11c => {
                p.fifo_cfg = val & !(PP5002_CLEAR_TX | 0x0780_000f);
                if val & PP5002_CLEAR_TX != 0 {
                    p.half = None;
                    self.fifo.clear();
                }
            }
            0x120 => p.irq_enable = val,
            0x140 => {
                let sample = (val >> 16) as u16;
                match p.half.take() {
                    None if self.fifo.len() < PP5002_SLOTS / 2 => p.half = Some(sample),
                    Some(left) => self.fifo.push_back(left as u32 | (sample as u32) << 16),
                    // A full FIFO drops the sample.
                    None => {}
                }
            }
            _ => ctx.unimplemented("i2s", off, Access::Write),
        }
        self.pp5002_update_irq();
    }

    pub fn tick(&mut self, ctx: &Ctx) {
        let playing = match &self.pp5002 {
            Some(p) => p.config & 1 != 0,
            None => self.control & CONTROL_FIFO1_TX != 0,
        };
        if !playing || self.fifo.is_empty() {
            return;
        }
        let hz = ctx.cycles_per_us * 1_000_000;
        let due = (ctx.cycles - self.drain_epoch) * SAMPLE_RATE / hz - self.drained_since_epoch;
        if due == 0 {
            return;
        }
        let n = (due as usize).min(self.fifo.len());
        if due as usize > self.fifo.len() {
            // An underrun: start the clock again from now.
            self.drain_epoch = ctx.cycles;
            self.drained_since_epoch = 0;
        } else {
            self.drained_since_epoch += due;
        }
        let played = self.fifo.drain(..n);
        match &mut self.recording {
            Some(r) => {
                r.extend(played);
                self.recording_gain.resize(r.len(), self.codec.borrow().headphone());
            }
            None => drop(played),
        }
        self.frames_played += n as u64;
        self.update_drq();
        self.pp5002_update_irq();
    }

    /// Starts keeping what plays, unless it is kept already. Returns where
    /// the frames from now on start in `recording`, and whether this started it.
    pub fn start_recording(&mut self) -> (usize, bool) {
        if let Some(r) = &self.recording {
            return (r.len(), false);
        }
        self.recording = Some(Vec::new());
        self.recording_gain.clear();
        (0, true)
    }

    pub fn stop_recording(&mut self) {
        self.recording = None;
        self.recording_gain.clear();
    }

    /// A WAV of what was recorded, at the rate the FIFO plays.
    pub fn recording_wav(&self) -> Option<Vec<u8>> {
        self.recording.as_ref().map(|r| crate::wav::encode(r, SAMPLE_RATE as u32))
    }

    /// A WAV of what the headphones got from the recording from frame
    /// `start` on: each sample scaled by the headphone gain it played at.
    pub fn headphone_wav(&self, start: usize) -> Option<Vec<u8>> {
        let r = self.recording.as_ref()?;
        Some(crate::wav::encode_headphone(&r[start..], &self.recording_gain[start..], SAMPLE_RATE as u32))
    }

    fn update_drq(&mut self) {
        let attention = match self.fifo_scr & 3 {
            0 => 1,
            1 => 4,
            2 => 8,
            _ => 12,
        };
        self.drq = FIFO_SLOTS - self.fifo.len() >= attention;
    }
}

impl Dev for I2s {
    fn name(&self) -> &'static str {
        "i2s"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        if self.pp5002.is_some() {
            return self.pp5002_r32(ctx, off);
        }
        match off {
            0x00 => self.control,
            0x08 => self.timing,
            0x0c => self.fifo_scr,
            _ => {
                ctx.unimplemented("i2s", off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        if self.pp5002.is_some() {
            return self.pp5002_w32(ctx, off, val);
        }
        match off {
            0x00 => {
                self.control = val;
                if val & CONTROL_RESET != 0 {
                    self.fifo.clear();
                    self.update_drq();
                }
            }
            0x08 => self.timing = val,
            0x0c => {
                self.fifo_scr = val & !FIFO_SCR_READ_ONLY;
                self.update_drq();
            }
            0x40 => {
                // A full FIFO drops the sample, as clicky does.
                if self.fifo.len() < FIFO_SLOTS {
                    self.fifo.push_back(val);
                }
                self.update_drq();
            }
            _ => ctx.unimplemented("i2s", off, Access::Write),
        }
    }

    // 2.3 reads and writes the upper half of the PP5002's +0x120 on its own.
    fn r16(&mut self, ctx: &mut Ctx, off: u32) -> u16 {
        match (&self.pp5002, off & 3) {
            (_, 0) => self.r32(ctx, off) as u16,
            (Some(_), 2) => (self.r32(ctx, off - 2) >> 16) as u16,
            _ => {
                ctx.unimplemented("i2s", off, Access::Read);
                0
            }
        }
    }

    fn w16(&mut self, ctx: &mut Ctx, off: u32, val: u16) {
        match (&self.pp5002, off & 3) {
            (Some(_), 0) if off == 0x140 => self.w32(ctx, off, (val as u32) << 16 | val as u32),
            (Some(_), 2) => {
                let old = self.r32(ctx, off - 2);
                self.w32(ctx, off - 2, (old & 0xffff) | (val as u32) << 16);
            }
            (_, 0) => self.w32(ctx, off, val as u32),
            _ => ctx.unimplemented("i2s", off, Access::Write),
        }
    }
}
