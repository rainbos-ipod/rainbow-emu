//! The PP5020's ARC USB OTG controller in device mode, with a computer on the
//! other end of the cable.
//!
//! A plugged-in host shows as VBUS in OTGSC and, once the firmware runs the
//! controller, resets the bus and enumerates the device on endpoint 0 as a
//! computer does: it reads the device descriptor, sets an address, reads the
//! configuration and sets it. Endpoint 0's transfers move through the queue
//! heads and transfer descriptors in RAM as the controller moves them. Other
//! endpoints stay primed with no traffic. Registers not named here keep what
//! is written.

use crate::ctx::{Access, Ctx, Event, NEVER};
use crate::devices::Dev;

const USBCMD: u32 = 0x140;
const USBSTS: u32 = 0x144;
const USBINTR: u32 = 0x148;
const ENDPOINTLISTADDR: u32 = 0x158;
const PORTSC1: u32 = 0x184;
const OTGSC: u32 = 0x1a4;
const EPSETUPSTAT: u32 = 0x1ac;
const EPPRIME: u32 = 0x1b0;
const EPFLUSH: u32 = 0x1b4;
const EPSTATUS: u32 = 0x1b8;
const EPCOMPLETE: u32 = 0x1bc;

const CMD_RUN: u32 = 1 << 0;
const CMD_RESET: u32 = 1 << 1;
const STS_INT: u32 = 1 << 0;
const STS_PORT_CHANGE: u32 = 1 << 2;
const STS_BUS_RESET: u32 = 1 << 6;
const PORT_CONNECTED: u32 = 1 << 0;
const PORT_ENABLED: u32 = 1 << 2;
/// Line state J, which a full-speed device's pull-up puts on the bus.
const PORT_LINE_J: u32 = 2 << 10;
const PORT_STATE: u32 = PORT_CONNECTED | PORT_ENABLED | PORT_LINE_J;
/// ID high (a B-device) and A-VBUS, A-session and B-session valid.
const OTG_VBUS: u32 = 0x0f00;
const OTG_STATUS: u32 = 0x007f_0000;
const OTG_B_SESSION_VALID_CHANGE: u32 = 1 << 19;
const OTG_B_SESSION_END_CHANGE: u32 = 1 << 20;

const EP0_OUT: u32 = 1 << 0;
const EP0_IN: u32 = 1 << 16;
const DTD_TERMINATE: u32 = 1;
const DTD_ACTIVE: u32 = 1 << 7;
const DTD_IOC: u32 = 1 << 15;

/// How long after the pull-up the host resets the bus, as hosts debounce a
/// new connection for 100 ms first.
const RESET_AFTER_US: u64 = 100_000;
/// How long the host takes over each step of a control transfer.
const STEP_US: u64 = 1_000;

/// The requests a computer makes to enumerate a device, as setup packets.
const ENUMERATION: [[u8; 8]; 6] = [
    [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x40, 0x00], // GET_DESCRIPTOR device, 64
    [0x00, 0x05, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00], // SET_ADDRESS 1
    [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x12, 0x00], // GET_DESCRIPTOR device, 18
    [0x80, 0x06, 0x00, 0x02, 0x00, 0x00, 0x09, 0x00], // GET_DESCRIPTOR configuration, 9
    [0x80, 0x06, 0x00, 0x02, 0x00, 0x00, 0xff, 0x00], // GET_DESCRIPTOR configuration, 255
    [0x00, 0x09, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00], // SET_CONFIGURATION 1
];

/// Where the host is in enumerating the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Host {
    /// Unplugged, or waiting for the controller to run.
    Idle,
    /// Waiting to reset the bus.
    Reset,
    /// About to send setup packet `n`.
    Setup(usize),
    /// In request `n`'s data stage, waiting for the IN transfer.
    Data(usize),
    /// In request `n`'s status stage, waiting for the device's transfer the
    /// other way.
    Status(usize, u32),
    /// Enumerated; the bus stays quiet.
    Done,
}

pub struct Usb {
    regs: Vec<u32>,
    plugged: bool,
    host: Host,
    /// What the host has seen, one line a step, for tests and logs.
    pub log: Vec<String>,
}

impl Usb {
    pub fn new() -> Usb {
        Usb {
            regs: vec![0; 0x200 / 4],
            plugged: false,
            host: Host::Idle,
            log: Vec::new(),
        }
    }

    fn reg(&mut self, off: u32) -> &mut u32 {
        &mut self.regs[(off / 4) as usize]
    }

    fn get(&self, off: u32) -> u32 {
        self.regs[(off / 4) as usize]
    }

    pub fn irq(&self) -> bool {
        let otg = self.get(OTGSC);
        self.get(USBSTS) & self.get(USBINTR) != 0 || otg & OTG_STATUS & (otg >> 8) != 0
    }

    pub fn plugged(&self) -> bool {
        self.plugged
    }

    /// Plugs a computer into the port or unplugs it.
    pub fn set_plugged(&mut self, ctx: &mut Ctx, plugged: bool) {
        if plugged == self.plugged {
            return;
        }
        self.plugged = plugged;
        *self.reg(OTGSC) |= if plugged { OTG_B_SESSION_VALID_CHANGE } else { OTG_B_SESSION_END_CHANGE };
        self.log.push(if plugged { "plugged" } else { "unplugged" }.into());
        if plugged {
            self.attach(ctx);
        } else {
            self.detach(ctx);
        }
    }

    /// With a computer on the cable and the controller running, the computer
    /// sees the pull-up and starts over.
    fn attach(&mut self, ctx: &mut Ctx) {
        if self.plugged && self.get(USBCMD) & CMD_RUN != 0 && self.host == Host::Idle {
            self.host = Host::Reset;
            ctx.schedule(Event::Usb, ctx.cycles + ctx.us_to_cycles(RESET_AFTER_US));
        }
    }

    fn detach(&mut self, ctx: &mut Ctx) {
        self.host = Host::Idle;
        ctx.cancel(Event::Usb);
        if self.get(PORTSC1) & PORT_CONNECTED != 0 {
            *self.reg(USBSTS) |= STS_PORT_CHANGE;
        }
        *self.reg(PORTSC1) &= !PORT_STATE;
    }

    fn soon(&self, ctx: &mut Ctx) {
        if ctx.deadline(Event::Usb) == NEVER {
            ctx.schedule(Event::Usb, ctx.cycles + ctx.us_to_cycles(STEP_US));
        }
    }

    /// The host's next step, when its event comes due. `ram` reads and writes
    /// the controller's view of memory.
    pub fn fire(&mut self, ctx: &mut Ctx, ram: &mut dyn Ram) {
        ctx.cancel(Event::Usb);
        if !self.plugged || self.get(USBCMD) & CMD_RUN == 0 {
            self.host = Host::Idle;
            return;
        }
        match self.host {
            Host::Idle | Host::Done => {}
            Host::Reset => {
                *self.reg(PORTSC1) |= PORT_STATE;
                *self.reg(USBSTS) |= STS_BUS_RESET | STS_PORT_CHANGE;
                self.log.push("bus reset".into());
                self.host = Host::Setup(0);
                self.soon(ctx);
            }
            Host::Setup(n) => {
                if self.get(EPSETUPSTAT) & 1 != 0 {
                    // The device has not taken the last setup packet yet.
                    return self.soon(ctx);
                }
                let qh = self.get(ENDPOINTLISTADDR) & !0x7ff;
                let p = ENUMERATION[n];
                ram.write32(qh + 0x28, u32::from_le_bytes([p[0], p[1], p[2], p[3]]));
                ram.write32(qh + 0x2c, u32::from_le_bytes([p[4], p[5], p[6], p[7]]));
                *self.reg(EPSETUPSTAT) |= 1;
                *self.reg(USBSTS) |= STS_INT;
                self.log.push(format!("setup {}", hex(&p)));
                let length = u16::from_le_bytes([p[6], p[7]]);
                self.host = if p[0] & 0x80 != 0 && length > 0 {
                    Host::Data(n)
                } else {
                    Host::Status(n, EP0_IN)
                };
                self.soon(ctx);
            }
            Host::Data(n) => match self.complete(ram, 1, true) {
                Some(data) => {
                    self.log.push(format!("in {}", hex(&data)));
                    self.host = Host::Status(n, EP0_OUT);
                    self.soon(ctx);
                }
                None => self.soon(ctx),
            },
            Host::Status(n, ep) => {
                let index = if ep == EP0_IN { 1 } else { 0 };
                if self.complete(ram, index, ep == EP0_IN).is_none() {
                    return self.soon(ctx);
                }
                self.log.push("status".into());
                self.host = if n + 1 < ENUMERATION.len() { Host::Setup(n + 1) } else { Host::Done };
                if self.host == Host::Done {
                    self.log.push("enumerated".into());
                }
                self.soon(ctx);
            }
        }
    }

    /// Completes the transfer primed on endpoint 0's queue head `index` (0
    /// OUT, 1 IN), if there is one: an IN transfer's data goes to the host,
    /// and an OUT transfer receives nothing, as a status stage does. Returns
    /// the bytes sent.
    fn complete(&mut self, ram: &mut dyn Ram, index: u32, input: bool) -> Option<Vec<u8>> {
        let bit = if input { EP0_IN } else { EP0_OUT };
        if self.get(EPSTATUS) & bit == 0 {
            return None;
        }
        let qh = (self.get(ENDPOINTLISTADDR) & !0x7ff) + 64 * index;
        let mut td = ram.read32(qh + 8);
        let mut data = Vec::new();
        let mut ioc = false;
        while td & DTD_TERMINATE == 0 {
            let token = ram.read32(td + 4);
            if token & DTD_ACTIVE == 0 {
                break;
            }
            let length = (token >> 16) & 0x7fff;
            if input {
                let buf = ram.read32(td + 8);
                for i in 0..length {
                    let offset = (buf & 0xfff) + i;
                    let page = offset >> 12;
                    let addr = match page {
                        0 => buf + i,
                        _ => (ram.read32(td + 8 + 4 * page) & !0xfff) + (offset & 0xfff),
                    };
                    data.push(ram.read8(addr));
                }
            }
            let left = if input { 0 } else { length };
            let token = (token & !(0x7fff << 16) & !DTD_ACTIVE & !0x7f) | left << 16;
            ram.write32(td + 4, token);
            ram.write32(qh + 4, td);
            ram.write32(qh + 0xc, token);
            ioc |= token & DTD_IOC != 0;
            td = ram.read32(td);
            ram.write32(qh + 8, td);
        }
        *self.reg(EPSTATUS) &= !bit;
        *self.reg(EPCOMPLETE) |= bit;
        if ioc {
            *self.reg(USBSTS) |= STS_INT;
        }
        Some(data)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Memory as the USB controller's DMA sees it.
pub trait Ram {
    fn read8(&mut self, addr: u32) -> u8;
    fn write8(&mut self, addr: u32, val: u8);
    fn read32(&mut self, addr: u32) -> u32 {
        u32::from_le_bytes([0, 1, 2, 3].map(|i| self.read8(addr + i)))
    }
    fn write32(&mut self, addr: u32, val: u32) {
        for (i, b) in val.to_le_bytes().into_iter().enumerate() {
            self.write8(addr + i as u32, b);
        }
    }
}

impl Dev for Usb {
    fn name(&self) -> &'static str {
        "usb"
    }

    fn r32(&mut self, ctx: &mut Ctx, off: u32) -> u32 {
        let Some(&v) = self.regs.get((off / 4) as usize) else {
            ctx.unimplemented("usb", off, Access::Read);
            return 0;
        };
        match off {
            OTGSC if self.plugged => v | OTG_VBUS,
            _ => v,
        }
    }

    fn w32(&mut self, ctx: &mut Ctx, off: u32, val: u32) {
        if self.regs.get((off / 4) as usize).is_none() {
            return ctx.unimplemented("usb", off, Access::Write);
        }
        match off {
            USBSTS | EPSETUPSTAT | EPCOMPLETE => *self.reg(off) &= !val,
            OTGSC => {
                let r = self.reg(off);
                *r = (*r & OTG_STATUS & !val) | (val & !OTG_STATUS & !OTG_VBUS);
            }
            // Priming and flushing finish at once.
            EPPRIME => {
                *self.reg(EPSTATUS) |= val;
                if self.host != Host::Idle {
                    self.soon(ctx);
                }
            }
            EPFLUSH => *self.reg(EPSTATUS) &= !val,
            // A controller reset finishes at once.
            USBCMD => {
                *self.reg(off) = val & !CMD_RESET;
                if val & CMD_RESET != 0 {
                    for o in [USBSTS, USBINTR, PORTSC1, EPSETUPSTAT, EPSTATUS, EPCOMPLETE] {
                        *self.reg(o) = 0;
                    }
                }
                if val & (CMD_RESET | CMD_RUN) != CMD_RUN {
                    self.host = Host::Idle;
                    *self.reg(PORTSC1) &= !PORT_STATE;
                    ctx.cancel(Event::Usb);
                }
                self.attach(ctx);
            }
            _ => *self.reg(off) = val,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mem(Vec<u8>);

    impl Ram for Mem {
        fn read8(&mut self, addr: u32) -> u8 {
            self.0[(addr - 0x1000_0000) as usize]
        }
        fn write8(&mut self, addr: u32, val: u8) {
            self.0[(addr - 0x1000_0000) as usize] = val;
        }
    }

    const QH: u32 = 0x1000_0000;
    const TD: u32 = 0x1000_1000;
    const BUF: u32 = 0x1000_2000;

    fn fire(usb: &mut Usb, ctx: &mut Ctx, mem: &mut Mem) {
        ctx.cycles = ctx.deadline(Event::Usb);
        usb.fire(ctx, mem);
    }

    /// Primes endpoint 0 in one direction with one transfer descriptor.
    fn prime(usb: &mut Usb, ctx: &mut Ctx, mem: &mut Mem, input: bool, data: &[u8]) {
        let qh = QH + if input { 64 } else { 0 };
        mem.write32(qh + 8, TD);
        mem.write32(TD, DTD_TERMINATE);
        mem.write32(TD + 4, (data.len() as u32) << 16 | DTD_IOC | DTD_ACTIVE);
        mem.write32(TD + 8, BUF);
        for (i, b) in data.iter().enumerate() {
            mem.write8(BUF + i as u32, *b);
        }
        usb.w32(ctx, EPPRIME, if input { EP0_IN } else { EP0_OUT });
    }

    #[test]
    fn a_plugged_in_computer_resets_the_bus_and_asks_for_the_device_descriptor() {
        let (mut ctx, mut usb, mut mem) = (Ctx::new(80), Usb::new(), Mem(vec![0; 0x3000]));
        assert_eq!(usb.r32(&mut ctx, OTGSC) & OTG_VBUS, 0);
        usb.set_plugged(&mut ctx, true);
        assert_eq!(usb.r32(&mut ctx, OTGSC) & OTG_VBUS, OTG_VBUS);
        usb.w32(&mut ctx, ENDPOINTLISTADDR, QH);
        usb.w32(&mut ctx, USBINTR, STS_INT | STS_BUS_RESET);
        assert_eq!(ctx.deadline(Event::Usb), NEVER);
        usb.w32(&mut ctx, USBCMD, CMD_RUN);
        assert_eq!(ctx.deadline(Event::Usb), ctx.us_to_cycles(RESET_AFTER_US));

        fire(&mut usb, &mut ctx, &mut mem);
        assert_ne!(usb.r32(&mut ctx, USBSTS) & STS_BUS_RESET, 0);
        assert!(usb.irq());
        usb.w32(&mut ctx, USBSTS, STS_BUS_RESET | STS_PORT_CHANGE);
        assert!(!usb.irq());

        fire(&mut usb, &mut ctx, &mut mem);
        assert_eq!(usb.r32(&mut ctx, EPSETUPSTAT), 1);
        assert_eq!(mem.read32(QH + 0x28), 0x0100_0680);
        usb.w32(&mut ctx, EPSETUPSTAT, 1);

        prime(&mut usb, &mut ctx, &mut mem, true, &[0x12, 0x01]);
        fire(&mut usb, &mut ctx, &mut mem);
        assert_eq!(mem.read32(TD + 4) & (DTD_ACTIVE | 0x7fff << 16), 0);
        assert_eq!(usb.r32(&mut ctx, EPCOMPLETE), EP0_IN);
        assert_eq!(usb.log.last().unwrap(), "in 1201");
    }

    #[test]
    fn unplugging_ends_the_session() {
        let (mut ctx, mut usb) = (Ctx::new(80), Usb::new());
        usb.set_plugged(&mut ctx, true);
        usb.w32(&mut ctx, USBCMD, CMD_RUN);
        usb.set_plugged(&mut ctx, false);
        assert_eq!(ctx.deadline(Event::Usb), NEVER);
        assert_eq!(usb.r32(&mut ctx, OTGSC) & OTG_VBUS, 0);
        assert_ne!(usb.r32(&mut ctx, OTGSC) & OTG_B_SESSION_END_CHANGE, 0);
    }
}
