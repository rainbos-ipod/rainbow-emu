# rainbow-emu

An emulator for the iPod 4th generation with a black-and-white screen (PP5020, board revisions `0x00050013` and
`0x00050014`). It boots Apple's own firmware, RetailOS 3.1.1, and gives the same run, instruction for instruction,
every time. It also emulates the iPod mini 2nd generation (PP5022), which boots its RetailOS 1.4.1 with
`--model mini2g`, and the iPod 4G Color and Photo (PP5020 with a colour screen), which boot their RetailOS 1.2.1
with `--model color`; see [The mini 2G](#the-mini-2g) and [The 4G Color](#the-4g-color). It boots the iPod Video
5.5G's and 5G's RetailOS 1.3 to its menus with `--model video` and `--model video5g`, drawing through a model of
the Broadcom screen chip; see [The Video](#the-video). It boots the iPod 3G's RetailOS 2.3 on its older PP5002 with
`--model 3g`; see [The 3G](#the-3g). Use it to develop or study 4G firmware without an iPod: drive the click wheel from a script, take
screenshots, record the audio, read memory, plug in a USB cable, or debug with GDB.

rainbow-emu ships no Apple firmware. You download Apple's file yourself, as below.

## Quick start

You need a stable Rust toolchain.

```sh
cargo build --release
curl -O https://secure-appldnld.apple.com/iPod/SBML/osx/bundles/061-2691.20060912.ipDcw/iPod_4.3.1.1.ipsw
unzip iPod_4.3.1.1.ipsw Firmware-4.3.1.1
target/release/rainbow-emu --firmware Firmware-4.3.1.1 --until-screen --screenshot screen.png
```

`screen.png` shows the first-boot Language menu, about 2 seconds later on an M-series Mac. [Scripts](#scripts)
press buttons and turn the wheel; [Running](#running) covers disks with music on them.

rainbow-emu was written for [RainbOS](https://github.com/rainbos-ipod/rainbos-4g), whose tests boot in it, but it
needs nothing from RainbOS.

## What it emulates

The PP5020 and its devices follow [clicky](https://github.com/daniel5151/clicky), which is the reference for how
the hardware behaves. Where rainbow-emu departs from clicky:

- **The 4G mono**, both board revisions, **the mini 2G**, **the 4G Color**, **the Video 5.5G and 5G** and **the
  3G** (PP5002). The 4G mono is the default.
- **One thread and a cycle-counted clock.** One step runs one instruction on each running core and advances
  virtual time by one cycle; `--cycles-per-us` sets how many cycles make a microsecond (default 80). Timers, the
  RTC and the PCF50605's clock run on that clock, so two runs with the same inputs are identical. When both cores
  sleep, time skips to the next scheduled event, unless a DMA channel is running.
- **Battery power by default.** clicky leaves the power pins unwired, which 3.1.1 reads as FireWire power.
- **Testing features built in**, listed above.

The CPU is [`armv4t_emu`](https://github.com/daniel5151/armv4t_emu). [What is modelled](#what-is-modelled) lists
each device.

## Building

rainbow-emu needs a stable Rust toolchain.

```sh
cargo build --release
target/release/rainbow-emu --help
```

## Supplying the firmware

`--firmware` takes a firmware partition image: the `[hi]` volume that holds `osos`, not the `.ipsw`. Apple still
serves the 4G's last firmware, and the image is the `Firmware-4.3.1.1` file inside it:

```sh
curl -O https://secure-appldnld.apple.com/iPod/SBML/osx/bundles/061-2691.20060912.ipDcw/iPod_4.3.1.1.ipsw
unzip iPod_4.3.1.1.ipsw Firmware-4.3.1.1
```

A copy of the firmware partition read from your own player works too. Keep these files out of any repository:
they are Apple's.

## Running

```sh
target/release/rainbow-emu --firmware Firmware-4.3.1.1 --until-screen --quiet-steps 200000 --screenshot screen.png
```

On a blank disk, stock 3.1.1 draws the first-boot Language menu after 69,042,176 steps, 2.9 s of virtual time,
in about 2 s on an M-series Mac. `--until-screen` stops once the LCD has drawn a screen and gone quiet.

Without `--disk` the drive is a blank 64 MiB image held in memory (`--blank-disk-mib` sets the size). `--disk`
loads a raw disk image, also held in memory: the firmware's writes stay there. `--write-back` writes the sectors
the firmware wrote into the `--disk` file when the run ends, and `--save-disk <file>` writes the whole disk to a
new file instead. A 3.1.1 disk with music on it needs an iTunes database; the RainbOS firmware repository's
[`tools/testlib`](https://github.com/rainbos-ipod/rainbos-4g/tree/main/tools/testlib) generates disk images with a synthetic library of any size.

| Option | What it sets |
|---|---|
| `--model 4g\|mini2g\|color\|video\|video5g\|3g` | Which iPod (default `4g`, the 4G mono); see [The mini 2G](#the-mini-2g), [The 4G Color](#the-4g-color), [The Video](#the-video) and [The 3G](#the-3g) |
| `--board 0x50013\|0x50014` | The board revision the boot loader reports (default `0x50014`; `0x70000` with `--model mini2g`, `0x60000` with `--model color`, `0x30001` with `--model 3g`) |
| `--policy-flags <n>` | The `PolicyFlags` word at `sysinfo + 0x138`, which 3.1.1 reads at `0x799e8`: bit 0 caps the volume at 216 of 256, as on players sold in the EU. Without it the word is RAM's fill, `0x2d2d2d2d`, so 3.1.1 runs as an EU player; `--policy-flags 0` runs it as most players |
| `--power battery\|firewire\|usb` | What the firmware sees on the power pins (default `battery`). On FireWire or USB power, 3.1.1 left alone for about a minute of virtual time shows the full-screen "Charging" battery. `usb` is a charger; to plug into a computer, see [USB](#usb) |
| `--disk-kind hdd\|flash` | What the drive reports in IDENTIFY. `hdd` is the stock Toshiba MK2004GAL (rotation rate not reported); `flash` is an iFlash SD adapter (non-rotating). Both report the same geometry and capacity |
| `--steps <n>`, `--until <addr>` | Where the run stops |
| `--trace <file>` | Writes every device access, one `core pc access address value mode` line each |

Any access to a device the emulator does not model is reported once, unless `--quiet`, and reads as 0.

## Screenshots

`--screenshot <file>` saves the LCD as a PNG when the run ends, and a script's `screenshot <name>` saves it at
that point. The PNG holds the LCD controller's display RAM in four greys, 168 pixels wide, a little more than
the 160 by 128 the screen shows. On the mini 2G it holds the 138 by 110 pixels the mini's screen shows. On the 4G
Color it is the 220 by 176 panel in colour, 8 bits for each of red, green and blue.

## Scripts

`--script <file> --out <dir>` runs a script headless. The run writes `run.log` and the script's screenshots and
recordings into `<dir>`. The same script, firmware, disk and options give a byte-identical directory every time.
With a script, `--steps` is unlimited unless given.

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
| `down <button>`, `up <button>` | Presses or releases a button and leaves it so; `down` before any `wait` holds it from reset (see [The click wheel](#the-click-wheel)) |
| `turn <n> [<per event> [<time>]]` | Turns the wheel `n` positions, one every 10 ms; negative is anticlockwise. `turn 96 4 8ms` moves four positions at once every 8 ms, as a fast spin on the player reports several positions in one packet |
| `hold-switch on\|off` | Sets the Hold switch |
| `usb plug\|unplug` | Plugs the player into a computer's USB port, or unplugs it; see [USB](#usb) |
| `run-until <addr>` | Runs until either core is about to execute at `<addr>` |
| `screenshot <name>` | Saves the LCD as a PNG in the output directory |
| `record <name> [<headphone name>]` | Starts recording what the I2S output plays, for a WAV in the output directory; with a second name, also what the headphones get (see [Recording the audio output](#recording-the-audio-output)) |
| `record-stop` | Writes the recording to its WAV and stops it. A recording still going when the script ends is written then |
| `codec-log <name>` | Writes every codec register write since reset to a file in the output directory |
| `probe-define <name> <addr> w8\|w16\|w32` | Names a memory location |
| `probe <name>` | Writes the probe's value to `run.log` |
| `probe-at <addr> <name>` | From here on, writes the probe's value each time `<addr>` is about to execute |
| `log <text>` | Writes a line to `run.log` |
| `serial <hex bytes>` | 3G only: queues raw bytes for the dock serial port to receive |
| `iap <mode> <command> [params]` | 3G only: queues one Apple accessory protocol packet, adding `ff 55`, the length and the checksum |
| `serial-log` | 3G only: writes the bytes the iPod sent on the dock serial port since the last `serial-log` to `run.log` |
| `gdb <port>` | Waits for GDB on `127.0.0.1:<port>`; the script goes on when GDB detaches |

Each `run.log` line starts with the step count and the virtual time. A failing command ends the run, and the log
ends with its line number and the error.

`scripts/library-songs.txt` records free heap around the database import and opens Music > Songs.
`scripts/tone.txt` plays the first song of a tone library and records 3 s of it.

### The click wheel

The wheel has 96 positions to a turn. As in clicky, it always reports a finger on it. 3.1.1's wheel code
(`0x862dc`) has a dead zone that, with the finger always down, applies once after boot: the first four positions
do nothing, and from then on every five positions move a list by one row. `turn 14` moves two rows from the top
of a fresh boot's first list, and `turn 5` one more.

The wheel reports a change of a button, the wheel or Hold only after the firmware has set the controller up, and
its status packets give the buttons as of the last such change, as the player does. A button held steadily from
the reset never reaches 3.1.1's held-buttons word at `0x10419c6c` until some button changes; the firmware sees it
by sending command `0x8000023a`, whose reply holds the buttons held now in bits 16 to 20.

## Probes

A probe is a named memory location whose value a script writes to `run.log`. `probe-define` names one by its
physical address and width; `heap`, 3.1.1's free heap at `0x103ca088`, is built in. `probe` writes the value now,
and `probe-at` writes it each time a core is about to execute an address, without stopping the run.

Addresses in `run-until`, `probe-at` and breakpoints match the address a core executes at, or the same physical
address after the core's memory controller. 3.1.1 runs its code through the controller's alias of SDRAM at
address 0, so code at `0xd31b4` is also reached by `0x100d31b4`, its SDRAM address. Probe addresses are physical.

On a 100-track library, free heap is 27,247,000 bytes when the database parse driver starts, 26,804,368 after the
import, and 1,882,144 at 10 s, once the menus are up.

## Recording the audio output

`--wav <file>` writes every frame the I2S output played, from reset to the end of the run, as a 16-bit stereo
PCM WAV. A script's `record <name>` and `record-stop` write the frames played between them. Both work in the same
run.

The file holds exactly the samples the firmware wrote into the FIFO and the FIFO played, in order: nothing is
added for an underrun or for time the output is off, and nothing is dropped except a sample written to a full
FIFO, which clicky drops too. The FIFO plays at the rate the codec is set to, 44,100 Hz unless the WM8975's R8 sets
another (see below), and the header's rate is the one most of the file's frames played at; frames that played at
another rate play too fast or too slow in it. Each FIFO word is one frame in the packed 16-bit format 3.1.1 selects,
low half left and high half right. At the first-boot volume, samples arrive exactly as the track holds them.

```sh
testlib --tracks 100 --tone 441 --out tone441.img
rainbow-emu --firmware Firmware-4.3.1.1 --disk tone441.img --board 0x50013 \
    --script scripts/tone.txt --out runs/tone --wav runs/tone/whole.wav
```

Stock 3.1.1 plays testlib's 1-second WAV tracks sample for sample, but stops each 1,152 frames short of its end
and plays about 2,000 to 4,000 frames of silence between tracks.

The recording is taken at the FIFO, before the codec, so it does not change with the volume: 3.1.1 sets the volume
as the codec's analog headphone gain. The headphone recording shows it. `--headphone-wav <file>`, or a second name
after `record`, writes the same frames as a 32-bit float stereo WAV, each sample as a fraction of full scale times
the headphone gain it played at: 1.0 is full scale at 0 dB, and the codec's top, +6 dB, makes it 2.0. Both codecs
keep the gain in R2 for the left and R3 for the right (`LOUT1VOL` and `ROUT1VOL` on the 4G mono's WM8975, `LHPVOL`
and `RHPVOL` on the mini 2G's WM8711), bits 0 to 6, in 1 dB steps with `0x79` at 0 dB and mute below `0x30`, as
Wolfson's register descriptions give them. They differ in bit 8. On the WM8975 it is the update bit: a write without
it waits in the codec's latch, and one with it sets both channels. On the WM8711 every write applies at once, and bit
8, `LRHPBOTH` or `RLHPBOTH`, writes the same gain to the other channel too. Either codec starts at 0 dB and R15
resets it there. A change takes effect from the next frame the FIFO plays: the zero-cross bit, bit 7, is not
modelled, nor is anything else about the codec's analog side, such as its power, its tone controls or the line out.

`--codec-log <file>`, or a script's `codec-log <name>`, writes every codec register write since reset, one a line:
the virtual time in microseconds, the register and the 9-bit value.

On the WM8975 the sample rate is modelled too: R8's values in USB mode from a 24 MHz clock halved, which Rockbox's
`wm8975.h` names `WM8975_USB24_*`, set the rate the FIFO plays at, from 8 kHz to 96 kHz; another value leaves it, and
R15 sets it back to 44.1 kHz. 3.1.1 converts every file to 44.1 kHz and writes only `0x63`, 44.1 kHz. 1.2.1 on the
4G Color sends a 22.05 kHz file to the FIFO as it is and writes `0x77`, 22.05 kHz, so the file plays for its own
length (ticket 0264). The other codecs' rates are not modelled; their FIFOs play at 44.1 kHz.

```text
13604490 R02 0x058
13604494 R03 0x1d8
```

Stock 3.1.1 first writes the headphone gain when a song starts to play: the left, then the right with the update
and zero-cross bits. At the first-boot volume that is `0x58`, -33 dB.

## USB

A script's `usb plug`, or `System::set_usb(true)`, plugs the player into a computer: GPIO D3 goes high, the
battery charges (B0 low), and the ARC USB controller at `0xc5000000` reports VBUS. Once the firmware runs the
controller, the computer waits 100 ms, resets the bus and enumerates the device on endpoint 0 as macOS does, one
step a millisecond: the device descriptor (64 bytes, then 18), SET_ADDRESS 1, the configuration (9 bytes, then
255) and SET_CONFIGURATION 1. Bulk endpoints stay primed with no traffic: no SCSI command ever arrives.
`usb unplug` takes the cable out. Each step the computer takes is a `usb:` line in `run.log`, with the bytes each
IN transfer sent.

Stock 3.1.1 answers as Apple's disk-mode device, `05ac:1203`, a USB 2.0 mass-storage device with bulk endpoints
0x82 and 0x01. It shows "Do not disconnect.", stops the music and unmounts the data volume. Unplugged, it goes
back to the main menu.

```text
usb plug
wait 5s
screenshot do-not-disconnect.png
usb unplug
```

## GDB

`--gdb <port>` waits for GDB at reset, and the run ends when GDB detaches. A script's `gdb <port>` waits at that
point instead. The CPU is thread 1 and the COP thread 2. Breakpoints, write, read and access watchpoints, and
single steps work. Memory reads and writes go through the thread's memory controller and reach RAM only.

The two cores run in lockstep, so the other core runs while one steps or continues; scheduler locking is accepted
but has no effect. While GDB is attached, a script's `probe-at` points still write to `run.log` without stopping
GDB, so the log is the same whether or not GDB attached. Ctrl-C in GDB interrupts the run.

```sh
rainbow-emu --firmware Firmware-4.3.1.1 --disk lib100-audio.img --gdb 9001
arm-none-eabi-gdb -ex 'target remote :9001' -ex 'break *0x100d31b4' -ex continue
```

macOS's lldb connects, sets breakpoints and continues, but does not read the register description, so it shows
no registers. Use GDB.

## The Rust library

Tests can drive the player directly. `System::new(&Config, firmware, disk)` builds one; `run_for_us` runs for a
span of virtual time; `board.set_button`, `board.turn_wheel` and `board.set_hold` are the click wheel and Hold
switch; `screenshot_png` is the screen. `add_breakpoint`, `add_watchpoint` and their `remove_` pairs make `run`
and `step` return `Stop::Breakpoint` before an instruction and `Stop::Watchpoint` after an access. A stop can fall
between the two cores' instructions in a step, and the next call finishes the step, so a run with stops executes
the same instructions as one without. `runner::Runner` runs a parsed script, as the command line does.

Two examples build on it:

- `examples/pc_count.rs` counts how often instructions at chosen addresses execute. `probe-at` suits a few hits;
  this suits millions. Give image offsets (`0xb6930`), not `0x100b6930`.

  ```sh
  cargo run --release --example pc_count -- --firmware Firmware-4.3.1.1 --disk lib100.img \
      --pc 0xb68c0 --pc 0xb6930 --steps 120000000 --dump-disk after.img
  ```

- `examples/break_log.rs` drives the player through a list of steps and prints the registers, and optionally
  memory, each time a breakpoint hits once armed. It can also write memory before boot (`poke`, `load`), write a
  word when an address hits (`--set`) and log writes to a word (`--watch`). Its header lists the steps.

  ```sh
  cargo run --release --example break_log -- --firmware Firmware-4.3.1.1 --disk lib100.img \
      --break 0x95228 --mem r8:0:2 --do wait:10000 --do press:select --do press:select --do turn:9 \
      --do arm --do press:select --do wait:1500
  ```

## Tests

```sh
cargo test
```

The unit tests need nothing. The tests in `tests/` run Apple's firmware and skip unless the variables they need are
set. A skipped test still reports `ok`, and prints a line `SKIPPED: <test> needs ...` naming each missing variable.
Set `RAINBOW_REQUIRE_INPUTS=1` to make a missing input fail the test instead, naming the variable. The test profile
builds at opt-level 3 with overflow checks on, so plain `cargo test` is fast enough and catches arithmetic overflow
that `--release` hides.

| Variable | What it points at |
|---|---|
| `RAINBOW_FIRMWARE` | Your own `Firmware-4.3.1.1`; see [Supplying the firmware](#supplying-the-firmware) |
| `RAINBOW_LIBRARY` | A disk image made with `testlib --tracks 100 --audio` |
| `RAINBOW_TONE_LIBRARY` | A disk image made with `testlib --tracks 100 --tone 441` |
| `RAINBOW_MINI2G_FIRMWARE` | Your own `Firmware-7.2.6.1`; see [The mini 2G](#the-mini-2g) |
| `RAINBOW_COLOR_FIRMWARE` | Your own `Firmware-11.4.2.1`; see [The 4G Color](#the-4g-color) |
| `RAINBOW_VIDEO_FIRMWARE` | Your own `Firmware-25.6.3`; see [The Video](#the-video) |
| `RAINBOW_VIDEO5G_FIRMWARE` | Your own `Firmware-13.6.3` (or `Firmware-20.6.3`, the same file); see [The Video](#the-video) |
| `RAINBOW_3G_FIRMWARE` | Your own `Firmware-2.2.3`; see [The 3G](#the-3g) |

```sh
testlib --tracks 100 --audio --out lib100-audio.img
testlib --tracks 100 --tone 441 --out tone441.img
RAINBOW_REQUIRE_INPUTS=1 RAINBOW_FIRMWARE=Firmware-4.3.1.1 \
    RAINBOW_LIBRARY=lib100-audio.img RAINBOW_TONE_LIBRARY=tone441.img \
    RAINBOW_MINI2G_FIRMWARE=Firmware-7.2.6.1 RAINBOW_COLOR_FIRMWARE=Firmware-11.4.2.1 \
    RAINBOW_VIDEO_FIRMWARE=Firmware-25.6.3 RAINBOW_VIDEO5G_FIRMWARE=Firmware-13.6.3 \
    RAINBOW_3G_FIRMWARE=Firmware-2.2.3 cargo test
```

- `tests/boot.rs` (firmware) boots to the first screen twice and checks that the traces and screens are identical
  and that the firmware made no access the emulator does not model.
- `tests/script.rs` (firmware, library) runs `scripts/library-songs.txt` twice, checks that the two output
  directories are byte-identical, that the run stopped at the parse driver, and that free heap falls during the
  import and again after it.
- `tests/menu.rs` (firmware, library) presses Select past the Language menu, opens Music, turns to Songs and plays
  the first song, checking the highlighted row after each turn, the hashes of four screens and that audio played.
  It then writes the disk back and checks the volume with macOS's `fsck_msdos`; without it, the test skips. Each
  screen is saved under `target/tmp/menu`.
- `tests/wav.rs` (firmware, tone library) runs `scripts/tone.txt` twice with `--wav`, checks that both runs wrote
  identical files, and that the first track is 441 Hz in both channels with a peak of 16,384 (-6.02 dBFS, the
  level testlib writes). A third run checks the codec log's headphone gain writes and that the headphone
  recording is the tone at that gain.
- `tests/mini.rs` (mini 2G firmware) boots 1.4.1 to its Language menu, checks that screenshots are 138 by 110,
  presses Select to the main menu, turns to Settings, opens it and goes back with Menu, checking the highlighted
  row and the hashes of four screens, saved under `target/tmp/mini`. With the tone library too, it plays the first
  song and checks the I2S recording as `tests/wav.rs` does.
- `tests/color.rs` (4G Color firmware) boots 1.2.1 to its Language menu, checks that screenshots are 220 by 176
  in colour, presses Select to the main menu, turns to Extras, opens it and goes back with Menu, checking the blue
  highlighted row and the hashes of four screens, saved under `target/tmp/color`. With the tone library too, it
  plays the first song and checks the I2S recording as `tests/wav.rs` does, then plays the library again with every
  song's WAV made 1 s at 22.05 kHz and checks that the first song plays for its own second and records at 22.05 kHz.
- `tests/video.rs` (5.5G firmware, 5G firmware) boots 1.3 on each board on a blank disk in its block size to the
  Language menu, checks that the BCM2722's program was started, that 1.3 made two surfaces and showed one, and that
  screenshots are 320 by 240 in colour, then presses Select to the main menu, turns to Extras, opens it and goes
  back with Menu, checking the blue highlighted row, the hashes of four screens (the same on both boards) and that
  1.3 made no access the emulator does not model. With the tone library too, it fits the library to each board
  with `rainbow_emu::disk::for_video`, plays the first song, checks the I2S recording as `tests/wav.rs` does and
  checks the WM8758's headphone gain. Screens are saved under `target/tmp/video`, `video-5g` and their `-tone`
  folders.

- `tests/g3.rs` (3G firmware) boots 2.3 on a disk with its firmware partition and an empty FAT32 volume to the
  Language menu, checks that screenshots are 160 by 128, presses Select to the main menu, turns the touch wheel to
  Settings, opens it and goes back with Menu, checks that Hold keeps the wheel from moving the list, and checks the
  highlighted row, the hashes of four screens (saved under `target/tmp/3g`) and that 2.3 made no access the
  emulator does not model. With the tone library too, it starts Shuffle Songs and checks the I2S recording as
  `tests/wav.rs` does.

The firmware tests take about 50 s together on an M-series Mac, the Video's four about 25 s more and the 3G's two
about 12 s.

## The mini 2G

`--model mini2g` makes the board an iPod mini 2nd generation. Its restore image is `iPod_7.1.4.1.ipsw`, and the
firmware partition image inside it is `Firmware-7.2.6.1`, RetailOS 1.4.1:

```sh
curl -O https://secure-appldnld.apple.com/iPod/SBML/osx/bundles/061-2690.20060912.PdMin/iPod_7.1.4.1.ipsw
unzip iPod_7.1.4.1.ipsw Firmware-7.2.6.1
target/release/rainbow-emu --model mini2g --firmware Firmware-7.2.6.1 --until-screen --quiet-steps 200000 \
    --screenshot mini.png
```

On a blank disk 1.4.1 draws the first-boot Language menu after 60,645,376 steps, 2.8 s of virtual time. Select
then opens the main menu, titled "iPod mini". Scripts, the wheel, disks made with testlib, `--wav`, the headphone
recording, the codec log and GDB work as on the 4G mono. 1.4.1 mutes the headphones at boot and writes the volume to
R2 alone with bit 8 set, for both channels. The mini differs from the 4G mono in:

| | 4G mono | mini 2G |
|---|---|---|
| Chip ID at `0x70000000` | `PP5020D` | `PP5022C` |
| Fast RAM | 96 KiB | 128 KiB |
| `'IsyS'` tag | `0x40017f18` | `0x4001ff18`: RetailOS looks there when the chip ID's second digit is `2` |
| Board revision | `0x5xxxx` | `0x7xxxx`: 1.4.1 asks for a reset otherwise |
| Codec on I2C `0x1a` | WM8975 | WM8711 (Rockbox's `ipodmini2g.h`), keeping what is written and modelling the headphone gain |
| Screenshots | 168 by 128 | 138 by 110 |

The PP5022's bits 22 and 30 of `0x7000003c` are a handshake: 1.4.1's reset path sets bit 22 and waits for bit 30
before it resets the chip, and the emulator answers at once. Three registers 1.4.1 sets have no known effect and
keep what is written: the cache controller's `+0x10` and `+0x14` and the device controller's `+0x48`. Both models
share the mono LCD bridge and HD66753, the click wheel, the drive, the I2S output and the rest. The mini's screen
shows rows 0 to 109 of the controller and the 138 columns 1.4.1 draws in.

## The 4G Color

`--model color` makes the board an iPod 4G Color, which is also the iPod photo: Apple's `iPod_11.1.2.1.ipsw`
(Color) and `iPod_5.1.2.1.ipsw` (Photo) hold the same firmware partition image, `Firmware-11.4.2.1` and
`Firmware-5.4.2.1`, RetailOS 1.2.1:

```sh
curl -O https://secure-appldnld.apple.com/iPod/SBML/osx/bundles/061-2694.20060912.ipDcD/iPod_11.1.2.1.ipsw
unzip iPod_11.1.2.1.ipsw Firmware-11.4.2.1
target/release/rainbow-emu --model color --firmware Firmware-11.4.2.1 --until-screen --quiet-steps 2000000 \
    --screenshot color.png
```

On a blank disk 1.2.1 has drawn the first-boot Language menu by 89,669,632 steps, 6.6 s of virtual time. Select
then opens the main menu, titled "iPod". Scripts, the wheel, disks made with testlib, `--wav`, the headphone
recording, the codec log and GDB work as on the 4G mono. The Color has the same PP5020, 96 KiB of fast RAM, `'IsyS'`
tag and WM8975 as the 4G mono. It differs in:

| | 4G mono | 4G Color |
|---|---|---|
| Board revision | `0x5xxxx` | `0x6xxxx`: 1.2.1 asks for a reset otherwise. `0x60000` is the Color, `0x60004` the Photo (Rockbox) |
| Screen | Mono LCD bridge at `0x70003000`, HD66753 | Colour LCD bridge at `0x70008a00`, 220 by 176, 16 bits a pixel |
| GPIO A0 | | The LCD's frame signal |
| Screenshots | 168 by 128, four greys | 220 by 176, colour |

How 1.2.1 draws a frame. It sets the controller's window through the bridge's port (`+0x0c`), two 16-bit words
with top byte `0x80` for each register: `0x13` to `0x16` bound the controller's lines, which run down the panel
from its right edge, and `0x12` to `0x15` the pixels within a line. It writes the block's length in bytes less
one to the low half of the block config register (`+0x24`), points APB DMA channel 0 at the frame and at the
block data port (`+0x100`) on request line 11, and sets bit 29 of the block control register (`+0x20`). Then it
waits. A thread (`0x1a4e8c`) that wakes on every change of GPIO A0 starts the channel, with its interrupt, when a
block is waiting. The channel's end-of-block interrupt on line 26 then releases the next block. A full frame is
77,440 bytes, more than a block holds, so it goes as two blocks of 65,472 and 11,968 bytes. Pixels are RGB565
with their two bytes swapped.

The bridge requests DMA on line 11 while a block wants data, and clears bit 29 once it has the whole block. The
frame signal is a 60 Hz square wave: what drives GPIO A0 on the board, and how fast, is a guess that only has to
make 1.2.1 start its blocks. Of the two controller types Rockbox knows, only type 0, which 1.2.1 uses with
revision `0x60000`, is modelled. 1.2.1 also addresses an I2C device at `0x2a` now and then; the emulator has
none there, the firmware gets no acknowledgement and carries on, and the run reports the access as unmodelled.

## The Video

`--model video` makes the board an iPod Video 5.5G and `--model video5g` a 5G: a PP5022 whose screen is driven by a
Broadcom BCM2722. Both run RetailOS 1.3. The 5.5G's restore image is `iPod_25.1.3.ipsw`, holding `Firmware-25.6.3`;
the 5G's are `iPod_13.1.3.ipsw` and `iPod_20.1.3.ipsw`, holding the same file as `Firmware-13.6.3` and
`Firmware-20.6.3`. The two files hold the same `osos` code, laid out for 2048-byte and 512-byte sectors:

```sh
curl -O https://secure-appldnld.apple.com/iPod/SBML/osx/bundles/061-2967.20080313.Cnvkg/iPod_25.1.3.ipsw
unzip iPod_25.1.3.ipsw Firmware-25.6.3
target/release/rainbow-emu --model video --firmware Firmware-25.6.3 --until-screen --screenshot video.png
unzip iPod_13.1.3.ipsw Firmware-13.6.3
target/release/rainbow-emu --model video5g --firmware Firmware-13.6.3 --until-screen --screenshot video5g.png
```

1.3 reads its `rsrc` image, which holds its fonts and the BCM2722's program `vmcs.bin`, from the firmware partition
on the disk, after it has mounted the data partition. Without `--disk`, the emulator therefore builds the disk a
restored Windows-formatted Video holds (`src/disk.rs`): an MBR, the firmware image at block 63 and an empty FAT32
volume, 256 MiB in all, in 2048-byte blocks on the 5.5G and 512-byte ones on the 5G. On a blank disk 1.3 never
reads `rsrc` and asks for a reset at 0.249 s, when its display server finds no screen.

1.3 picks the block size from the board revision: the function at `0x2657c8` gives 4 sectors a block on
generation `0xb` at revision `0x11` and up, and 1 below. Firmware-13.6.3 on a 512-byte disk at revision `0xb0011`
asks for a reset at 0.248 s, and so does Firmware-25.6.3 on a 2048-byte disk at `0xb0005` or `0xb0010`. The
emulator warns when the firmware's layout and the board's block size differ.

`--disk` takes a disk made for the 4G, such as a testlib library, on either Video. A firmware partition without a
firmware header gets `--firmware`. On the 5G the disk is used as it is. On the 5.5G a disk in 512-byte blocks is
rebuilt in memory in 2048-byte ones: the MBR counts 2048-byte blocks, the firmware partition is at block 63, and
the FAT32 volume is re-laid in 2048-byte sectors with the same clusters, FATs and files, which needs clusters of
2048 bytes or more (testlib's are 4 KiB). `--write-back` then refuses, since the sectors no longer match the file;
`--save-disk` writes the rebuilt disk.

On a blank disk 1.3 draws the first-boot Language menu, in colour, 3.4 s of virtual time after reset;
`--until-screen` stops after about 263 million steps, 10 to 14 s on an M-series Mac. Select opens the main menu,
titled "iPod", and the wheel and buttons move through the menus as on the other models. On a testlib tone library
Music > Songs plays, and `--wav`, the headphone recording and the codec log work. Pressing Select plays a quiet
click through the I2S output (peaks of about 12) before the song. After writing to the data volume 1.3 leaves
FSInfo's free cluster count at 0 on both boards, which `fsck_msdos` reports as a warning. The 5G and the 5.5G draw
the same screens.

The codec is a WM8758 on I2C `0x1a` (Rockbox's `ipodvideo.h`). As on the other codecs only the headphone gain is
modelled: `LOUT1VOL` (R52) and `ROUT1VOL` (R53), bits 0 to 5 in 1 dB steps with `0x39` at 0 dB, bit 6 mute and bit
8, `HPVU`, which applies both channels' latched gains, as Wolfson's datasheet gives them. The codec log names the
registers in hex, so they appear as `R34` and `R35`. 1.3 sets `0x19`, -32 dB, at the first-boot volume, the
right channel with `HPVU`. The headphone recording counts gain in the WM8975's steps, `0x40` above the WM8758's.

A block at `0x7000c300` keeps what is written. 1.3 steps a level from 0 to 32 through it, one step a call
(`0x266200`: `0x7f` goes up, 1 down), so it may be the backlight's brightness; its only read is a busy bit, which
reads clear.

| | mini 2G | Video 5.5G and 5G |
|---|---|---|
| Image base in the firmware file | `0x200` | `0x800` on the 5.5G: its disk has 2048-byte blocks. The loader takes the base whose bytes sum to the image's checksum. `0x200` on the 5G |
| `sysinfo` | Board revision at `+0x128` | Also the SDRAM base at `+0x7c`, the board revision at `+0x84` and the RAM size at `+0xe0`, which 1.3 reads |
| Board revision | `0x7xxxx` | `0xb0011` and up on the 5.5G (default `0xb0011`, a retail 5.5G's), below on the 5G (default `0xb0005`, a 5G's, from iPod5.5Firm's `re/search-5g.md`) |
| GPIO A3 | | High. 1.3 treats it as the PCF50605's interrupt line: low before a clock listener exists, it resets the player |
| Power pins | C2 FireWire, D3 USB | L3 low FireWire, L4 high USB (Rockbox's `power-ipod.c`), as well as C2 and D3 |
| Screen | Mono LCD bridge, 138 by 110 | BCM2722 at `0x30000000`, 320 by 240 RGB565; screenshots in colour |
| DMA controller at `0x60008000` | Registers only | Modelled: 1.3 moves `vmcs.bin` and every frame to the BCM2722 with it |
| Codec on I2C `0x1a` | WM8711 | WM8758 |
| SDRAM | 32 MiB | 32 MiB; 60 and 80 GB players have 64 MiB, which is not modelled |

### The BCM2722

`src/devices/bcm2722.rs` models the chip at its host port and at the protocol 1.3 speaks over it; it does not run
the VideoCore program 1.3 uploads. The port is eight 16-bit registers `0x10000` apart: data, write address, read
address and control, twice. Addresses auto-increment, and 1.3 writes them as two halfwords.

1.3's start-up, read from its uploader at `0x287698`: it writes eight bootstrap bytes to both control registers,
`vmcs.bin` (201,376 bytes) to chip address 0 through DMA, zero to `0x1f8`, `0xc0000000` to `0x10000c00` and waits
for bit 0 there, then writes `0xa5a50002` to `0x10000400`, which starts the program, and waits for `0x1f8` to turn
non-zero. 2 ms after that write the model answers as the program would: `0x1f8` reads 1 and `0x1fc` the address of
a channel directory. The directory has eight slots; each used slot points at a record with a service tag and two
rings, host to chip and chip to host, with their read and write pointers. A message is a 16-byte header
(`0xf1a55a1f`, a sequence number, an opcode, the payload length) and its payload padded to 16 bytes. When 1.3
moves a ring's write pointer, the model reads the messages and puts a reply on the other ring at once.

Two services are offered. Tag 1 takes general commands as text (1.3 sends `set_vll_dir`,
`power_management set_policy manual 27`, `display_control` and `pm_set_policy min` before its first screen) and
answers each with an empty reply. Tag 2 is the display. 1.3 also looks for a tag 7 service, which is not
identified; with or without it, 1.3 draws the same first screen, so it is left out. On the display, opcode 8 makes a surface (1.3 makes two, 320 by 240 with a
640-byte pitch) and answers a handle and a chip address, where 1.3 then uploads its pixels; opcode 1 starts an
update; opcode 3 shows a surface (word 3 of its payload); opcode 2 ends the update, and the model copies the shown
surface to the panel. The panel is what screenshots show. The command interface the boot loader and Rockbox use,
a frame at `0xe0000` and command 0 at `0x1f8` started by writing `0x31` to the control register, also reaches the
panel.

What is our choice rather than read from 1.3: where the directory and rings live, the ring sizes, the handle
values, the chip addresses of surfaces, the 2 ms start-up time and the answers' contents beyond the words 1.3 reads.
The layout of the channels follows siggifly/ipod-emulator's research notes, checked against 1.3's readers at
`0x2882c0`, `0x2883d4` and `0x2872fc`. The DMA controller at `0x60008000` has the PP5020 DMA registers Rockbox
names (command, status, RAM and peripheral addresses), two channels of which 1.3's driver at `0x1da160` builds,
and four of which its start-up code at `0x1244` stops; its
status clears on read and it interrupts on line 27. A block moves when it is done, one microsecond per 32 bytes
after it starts.

## The 3G

`--model 3g` makes the board an iPod 3rd generation: a PP5002, the chip before the PP5020, with a 160 by 128 mono
screen, a touch wheel and touch buttons. Its restore image is `iPod_2.2.3.ipsw`, holding `Firmware-2.2.3`,
RetailOS 2.3:

```sh
curl -O https://secure-appldnld.apple.com/iPod/SBML/osx/bundles/061-2687.20060912.IPwdC/iPod_2.2.3.ipsw
unzip iPod_2.2.3.ipsw Firmware-2.2.3
target/release/rainbow-emu --model 3g --firmware Firmware-2.2.3 --until-screen --quiet-steps 200000 \
    --screenshot 3g.png
```

2.3 draws its first-boot Language menu after 84,922,368 steps, 1.06 s of virtual time. Select opens the main menu,
titled "iPod", with Music, Extras, Settings, Shuffle Songs and Backlight. Scripts, the wheel, Hold, disks made with
testlib, `--wav`, the codec log and GDB work as on the 4G mono; USB does not (see below). 2.3 reads testlib's
database: Shuffle Songs plays a tone library's songs, and the I2S recording holds the tone. `examples/pc_trail.rs`
prints the last PCs each core ran before a stop, which is how most of the board below was found.

**The disk.** 2.3 reads the partition table and does not get to a screen without one. Without `--disk` the emulator
builds the disk a restored Windows-formatted 3G holds, as for the 5G (`src/disk.rs`): an MBR, the firmware image
at block 63 and an empty FAT32 volume, 128 MiB in all, in 512-byte blocks.

**The loader.** The firmware file is format version 2: an image's data starts at its `devOffset`, with no leading
block, and `osos` loads at `0x28000000`. Both cores start at its first word, `b 0x188`. The reset code works out
where it runs from the PC, copies a stub to `0x40010000` that maps logical 0 to SDRAM (`0x3b00` to `0xf000f008`,
`0x28003f84` to `0xf000f00c`) and jumps to `0x23c`, where each core tells itself apart by its ID. 2.3 finds
`sysinfo` through the same `'IsyS'` record at `0x40017f18` as 3.1.1, and asks for a reset with revision `0`,
`0x10000` or `0x20000`; Rockbox's `0x3xxxx` boots.

**The board.** `src/board/pp5002.rs` routes the PP5002's addresses and `src/devices/pp5002.rs` holds the blocks the
PP5020 does not have. Names are Rockbox's `pp5002.h` (R); behaviour is what 2.3 was seen to need (V):

| Block | Address | Notes |
|---|---|---|
| SDRAM | `0x28000000`, 32 MiB | Repeats up to `0x2fffffff`: 2.3 reads its start-up table through `0x2cxxxxxx` |
| Fast RAM | `0x40000000`, 96 KiB | |
| Memory controller | `0xf000f000` | The PP5020's, with four windows and the cache mask and operation at `+0xf020` and `+0xf024` |
| CPU ID | `0xc4000000` | `0x55555555` on the CPU, `0xaaaaaaaa` on the COP |
| Mailbox | `0xc8004000` | The PP5020's. A write to the CPU's queue interrupts it on line 18, where 2.3's dispatcher reads the queue |
| GPIO | `0xcf000000` | Four ports; the interrupt registers are status, enable, level, clear. A: Next, Select, Play, Previous, Menu, Hold (all active low) and the wheel's two quadrature bits. C4 low is FireWire power. D6 is the I2S word clock, 44.1 kHz |
| Interrupt controller | `0xcf001000` | The PP5020's first bank. Modelled sources: IDE 1, I2S 5, timers 11 and 12, GPIO 14, mailbox 18 |
| Timers, microsecond counter | `0xcf001100` | The PP5020's |
| System registers | `0xcf004000` | Keep what is written. `PP_VER4` to `PP_VER1` read "PP5002D ", which picks 2.3's fast RAM overlays and clock set-up; the 3G's real part is assumed |
| Processor control | `0xcf004050` | `PROC_STAT`, `CPU_CTL`, `COP_CTL`: 0xca sleeps a core until an interrupt or a write of 0xce |
| Device control | `0xcf005000` | Keeps what is written; bit 2 of `DEV_RS` resets. The clocks start as Rockbox's 24 MHz set-up: 2.3 divides by `PLL_DIV` |
| LCD bridge and HD66753 | `0xc0001000` | The PP5020's. 2.3 draws in columns 0 to 159 and rows 0 to 127, which screenshots keep |
| I2S output | `0xc0002400` | A 16-slot FIFO, one sample a slot in the high half of the word, at 44.1 kHz; the interrupt when at most a quarter full, which 2.3 takes as a FIQ on the COP |
| IDE controller and drive | `0xc0003000` | The PP5020's, with `IDE_CFG_STATUS` at `+0x24`: bit 6 always set, bit 4 the drive's interrupt. SET MULTIPLE MODE ends with an interrupt, which 2.3 waits for |
| Serial ports | `0xc0006000`, `0xc0006040` | 16550-style. Their clock is 24 MHz going by the boot ROM's table of divisors, not by a measurement. 2.3 clicks the piezo by writing `0xaa` to the second while the transmitter is empty, so each byte takes ten bit times |
| I2C with PCF50605 and WM8731 | `0xc0008000` | The PP5020's controller with `+0x20` to `+0x3c` kept. The WM8731 is the WM8711 model |
| FireWire link | `0x30000000` | Byte registers a half-word apart. A PHY register read finishes at once with 0, as with no cable |

**The touch wheel.** `turn` steps are quadrature steps, 96 a turn; each reaches the pins on its own, 6 ms apart, so
2.3 sees every one. 2.3 moves a row every six steps while the wheel keeps moving, and needed eight for the first row
after a pause in `tests/g3.rs`.

**The dock serial port.** The first serial port is the dock connector's, run by 2.3's `SerialAccsryMgr` task
(`osos+0x13b600`) at divisor 18, 8N1, on interrupt 4. `serial` and `iap` hand it bytes to receive, all ready at
once, and `serial-log` shows what 2.3 answered. Mode 4 works end to end: after `iap 00 01 04` the screen shows "OK to
disconnect.", and `iap 04 00 12` is answered `ff 55 05 04 00 13 01 02 e1`, iPod type 1.2, as the iPodLinux wiki
reports for a 3G.

**Not modelled, or not known.** USB (2.3 has the address of a USB block at `0xc0005000` but did not touch it in
these runs, and `usb plug` does nothing on the 3G), the FireWire bus, the piezo's sound, the codec's effect on the sound, the cache. The clock register at `0xc0002400` keeps what
is written and does not change the rate. At about 14 s, after the disk spins down, 2.3 reads `0xa841e5fc` once
from its kernel (`0xba0`) with an object number of `0x2a000051`; why is not known. The PP5002's real version
string, revision and clock values need a player.

## What is modelled

| Block | Address | Notes |
|---|---|---|
| SDRAM | `0x10000000`, 32 MiB | Repeats every 32 MiB, cached and uncached (`0x9xxxxxxx`) |
| Fast RAM | `0x40000000`, 96 KiB | 128 KiB on the mini 2G and the Video |
| Memory controller | `0xf000f000` | Per core: the eight remapping windows and cache registers. Cache contents are not modelled |
| CPU ID, mailbox, processor control | `0x60000000`, `0x60001000`, `0x60007000` | Sleep, timed waits and wake on interrupt. A mailbox set or a queue write interrupts; a clear does not |
| Interrupt controller | `0x60004000` | Both banks, IRQ and FIQ, per core |
| Timers, microsecond counter, RTC | `0x60005000` | |
| Device and cache controllers, exception vectors | `0x60006000`, `0x6000c000`, `0x6000f000` | |
| GPIO and its masked-write mirrors | `0x6000d000`, `0x6000d800` | Hold on A5; charging on B0, FireWire power on C2, USB power on D3; on the 4G Color, the LCD's frame signal on A0; on the Video, the PMU's interrupt on A3 and power on L3 and L4 |
| PP controller | `0x70000000` | Chip ID `PP5020D`, or `PP5022C` on the mini 2G and the Video |
| Mono LCD bridge and HD66753 | `0x70003000` | |
| Colour LCD bridge and its controller | `0x70008a00` | 4G Color only: the port, the block registers and the block data port fed by APB DMA on request line 11; type 0 window registers |
| I2C with PCF50605 and WM8975 (WM8711 on the mini 2G, WM8758 on the Video) | `0x7000c000` | The PCF50605's clock starts at 2026-01-01 00:00 UTC. A word written at `0x0c` carries up to four bytes, as RetailOS packs them. Of either codec only the headphone gain, and the WM8975's sample rate, is modelled; every register write is logged |
| Click wheel controller | `0x7000c100` | Five buttons, 96 wheel positions, Hold. Always touched, as in clicky |
| Video block at `0x7000c300` | `0x7000c300` | The Video only: keeps what is written; see [The Video](#the-video) |
| IDE controller and drive | `0xc3000000` | PIO and the controller's DMA engine. As ATA has it, no interrupt before a write's first block, none in a DMA write until it ends, and none after a PIO read's last block. Written sectors are tracked for write-back |
| APB DMA | `0x6000a000` | Four channels, flow control on request lines, end-of-block interrupt on line 26. Double buffering is not modelled. Request line 11 is the 4G Color's LCD bridge; on the other models it reads as asserted, as in clicky |
| I2S output | `0x70002800` | A 16-slot FIFO that plays one frame a sample period of virtual time, at the WM8975's rate (44.1 kHz by default), and requests DMA |
| FireWire | `0xc6000000` | Registers only |
| USB controller | `0xc5000000` | VBUS, a bus reset and a computer's enumeration on endpoint 0. USB interrupt on line 20 |
| AHB DMA | `0x60008000` | On the Video, four channels from RAM to a fixed peripheral address and back, interrupt on line 27; elsewhere registers that keep what is written |
| BCM2722 | `0x30000000` | The Video only; see [The BCM2722](#the-bcm2722) |
| PWM | | Registers that keep what is written |
| Flash ROM | `0x00000000` | The two words RetailOS reads, as clicky's simulated mode answers them |

The 3G's PP5002 has its own map; see [The 3G](#the-3g).

The boot ROM and Apple's flash loader are not emulated. `src/hle.rs` does what the loader leaves behind: it copies
`osos` to SDRAM, starts both cores at its entry point in supervisor mode, writes the `sysinfo` record at
`0x4000ff18` with the board revision at `+0x128`, and enables GPIO A5. 3.1.1 finds `sysinfo` through a two-word
record at `0x40017f18`, the tag `'IsyS'` then the pointer, and reboots without the tag; clicky as published
writes only the pointer, so it does not boot 3.1.1. On the mini 2G and the Video the record is at `0x4001ff18`.

## References

These were the references for how the hardware behaves:

- [clicky](https://github.com/daniel5151/clicky), Daniel Prilik's iPod emulator, the reference for the PP5020 and
  its devices. An early comparison of device-access traces found the two agree up
  to the first screen, apart from clicky's timers following the host's clock.
- [Rockbox](https://www.rockbox.org/), as a hardware reference: the power pins in
  `power-ipod.c`, the wheel's positions in `button-clickwheel.c`, the I2S FIFO's sample layout in the PP502x audio
  driver, and the hardware revisions on its
  [IpodHardwareInfo](https://www.rockbox.org/wiki/IpodHardwareInfo) page.
- [iPodLinux](http://www.ipodlinux.org/Firmware.html)'s description of the firmware partition format, and the
  registers iPodLinux touches.
- Daniel Stenberg's notes on the PortalPlayer
  [memory controller](https://daniel.haxx.se/sansa/memory_controller.txt), as clicky implements them.
- The ATA command set, for the drive's interrupts in PIO and DMA transfers.
- For the Video: Rockbox's `lcd-video.c` for the BCM2722's host port and command interface, and
  [siggifly/ipod-emulator](https://github.com/siggifly/ipod-emulator)'s research notes (CC BY-SA 4.0) for the
  `sysinfo` fields, the DMA controller at `0x60008000` and the layout of the BCM2722's channels. No code was taken
  from it.

The crates it uses are [`armv4t_emu`](https://github.com/daniel5151/armv4t_emu), the CPU, and
[`gdbstub`](https://github.com/daniel5151/gdbstub) with `gdbstub_arch`, the GDB server.

## Thanks

RainbOS is inspired by [RepriseOS](https://github.com/RepriseOS), which brings patched firmware and extensions to the
iPod Classic 6th generation. We wanted the same for the 4th generation mono. Thanks to the RepriseOS developers.

## Licence

GPL-3.0. See [LICENSE](LICENSE).
