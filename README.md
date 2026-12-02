# rainbow-emu

A deterministic emulator for the iPod 4th generation (mono, PP5020), for developing RainbOS 4G. It runs stock
RetailOS 3.1.1 from its firmware file and gives the same run, instruction for instruction, every time.

The PP5020 and its devices follow [clicky](https://github.com/daniel5151/clicky), which is the reference for
how the hardware behaves. Where rainbow-emu departs from clicky:

- **4G mono only**, both board revisions, `0x00050013` and `0x00050014`.
- **One thread and a cycle-counted clock.** One step runs one instruction on each running core and advances
  virtual time by one cycle; `--cycles-per-us` sets how many cycles make a microsecond (default 80). Timers,
  the RTC and the PCF50605's clock run on that clock, so two runs with the same inputs are identical. When both
  cores sleep, time skips to the next scheduled event.
- **Testing features built in**: a device-access trace, screenshots, and stopping when a screen has been drawn.

It lives outside both project repositories and is not redistributed. clicky has no licence file, so its code is
read, not copied; [`armv4t_emu`](https://github.com/daniel5151/armv4t_emu) (MIT) is the CPU.

## Build and run

```sh
cargo build --release
target/release/rainbow-emu --firmware Firmware-4.3.1.1 --until-screen --quiet-steps 200000 --screenshot screen.png
```

`--firmware` takes the firmware partition image (the `[hi]` volume holding `osos`), not the `.ipsw`. Without
`--disk` the drive is a blank 64 MiB image held in memory. `--help` lists every option.

On a blank disk, stock 3.1.1 draws the first-boot Language menu after 69,042,176 steps, 2.9 s of virtual time,
in about 2 s on an M-series Mac. Left alone for about a minute of virtual time, it switches to the full-screen
"Charging" battery, the idle screen on external power. A disk with a library behaves the same way.

## Counting instructions

`examples/pc_count.rs` counts how often instructions at chosen addresses execute, until the probes in ticket 0041
replace it. The firmware runs from the memory controller's alias at address 0, so the addresses are image
offsets: `0xb6930`, not `0x100b6930`.

```sh
cargo run --release --example pc_count -- --firmware Firmware-4.3.1.1 --disk lib100.img \
    --pc 0xb68c0 --pc 0xb6930 --steps 120000000 --dump-disk after.img
```

`--dump-disk` writes the disk as the firmware left it. Ticket 0042 uses `0xb68c0` (the importer reads an `mhit`
header) and `0xb6930` (it accepts the track) to check that stock 3.1.1 imports a generated library.

## Tests

```sh
RAINBOW_FIRMWARE=path/to/Firmware-4.3.1.1 cargo test
```

The unit tests need nothing. `tests/boot.rs` needs Apple's firmware, which is not in this repository; without
`RAINBOW_FIRMWARE` it is skipped. It boots to the first screen twice, checks that the traces and screens are
identical, and that the firmware made no access the emulator does not model.

## What is modelled

| Block | Address | Notes |
|---|---|---|
| SDRAM | `0x10000000`, 32 MiB | Repeats every 32 MiB, cached and uncached (`0x9xxxxxxx`) |
| Fast RAM | `0x40000000`, 96 KiB | |
| Memory controller | `0xf000f000` | Per core: the eight remapping windows and cache registers. Cache contents are not modelled |
| CPU ID, mailbox, processor control | `0x60000000`, `0x60001000`, `0x60007000` | Sleep, timed waits and wake on interrupt |
| Interrupt controller | `0x60004000` | Both banks, IRQ and FIQ, per core |
| Timers, microsecond counter, RTC | `0x60005000` | |
| Device and cache controllers, exception vectors | `0x60006000`, `0x6000c000`, `0x6000f000` | |
| GPIO and its masked-write mirrors | `0x6000d000`, `0x6000d800` | Hold switch on A5 |
| PP controller | `0x70000000` | Chip ID `PP5020D` |
| Mono LCD bridge and HD66753 | `0x70003000` | |
| I2C with PCF50605 and WM8975 | `0x7000c000` | PCF50605 clock starts at 2026-01-01 00:00 UTC |
| Click wheel controller | `0x7000c100` | Idle wheel, no buttons, Hold off |
| IDE controller and drive | `0xc3000000` | PIO and the controller's DMA engine; writes stay in memory |
| FireWire | `0xc6000000` | Registers only |
| DMA, I2S, USB, PWM | | Registers that keep what is written |
| Flash ROM | `0x00000000` | The two words RetailOS reads, as clicky's simulated mode answers them |

Any other access is reported once as unimplemented and reads as 0.

## The simulated boot loader

`src/hle.rs` does what the flash ROM's loader leaves behind: it copies `osos` to SDRAM, starts both cores at its
entry point in supervisor mode, writes the `sysinfo` record at `0x4000ff18` with `boardHwSwInterfaceRev` at
`+0x128`, and enables GPIO A5.

RetailOS 3.1.1 finds `sysinfo` through a two-word record at `0x40017f18`: the tag `'IsyS'`, then the pointer.
It checks the tag at `0x8a0` (reading the pair through `0x10fa60`) and treats the record as missing without it.
It then reads board revision 0 and reboots through `0x144600` after about 2M instructions. clicky as published
writes only the pointer, so it does not boot 3.1.1; rainbow-emu writes both.

## Checking against clicky

`tools/clicky-reference.patch`, against clicky `c2bb076`, makes a local clicky build usable as the reference:

- it writes the `'IsyS'` tag;
- `CLICKY_TRACE=<file>` writes every device access, in the same format as `--trace`;
- `CLICKY_STOP=<steps>` stops the run and writes the LCD to `<file>.lcd.pgm`;
- `CLICKY_PCS=<hex,...>` logs registers when those addresses execute;
- headless runs wait for the system thread.

```sh
git -C clicky apply /path/to/rainbow-emu/tools/clicky-reference.patch
cargo build --release -p clicky-desktop --no-default-features
dd if=/dev/zero of=blank.img bs=1m count=64
CLICKY_TRACE=ref.trace CLICKY_STOP=90000000 clicky/target/release/clicky-desktop \
    --model ipod4g --hle Firmware-4.3.1.1 --hdd mem:file=blank.img
rainbow-emu --firmware Firmware-4.3.1.1 --steps 90000000 --trace ours.trace --quiet
tools/compare_traces.py ours.trace ref.trace --lcd-accesses 16936
```

A trace line is `core pc access address value mode`. `compare_traces.py` cuts both traces when the LCD bridge
has taken 16,936 accesses, which is the finished Language menu. It masks time values and collapses polling
loops. It then diffs each core's accesses, lists accesses that occur in only one trace, and compares the
sequence of values each register sees.

### Result, 2026-12-02

Up to the first screen, every difference has one of these causes:

- **Time values.** clicky's timers, microsecond counter, RTC and PCF50605 clock follow the host's clock;
  its PLL counter is random.
- **Where interrupts land.** clicky's timers fire on host time, so timer, mailbox and IDE interrupts arrive
  at different instructions. Polling loops go round a different number of times, and work moves relative to
  timer ticks. Each interrupt is handled the same way in both. For example, the GPIO A6 interrupt the firmware
  takes right after enabling it at `0xcafb4` produces the same accesses and values in both.
- **The drive's identity.** IDENTIFY returns "rainbow-emu disk" and its own serial number, where clicky
  returns "clickydrive".
- **The battery icon's charging animation**, whose frame depends on time. On the finished Language menu
  the two screens differ only in the icon, rows 4 to 13 and columns 134 to 141.
- **The cut.** A few background accesses fall on either side of it. Every one of them appears in the other
  trace, with the same values.

Within each core, every access in one trace occurs in the other except the IDENTIFY words and the icon's pixel
words. Every register sees the same sequence of values except these:

- the interrupt status registers, because interrupts arrive in a different order;
- the I2C controller's registers, because the PCF50605 transactions run in a different order and the clock
  reads differ;
- the CPU ID register, which different code reads as a byte or a word, with the same value;
- the LCD data register, because of the icon;
- the IDE data register, because of the IDENTIFY words.

Two runs of rainbow-emu produce byte-identical traces and screens. Boards `0x00050013` and `0x00050014` produce
identical traces up to the first screen: before then, 3.1.1 only checks that the revision's top half is 5.
