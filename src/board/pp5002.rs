//! The iPod 3G's board: a PP5002. It shares the ARM7TDMI cores, the timers,
//! the interrupt controller's first bank, the memory controller, the mailbox,
//! the mono LCD bridge with its HD66753, the I2C controller and the IDE
//! controller with the PP5020, at other addresses. Its GPIO, processor control, device control and
//! memory map are its own. Addresses follow Rockbox's `pp5002.h` (R) unless a
//! comment says 2.3 was seen using them (V).

use super::{Board, Target};
use crate::ctx::{Core, Ctx, Event};
use crate::devices::intcon::Lines;
use crate::devices::opto::Button;
use crate::devices::RegFile;
use crate::devices::pp5002::{self as dev, DevCtl, FwLink, Gpio, SysCtl, Uart, Wheel};

/// SDRAM: 32 MiB at 0x28000000, where both images in `Firmware-2.2.3` load.
pub const SDRAM_BASE: u32 = 0x2800_0000;

/// The panel, 160 by 128 (R), in the HD66753's 168-pixel rows.
pub const SCREEN: (usize, usize) = (160, 128);

/// Interrupt sources on the PP5002's controller (Rockbox's `pp5002.h`).
const IDE_IRQ: u32 = 1;
const TIMER1_IRQ: u32 = 11;
const TIMER2_IRQ: u32 = 12;
const GPIO_IRQ: u32 = 14;
/// The dock serial port's interrupt (Rockbox's `SER0_IRQ`). 2.3 enables it
/// by writing 0x10 to the CPU's enable register after setting the port up
/// (`osos+0x13b75c`; V).
const SER0_IRQ: u32 = 4;
/// The I2S output's interrupt (Rockbox's `I2S_IRQ`); 2.3 enables it on the
/// COP as a FIQ (V).
const I2S_IRQ: u32 = 5;
/// The mailbox's interrupt to the CPU. 2.3's CPU interrupt dispatcher sends
/// bit 18 to the routine that reads the CPU's queue at 0xc8004010
/// (`osos+0x128314`, `osos+0x11c318`; V).
const MAILBOX_IRQ: u32 = 18;

pub struct Pp5002 {
    pub gpio: Gpio,
    sysctl: SysCtl,
    devctl: DevCtl,
    pub wheel: Wheel,
    /// The rest of the block at 0xc8000000, which keeps what is written.
    unknown_c8: RegFile,
    firewire: FwLink,
    pub serial: [Uart; 2],
}

impl Pp5002 {
    pub fn new(power: super::Power) -> Pp5002 {
        let mut gpio = Gpio::new();
        gpio.set_inputs(2, dev::C_FIREWIRE_POWER, power != super::Power::Firewire);
        Pp5002 { gpio, sysctl: SysCtl::new(), devctl: DevCtl::new(), wheel: Wheel::default(), unknown_c8: RegFile::new("pp5002-c8", 0x1_0000),
            firewire: FwLink::new(),
            serial: Default::default(),
        }
    }

    /// The buttons are active low.
    pub fn set_button(&mut self, button: Button, pressed: bool) {
        self.gpio.set_inputs(0, dev::button_bit(button), !pressed);
    }

    /// Hold is active low too.
    pub fn set_hold(&mut self, engaged: bool) {
        self.gpio.set_inputs(0, dev::A_HOLD, !engaged);
    }
}

impl Board {
    pub(super) fn route_pp5002(&mut self, core: Core, phys: u32) -> Target<'_> {
        use Target::Dev as D;
        match phys {
            // 2.3 reads its start-up table through logical 0x04xxxxxx, which
            // its mapping sends to 0x2cxxxxxx (V): SDRAM repeats above its 32 MiB.
            0x2800_0000..=0x2fff_ffff => Target::Sdram((phys - SDRAM_BASE) as usize % super::SDRAM_SIZE),
            0x4000_0000..=0x4001_7fff => Target::Iram((phys - super::IRAM_BASE) as usize),
            0x0000_0000..=0x000f_ffff => D(&mut self.flash, phys),
            0x3000_0000..=0x3000_01ff => D(&mut self.pp5002.firewire, phys - 0x3000_0000),
            0xc000_1000..=0xc000_101f => D(&mut self.lcd, phys - 0xc000_1000),
            0xc000_3000..=0xc000_3fff => D(&mut self.eide, phys - 0xc000_3000),
            0xc000_2400..=0xc000_25ff => D(&mut self.i2s, phys - 0xc000_2400),
            0xc000_8000..=0xc000_80ff => D(&mut self.i2c, phys - 0xc000_8000),
            0xc000_6000..=0xc000_603f => D(&mut self.pp5002.serial[0], phys - 0xc000_6000),
            0xc000_6040..=0xc000_607f => D(&mut self.pp5002.serial[1], phys - 0xc000_6040),
            0xc800_4000..=0xc800_402f => D(&mut self.mailbox, phys - 0xc800_4000),
            0xc800_0000..=0xc800_ffff => D(&mut self.pp5002.unknown_c8, phys - 0xc800_0000),
            0xc400_0000..=0xc400_0fff => D(&mut self.cpuid, phys - 0xc400_0000),
            0xcf00_0000..=0xcf00_007f => D(&mut self.pp5002.gpio, phys - 0xcf00_0000),
            0xcf00_1000..=0xcf00_10ff => Target::IntCon(phys - 0xcf00_1000),
            0xcf00_1100..=0xcf00_1107 => D(&mut self.timer1, phys - 0xcf00_1100),
            0xcf00_1108..=0xcf00_110f => D(&mut self.timer2, phys - 0xcf00_1108),
            0xcf00_1110..=0xcf00_1113 => D(&mut self.usec, phys - 0xcf00_1110),
            0xcf00_4050..=0xcf00_405b => D(&mut self.cpucon, phys - 0xcf00_4050),
            0xcf00_4000..=0xcf00_40ff => D(&mut self.pp5002.sysctl, phys - 0xcf00_4000),
            0xcf00_5000..=0xcf00_50ff => D(&mut self.pp5002.devctl, phys - 0xcf00_5000),
            0xf000_0000..=0xf000_ffff => D(&mut self.memcon[core.idx()], phys - 0xf000_0000),
            _ => Target::Unmapped,
        }
    }

    pub(super) fn lines_pp5002(&self) -> Lines {
        let shared = (self.eide.drive.irq as u64) << IDE_IRQ
            | (self.timer1.irq as u64) << TIMER1_IRQ
            | (self.timer2.irq as u64) << TIMER2_IRQ
            | (self.pp5002.gpio.irq() as u64) << GPIO_IRQ
            | (self.i2s.pp5002_irq() as u64) << I2S_IRQ;
        Lines {
            cpu: shared | (self.mailbox.cpu_irq as u64) << MAILBOX_IRQ | (self.pp5002.serial[0].irq() as u64) << SER0_IRQ,
            cop: shared,
        }
    }

    /// Makes the 3G wheel's next queued step and schedules the one after.
    pub fn wheel_step(&mut self, ctx: &mut Ctx) {
        ctx.cancel(Event::Wheel);
        if !self.pp5002.wheel.pending() {
            return;
        }
        let bits = self.pp5002.wheel.step() << dev::A_WHEEL_SHIFT;
        let gpio = &mut self.pp5002.gpio;
        gpio.set_inputs(0, 0xc0 & !bits, false);
        gpio.set_inputs(0, bits, true);
        if self.pp5002.wheel.pending() {
            ctx.schedule(Event::Wheel, ctx.cycles + ctx.us_to_cycles(dev::STEP_US));
        }
    }
}
