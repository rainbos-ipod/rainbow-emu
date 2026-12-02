//! The click wheel ("opto") controller. Its interrupt shares line 40 with
//! I2C. Every change of a button, the wheel, touch or Hold raises the
//! interrupt, as in clicky.
//!
//! Unlike clicky, bit 30 is set only while a finger is on the wheel. 3.1.1's
//! wheel code (0x862dc) counts movement only between two samples that both
//! have it, so a stroke is touch, turn, release.

use crate::ctx::{Access, Ctx};
use crate::devices::Dev;

/// The five click wheel buttons, by their bit in the status word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Select = 0,
    Next = 1,
    Previous = 2,
    Play = 3,
    Menu = 4,
}

/// Wheel positions in one turn, from Rockbox's button-clickwheel.c.
pub const WHEEL_POSITIONS: i32 = 96;

pub struct Opto {
    status: u32,
    pending_cmd: Option<u32>,
    pub irq: bool,
    /// False when the Hold switch is engaged.
    pub hold_off: bool,
    pub buttons: u32,
    pub wheel: u32,
    /// A finger is on the wheel.
    pub touched: bool,
}

impl Opto {
    pub fn new() -> Opto {
        Opto {
            status: 0,
            pending_cmd: None,
            irq: false,
            hold_off: true,
            buttons: 0,
            wheel: 0,
            touched: false,
        }
    }

    pub fn set_button(&mut self, button: Button, pressed: bool) {
        let bit = 1 << button as u32;
        if pressed {
            self.buttons |= bit;
        } else {
            self.buttons &= !bit;
        }
        self.irq = true;
    }

    /// Turns the wheel by `clicks` positions; positive is clockwise.
    pub fn turn(&mut self, clicks: i32) {
        self.wheel = (self.wheel as i32 + clicks).rem_euclid(WHEEL_POSITIONS) as u32;
        self.irq = true;
    }

    pub fn set_touch(&mut self, touched: bool) {
        self.touched = touched;
        self.irq = true;
    }

    /// Sets the opto side of the Hold switch. GPIO A5 carries the other side.
    pub fn set_hold(&mut self, engaged: bool) {
        self.hold_off = !engaged;
        self.irq = true;
    }

    fn read_status(&self, cmd: Option<u32>) -> u32 {
        if matches!(cmd, Some(c) if c & 0xffff == 0x023a) {
            return 0x8000_023a | (self.buttons << 16);
        }
        (if self.hold_off { 0x1a } else { 0 })
            | (self.buttons & 0x1f) << 8
            | (self.wheel & 0x7f) << 16
            | (self.touched as u32) << 30
            | (self.hold_off as u32) << 31
    }
}

impl Dev for Opto {
    fn name(&self) -> &'static str {
        "opto"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            0x00 => 0,
            // Never busy.
            0x04 => self.status | 0x0400_0000,
            0x40 => {
                let cmd = self.pending_cmd.take();
                self.read_status(cmd)
            }
            _ => {
                ctx.unimplemented("opto", off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        match off {
            0x00 => self.irq = false,
            0x04 => self.status = val,
            0x20 => {
                if val & (1 << 31) != 0 {
                    self.pending_cmd = Some(val);
                    self.irq = true;
                }
            }
            0x24 => {}
            0x40 => {
                self.pending_cmd = None;
                self.irq = false;
            }
            _ => ctx.unimplemented("opto", off, Access::Write),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(o: &mut Opto) -> u32 {
        o.r32(&mut Ctx::new(80), 0x40)
    }

    #[test]
    fn idle_wheel_reports_hold_off_and_nothing_pressed() {
        let mut o = Opto::new();
        assert_eq!(status(&mut o), 0x8000_001a);
    }

    #[test]
    fn a_button_press_sets_its_bit_and_raises_the_interrupt() {
        let mut o = Opto::new();
        o.set_button(Button::Menu, true);
        assert!(o.irq);
        assert_eq!(status(&mut o), 0x8000_101a);
        o.irq = false;
        o.set_button(Button::Menu, false);
        assert!(o.irq);
        assert_eq!(status(&mut o), 0x8000_001a);
    }

    #[test]
    fn select_is_bit_0_and_play_is_bit_3() {
        let mut o = Opto::new();
        o.set_button(Button::Select, true);
        o.set_button(Button::Play, true);
        assert_eq!(status(&mut o) >> 8 & 0x1f, 0b01001);
    }

    #[test]
    fn the_wheel_wraps_at_96_positions() {
        let mut o = Opto::new();
        o.turn(-1);
        assert!(o.irq);
        assert_eq!(status(&mut o) >> 16 & 0x7f, 95);
        o.turn(3);
        assert_eq!(status(&mut o) >> 16 & 0x7f, 2);
    }

    #[test]
    fn a_finger_on_the_wheel_sets_bit_30() {
        let mut o = Opto::new();
        o.set_touch(true);
        assert!(o.irq);
        assert_eq!(status(&mut o), 0xc000_001a);
    }

    #[test]
    fn hold_clears_the_hold_bits() {
        let mut o = Opto::new();
        o.set_hold(true);
        assert!(o.irq);
        assert_eq!(status(&mut o), 0);
    }
}
