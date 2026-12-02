# rainbow-emu

A deterministic emulator for the iPod 4th generation (mono, PP5020), for developing RainbOS 4G. It runs stock
RetailOS 3.1.1 from its firmware file and gives the same run, instruction for instruction, every time.

The PP5020 and its devices follow [clicky](https://github.com/daniel5151/clicky), which is the reference for
how the hardware behaves. Where rainbow-emu departs from clicky:

- **4G mono only**, both board revisions, `0x00050013` and `0x00050014`.
- **One thread and a cycle-counted clock.** One step runs one instruction on each running core and advances
  virtual time by one cycle; `--cycles-per-us` sets how many cycles make a microsecond (default 80). Timers,
  the RTC and the PCF50605's clock run on that clock, so two runs with the same inputs are identical. When both
  cores sleep, time skips to the next scheduled event, unless a DMA channel is running.
- **A finger on the click wheel.** Bit 30 of the wheel status is set only while the wheel is touched; clicky
  always sets it. 3.1.1 counts turns only between two touched samples (see [Input](#input)).
- **Battery power by default.** clicky leaves the power pins unwired, which 3.1.1 reads as FireWire power.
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

The firmware's writes stay in memory. `--write-back` writes the sectors the firmware wrote into the `--disk`
file when the run ends, so the file becomes the player's disk after the run. `--save-disk <file>` writes the
whole disk to a new file instead and leaves `--disk` untouched.

On a blank disk, stock 3.1.1 draws the first-boot Language menu after 69,042,176 steps, 2.9 s of virtual time,
in about 2 s on an M-series Mac.

`--power` sets what the firmware sees on the pins Rockbox's `power-ipod.c` reads: `battery` (the default),
`firewire` (C2 low, B0 low for charging) or `usb` (D3 high, B0 low). On FireWire or USB power, 3.1.1 left alone
for about a minute of virtual time switches to the full-screen "Charging" battery. On battery it stays on its
menu.

## Input

`Board` has the click wheel and Hold switch: `set_button(Button, pressed)` for Select, Next, Previous, Play and
Menu, `touch_wheel(touched)`, `turn_wheel(clicks)` with 96 positions to a turn, and `set_hold(engaged)`, which
sets GPIO A5 and the wheel's status together. Each change raises the wheel's interrupt. `System::run_for_us`
runs for a span of virtual time, so a test can hold a button down. Scripted input from the command line is
ticket 0041's.

A turn of the wheel is a stroke: touch, move one position at a time, lift. 3.1.1's wheel code at `0x862dc`
takes the difference between two touched samples, wrapped into -72 to 72, and ignores differences above 35. While the threshold is 3, which it is after
each lift, it adds small differences to a dead-zone count. Once that count passes 3 it drops the threshold to
0 and discards the count, so the first four positions of a stroke do nothing and every later one counts. An
8-position stroke, one position every 10 ms, moves a list by about one row; `tests/menu.rs` uses 16 and 8.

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
testlib --tracks 100 --audio --out lib100-audio.img      # rainbos-4g/tools/testlib
RAINBOW_FIRMWARE=path/to/Firmware-4.3.1.1 RAINBOW_LIBRARY=lib100-audio.img cargo test --release
```

The unit tests need nothing. `tests/boot.rs` needs Apple's firmware, which is not in this repository; without
`RAINBOW_FIRMWARE` it is skipped. It boots to the first screen twice, checks that the traces and screens are
identical, and that the firmware made no access the emulator does not model.

`tests/menu.rs` also needs `RAINBOW_LIBRARY`, a 100-track image from rainbos-4g's `testlib` made with `--audio`,
and macOS's `fsck_msdos`. On board `0x00050013` on battery, it presses Select past the Language menu to the main
menu ("iPod": Music, Extras, Settings, Shuffle Songs, Backlight), opens Music, strokes the wheel down to Songs,
opens the song list, and starts its first song. It checks the highlighted row after each stroke, the hashes of
the main menu, Music, Songs and Now Playing screens, and that the I2S FIFO played at least three of the four seconds after
the press. It then writes the disk back to a copy of the image, checks that the copy equals the drive's image,
and that `fsck_msdos` finds a clean volume with more files than before: first boot adds `SysInfo`, `Contacts`,
`Calendars` and `Notes`. Each screen is saved under `target/tmp/menu`. It takes about 8 s.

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
| GPIO and its masked-write mirrors | `0x6000d000`, `0x6000d800` | Hold on A5; charging on B0, FireWire power on C2, USB power on D3 |
| PP controller | `0x70000000` | Chip ID `PP5020D` |
| Mono LCD bridge and HD66753 | `0x70003000` | |
| I2C with PCF50605 and WM8975 | `0x7000c000` | PCF50605 clock starts at 2026-01-01 00:00 UTC |
| Click wheel controller | `0x7000c100` | Five buttons, touch, 96 wheel positions, Hold |
| IDE controller and drive | `0xc3000000` | PIO and the controller's DMA engine; written sectors are tracked for write-back |
| APB DMA | `0x6000a000` | Four channels, flow control on request lines, end-of-block interrupt on line 26. Double buffering is not modelled |
| I2S output | `0x70002800` | A 16-slot FIFO that plays one frame per 1/44,100 s of virtual time and requests DMA. Frames are counted, not played |
| FireWire | `0xc6000000` | Registers only |
| AHB DMA, USB, PWM | | Registers that keep what is written. 3.1.1 only stops the AHB DMA channels |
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
rainbow-emu --firmware Firmware-4.3.1.1 --power firewire --steps 90000000 --trace ours.trace --quiet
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

Since E1, one more value differs: the wheel status that 3.1.1 reads once at `0x14964c` is `0x8000001a` here and
`0xc000001a` in clicky, because no finger is on the wheel.

Two runs of rainbow-emu produce byte-identical traces and screens. Boards `0x00050013` and `0x00050014` produce
identical traces up to the first screen: before then, 3.1.1 only checks that the revision's top half is 5.
