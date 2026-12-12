//! The click wheel ("opto") controller. Its interrupt shares line 40 with
//! I2C. Every change of a button, the wheel or Hold raises the interrupt, as
//! in clicky, once the firmware has set the controller up; 3.1.1 resets it and
//! writes its control word at start-up (0x155644). A status packet's buttons
//! are those held at the last change the controller saw after that, so a button
//! held steadily from the reset shows in none until some button changes: on the
//! player, Menu and Play held from the reset left 3.1.1's held-buttons word at
//! 0x10419c6c at 0, and pressing Next as well set it to 0x1a (ticket 0169).
//! Command 0x8000023a, sent through +0x20, asks for the buttons held now: its
//! reply holds them in bits 16 to 20. Any other command, such as the
//! 0x8001052a 3.1.1 sends at start-up, raises a status packet, as before.
//!
//! Bit 30 of the status means a finger is on the wheel. As in clicky, it is
//! always set: the wheel reports no position unless it is touched, so any turn
//! of the emulated wheel implies a finger on it. 3.1.1's wheel code (0x862dc)
//! counts movement only between two touched samples, and after each untouched
//! sample it ignores the first four positions of the next turn. With the bit
//! always set, that dead zone happens once after boot. Clearing the bit
//! between turns would bring it back for every turn, if a test ever needs it.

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
    /// Set once the firmware writes the control word; changes before it are
    /// not reported.
    set_up: bool,
    /// The buttons as of the last change after set-up, which status packets
    /// report.
    reported: u32,
    pub irq: bool,
    /// False when the Hold switch is engaged.
    pub hold_off: bool,
    pub buttons: u32,
    pub wheel: u32,
}

impl Opto {
    pub fn new() -> Opto {
        Opto {
            status: 0,
            pending_cmd: None,
            set_up: false,
            reported: 0,
            irq: false,
            hold_off: true,
            buttons: 0,
            wheel: 0,
        }
    }

    pub fn set_button(&mut self, button: Button, pressed: bool) {
        let bit = 1 << button as u32;
        if pressed {
            self.buttons |= bit;
        } else {
            self.buttons &= !bit;
        }
        self.changed();
    }

    fn changed(&mut self) {
        if self.set_up {
            self.reported = self.buttons;
            self.irq = true;
        }
    }

    /// Turns the wheel by `clicks` positions; positive is clockwise.
    pub fn turn(&mut self, clicks: i32) {
        self.wheel = (self.wheel as i32 + clicks).rem_euclid(WHEEL_POSITIONS) as u32;
        self.changed();
    }

    /// Sets the opto side of the Hold switch. GPIO A5 carries the other side.
    pub fn set_hold(&mut self, engaged: bool) {
        self.hold_off = !engaged;
        self.changed();
    }

    fn read_status(&self, cmd: Option<u32>) -> u32 {
        if matches!(cmd, Some(c) if c & 0xffff == 0x023a) {
            return 0x8000_023a | (self.buttons << 16);
        }
        (if self.hold_off { 0x1a } else { 0 })
            | (self.reported & 0x1f) << 8
            | (self.wheel & 0x7f) << 16
            | 1 << 30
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
            0x00 => {
                self.set_up = true;
                self.irq = false;
            }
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

    /// The controller after the firmware has written its control word.
    fn set_up() -> Opto {
        let mut o = Opto::new();
        o.w32(&mut Ctx::new(80), 0x00, 0x600a_1f00);
        o
    }

    #[test]
    fn a_button_held_from_reset_raises_nothing_and_shows_in_no_status() {
        let mut o = Opto::new();
        o.set_button(Button::Menu, true);
        o.set_button(Button::Play, true);
        o.w32(&mut Ctx::new(80), 0x00, 0x600a_1f00);
        assert!(!o.irq);
        o.w32(&mut Ctx::new(80), 0x20, 0x8001_052a);
        assert!(o.irq);
        assert_eq!(status(&mut o) >> 8 & 0x1f, 0);
    }

    #[test]
    fn a_change_after_set_up_reports_every_button_held() {
        let mut o = Opto::new();
        o.set_button(Button::Menu, true);
        o.set_button(Button::Play, true);
        o.w32(&mut Ctx::new(80), 0x00, 0x600a_1f00);
        o.set_button(Button::Next, true);
        assert!(o.irq);
        assert_eq!(status(&mut o) >> 8 & 0x1f, 0x1a);
    }

    #[test]
    fn command_0x023a_reports_the_buttons_held_from_reset() {
        let mut o = Opto::new();
        o.set_button(Button::Menu, true);
        o.set_button(Button::Play, true);
        o.w32(&mut Ctx::new(80), 0x00, 0x600a_1f00);
        o.w32(&mut Ctx::new(80), 0x20, 0x8000_023a);
        assert!(o.irq);
        assert_eq!(status(&mut o), 0x8018_023a);
    }

    #[test]
    fn idle_wheel_reports_hold_off_and_nothing_pressed() {
        let mut o = Opto::new();
        assert_eq!(status(&mut o), 0xc000_001a);
    }

    #[test]
    fn a_button_press_sets_its_bit_and_raises_the_interrupt() {
        let mut o = set_up();
        o.set_button(Button::Menu, true);
        assert!(o.irq);
        assert_eq!(status(&mut o), 0xc000_101a);
        o.irq = false;
        o.set_button(Button::Menu, false);
        assert!(o.irq);
        assert_eq!(status(&mut o), 0xc000_001a);
    }

    #[test]
    fn select_is_bit_0_and_play_is_bit_3() {
        let mut o = set_up();
        o.set_button(Button::Select, true);
        o.set_button(Button::Play, true);
        assert_eq!(status(&mut o) >> 8 & 0x1f, 0b01001);
    }

    #[test]
    fn the_wheel_wraps_at_96_positions() {
        let mut o = set_up();
        o.turn(-1);
        assert!(o.irq);
        assert_eq!(status(&mut o) >> 16 & 0x7f, 95);
        o.turn(3);
        assert_eq!(status(&mut o) >> 16 & 0x7f, 2);
    }

    #[test]
    fn hold_clears_the_hold_bits() {
        let mut o = set_up();
        o.set_hold(true);
        assert!(o.irq);
        assert_eq!(status(&mut o), 0x4000_0000);
    }
}
