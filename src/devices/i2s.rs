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
}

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
        };
        i2s.update_drq();
        i2s
    }

    pub fn tick(&mut self, ctx: &Ctx) {
        if self.control & CONTROL_FIFO1_TX == 0 || self.fifo.is_empty() {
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
}
