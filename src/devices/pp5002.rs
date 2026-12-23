//! The PP5002's own blocks, for the iPod 3G: its GPIO ports with the 3G's
//! buttons and touch wheel, the system registers at 0xcf004000 and the device
//! controller at 0xcf005000. Register names and offsets follow Rockbox's
//! `pp5002.h`; the blocks the PP5002 shares with the PP5020 (timers,
//! interrupt controller, memory controller, LCD bridge, I2C, IDE) reuse the
//! PP5020 models at the PP5002's addresses.

use crate::ctx::{Access, Ctx};
use crate::devices::opto::Button;
use crate::devices::Dev;

/// GPIO A on the 3G (Rockbox's `button-1g-3g.c`): five buttons, the hold
/// switch and the wheel's two quadrature bits, all active low except the
/// wheel.
pub const A_NEXT: u8 = 1 << 0;
pub const A_SELECT: u8 = 1 << 1;
pub const A_PLAY: u8 = 1 << 2;
pub const A_PREVIOUS: u8 = 1 << 3;
pub const A_MENU: u8 = 1 << 4;
pub const A_HOLD: u8 = 1 << 5;
pub const A_WHEEL_SHIFT: u32 = 6;

/// GPIO C4 low means FireWire power (Rockbox's `power-ipod.c`).
pub const C_FIREWIRE_POWER: u8 = 1 << 4;

/// GPIO D6 carries the I2S word clock: 2.3 waits for its edges before it
/// starts the output (`osos+0x1258b8`, V). It runs at 44.1 kHz from reset.
pub const D_WORD_CLOCK: u8 = 1 << 6;

fn word_clock(ctx: &Ctx) -> bool {
    let hz = ctx.cycles_per_us * 1_000_000;
    ctx.cycles * 2 * crate::devices::headphone::DEFAULT_RATE as u64 / hz & 1 != 0
}

/// The wheel's two bits through one turn clockwise. Rockbox's table counts
/// 0, 2, 3, 1 as the direction it calls forward.
const CLOCKWISE: [u8; 4] = [0, 2, 3, 1];

#[derive(Default, Clone, Copy)]
struct Port {
    enable: u8,
    output_enable: u8,
    output_val: u8,
    input_val: u8,
    int_status: u8,
    int_enable: u8,
    int_level: u8,
    /// The level outside the chip on each pin.
    inputs: u8,
}

impl Port {
    fn update(&mut self) {
        // A pin set as an output reads back what it drives.
        self.input_val = (self.inputs & !self.output_enable) | (self.output_val & self.output_enable);
        self.int_status |= self.int_enable & !(self.input_val ^ self.int_level);
    }
}

/// Four 8-bit ports. The PP5002 orders the interrupt registers status,
/// enable, level, clear, where the PP5020 orders them enable, level, status,
/// clear.
pub struct Gpio {
    ports: [Port; 4],
}

impl Gpio {
    pub fn new() -> Gpio {
        let mut g = Gpio { ports: [Port::default(); 4] };
        // Buttons released, hold off, the wheel at rest in phase 0; no
        // FireWire power.
        g.ports[0].inputs = A_NEXT | A_SELECT | A_PLAY | A_PREVIOUS | A_MENU | A_HOLD;
        g.ports[2].inputs = C_FIREWIRE_POWER;
        for p in &mut g.ports {
            p.update();
        }
        g
    }

    /// Sets or clears input pins `bits` of port `port` (0 for A).
    pub fn set_inputs(&mut self, port: usize, bits: u8, high: bool) {
        let p = &mut self.ports[port];
        if high {
            p.inputs |= bits;
        } else {
            p.inputs &= !bits;
        }
        p.update();
    }

    pub fn inputs(&self, port: usize) -> u8 {
        self.ports[port].inputs
    }

    pub fn irq(&self) -> bool {
        self.ports.iter().any(|p| p.int_status & p.int_enable != 0)
    }
}

impl Default for Gpio {
    fn default() -> Gpio {
        Gpio::new()
    }
}

impl Dev for Gpio {
    fn name(&self) -> &'static str {
        "pp5002-gpio"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        let (p, reg) = ((off / 4 % 4) as usize, off & !0xc);
        let port = &self.ports[p];
        if p == 3 && reg == 0x30 {
            let clock = if word_clock(ctx) { D_WORD_CLOCK } else { 0 };
            return ((port.input_val & !D_WORD_CLOCK) | clock) as u32;
        }
        (match reg {
            0x00 => port.enable,
            0x10 => port.output_enable,
            0x20 => port.output_val,
            0x30 => port.input_val,
            0x40 => port.int_status,
            0x50 => port.int_enable,
            0x60 => port.int_level,
            _ => {
                ctx.unimplemented("pp5002-gpio", off, Access::Read);
                0
            }
        }) as u32
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        let (p, reg) = ((off / 4 % 4) as usize, off & !0xc);
        let port = &mut self.ports[p];
        let val = val as u8;
        match reg {
            0x00 => port.enable = val,
            0x10 => port.output_enable = val,
            0x20 => port.output_val = val,
            0x40 => {}
            0x50 => port.int_enable = val,
            0x60 => port.int_level = val,
            0x70 => port.int_status &= !val,
            _ => return ctx.unimplemented("pp5002-gpio", off, Access::Write),
        }
        port.update();
    }

    fn r8(&mut self, ctx: &mut Ctx, off: u32) -> u8 {
        self.r32(ctx, off) as u8
    }

    fn w8(&mut self, ctx: &mut Ctx, off: u32, val: u8) {
        self.w32(ctx, off, val as u32)
    }
}

/// The 3G's buttons and touch wheel as pins on GPIO A. The wheel is a
/// quadrature encoder: each step changes one of its two bits, and the
/// firmware sees every change as a GPIO interrupt. Steps queued by `turn`
/// reach the pins one at a time, `STEP_US` apart, so none is lost.
#[derive(Default)]
pub struct Wheel {
    phase: usize,
    /// Steps still to make: positive clockwise.
    pending: i32,
}

/// Time between two wheel steps: 96 steps a turn, a turn in about 0.6 s.
pub const STEP_US: u64 = 6000;

impl Wheel {
    pub fn turn(&mut self, steps: i32) {
        self.pending += steps;
    }

    pub fn pending(&self) -> bool {
        self.pending != 0
    }

    /// Makes one queued step and returns the wheel's two bits after it.
    pub fn step(&mut self) -> u8 {
        let dir = self.pending.signum();
        self.pending -= dir;
        self.phase = (self.phase as i32 + dir).rem_euclid(4) as usize;
        CLOCKWISE[self.phase]
    }
}

pub fn button_bit(b: Button) -> u8 {
    match b {
        Button::Select => A_SELECT,
        Button::Next => A_NEXT,
        Button::Previous => A_PREVIOUS,
        Button::Play => A_PLAY,
        Button::Menu => A_MENU,
    }
}

/// System registers at 0xcf004000, apart from processor control at +0x50 to
/// +0x5b, which `CpuCon` models. Rockbox names `TIMING1_CTL` (+0x00),
/// `TIMING2_CTL` (+0x08), `CACHE_CTL` (+0x24) and `PP_VER1` to `PP_VER4`
/// (+0x30 to +0x3c). The rest keep what is written.
pub struct SysCtl {
    regs: [u32; 0x40],
}

impl SysCtl {
    pub fn new() -> SysCtl {
        SysCtl { regs: [0; 0x40] }
    }
}

impl Default for SysCtl {
    fn default() -> SysCtl {
        SysCtl::new()
    }
}

/// `PP_VER4` to `PP_VER1` (+0x3c down to +0x30) spell the chip's version,
/// two characters each, high byte first (Rockbox's `debug-pp.c`). 2.3
/// compares the string with six names at `osos+0x1248d4` and picks its fast
/// RAM overlays and its clock set-up by the answer; "PP5002D " is the last and
/// newest it knows, and is assumed here for the 3G, the newest PP5002 iPod.
const PP_VER: [u32; 4] = [0x4420, 0x3032, 0x3530, 0x5050];

impl Dev for SysCtl {
    fn name(&self) -> &'static str {
        "pp5002-sysctl"
    }

    fn r32(&mut self, _: &mut Ctx, off: u32) -> u32 {
        match off {
            0x30..=0x3c => PP_VER[((off - 0x30) / 4) as usize],
            _ => self.regs[(off / 4) as usize & 0x3f],
        }
    }

    fn w32(&mut self, _: &mut Ctx, off: u32, val: u32) {
        self.regs[(off / 4) as usize & 0x3f] = val;
    }
}

const DEV_RS: u32 = 0x30;
/// `system_reboot` sets this bit of `DEV_RS` (Rockbox's `system-pp5002.c`).
const DEV_RS_SYSTEM: u32 = 1 << 2;

/// The device controller at 0xcf005000: device enables (`DEV_EN`, +0x00),
/// clocks and PLL (+0x08 to +0x1c, +0x38) and device resets (`DEV_RS`,
/// +0x30). It keeps what is written; setting bit 2 of `DEV_RS` resets the
/// system.
pub struct DevCtl {
    regs: [u32; 0x40],
}

impl DevCtl {
    /// The clocks as the boot loader leaves them is not known. 2.3 divides
    /// by `PLL_DIV` at `osos+0x12ef28` and calls a null signal handler when
    /// it is 0, so it starts as Rockbox's 24 MHz default: every clock source
    /// on the 24 MHz crystal (`CLOCK_SOURCE` 0x55, `CLOCK_ENABLE` 2), the
    /// PLL off (`PLL_CONTROL` 0x6000) and set for 5/4 (`PLL_DIV` 4,
    /// `PLL_MULT` 5).
    pub fn new() -> DevCtl {
        let mut regs = [0; 0x40];
        regs[0x08 / 4] = 0x02;
        regs[0x0c / 4] = 0x55;
        regs[0x10 / 4] = 0x6000;
        regs[0x18 / 4] = 4;
        regs[0x1c / 4] = 5;
        DevCtl { regs }
    }
}

impl Default for DevCtl {
    fn default() -> DevCtl {
        DevCtl::new()
    }
}

impl Dev for DevCtl {
    fn name(&self) -> &'static str {
        "pp5002-devctl"
    }

    fn r32(&mut self, _: &mut Ctx, off: u32) -> u32 {
        self.regs[(off / 4) as usize & 0x3f]
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        if off == DEV_RS && val & DEV_RS_SYSTEM != 0 {
            ctx.reset_requested = true;
        }
        self.regs[(off / 4) as usize & 0x3f] = val;
    }
}

/// The 3G's FireWire link controller at 0x30000000, as far as 2.3 uses it
/// on the way to its menus (V, from the run; the part is not known). Its
/// 32-bit registers sit one byte per half-word: byte `n` of the register
/// file is at `+2n`. 2.3 reads a PHY register by clearing bit 22 of the
/// register at 0x0c, writing bit 31 and the PHY register's number in bits 24
/// to 27 of the register at 0x20, and waiting for bit 22 (`osos+0x7cadc`).
/// The read finishes at once with 0, as with no cable. Bits of the register
/// at 0x0c clear when written with 1.
pub struct FwLink {
    bytes: [u8; 0x100],
}

const FW_EVENTS: usize = 0x0c;
const FW_PHY_ACCESS: usize = 0x20;
const FW_PHY_READ: u32 = 1 << 31;
const FW_PHY_RECEIVED: u32 = 1 << 22;

impl FwLink {
    pub fn new() -> FwLink {
        FwLink { bytes: [0; 0x100] }
    }

    fn word(&self, reg: usize) -> u32 {
        u32::from_le_bytes(self.bytes[reg..reg + 4].try_into().unwrap())
    }

    fn set_word(&mut self, reg: usize, val: u32) {
        self.bytes[reg..reg + 4].copy_from_slice(&val.to_le_bytes());
    }

    fn write_byte(&mut self, n: usize, val: u8) {
        if n & !3 == FW_EVENTS {
            self.bytes[n] &= !val;
            return;
        }
        self.bytes[n] = val;
        // The top byte of the PHY access register is written last.
        if n == FW_PHY_ACCESS + 3 && self.word(FW_PHY_ACCESS) & FW_PHY_READ != 0 {
            let w = self.word(FW_PHY_ACCESS) & !FW_PHY_READ & !0xff;
            self.set_word(FW_PHY_ACCESS, w);
            let e = self.word(FW_EVENTS) | FW_PHY_RECEIVED;
            self.set_word(FW_EVENTS, e);
        }
    }
}

impl Default for FwLink {
    fn default() -> FwLink {
        FwLink::new()
    }
}

impl Dev for FwLink {
    fn name(&self) -> &'static str {
        "3g-firewire"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        self.r16(ctx, off) as u32
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        self.w16(ctx, off, val as u16)
    }

    fn r16(&mut self, ctx: &mut Ctx, off: u32) -> u16 {
        match self.bytes.get((off / 2) as usize) {
            Some(b) if off & 1 == 0 => *b as u16,
            _ => {
                ctx.unimplemented("3g-firewire", off, Access::Read);
                0
            }
        }
    }

    fn w16(&mut self, ctx: &mut Ctx, off: u32, val: u16) {
        let n = (off / 2) as usize;
        if off & 1 != 0 || n >= self.bytes.len() {
            return ctx.unimplemented("3g-firewire", off, Access::Write);
        }
        self.write_byte(n, val as u8);
    }
}

/// One of the PP5002's two 16550-style serial ports at 0xc0006000 and
/// 0xc0006040, registers 4 bytes apart. 2.3 plays its clicks through the
/// second: it sets a divisor of 100 or 160 and writes 0xaa while the line
/// status says the transmitter is empty (`osos+0x13c7b8`), so the port must
/// take time to send a byte. A byte takes ten bit times of 16 times the
/// divisor.
///
/// Their clock is 24 MHz. The boot ROM in 2.3's updater has a table of
/// divisors for it (ROM 0x13a40; V): 625 for 2400 baud, 156 for 9600, 78 for
/// 19200, 39 for 38400 and 26 for 57600. iPodLinux's 3G serial driver also
/// takes it as 24 MHz (R). It has not been measured on a 3G.
///
/// The first port is the dock connector's serial line, which 2.3's
/// `SerialAccsryMgr` task (`osos+0x13b600`) sets to divisor 18, 8N1, with
/// IER 7 and FCR 0x0f (`osos+0x13b720`), and reads from its interrupt handler
/// (`osos+0x10e384`). A script queues bytes for it to receive with `serial`
/// or `iap`; they are all ready at once, as if the FIFO had filled. Bytes the
/// firmware sends are kept in `tx`.
#[derive(Default)]
pub struct Uart {
    regs: [u8; 0x10],
    divisor: u16,
    /// Cycle at which the last byte written has gone out.
    busy_until: u64,
    /// Bytes sent since reset.
    pub sent: u64,
    /// Bytes waiting to be received.
    pub rx: std::collections::VecDeque<u8>,
    /// Bytes sent and not yet taken by `take_tx`.
    pub tx: Vec<u8>,
    /// The transmitter-empty interrupt is pending: set when the holding
    /// register empties or the interrupt is enabled, cleared by reading IIR
    /// while it is the reason or by writing a byte.
    thre_pending: bool,
}

const UART_IER: u32 = 0x04;
const UART_IIR: u32 = 0x08;
const UART_LSR: u32 = 0x14;
const UART_LCR: u32 = 0x0c;
const UART_DLAB: u8 = 0x80;
const UART_CLOCK_HZ: u64 = 24_000_000;
const IER_RX: u8 = 1;
const IER_THRE: u8 = 2;

impl Uart {
    fn dlab(&self) -> bool {
        self.regs[(UART_LCR / 4) as usize] & UART_DLAB != 0
    }

    fn ier(&self) -> u8 {
        self.regs[(UART_IER / 4) as usize]
    }

    fn byte_cycles(&self, ctx: &Ctx) -> u64 {
        let div = self.divisor.max(1) as u64;
        ctx.cycles_per_us * 10 * 16 * div * 1_000_000 / UART_CLOCK_HZ
    }

    /// Whether the port asks for an interrupt.
    pub fn irq(&self) -> bool {
        (self.ier() & IER_RX != 0 && !self.rx.is_empty()) || (self.ier() & IER_THRE != 0 && self.thre_pending)
    }

    /// Queue bytes to be received.
    pub fn receive(&mut self, bytes: &[u8]) {
        self.rx.extend(bytes);
    }

    /// The bytes sent since the last call.
    pub fn take_tx(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.tx)
    }

    fn iir(&mut self) -> u32 {
        if self.ier() & IER_RX != 0 && !self.rx.is_empty() {
            0x04
        } else if self.ier() & IER_THRE != 0 && self.thre_pending {
            self.thre_pending = false;
            0x02
        } else {
            0x01
        }
    }
}

impl Dev for Uart {
    fn name(&self) -> &'static str {
        "pp5002-serial"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        match off {
            0x00 if self.dlab() => self.divisor as u32 & 0xff,
            0x04 if self.dlab() => self.divisor as u32 >> 8,
            0x00 => self.rx.pop_front().unwrap_or(0) as u32,
            UART_IIR => self.iir(),
            // Transmitter empty (bits 5 and 6) once the last byte has gone;
            // data ready (bit 0) while a byte waits.
            UART_LSR => {
                let empty = if ctx.cycles >= self.busy_until { 0x60 } else { 0 };
                empty | !self.rx.is_empty() as u32
            }
            0x04..=0x3c if off & 3 == 0 => self.regs[(off / 4) as usize] as u32,
            _ => {
                ctx.unimplemented("pp5002-serial", off, Access::Read);
                0
            }
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        let val = val as u8;
        match off {
            0x00 if self.dlab() => self.divisor = (self.divisor & 0xff00) | val as u16,
            0x04 if self.dlab() => self.divisor = (self.divisor & 0x00ff) | (val as u16) << 8,
            0x00 => {
                self.sent += 1;
                self.tx.push(val);
                // The holding register passes the byte to the shift register
                // at once, so it is empty again straight away.
                self.thre_pending = true;
                self.busy_until = self.busy_until.max(ctx.cycles) + self.byte_cycles(ctx);
            }
            UART_IER => {
                if val & IER_THRE != 0 && self.ier() & IER_THRE == 0 {
                    self.thre_pending = true;
                }
                self.regs[(UART_IER / 4) as usize] = val;
            }
            UART_LSR => {}
            0x04..=0x3c if off & 3 == 0 => self.regs[(off / 4) as usize] = val,
            _ => ctx.unimplemented("pp5002-serial", off, Access::Write),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_change_interrupts_when_the_level_says_so() {
        let mut ctx = Ctx::new(80);
        let mut g = Gpio::new();
        g.w32(&mut ctx, 0x00, 0xff);
        // The firmware arms each pin for the level it does not have now.
        let now = g.r32(&mut ctx, 0x30);
        assert_eq!(now, 0x3f);
        g.w32(&mut ctx, 0x60, !now);
        g.w32(&mut ctx, 0x50, 0xff);
        assert!(!g.irq());
        g.set_inputs(0, A_MENU, false);
        assert!(g.irq());
        assert_eq!(g.r32(&mut ctx, 0x40), A_MENU as u32);
        g.w32(&mut ctx, 0x60, !(now & !A_MENU as u32));
        g.w32(&mut ctx, 0x70, A_MENU as u32);
        assert!(!g.irq());
    }

    #[test]
    fn the_wheel_steps_through_gray_code_in_either_direction() {
        let mut w = Wheel::default();
        w.turn(4);
        let cw: Vec<u8> = (0..4).map(|_| w.step()).collect();
        assert_eq!(cw, [2, 3, 1, 0]);
        assert!(!w.pending());
        w.turn(-2);
        assert_eq!([w.step(), w.step()], [1, 3]);
    }

    #[test]
    fn a_phy_register_read_finishes_at_once() {
        let mut ctx = Ctx::new(80);
        let mut f = FwLink::new();
        let write = |f: &mut FwLink, ctx: &mut Ctx, reg: u32, v: u32| {
            for i in 0..4 {
                f.w16(ctx, 2 * (reg + i), (v >> (8 * i)) as u16 & 0xff);
            }
        };
        let read = |f: &mut FwLink, ctx: &mut Ctx, reg: u32| (0..4).fold(0, |a, i| a | (f.r16(ctx, 2 * (reg + i)) as u32) << (8 * i));
        write(&mut f, &mut ctx, 0x0c, FW_PHY_RECEIVED);
        assert_eq!(read(&mut f, &mut ctx, 0x0c), 0);
        write(&mut f, &mut ctx, 0x20, FW_PHY_READ | 2 << 24);
        assert_eq!(read(&mut f, &mut ctx, 0x0c), FW_PHY_RECEIVED);
        assert_eq!(read(&mut f, &mut ctx, 0x20) & 0xff, 0);
        write(&mut f, &mut ctx, 0x0c, FW_PHY_RECEIVED);
        assert_eq!(read(&mut f, &mut ctx, 0x0c), 0);
    }

    #[test]
    fn received_bytes_raise_data_ready_and_the_interrupt() {
        let mut ctx = Ctx::new(80);
        let mut u = Uart::default();
        u.w32(&mut ctx, UART_IER, 1);
        assert!(!u.irq());
        u.receive(&[0xff, 0x55]);
        assert!(u.irq());
        assert_eq!(u.r32(&mut ctx, UART_IIR), 0x04);
        assert_eq!(u.r32(&mut ctx, UART_LSR) & 1, 1);
        assert_eq!(u.r32(&mut ctx, 0x00), 0xff);
        assert_eq!(u.r32(&mut ctx, 0x00), 0x55);
        assert_eq!(u.r32(&mut ctx, UART_LSR) & 1, 0);
        assert!(!u.irq());
        assert_eq!(u.r32(&mut ctx, UART_IIR), 0x01);
    }

    #[test]
    fn sent_bytes_are_kept_and_raise_the_empty_interrupt_once() {
        let mut ctx = Ctx::new(80);
        let mut u = Uart::default();
        u.w32(&mut ctx, UART_IER, 2);
        assert_eq!(u.r32(&mut ctx, UART_IIR), 0x02);
        assert!(!u.irq());
        u.w32(&mut ctx, 0x00, 0x42);
        assert!(u.irq());
        assert_eq!(u.r32(&mut ctx, UART_IIR), 0x02);
        assert_eq!(u.r32(&mut ctx, UART_IIR), 0x01);
        assert_eq!(u.take_tx(), vec![0x42]);
        assert!(u.take_tx().is_empty());
    }

    #[test]
    fn a_byte_keeps_the_serial_transmitter_busy_for_ten_bit_times() {
        let mut ctx = Ctx::new(80);
        let mut u = Uart::default();
        u.w32(&mut ctx, 0x0c, 0x80);
        u.w32(&mut ctx, 0x00, 100);
        u.w32(&mut ctx, 0x0c, 0x03);
        assert_eq!(u.r32(&mut ctx, UART_LSR), 0x60);
        u.w32(&mut ctx, 0x00, 0xaa);
        assert_eq!(u.r32(&mut ctx, UART_LSR), 0);
        // 10 bits at 24,000,000 / 1,600 baud: 666.7 us.
        ctx.cycles = 666 * 80;
        assert_eq!(u.r32(&mut ctx, UART_LSR), 0);
        ctx.cycles = 667 * 80;
        assert_eq!(u.r32(&mut ctx, UART_LSR), 0x60);
    }

    #[test]
    fn dev_rs_bit_2_resets_the_system() {
        let mut ctx = Ctx::new(80);
        let mut d = DevCtl::new();
        d.w32(&mut ctx, DEV_RS, 0x100);
        assert!(!ctx.reset_requested);
        d.w32(&mut ctx, DEV_RS, 0x104);
        assert!(ctx.reset_requested);
    }
}
