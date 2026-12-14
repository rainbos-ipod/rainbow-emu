//! The board: SDRAM, the PP5020's or PP5022's fast RAM and devices, and the
//! routing of each access through the accessing core's memory controller.
//! `Model` says which iPod it is.

use std::io::Write;

use crate::ctx::{Core, Ctx};
use crate::devices::ahb_dma::{self, AhbDma};
use crate::devices::apb_dma::ApbDma;
use crate::devices::bcm2722::Bcm2722;
use crate::devices::cpucon::CpuCon;
use crate::devices::firewire::Firewire;
use crate::devices::flash::Flash;
use crate::devices::gpio::{mirror_write, GpioBlock};
use crate::devices::headphone;
use crate::devices::i2c::{I2c, Pcf50605};
use crate::devices::wm8711::Wm8711;
use crate::devices::wm8758::Wm8758;
use crate::devices::wm8975::Wm8975;
use crate::devices::i2s::I2s;
use crate::devices::ide::Eide;
use crate::devices::intcon::{IntCon, Lines};
use crate::devices::lcd::MonoLcd;
use crate::devices::lcd_color::ColorLcd;
use crate::devices::memcon::{alias_sdram, Kind, MemCon};
use crate::devices::misc::{CacheCon, CpuIdReg, DevCon, Evp, Mailbox, PpCon, Serial};
use crate::devices::opto::{Button, Opto};
use crate::devices::timers::{CfgTimer, Rtc, UsecTimer};
use crate::devices::usb::{Ram, Usb};
use crate::devices::{Dev, RegFile, Zero};
use crate::ctx::Event;

pub const SDRAM_BASE: u32 = 0x1000_0000;
pub const SDRAM_SIZE: usize = 32 << 20;
pub const IRAM_BASE: u32 = 0x4000_0000;
/// Fast RAM on the PP5020. The PP5022 has 128 KiB; see `Model::iram_size`.
pub const IRAM_SIZE: usize = 96 << 10;
/// clicky fills RAM with '-' so stray reads of uninitialised memory stand out.
pub const RAM_FILL: u8 = b'-';

/// Which iPod the board is. The 4G mono is the default; the mini 2G is the
/// same board with a PP5022, a smaller panel on the same LCD controller and a
/// WM8711 codec in place of the WM8975. The 4G Color (and Photo) is the 4G
/// mono's board with a colour screen behind the LCD bridge at 0x70008a00.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Model {
    #[default]
    Mono4g,
    Mini2g,
    Color4g,
    /// The iPod Video 5.5G: a PP5022 with its screen behind a BCM2722.
    Video,
    /// The iPod Video 5G: the same board as the 5.5G at an earlier
    /// revision, whose disk has 512-byte blocks.
    Video5g,
    /// The iPod 3G: a PP5002, a board of its own; see `board/pp5002.rs`.
    G3,
}

impl Model {
    pub fn parse(s: &str) -> Option<Model> {
        match s {
            "4g" | "4g-mono" => Some(Model::Mono4g),
            "mini2g" | "mini-2g" => Some(Model::Mini2g),
            "color" | "4g-color" | "photo" => Some(Model::Color4g),
            "video" | "video5.5g" | "video-5.5g" => Some(Model::Video),
            "video5g" | "video-5g" => Some(Model::Video5g),
            "3g" => Some(Model::G3),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Model::Mono4g => "4G mono",
            Model::Mini2g => "mini 2G",
            Model::Color4g => "4G Color",
            Model::Video => "Video 5.5G",
            Model::Video5g => "Video 5G",
            Model::G3 => "3G",
        }
    }

    /// Either Video: a BCM2722 for the screen and a WM8758 codec.
    pub fn is_video(self) -> bool {
        matches!(self, Model::Video | Model::Video5g)
    }

    /// The Video's disk block size: 1.3 counts the MBR's entries and its
    /// firmware partition in 2048-byte blocks when the board revision's low
    /// half is 0x11 or more (the function at 0x2657c8 returns 4 sectors a
    /// block there, 1 below), so on the 5.5G, and in 512-byte ones on the 5G.
    pub fn disk_block(self) -> Option<usize> {
        match self {
            Model::Video => Some(crate::disk::VIDEO_BLOCK),
            Model::Video5g => Some(crate::disk::VIDEO_5G_BLOCK),
            _ => None,
        }
    }

    /// The chip ID at 0x70000000, as its eight ASCII bytes.
    pub fn chip_id(self) -> &'static [u8; 8] {
        match self {
            Model::Mono4g | Model::Color4g => b"PP5020D ",
            Model::Mini2g | Model::Video | Model::Video5g => b"PP5022C ",
            // The PP5002 has no chip ID register at 0x70000000.
            Model::G3 => b"PP5002  ",
        }
    }

    /// A PP5022: 128 KiB of fast RAM, the `'IsyS'` tag at its top and the
    /// handshake on bits 22 and 30 of 0x7000003c.
    pub fn pp5022(self) -> bool {
        matches!(self, Model::Mini2g | Model::Video | Model::Video5g)
    }

    /// A PP5002, with its own memory map: see `board/pp5002.rs`.
    pub fn pp5002(self) -> bool {
        self == Model::G3
    }

    pub fn iram_size(self) -> usize {
        if self.pp5022() {
            128 << 10
        } else {
            IRAM_SIZE
        }
    }

    /// `boardHwSwInterfaceRev`. RetailOS checks the top half: 5 on the 4G
    /// mono, 7 on the mini 2G (1.4.1's check is at 0x105bd8), 6 on the 4G
    /// Color, where 0x60000 is the Color and 0x60004 the Photo (Rockbox).
    pub fn default_board_rev(self) -> u32 {
        match self {
            Model::Mono4g => 0x0005_0014,
            Model::Mini2g => 0x0007_0000,
            Model::Color4g => 0x0006_0000,
            // A retail 5.5G's, per siggifly/ipod-emulator's research/17.
            Model::Video => 0x000b_0011,
            // A 5G's, per iPod5.5Firm's re/search-5g.md (a NOR dump).
            Model::Video5g => 0x000b_0005,
            // Rockbox lists 0x3xxxx for the 3G.
            Model::G3 => 0x0003_0001,
        }
    }

    pub fn board_rev_ok(self, rev: u32) -> bool {
        match self {
            Model::Mono4g => matches!(rev, 0x0005_0013 | 0x0005_0014),
            Model::Mini2g => rev >> 16 == 7,
            Model::Color4g => rev >> 16 == 6,
            // 1.3's switch at 0x2653a4 gives model type 3 for 0xb.
            Model::Video => rev >> 16 == 0xb && rev & 0xffff >= 0x11,
            Model::Video5g => rev >> 16 == 0xb && rev & 0xffff < 0x11,
            Model::G3 => rev >> 16 == 3,
        }
    }

    /// The panel's size in pixels, where screenshots crop the controller's
    /// RAM to it: 138 by 110 on the mini 2G, 220 by 176 on the 4G Color,
    /// whose screen is its own frame. `None` keeps the 4G mono's
    /// screenshots as they were, the controller's 168-pixel rows.
    pub fn screen_size(self) -> Option<(usize, usize)> {
        match self {
            Model::Mono4g => None,
            Model::Mini2g => Some((138, 110)),
            Model::Color4g => Some((crate::devices::lcd_color::WIDTH, crate::devices::lcd_color::HEIGHT)),
            Model::Video | Model::Video5g => Some((320, 240)),
            Model::G3 => Some(pp5002::SCREEN),
        }
    }
}

mod pp5002;
pub use pp5002::SDRAM_BASE as PP5002_SDRAM_BASE;

pub struct Board {
    pub model: Model,
    pub sdram: Vec<u8>,
    pub iram: Vec<u8>,
    pub flash: Flash,
    pub memcon: [MemCon; 2],
    pub cachecon: CacheCon,
    pub evp: Evp,
    cpuid: CpuIdReg,
    pub cpucon: CpuCon,
    pub mailbox: Mailbox,
    pub intcon: IntCon,
    pub timer1: CfgTimer,
    pub timer2: CfgTimer,
    usec: UsecTimer,
    rtc: Rtc,
    devcon: DevCon,
    ppcon: PpCon,
    pub gpio: [GpioBlock; 3],
    i2c: I2c,
    pub opto: Opto,
    pub lcd: MonoLcd,
    /// The 4G Color's screen; unmapped on the other models.
    pub lcd_color: ColorLcd,
    pub eide: Eide,
    firewire: Firewire,
    pub serial: [Serial; 2],
    ahb_dma: RegFile,
    pub apb_dma: ApbDma,
    /// The Video's DMA controller at 0x60008000 and its screen chip. Other
    /// models keep `ahb_dma` and have no chip at 0x30000000.
    pub video_dma: AhbDma,
    pub bcm: Bcm2722,
    pub i2s: I2s,
    /// The codec's headphone gain and its log of register writes, from either chip.
    pub codec: headphone::Shared,
    tv: RegFile,
    pwm: RegFile,
    /// The Video's block at 0x7000c300, which keeps what is written. 1.3
    /// steps a level from 0 to 32 through it one step a call (0x266200:
    /// 0x7f up, 1 down), on boards 0x111600 accepts, so it may be the
    /// backlight's brightness; nothing is read back but a busy bit.
    video_c300: RegFile,
    pub usb: Usb,
    /// The PP5002's own blocks, used on the 3G only.
    pub pp5002: pp5002::Pp5002,
    unknown: Zero,
    pub trace: Option<Trace>,
    /// Watchpoints, by physical address. Instruction fetches never hit them.
    pub watches: Vec<Watch>,
    /// The first watchpoint an access hit since the system last looked.
    pub watch_hit: Option<(u32, WatchKind)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchKind {
    Read,
    Write,
    Access,
}

/// A watched span of physical memory.
pub struct Watch {
    pub addr: u32,
    pub len: u32,
    pub kind: WatchKind,
}

pub struct Trace {
    pub out: Box<dyn Write>,
    /// Stop writing after this many device accesses.
    pub limit: u64,
    pub count: u64,
}

/// What powers the player, as the firmware sees it on GPIO. The pins are the
/// ones Rockbox's power-ipod.c reads on the 4G: C2 low is FireWire power, D3
/// high is USB power, and B0 low means the battery is charging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    Battery,
    Firewire,
    Usb,
}

impl Power {
    pub fn parse(s: &str) -> Option<Power> {
        match s {
            "battery" => Some(Power::Battery),
            "firewire" => Some(Power::Firewire),
            "usb" => Some(Power::Usb),
            _ => None,
        }
    }
}

/// The 4G Color's LCD frame signal.
const GPIO_LCD_FRAME: usize = 0;
const GPIO_HOLD: usize = 5;
const GPIO_CHARGING: usize = 8;
const GPIO_FIREWIRE_POWER: usize = 18;
const GPIO_USB_POWER: usize = 27;
/// GPIO A3 on the Video, active low. 1.3 handles it at 0x22ec34: low, it
/// reads the PCF50605's clock and tells a listener when the minute changed,
/// so it looks like the PMU's interrupt line. Low before a listener exists,
/// it resets the player (0x281b28), which is what stopped the 0180 spike.
const GPIO_VIDEO_PMU_INT: usize = 3;
/// The Video's power pins, in the I to L block, per Rockbox's power-ipod.c:
/// L3 low is the FireWire charger, L4 high is USB power.
const GPIO_VIDEO_FIREWIRE_POWER: usize = 27;
const GPIO_VIDEO_USB_POWER: usize = 28;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
    W8,
    W16,
    W32,
}

impl Width {
    pub fn bytes(self) -> u32 {
        match self {
            Width::W8 => 1,
            Width::W16 => 2,
            Width::W32 => 4,
        }
    }
}

enum Target<'a> {
    Dev(&'a mut dyn Dev, u32),
    IntCon(u32),
    GpioMirror(usize, u32),
    Sdram(usize),
    Iram(usize),
    Unmapped,
}

impl Board {
    pub fn new(model: Model, board_rev: u32, rtc_epoch: u64, power: Power, disk: Vec<u8>) -> Board {
        let codec = headphone::Shared::default();
        let mut i2c = I2c::new();
        i2c.attach(0x08, Box::new(Pcf50605::new(rtc_epoch)));
        match model {
            Model::Mono4g | Model::Color4g => i2c.attach(0x1a, Box::new(Wm8975::new(codec.clone()))),
            // The 3G's WM8731 has the WM8711's registers and a line input.
            Model::Mini2g | Model::G3 => i2c.attach(0x1a, Box::new(Wm8711::new(codec.clone()))),
            Model::Video | Model::Video5g => i2c.attach(0x1a, Box::new(Wm8758::new(codec.clone()))),
        }
        let mut gpio = [GpioBlock::new("gpio-abcd"), GpioBlock::new("gpio-efgh"), GpioBlock::new("gpio-ijkl")];
        // Hold is active low: high means the switch is off.
        gpio[0].set_input(GPIO_HOLD, true);
        gpio[0].set_input(GPIO_CHARGING, power == Power::Battery);
        gpio[0].set_input(GPIO_FIREWIRE_POWER, power != Power::Firewire);
        gpio[0].set_input(GPIO_USB_POWER, power == Power::Usb);
        if model.is_video() {
            gpio[0].set_input(GPIO_VIDEO_PMU_INT, true);
            gpio[2].set_input(GPIO_VIDEO_FIREWIRE_POWER, power != Power::Firewire);
            gpio[2].set_input(GPIO_VIDEO_USB_POWER, power == Power::Usb);
        }
        Board {
            model,
            sdram: vec![RAM_FILL; SDRAM_SIZE],
            iram: vec![RAM_FILL; model.iram_size()],
            flash: Flash::new(board_rev),
            memcon: if model.pp5002() {
                [MemCon::new_pp5002(), MemCon::new_pp5002()]
            } else {
                [MemCon::new(), MemCon::new()]
            },
            cachecon: CacheCon::default(),
            evp: Evp::new(),
            cpuid: CpuIdReg,
            cpucon: if model.pp5002() { CpuCon::new_pp5002() } else { CpuCon::default() },
            mailbox: Mailbox::default(),
            intcon: IntCon::default(),
            timer1: CfgTimer::new("timer1", Event::Timer1),
            timer2: CfgTimer::new("timer2", Event::Timer2),
            usec: UsecTimer,
            rtc: Rtc::default(),
            devcon: DevCon::default(),
            ppcon: PpCon::new(model.chip_id(), model.pp5022()),
            gpio,
            i2c,
            opto: Opto::new(),
            lcd: MonoLcd::new(),
            lcd_color: ColorLcd::new(),
            eide: Eide::new(disk),
            firewire: Firewire::new(),
            serial: [Serial::default(), Serial::default()],
            ahb_dma: RegFile::new("ahb-dma", 0x2000),
            apb_dma: ApbDma::new(),
            video_dma: AhbDma::new(),
            bcm: Bcm2722::new(),
            i2s: if model.pp5002() { I2s::new_pp5002(codec.clone()) } else { I2s::new(codec.clone()) },
            codec,
            tv: RegFile::new("tv-out?", 0x100),
            pwm: RegFile::new("pwm", 0x40),
            video_c300: RegFile::new("video-c300", 0x100),
            usb: Usb::new(),
            pp5002: pp5002::Pp5002::new(power),
            unknown: Zero("unknown"),
            trace: None,
            watches: Vec::new(),
            watch_hit: None,
        }
    }

    pub fn set_button(&mut self, button: Button, pressed: bool) {
        if self.model.pp5002() {
            return self.pp5002.set_button(button, pressed);
        }
        self.opto.set_button(button, pressed);
    }

    /// The panel as 2-bit levels, 0 black to 3 white: the LCD controller's
    /// image, cropped to the model's panel. 1.4.1 never sets the controller's
    /// driver output or screen position registers (the boot loader does, and
    /// rainbow-emu does not run it), and draws in the first 138 columns of
    /// the image and rows 0 to 109, which is Rockbox's unflipped mini setup.
    /// On the 4G Color, each pixel's luma in four levels; `screen_rgb` has
    /// its colours.
    pub fn screen(&self) -> (usize, usize, Vec<u8>) {
        if let Some((w, h, rgb)) = self.screen_rgb() {
            let px = rgb.chunks_exact(3).map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 14) as u8).collect();
            return (w, h, px);
        }
        let (w, h, px) = self.lcd.lcd.render();
        let Some((sw, sh)) = self.model.screen_size() else {
            return (w, h, px);
        };
        let (sw, sh) = (sw.min(w), sh.min(h));
        let px = px.chunks_exact(w).take(sh).flat_map(|row| &row[..sw]).copied().collect();
        (sw, sh, px)
    }

    /// The 4G Color's panel as 8-bit RGB triples, row-major. `None` on the
    /// models with a mono screen.
    pub fn screen_rgb(&self) -> Option<(usize, usize, Vec<u8>)> {
        use crate::devices::{bcm2722, lcd_color};
        match self.model {
            Model::Color4g => Some((lcd_color::WIDTH, lcd_color::HEIGHT, self.lcd_color.render_rgb())),
            Model::Video | Model::Video5g => Some((bcm2722::WIDTH, bcm2722::HEIGHT, self.bcm.panel_rgb())),
            _ => None,
        }
    }

    /// Writes to whichever LCD the model has, for telling when a screen is drawn.
    pub fn lcd_writes(&self) -> u64 {
        self.lcd.writes + self.lcd_color.writes + self.bcm.panel_writes
    }

    /// Toggles the 4G Color's frame signal on GPIO A0 and schedules the next
    /// change. 1.2.1 starts each block's DMA on a change of this pin.
    pub fn lcd_frame(&mut self, ctx: &mut Ctx) {
        self.lcd_color.frame_signal = !self.lcd_color.frame_signal;
        self.gpio[0].set_input(GPIO_LCD_FRAME, self.lcd_color.frame_signal);
        ctx.schedule(Event::LcdFrame, ctx.cycles + ctx.cycles_per_us * crate::devices::lcd_color::FRAME_SIGNAL_US);
    }

    /// Turns the click wheel by `clicks` of the 96 positions in a turn;
    /// positive is clockwise, which moves down a list.
    /// On the 3G, `clicks` are steps of its touch wheel, also 96 a turn,
    /// which reach the pins one at a time (`Event::Wheel`).
    pub fn turn_wheel(&mut self, clicks: i32) {
        if self.model.pp5002() {
            return self.pp5002.wheel.turn(clicks);
        }
        self.opto.turn(clicks);
    }

    /// Puts USB power on the pins or takes it off: D3 high and the battery
    /// charging (B0 low) while the cable is in.
    pub fn set_usb_power(&mut self, on: bool) {
        if self.model.pp5002() {
            return;
        }
        self.gpio[0].set_input(GPIO_USB_POWER, on);
        self.gpio[0].set_input(GPIO_CHARGING, !on);
        if self.model.is_video() {
            self.gpio[2].set_input(GPIO_VIDEO_USB_POWER, on);
        }
    }

    /// The USB host's next step, when its event comes due.
    pub fn usb_fire(&mut self, ctx: &mut Ctx) {
        let mut ram = DmaRam { sdram: &mut self.sdram, iram: &mut self.iram };
        self.usb.fire(ctx, &mut ram);
    }

    /// Hold reaches the firmware twice: on GPIO A5 and in the wheel's status.
    pub fn set_hold(&mut self, engaged: bool) {
        if self.model.pp5002() {
            return self.pp5002.set_hold(engaged);
        }
        self.gpio[0].set_input(GPIO_HOLD, !engaged);
        self.opto.set_hold(engaged);
    }

    /// Interrupt sources currently asserting, per core.
    pub fn lines(&self) -> Lines {
        if self.model.pp5002() {
            return self.lines_pp5002();
        }
        let shared = (self.timer1.irq as u64)
            | (self.timer2.irq as u64) << 1
            | (self.apb_dma.irq as u64) << 26
            | (self.usb.irq() as u64) << 20
            | (self.eide.drive.irq as u64) << 23
            | (self.gpio[0].irq() as u64) << 32
            | (self.gpio[1].irq() as u64) << 33
            | (self.gpio[2].irq() as u64) << 34
            | (self.opto.irq as u64) << 40
            | (self.video_dma.irq() as u64) << ahb_dma::IRQ_LINE;
        Lines {
            cpu: shared | (self.mailbox.cpu_irq as u64) << 4,
            cop: shared | (self.mailbox.cop_irq as u64) << 4,
        }
    }

    fn route(&mut self, core: Core, phys: u32) -> Target<'_> {
        use Target::Dev as D;
        if self.model.pp5002() {
            return self.route_pp5002(core, phys);
        }
        match phys {
            0x1000_0000..=0x11ff_ffff => Target::Sdram((phys - SDRAM_BASE) as usize),
            0x4000_0000..=0x4001_ffff if ((phys - IRAM_BASE) as usize) < self.iram.len() => {
                Target::Iram((phys - IRAM_BASE) as usize)
            }
            0x0000_0000..=0x000f_ffff => D(&mut self.flash, phys),
            0x6000_0000..=0x6000_0fff => D(&mut self.cpuid, phys - 0x6000_0000),
            0x6000_1000..=0x6000_102f => D(&mut self.mailbox, phys - 0x6000_1000),
            0x6000_4000..=0x6000_41ff | 0x6400_4000..=0x6400_41ff => Target::IntCon(phys & 0x1ff),
            0x6000_5000..=0x6000_5007 => D(&mut self.timer1, phys - 0x6000_5000),
            0x6000_5008..=0x6000_500f => D(&mut self.timer2, phys - 0x6000_5008),
            0x6000_5010..=0x6000_5013 => D(&mut self.usec, phys - 0x6000_5010),
            0x6000_5014..=0x6000_5017 => D(&mut self.rtc, phys - 0x6000_5014),
            0x6000_6000..=0x6000_6fff => D(&mut self.devcon, phys - 0x6000_6000),
            0x6000_7000..=0x6000_7fff => D(&mut self.cpucon, phys - 0x6000_7000),
            0x6000_8000..=0x6000_9fff if self.model.is_video() => D(&mut self.video_dma, phys - 0x6000_8000),
            0x6000_8000..=0x6000_9fff => D(&mut self.ahb_dma, phys - 0x6000_8000),
            0x3000_0000..=0x3007_ffff if self.model.is_video() => D(&mut self.bcm, phys - 0x3000_0000),
            0x6000_a000..=0x6000_bfff => D(&mut self.apb_dma, phys - 0x6000_a000),
            0x6000_c000..=0x6000_cfff => D(&mut self.cachecon, phys - 0x6000_c000),
            0x6000_d000..=0x6000_d07f => D(&mut self.gpio[0], phys - 0x6000_d000),
            0x6000_d080..=0x6000_d0ff => D(&mut self.gpio[1], phys - 0x6000_d080),
            0x6000_d100..=0x6000_d17f => D(&mut self.gpio[2], phys - 0x6000_d100),
            0x6000_d800..=0x6000_d97f => {
                let o = phys - 0x6000_d800;
                Target::GpioMirror((o / 0x80) as usize, o % 0x80)
            }
            0x6000_f000..=0x6000_f01f | 0x6000_f100..=0x6000_f11f => D(&mut self.evp, phys & 0x1f),
            0x7000_0000..=0x7000_1fff => D(&mut self.ppcon, phys - 0x7000_0000),
            0x7000_2800..=0x7000_28ff => D(&mut self.i2s, phys - 0x7000_2800),
            0x7000_2c00..=0x7000_2cff => D(&mut self.tv, phys - 0x7000_2c00),
            0x7000_3000..=0x7000_301f => D(&mut self.lcd, phys - 0x7000_3000),
            0x7000_8a00..=0x7000_8bff if self.model == Model::Color4g => D(&mut self.lcd_color, phys - 0x7000_8a00),
            0x7000_6000..=0x7000_603f => D(&mut self.serial[0], phys - 0x7000_6000),
            0x7000_6040..=0x7000_607f => D(&mut self.serial[1], phys - 0x7000_6040),
            0x7000_a000..=0x7000_a03f => D(&mut self.pwm, phys - 0x7000_a000),
            0x7000_c000..=0x7000_c0ff => D(&mut self.i2c, phys - 0x7000_c000),
            0x7000_c100..=0x7000_c1ff => D(&mut self.opto, phys - 0x7000_c100),
            0x7000_c300..=0x7000_c3ff if self.model.is_video() => D(&mut self.video_c300, phys - 0x7000_c300),
            0xc300_0000..=0xc300_0fff => D(&mut self.eide, phys - 0xc300_0000),
            0xc500_0000..=0xc500_01ff => D(&mut self.usb, phys - 0xc500_0000),
            0xc600_0000..=0xc600_01ff => D(&mut self.firewire, phys - 0xc600_0000),
            0xf000_0000..=0xf000_ffff => D(&mut self.memcon[core.idx()], phys - 0xf000_0000),
            // Registers clicky stubs without knowing their purpose: an
            // interrupt-related block, what may be a memory arbiter's priority
            // matrix, flash controller words, and PP5002 UART addresses that
            // iPodLinux touches.
            0x6000_1038 | 0x6000_111c | 0x6000_1128 | 0x6000_1138 | 0x6000_3000..=0x6000_30ff | 0x7000_3800
            | 0xc031_b1d8 | 0xc031_b1e8 | 0xffff_fe00..=0xffff_ffff | 0xc000_6000..=0xc000_6060 => {
                D(&mut self.unknown, phys)
            }
            _ => Target::Unmapped,
        }
    }

    fn trace(&mut self, ctx: &Ctx, write: bool, width: &Width, phys: u32, val: u32) {
        if let Some(t) = self.trace.as_mut() {
            t.count += 1;
            if t.count <= t.limit {
                let w = match width {
                    Width::W8 => 8,
                    Width::W16 => 16,
                    Width::W32 => 32,
                };
                let _ = writeln!(
                    t.out,
                    "{} {:08x} {}{} {:08x} {:x} {}",
                    ctx.core.name(),
                    ctx.pc,
                    if write { 'W' } else { 'R' },
                    w,
                    phys,
                    val,
                    ctx.mode
                );
            }
        }
    }

    pub fn read(&mut self, ctx: &mut Ctx, addr: u32, width: Width, kind: Kind) -> u32 {
        let mut addr = addr;
        if kind == Kind::Read && addr < 0x1f && self.cachecon.local_evt {
            addr |= 0x6000_f100;
        }
        let phys = self.memcon[ctx.core.idx()].translate(addr, kind);
        if kind == Kind::Read && !self.watches.is_empty() {
            self.check_watches(phys, &width, false);
        }
        let val = match self.route(ctx.core, phys) {
            Target::Sdram(o) => return ram_read(&self.sdram, o, &width),
            Target::Iram(o) => return ram_read(&self.iram, o, &width),
            Target::Dev(d, o) => match width {
                Width::W8 => d.r8(ctx, o) as u32,
                Width::W16 => d.r16(ctx, o) as u32,
                Width::W32 => d.r32(ctx, o),
            },
            Target::IntCon(o) => {
                let lines = self.lines();
                if o & 3 == 0 {
                    let v = self.intcon.r32(ctx, o, lines);
                    match width {
                        Width::W8 => v & 0xff,
                        Width::W16 => v & 0xffff,
                        Width::W32 => v,
                    }
                } else {
                    ctx.unimplemented("intcon", o, crate::ctx::Access::Read);
                    0
                }
            }
            Target::GpioMirror(_, o) => {
                ctx.unimplemented("gpio-mirror", o, crate::ctx::Access::Read);
                0
            }
            Target::Unmapped => {
                ctx.unimplemented("unmapped", phys, crate::ctx::Access::Read);
                0
            }
        };
        if kind != Kind::Execute {
            self.trace(ctx, false, &width, phys, val);
        }
        val
    }

    fn check_watches(&mut self, phys: u32, width: &Width, write: bool) {
        let len = width.bytes();
        let phys = alias_sdram(phys);
        for w in &self.watches {
            let kind_hits = match w.kind {
                WatchKind::Read => !write,
                WatchKind::Write => write,
                WatchKind::Access => true,
            };
            let start = alias_sdram(w.addr);
            if kind_hits && phys < start.wrapping_add(w.len) && start < phys.wrapping_add(len) {
                self.watch_hit.get_or_insert((w.addr, w.kind));
                return;
            }
        }
    }

    pub fn write(&mut self, ctx: &mut Ctx, addr: u32, width: Width, val: u32) {
        let phys = self.memcon[ctx.core.idx()].translate(addr, Kind::Write);
        if !self.watches.is_empty() {
            self.check_watches(phys, &width, true);
        }
        match self.route(ctx.core, phys) {
            Target::Sdram(o) => return ram_write(&mut self.sdram, o, &width, val),
            Target::Iram(o) => return ram_write(&mut self.iram, o, &width, val),
            _ => {}
        }
        self.trace(ctx, true, &width, phys, val);
        match self.route(ctx.core, phys) {
            Target::Dev(d, o) => match width {
                Width::W8 => d.w8(ctx, o, val as u8),
                Width::W16 => d.w16(ctx, o, val as u16),
                Width::W32 => d.w32(ctx, o, val),
            },
            Target::IntCon(o) if o & 3 == 0 => self.intcon.w32(ctx, o, val),
            Target::IntCon(o) => ctx.unimplemented("intcon", o, crate::ctx::Access::Write),
            Target::GpioMirror(b, o) => mirror_write(&mut self.gpio[b], ctx, o, val),
            Target::Unmapped => ctx.unimplemented("unmapped", phys, crate::ctx::Access::Write),
            Target::Sdram(_) | Target::Iram(_) => unreachable!(),
        }
    }

    /// Drains the I2S FIFO by virtual time, then lets APB DMA move one word,
    /// as clicky does each step. DMA accesses do not appear in the trace.
    pub fn tick_audio(&mut self, ctx: &mut Ctx) {
        if self.video_dma.next_due <= ctx.cycles {
            self.run_video_dma(ctx);
        }
        self.i2s.tick(ctx);
        self.apb_dma.i2s_request = self.i2s.drq;
        if self.model == Model::Color4g {
            self.apb_dma.lcd_request = Some(self.lcd_color.drq());
        }
        let Some(t) = self.apb_dma.next_transfer() else {
            return;
        };
        let width = match t.width {
            1 => Width::W8,
            2 => Width::W16,
            _ => Width::W32,
        };
        let val = match self.route(Core::Cpu, alias_sdram(t.src)) {
            Target::Sdram(o) => ram_read(&self.sdram, o, &width),
            Target::Iram(o) => ram_read(&self.iram, o, &width),
            Target::Dev(d, o) => match width {
                Width::W8 => d.r8(ctx, o) as u32,
                Width::W16 => d.r16(ctx, o) as u32,
                Width::W32 => d.r32(ctx, o),
            },
            _ => {
                ctx.unimplemented("apb-dma source", t.src, crate::ctx::Access::Read);
                0
            }
        };
        match self.route(Core::Cpu, alias_sdram(t.dst)) {
            Target::Sdram(o) => ram_write(&mut self.sdram, o, &width, val),
            Target::Iram(o) => ram_write(&mut self.iram, o, &width, val),
            Target::Dev(d, o) => match width {
                Width::W8 => d.w8(ctx, o, val as u8),
                Width::W16 => d.w16(ctx, o, val as u16),
                Width::W32 => d.w32(ctx, o, val),
            },
            _ => ctx.unimplemented("apb-dma destination", t.dst, crate::ctx::Access::Write),
        }
        self.apb_dma.complete(&t);
    }

    /// Moves the Video DMA controller's finished blocks between RAM and the
    /// peripheral, whose address stays put: the BCM2722's data port keeps its
    /// own address.
    fn run_video_dma(&mut self, ctx: &mut Ctx) {
        for b in self.video_dma.take_due(ctx.cycles) {
            let width = match b.width {
                1 => Width::W8,
                2 => Width::W16,
                _ => Width::W32,
            };
            for i in (0..b.len).step_by(b.width as usize) {
                let ram = alias_sdram(b.ram.wrapping_add(i));
                if b.to_peripheral {
                    let v = match self.route(Core::Cpu, ram) {
                        Target::Sdram(o) => ram_read(&self.sdram, o, &width),
                        Target::Iram(o) => ram_read(&self.iram, o, &width),
                        _ => 0,
                    };
                    match self.route(Core::Cpu, b.peripheral) {
                        Target::Dev(d, o) => match width {
                            Width::W8 => d.w8(ctx, o, v as u8),
                            Width::W16 => d.w16(ctx, o, v as u16),
                            Width::W32 => d.w32(ctx, o, v),
                        },
                        _ => ctx.unimplemented("ahb-dma peripheral", b.peripheral, crate::ctx::Access::Write),
                    }
                } else {
                    let v = match self.route(Core::Cpu, b.peripheral) {
                        Target::Dev(d, o) => match width {
                            Width::W8 => d.r8(ctx, o) as u32,
                            Width::W16 => d.r16(ctx, o) as u32,
                            Width::W32 => d.r32(ctx, o),
                        },
                        _ => 0,
                    };
                    match self.route(Core::Cpu, ram) {
                        Target::Sdram(o) => ram_write(&mut self.sdram, o, &width, v),
                        Target::Iram(o) => ram_write(&mut self.iram, o, &width, v),
                        _ => {}
                    }
                }
            }
        }
    }

    /// Reads RAM by physical address without side effects, for probes and
    /// debuggers. Returns None outside SDRAM and fast RAM.
    pub fn peek(&mut self, addr: u32, width: Width) -> Option<u32> {
        let iram_len = self.iram.len();
        match self.route(Core::Cpu, alias_sdram(addr)) {
            Target::Sdram(o) if o + width.bytes() as usize <= SDRAM_SIZE => Some(ram_read(&self.sdram, o, &width)),
            Target::Iram(o) if o + width.bytes() as usize <= iram_len => Some(ram_read(&self.iram, o, &width)),
            _ => None,
        }
    }

    /// Writes RAM by physical address, for debuggers. Returns false outside
    /// SDRAM and fast RAM.
    pub fn poke8(&mut self, addr: u32, val: u8) -> bool {
        match self.route(Core::Cpu, alias_sdram(addr)) {
            Target::Sdram(o) => self.sdram[o] = val,
            Target::Iram(o) => self.iram[o] = val,
            _ => return false,
        }
        true
    }

    /// A DMA access by physical address, bypassing the memory controllers.
    pub fn dma_read16(&mut self, addr: u32) -> u16 {
        match self.route(Core::Cpu, alias_sdram(addr)) {
            Target::Sdram(o) => ram_read(&self.sdram, o, &Width::W16) as u16,
            Target::Iram(o) => ram_read(&self.iram, o, &Width::W16) as u16,
            _ => 0,
        }
    }

    pub fn dma_write16(&mut self, addr: u32, val: u16) {
        match self.route(Core::Cpu, alias_sdram(addr)) {
            Target::Sdram(o) => ram_write(&mut self.sdram, o, &Width::W16, val as u32),
            Target::Iram(o) => ram_write(&mut self.iram, o, &Width::W16, val as u32),
            _ => {}
        }
    }
}

#[inline]
fn ram_read(mem: &[u8], o: usize, width: &Width) -> u32 {
    match width {
        Width::W8 => mem[o] as u32,
        Width::W16 => {
            let o = o & !1;
            u16::from_le_bytes([mem[o], mem[o + 1]]) as u32
        }
        Width::W32 => {
            let o = o & !3;
            u32::from_le_bytes([mem[o], mem[o + 1], mem[o + 2], mem[o + 3]])
        }
    }
}

#[inline]
fn ram_write(mem: &mut [u8], o: usize, width: &Width, val: u32) {
    match width {
        Width::W8 => mem[o] = val as u8,
        Width::W16 => {
            let o = o & !1;
            mem[o..o + 2].copy_from_slice(&(val as u16).to_le_bytes());
        }
        Width::W32 => {
            let o = o & !3;
            mem[o..o + 4].copy_from_slice(&val.to_le_bytes());
        }
    }
}

/// RAM as a bus master sees it: SDRAM at 0x10000000 and its uncached mirror at
/// 0x90000000, and fast RAM. Other addresses read as 0 and ignore writes.
struct DmaRam<'a> {
    sdram: &'a mut [u8],
    iram: &'a mut [u8],
}

impl DmaRam<'_> {
    fn at(&mut self, addr: u32) -> Option<&mut u8> {
        match addr >> 28 {
            0x1 | 0x9 => self.sdram.get_mut((addr & 0x0fff_ffff) as usize % SDRAM_SIZE),
            0x4 => self.iram.get_mut((addr - IRAM_BASE) as usize),
            _ => None,
        }
    }
}

impl Ram for DmaRam<'_> {
    fn read8(&mut self, addr: u32) -> u8 {
        self.at(addr).map_or(0, |b| *b)
    }
    fn write8(&mut self, addr: u32, val: u8) {
        if let Some(b) = self.at(addr) {
            *b = val;
        }
    }
}
