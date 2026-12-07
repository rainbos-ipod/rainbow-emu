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
- **Battery power by default.** clicky leaves the power pins unwired, which 3.1.1 reads as FireWire power.
- **Testing features built in**: headless scripts with timed input, screenshots and memory probes, a GDB
  server, a device-access trace, and stopping when a screen has been drawn.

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

`--power usb` is USB power with no computer on the cable, as from a charger. To plug the player into a computer,
use a script's `usb plug`, under [USB](#usb).

`--disk-kind` sets what the drive reports in its IDENTIFY reply, so firmware that tells flash adapters from hard
disks can be tested both ways. `hdd`, the default, reports the stock 4G's Toshiba MK2004GAL: model
`TOSHIBA MK2004GAL`, firmware revision `JC102A`, and word 217, the rotation rate, as 0 (not reported, as 2004
drives do). `flash` reports an iFlash adapter as the development player does: model `iFlash SD`, firmware
revision `iFlash85`, and word 217 as 1 (non-rotating). Both report the same geometry and capacity. In Rust tests,
set `Config::disk_kind`.

```sh
rainbow-emu --firmware Firmware-4.3.1.1 --disk lib100-audio.img --disk-kind flash \
    --script scripts/library-songs.txt --out runs/songs-flash
```

## USB

`usb plug` in a script, or `System::set_usb(true)`, plugs the player into a computer: GPIO D3 goes high, the
battery charges (B0 low), and the PP5020's ARC USB controller at `0xc5000000` reports VBUS in OTGSC. Once the
firmware runs the controller, the computer waits 100 ms, resets the bus and enumerates the device on endpoint 0 as
macOS does, one step a millisecond: the device descriptor (64 bytes, then 18), SET_ADDRESS 1, the configuration
(9 bytes, then 255) and SET_CONFIGURATION 1. Setup packets go into endpoint 0's queue head at
ENDPOINTLISTADDR + 0x28, and each transfer the firmware primes completes through its transfer descriptors in RAM.
Bulk endpoints stay primed with no traffic: no SCSI command ever arrives. `usb unplug` takes the cable out. Each
step the computer takes is a `usb:` line in `run.log`, with the bytes each IN transfer sent.

Stock 3.1.1 serves USB itself, as Apple's disk-mode device: it answers `05ac:1203`, a USB 2.0 mass-storage device
(class 8, SCSI, bulk-only) with bulk endpoints 0x82 and 0x01, shows "Do not disconnect." with a no-entry sign,
stops the music, and calls `0xbb7fc` in the interface task, which unmounts the data volume and retries every
millisecond while any file on it is open. Past that wait, at `0xbb854`, the sign goes and the disk is the
computer's. Unplugged, it goes back to the main menu. RainbOS's `core/test_usb.py` checks this path with every
extension (ticket 0117).

```text
usb plug
wait 5s
screenshot do-not-disconnect.png
usb unplug
```

## Input

`Board` has the click wheel and Hold switch: `set_button(Button, pressed)` for Select, Next, Previous, Play and
Menu, `turn_wheel(clicks)` with 96 positions to a turn, and `set_hold(engaged)`, which
sets GPIO A5 and the wheel's status together. Each change raises the wheel's interrupt. `System::run_for_us`
runs for a span of virtual time, so a test can hold a button down. Scripted input from the command line is
ticket 0041's.

Bit 30 of the wheel status means a finger is on the wheel. As in clicky, it is always set: the real wheel
reports no position unless it is touched, so any turn of the emulated wheel implies a finger on it. It can be
cleared between turns later if a test needs that.

3.1.1's wheel code at `0x862dc` takes the difference between two touched samples, wrapped into -72 to 72, and
ignores differences above 35. While its threshold is 3, which it is after any untouched sample and at boot, it
adds small differences to a dead-zone count. Once that count passes 3 it drops the threshold to 0 and discards
the count. With bit 30 always set, that dead zone happens once after boot: the first four positions do nothing,
and from then on every five positions, one every 10 ms, move a list by one row. `tests/menu.rs` turns 14
positions to move two rows from the top, then 5 for one more.

## Scripts

`--script <file> --out <dir>` runs a script headless. The run writes `run.log` and the script's screenshots into
`<dir>`. The same script, firmware, disk and options give a byte-identical directory every time. With a script,
`--steps` is unlimited unless given. `scripts/library-songs.txt` is an example: it records free heap around the
database import and opens Music > Songs.

```sh
rainbow-emu --firmware Firmware-4.3.1.1 --disk lib100-audio.img --board 0x50013 \
    --script scripts/library-songs.txt --out runs/songs
```

A script has one command per line, and `#` starts a comment. Every command runs on virtual time.

| Command | What it does |
|---|---|
| `wait <time>` | Runs for a span of virtual time: `250us`, `500ms`, `10s` |
| `run-cycles <n>` | Runs for `n` cycles |
| `press <button>` | Holds `select`, `menu`, `play`, `next` or `previous` for 100 ms, then releases it |
| `hold <button> <time>` | Holds a button for a span of time |
| `down <button>`, `up <button>` | Presses or releases a button and leaves it so; `down` before any `wait` holds it from reset |
| `turn <n>` | Turns the wheel `n` positions, one every 10 ms; negative is anticlockwise |
| `hold-switch on\|off` | Sets the Hold switch |
| `usb plug\|unplug` | Plugs the player into a computer's USB port, or unplugs it; see [USB](#usb) |
| `run-until <addr>` | Runs until either core is about to execute at `<addr>` |
| `screenshot <name>` | Saves the LCD as a PNG in the output directory |
| `record <name>` | Starts recording what the I2S output plays, for a WAV in the output directory |
| `record-stop` | Writes the recording to its WAV and stops it. A recording still going when the script ends is written then |
| `probe-define <name> <addr> w8\|w16\|w32` | Names a memory location. `heap`, free heap at `0x103ca088`, is built in |
| `probe <name>` | Writes the probe's value to `run.log` |
| `probe-at <addr> <name>` | From here on, writes the probe's value each time `<addr>` is about to execute |
| `log <text>` | Writes a line to `run.log` |
| `gdb <port>` | Waits for GDB on `127.0.0.1:<port>`; the script goes on when GDB detaches |

Each `run.log` line starts with the step count and the virtual time. A failing command ends the run, and the log
ends with its line number and the error.

Addresses in `run-until`, `probe-at` and breakpoints match the address a core executes at, or the same physical
address after the core's memory controller. 3.1.1 runs its code through the controller's alias of SDRAM at address
0, so the database parse driver executes at `0xd31b4`, and `0x100d31b4`, its SDRAM address in the research notes,
stops there too. Probe addresses are physical.

## Recording the audio output

`--wav <file>` writes every frame the I2S output played, from reset to the end of the run, to `<file>` as a
16-bit stereo PCM WAV. A script's `record <name>` and `record-stop` write the frames played between them. Both
work with a script at once. The file holds exactly the samples the firmware wrote into the FIFO and the FIFO
played, in order: nothing is added for an underrun or for time the output is off, and nothing is dropped except
a sample written to a full FIFO, which clicky drops too. The header's rate is 44,100 Hz, the rate the FIFO plays at;
the WM8975's rate registers are not modelled. Each FIFO word is one frame in the packed 16-bit format 3.1.1
selects (FIFO format 7 in the I2S control register), and the file takes the low half as left and the high half
as right, as Rockbox's PP502x driver does. At the first-boot volume, the samples arrive exactly as the track
holds them; whether other volumes scale them in the FIFO is not yet checked.

```sh
testlib --tracks 100 --tone 441 --out tone441.img      # rainbos-4g/tools/testlib
rainbow-emu --firmware Firmware-4.3.1.1 --disk tone441.img --board 0x50013 \
    --script scripts/tone.txt --out runs/tone --wav runs/tone/whole.wav
```

`scripts/tone.txt` plays the first song of a tone library and records 3 s to `tone.wav`. Stock 3.1.1 plays
testlib's 1-second WAV tracks sample for sample, but stops each 1,152 frames short of its end and plays about
2,000 to 4,000 frames of silence between tracks.

On a 100-track library, free heap is 27,247,000 bytes when the parse driver starts, 26,804,368 after the import,
and 1,882,144 at 10 s, once the menus are up.

## GDB

`--gdb <port>` waits for GDB at reset, and the run ends when GDB detaches. A script's `gdb <port>` waits at that
point instead. The CPU is thread 1 and the COP thread 2. Breakpoints, write, read and access watchpoints, and
single steps work. Memory reads and writes go through the thread's memory controller and reach RAM only.

The two cores run in lockstep, so the other core runs while one steps or continues; scheduler locking is accepted
but has no effect. While GDB is attached, a script's `probe-at` points still record to `run.log` without stopping
GDB, so the log is the same whether or not GDB attached. Ctrl-C in GDB interrupts the run.

```sh
rainbow-emu --firmware Firmware-4.3.1.1 --disk lib100-audio.img --gdb 9001
arm-none-eabi-gdb -ex 'target remote :9001' -ex 'break *0x100d31b4' -ex continue
```

Checked 2026-12-03 with a raw protocol client: a breakpoint at `0x100d31b4` stops the CPU at `0xd31b4` after
7,797,505 steps, single steps advance one instruction, and a write watchpoint on `0x103ca088` stops at
`0xd8608`. macOS's lldb connects, sets breakpoints and continues, but does not read the register description, so
it shows no registers. Use GDB.

The same breakpoints and watchpoints are on `System` for Rust tests: `add_breakpoint`, `add_watchpoint`, and
their `remove_` pairs. `run` and `step` return `Stop::Breakpoint` before the instruction and
`Stop::Watchpoint` after the access. A stop can fall between the two cores' instructions in a step, and the next
call finishes the step, so a run with stops executes the same instructions as one without.

## Counting instructions

`examples/pc_count.rs` counts how often instructions at chosen addresses execute. A script's `probe-at` writes a
log line each time instead, which suits a few hits; `pc_count` suits millions. The addresses are matched as
executed, so they are image offsets: `0xb6930`, not `0x100b6930`.

```sh
cargo run --release --example pc_count -- --firmware Firmware-4.3.1.1 --disk lib100.img \
    --pc 0xb68c0 --pc 0xb6930 --steps 120000000 --dump-disk after.img
```

`--dump-disk` writes the disk as the firmware left it. Ticket 0042 uses `0xb68c0` (the importer reads an `mhit`
header) and `0xb6930` (it accepts the track) to check that stock 3.1.1 imports a generated library.

## Tracing a path with breakpoints

`examples/break_log.rs` drives the player through a list of steps and prints the registers each time a breakpoint
hits. Breakpoints count only after the `arm` step, so the boot and navigation before it are not logged. Ticket 0044
used it to trace a Music menu selection from the click wheel to the action's bytecode.

```sh
cargo run --release --example break_log -- --firmware Firmware-4.3.1.1 --disk e1.img \
    --break 0x95228 --mem r8:0:2 --do wait:10000 --do press:select --do press:select --do turn:9 \
    --do arm --do press:select --do wait:1500
```

Steps are `wait:<ms>`, `press:<button>`, `hold:<button>:<ms>`, `turn:<clicks>`, `arm`, `disarm`, `poke:<addr>:<hex bytes>`,
`load:<addr>:<file>`, which writes a file such as a linked stub into memory, `shot:<file.png>`, which saves the
screen at that point of the run, `usb:plug` and `usb:unplug`, and `peek:<addr>:<words>`, which prints words of RAM. Ticket 0045 used `load` and
`poke` at step 0 to put a linked stub and its hooks in place before boot.
`--mem reg:offset:words` also prints memory at a register at each hit; it reads RAM only, so addresses in the
image alias print as dashes. `--set <pc>:<reg>:<offset>:<value>[:<reg>:<match>]` writes a word at a register
plus an offset when `<pc>` hits, optionally only while another register holds a value. `--watch <addr>` logs each
write to the word at a physical address once armed, with the core, PC, LR and the word written; ticket 0087 used it
to find who reset the audio counters. `--shot` saves the screen at the end.

## Tests

```sh
testlib --tracks 100 --audio --out lib100-audio.img      # rainbos-4g/tools/testlib
testlib --tracks 100 --tone 441 --out tone441.img
RAINBOW_FIRMWARE=path/to/Firmware-4.3.1.1 RAINBOW_LIBRARY=lib100-audio.img RAINBOW_TONE_LIBRARY=tone441.img \
    cargo test --release
```

The unit tests need nothing. `tests/boot.rs` needs Apple's firmware, which is not in this repository; without
`RAINBOW_FIRMWARE` it is skipped. It boots to the first screen twice, checks that the traces and screens are
identical, and that the firmware made no access the emulator does not model.

`tests/script.rs` runs `scripts/library-songs.txt` twice through the same `Runner` the command line uses, checks
that the two output directories are byte-identical, that the run stopped at the parse driver, and that free heap
falls during the import and again after it. It needs `RAINBOW_LIBRARY` as below and takes about 8 s.

`tests/wav.rs` needs `RAINBOW_TONE_LIBRARY`, an image made with `testlib --tracks 100 --tone 441`. It runs
`scripts/tone.txt` twice through the command line with `--wav`, checks that both runs wrote byte-identical
`tone.wav` and `--wav` files, that the script's recording is the end of the `--wav` one, and that the first
track holds 396 rising zero crossings in 39,600 frames (441 Hz), the same in both channels, with a peak of 16,384
(-6.02 dBFS, the level testlib writes) and the matching RMS. It takes about 17 s.

`tests/menu.rs` also needs `RAINBOW_LIBRARY`, a 100-track image from rainbos-4g's `testlib` made with `--audio`,
and macOS's `fsck_msdos`. On board `0x00050013` on battery, it presses Select past the Language menu to the main
menu ("iPod": Music, Extras, Settings, Shuffle Songs, Backlight), opens Music, turns the wheel down to Songs,
opens the song list, and starts its first song. It checks the highlighted row after each turn, the hashes of
the main menu, Music, Songs and Now Playing screens, and that the I2S FIFO played at least three of the four seconds after
the press. It then writes the disk back to a copy of the image, checks that the copy equals the drive's image,
and that `fsck_msdos` finds a clean volume with more files than before: first boot adds `SysInfo`, `Contacts`,
`Calendars` and `Notes`. Each screen is saved under `target/tmp/menu`. It takes about 8 s.

`tools/first_song_decoder.py` boots stock 3.1.1 at boot waits from 10 to 20 s on a disk made with
`testlib --tracks 100 --audio --covers --late-album`, plays Rainbow Test's first song, presses Next six times, and
fails if the first song's decoder (`0x156b48`) never opens or a Next takes more than 0.5 s to change the song. Before
the drive stopped interrupting after a PIO read's last block, boot waits of 14 to 15 and 17.5 to 18.5 s stalled
(ticket 0106). It takes about 3 minutes with `-j 2`.

## What is modelled

| Block | Address | Notes |
|---|---|---|
| SDRAM | `0x10000000`, 32 MiB | Repeats every 32 MiB, cached and uncached (`0x9xxxxxxx`) |
| Fast RAM | `0x40000000`, 96 KiB | |
| Memory controller | `0xf000f000` | Per core: the eight remapping windows and cache registers. Cache contents are not modelled |
| CPU ID, mailbox, processor control | `0x60000000`, `0x60001000`, `0x60007000` | Sleep, timed waits and wake on interrupt. A mailbox set or a queue write interrupts; a clear does not |
| Interrupt controller | `0x60004000` | Both banks, IRQ and FIQ, per core |
| Timers, microsecond counter, RTC | `0x60005000` | |
| Device and cache controllers, exception vectors | `0x60006000`, `0x6000c000`, `0x6000f000` | |
| GPIO and its masked-write mirrors | `0x6000d000`, `0x6000d800` | Hold on A5; charging on B0, FireWire power on C2, USB power on D3 |
| PP controller | `0x70000000` | Chip ID `PP5020D` |
| Mono LCD bridge and HD66753 | `0x70003000` | |
| I2C with PCF50605 and WM8975 | `0x7000c000` | PCF50605 clock starts at 2026-01-01 00:00 UTC |
| Click wheel controller | `0x7000c100` | Five buttons, 96 wheel positions, Hold. Always touched, as in clicky |
| IDE controller and drive | `0xc3000000` | PIO and the controller's DMA engine; as ATA has it, no interrupt before a write's first block, none in a DMA write until it ends, and none after a PIO read's last block; written sectors are tracked for write-back |
| APB DMA | `0x6000a000` | Four channels, flow control on request lines, end-of-block interrupt on line 26. Double buffering is not modelled |
| I2S output | `0x70002800` | A 16-slot FIFO that plays one frame per 1/44,100 s of virtual time and requests DMA. Frames are counted, and recorded for `--wav` and `record` |
| FireWire | `0xc6000000` | Registers only |
| USB controller | `0xc5000000` | VBUS, a bus reset and a computer's enumeration on endpoint 0; see [USB](#usb). USB interrupt on line 20 |
| AHB DMA, PWM | | Registers that keep what is written. 3.1.1 only stops the AHB DMA channels |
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
- **The drive's identity.** IDENTIFY returned "rainbow-emu disk" and its own serial number at the time, where clicky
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
