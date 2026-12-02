//! Timers: the two configurable timers, the microsecond counter and the
//! simple RTC at 0x60005014. All run on virtual time.

use crate::ctx::{Access, Ctx, Event};
use crate::devices::Dev;

/// A configurable timer. Bits 0-28 of the config register are the period in
/// microseconds, bit 30 repeats and bit 31 enables.
pub struct CfgTimer {
    name: &'static str,
    event: Event,
    period_us: u32,
    unknown_cfg: bool,
    repeat: bool,
    enable: bool,
    /// Whether a fire is scheduled. As in clicky, a one-shot timer that has
    /// fired stays quiet until the firmware clears and sets the enable bit.
    armed: bool,
    pub irq: bool,
}

impl CfgTimer {
    pub fn new(name: &'static str, event: Event) -> CfgTimer {
        CfgTimer {
            name,
            event,
            period_us: 0,
            unknown_cfg: false,
            repeat: false,
            enable: false,
            armed: false,
            irq: false,
        }
    }

    fn period(&self, ctx: &Ctx) -> u64 {
        ctx.us_to_cycles(self.period_us as u64).max(1)
    }

    /// Called when the timer's event comes due.
    pub fn fire(&mut self, ctx: &mut Ctx) {
        self.irq = true;
        if self.armed && self.repeat {
            let next = ctx.deadline(self.event) + self.period(ctx);
            ctx.schedule(self.event, next);
        } else {
            self.armed = false;
            ctx.cancel(self.event);
        }
    }
}

impl Dev for CfgTimer {
    fn name(&self) -> &'static str {
        self.name
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            0x0 => {
                self.period_us
                    | (self.unknown_cfg as u32) << 29
                    | (self.repeat as u32) << 30
                    | (self.enable as u32) << 31
            }
            0x4 => {
                self.irq = false;
                // clicky counts down from 0 in microseconds since start-up.
                0u32.wrapping_sub(ctx.now_us() as u32)
            }
            _ => {
                ctx.unimplemented(self.name, off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        match off {
            0x0 => {
                let was_enabled = self.enable;
                self.period_us = val & 0x1fff_ffff;
                self.unknown_cfg = val & (1 << 29) != 0;
                self.repeat = val & (1 << 30) != 0;
                self.enable = val & (1 << 31) != 0;
                if self.enable && !was_enabled {
                    self.armed = true;
                    let at = ctx.cycles + self.period(ctx);
                    ctx.schedule(self.event, at);
                } else if !self.enable {
                    self.armed = false;
                    ctx.cancel(self.event);
                }
            }
            _ => ctx.unimplemented(self.name, off, Access::Write),
        }
    }
}

/// Free-running microsecond counter.
pub struct UsecTimer;

impl Dev for UsecTimer {
    fn name(&self) -> &'static str {
        "usec-timer"
    }
    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        if off != 0 {
            ctx.unimplemented("usec-timer", off, Access::Read);
        }
        ctx.now_us() as u32
    }
    fn w32(&mut self, _: &mut Ctx, _: u32, _: u32) {}
}

/// Day, hour, minute and second counter that RetailOS sets at boot.
#[derive(Default)]
pub struct Rtc {
    set_at_us: u64,
    set_to_secs: u64,
}

impl Dev for Rtc {
    fn name(&self) -> &'static str {
        "rtc"
    }
    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        if off != 0 {
            ctx.unimplemented("rtc", off, Access::Read);
            return 0;
        }
        let secs = self.set_to_secs + (ctx.now_us() - self.set_at_us) / 1_000_000;
        let s = (secs % 60) as u32;
        let m = (secs / 60 % 60) as u32;
        let h = (secs / 3600 % 24) as u32;
        let d = (secs / 86400 % 64) as u32;
        d << 24 | h << 16 | m << 8 | s
    }
    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        if off != 0 {
            return ctx.unimplemented("rtc", off, Access::Write);
        }
        let s = (val & 0x3f) as u64;
        let m = (val >> 8 & 0x3f) as u64;
        let h = (val >> 16 & 0x1f) as u64;
        let d = (val >> 24 & 0x3f) as u64;
        self.set_at_us = ctx.now_us();
        self.set_to_secs = ((d * 24 + h) * 60 + m) * 60 + s;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeating_timer_fires_on_a_fixed_period() {
        let mut ctx = Ctx::new(10);
        let mut t = CfgTimer::new("timer1", Event::Timer1);
        t.w32(&mut ctx, 0, 1 << 31 | 1 << 30 | 100);
        assert_eq!(ctx.deadline(Event::Timer1), 1000);
        ctx.cycles = 1000;
        t.fire(&mut ctx);
        assert!(t.irq);
        assert_eq!(ctx.deadline(Event::Timer1), 2000);
        t.r32(&mut ctx, 4);
        assert!(!t.irq);
    }

    #[test]
    fn one_shot_timer_stays_quiet_until_reenabled() {
        let mut ctx = Ctx::new(10);
        let mut t = CfgTimer::new("timer1", Event::Timer1);
        t.w32(&mut ctx, 0, 1 << 31 | 5);
        ctx.cycles = 50;
        t.fire(&mut ctx);
        assert_eq!(ctx.deadline(Event::Timer1), crate::ctx::NEVER);
        // Writing the config again with enable still set does not re-arm it.
        t.w32(&mut ctx, 0, 1 << 31 | 5);
        assert_eq!(ctx.deadline(Event::Timer1), crate::ctx::NEVER);
        t.w32(&mut ctx, 0, 5);
        t.w32(&mut ctx, 0, 1 << 31 | 5);
        assert_eq!(ctx.deadline(Event::Timer1), 100);
    }
}
