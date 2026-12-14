# Running other iPods' stock firmware in rainbow-emu

Ticket 0180 asked what it takes to boot the stock firmware of the iPod mini 2G, the 4G Color, the Video and the 3G
to a main menu in rainbow-emu, which today models only the 4G mono. This note records one spike per model: what the
stock image does in rainbow-emu unchanged, how far it gets with small changes, where it stops and why, and what is
missing. It then weighs siggifly/ipod-emulator for the Video and ends with sizes and an order.

Marks: **V** means we checked it against Apple's image, our run or the code named. **R** means a source reports it
and we did not check it. Addresses in Apple's code are offsets in that model's `osos`.

## Summary

| Model | Image (inside the `.ipsw`) | Unchanged rainbow-emu | With spike changes | Rough size to a usable target |
| --- | --- | --- | --- | --- |
| mini 2G | `Firmware-7.2.6.1` (1.4.1) | Copies data past 96 KiB of fast RAM and runs into unmapped memory | Language menu at 2.8 s of virtual time, then the main menu; the wheel and Select work | 2 to 4 days |
| 4G Color | `Firmware-11.4.2.1` (1.2.1) | Resets after 1,988,251 steps (hardware revision check) | With a guessed colour LCD bridge: the first 186 of 220 columns of the Language menu at 3.1 s, then the screen stops updating | 1 to 2 weeks |
| Video (5.5G) | `Firmware-25.6.3` (1.3) | Reads the wrong bytes as `osos` (image base) and never starts | Gets through start-up into the RTOS, then asks for a reset at 0.135 s; the BCM2722 is never touched | 2 to 3 months |
| 3G | `Firmware-2.2.3` (2.2.3) | Refused: "firmware format version 2 is not supported" | Loads at `0x28000000`, then falls into unmapped memory within Apple's first 60 instructions | 4 to 8 weeks |

Recommended order: mini 2G, then 4G Color, then Video, then 3G. The reasons are under [Order](#order).

## The spike branch

The spike changes are on branch `spike-0180` of this repository (commit `116ff01`), checked out at
`/tmp/rainbos-0180/emu`. They are spike code, not for `main`: several values are guesses that only had to get the
run further. The branch adds:

- `--model 4g|color|mini2g|video|3g` (`board::Model`), which picks the fast RAM size, the chip ID string, the
  `'IsyS'` tag address, the firmware file's image base, the colour LCD bridge, the Video's `sysinfo` fields and the
  PP5002's SDRAM address.
- `src/devices/lcd2.rs`, a colour LCD bridge at `0x70008a00` for the 4G Color, and `ApbDma::spike_kick`.
- `examples/spike_dump.rs`, which runs a model for a number of steps and writes fast RAM and SDRAM to files, with
  `SPIKE_TRAIL`, `SPIKE_HEAD`, `SPIKE_STOP`, `SPIKE_LOGPC` and `SPIKE_BOARD` to log PCs and registers.

With `--model 4g` the branch boots 3.1.1 exactly as `main` does: the first screen after 69,033,984 steps, and
`cargo test --release` with `RAINBOW_FIRMWARE` set passes (V).

The images come from Apple's restore images in `~/ipod-research/<model>/stock/`:

| Model | Restore image | SHA-256 of the `.ipsw` |
| --- | --- | --- |
| mini 2G | `iPod_7.1.4.1.ipsw` | `8811a6c77cd478c1051c1a3de0aef26b2f341abdd76ae040a046c49d6a949ae9` |
| Video | `iPod_25.1.3.ipsw` | `840b2480ad5b692c098cb772c3d2bf8f58bf37557788782b596ac01c27ecdc32` |
| 4G Color | `iPod_11.1.2.1.ipsw` | `d8d566b7038b59cbcb07b41875eb3fe2ddb2f53cc6bff18dd18584a39c706349` |
| 3G | `iPod_2.2.3.ipsw` (also linked as `iPod_2.2.2.3.ipsw`) | `bec081f2bacd4099dcfc533048a6844c8fafb50197c60d9d7ef95075cf2c6e92` |

Each image's directory, from our own parse of the `[hi]` volume (V):

| Image | Format version | `osos` dev offset, length | `osos` load address | Other entries |
| --- | --- | --- | --- | --- |
| 4G mono `Firmware-4.3.1.1` | 3 | `0x4400`, `0x356f14` | `0x10000000` | `aupd` |
| mini 2G `Firmware-7.2.6.1` | 3 | `0x4400`, `0x33ec40` | `0x10000000` | `aupd` |
| 4G Color `Firmware-11.4.2.1` | 3 | `0x4400`, `0x523514` | `0x10000000` | `aupd` |
| Video `Firmware-25.6.3` | 3 | `0x4800`, `0x736000` | `0x10000000` | `rsrc` (`0x500800` bytes), `aupd` |
| 3G `Firmware-2.2.3` | 2 | `0x4400`, `0x346368` | `0x28000000` | `aupd` |

## mini 2G

**Unchanged.** Apple's start-up code copies data into fast RAM up to at least `0x4001cd44` (the copy loop at
`0x20a58`), past the PP5020's 96 KiB. rainbow-emu drops those writes, and the CPU later runs off the end of fast
RAM into unmapped memory (V).

**What the spike changed and what each change showed** (all V, from the runs and the disassembly):

1. Fast RAM of 128 KiB. The copy lands and the run goes on.
2. Apple's code in fast RAM sets bit 22 of `0x7000003c` and waits for bit 30 (`0x40000468` to `0x40000480`). The
   spike sets bit 30 once bit 22 is set. What the register is was not checked.
3. The chip ID at `0x70000000` reads `"PP5022C "` instead of `"PP5020D "`. The function at `0x5fc` tests the ID's
   second digit for `'2'`; when it matches, the function at `0x944` looks for the `'IsyS'` tag at `0x4001ff18`
   instead of `0x40017f18`. The 4G mono's 3.1.1 has the same test (`0x10fa60`), so Apple's code for the two chips
   is shared.
4. The hardware revision must have `7` in its top half: the function at `0x105bd8` checks `rev >> 16 == 7`, and with
   `0x50014` the firmware asks for a reset after 2,009,926 steps. With `--board 0x70000` it boots. Rockbox lists
   `0x70000` for the mini 2G (R).

**Where it gets to.** The Language menu after 60,645,376 steps, 2.8 s of virtual time, 1.9 s on an M-series Mac.
A script that turns the wheel 14 positions and presses Select twice reaches the main menu, titled "iPod mini" (V).
The mono LCD bridge at `0x70003000` with the HD66753 model draws the mini's screen unchanged, and the click wheel at
`0x7000c100` works unchanged.

**Since then.** Ticket 0207 turned the spike into `--model mini2g` on `main`; the README's "The mini 2G" section
describes it. One correction to item 2 above: with the right revision, 1.4.1 never touches bits 22 and 30 of
`0x7000003c` on its way to the menus. The wait is on its reset path in fast RAM (`0x4000046c` to `0x4000048c`), which
the spike reached while the revision was still `0x50014` (V).

**What was missing** (all done in 0207 except the codec's effect on the sound):

- A real model for `0x7000003c`, and three registers the run reports as unmodelled: cache controller `+0x10` and
  `+0x14`, and device controller `+0x48` (V).
- Cropping the screenshot: it shows the controller's 168-pixel-wide RAM, and the mini's screen is 138 by 110 (R,
  Rockbox).
- Audio: not tried. The mini 2G's codec and its I2C address are not checked.
- For 0171's chip question: the 1.4.1 build needs more than 96 KiB of fast RAM, so it cannot run on a PP5020 as
  rainbow-emu models it. That supports the PP5022 (V for the fast RAM need, R for the part number).

**Size.** 2 to 4 days: turn `--model` into a clean board description, model the PP5022 differences properly, add a
boot test and a menu test like `tests/boot.rs` and `tests/menu.rs`, crop the screenshot, then audio.

## 4G Color

**Unchanged.** The firmware asks for a reset after 1,988,251 steps: like the mini's, it checks the hardware
revision. With `--board 0x60000` or `0x60004` (Rockbox's values for the Color and Photo, R) it runs for 400 million
steps, 556 s of virtual time, and draws nothing. Its screen goes through registers at `0x70008a00`, which rainbow-emu
does not map (V). It also addresses an I2C device at 7-bit address `0x2a` that the 4G mono does not have (V; what
the device is was not checked).

The chip is the same PP5020 as the mono: 96 KiB of fast RAM is enough, the chip ID test passes as `"PP5020D "`, and
no other start-up difference showed up (V).

**The colour LCD bridge.** Rockbox's `pp5020.h` names the registers (R): `LCD2_PORT` at `+0x0c` for controller
commands, `LCD2_BLOCK_CTRL` at `+0x20`, `LCD2_BLOCK_CONFIG` at `+0x24` and `LCD2_BLOCK_DATA` at `+0x100`. Apple's
1.2.1 uses them differently from Rockbox (V, from the trace):

- It writes the controller's window through the port as 16-bit command and data words: registers `0x12`, `0x13`,
  `0x15` and `0x16` (top 0, bottom 175, horizontal 0 and 219). Rockbox calls this the "type 0" controller (R).
- It configures APB DMA channel 0 to move `0xffc0` bytes from a frame buffer at `0x11fa3000` to `0x70008b00`, flow
  controlled on request line 11, without setting the channel's enable bit. Then it sets bit 29 of `LCD2_BLOCK_CTRL`
  (`0x350000c0`) and waits.
- Before its first screen it enables interrupt lines 13, 26 and 27, which the mono's 3.1.1 does not enable before
  its first screen (V). Line 39 is a software line: its handler clears the forced bit (`0x6000411c`). Line 63 is
  routed to FIQ.

The spike's bridge starts every configured channel on request line 11 when bit 29 is set, and places pixels in a
220 by 176 RGB565 frame column by column from the right edge. With that, the Language menu appears after 90 million
steps, 3.1 s of virtual time. Only the first block arrives: `0xffc0` bytes are 32,736 pixels, 186 columns of 176.
The firmware then waits for the end of the block and the screen never updates again, so the wheel could not be
checked. Three guesses at the end-of-block event failed:

- an interrupt on line 39: a storm, because the handler treats it as a software interrupt;
- an interrupt on line 63: a FIQ storm, and the FIQ dispatcher at `0x15f0d4` does not touch the bridge;
- the DMA channel's end-of-block interrupt on line 26: the firmware re-initialises its DMA channels in a loop.

**What is missing.**

- The bridge's end-of-block signal, and how the DMA channel gets enabled on the real chip. Apple's LCD driver around
  `0x14cf30` to `0x14d070` and its DMA driver around `0x14aed0`, `0x198878` to `0x198cc4` and `0x1b83bc` are where
  to read it.
- Both controller types. Rockbox picks type 0 or type 1 from the hardware revision and GPIO A (R); the type 1
  controller takes 8-bit halves and different window registers.
- A colour screenshot. The spike converts to grey to reuse the PNG writer.
- The I2C device at `0x2a`, and audio (not tried).

**Size.** 1 to 2 weeks, most of it reading Apple's LCD and DMA drivers to model the block transfer properly.

**Since then.** Ticket 0233 added `--model color` on `main`; the README's "The 4G Color" section describes it.
1.2.1 boots to its Language menu and main menu, the wheel and buttons work, screenshots are in colour, and a song
plays through the I2S output (V). Reading Apple's drivers corrected the spike's picture (all V, from the image and
runs):

- Nothing was missing at the end of a block. The firmware never started the first block: 1.2.1 sets up channel 0
  and bit 29 of `LCD2_BLOCK_CTRL`, sets a flag (`0x195fc8`) and waits. A thread at `0x1a4e8c` waits for a change on
  GPIO A0 (its GPIO handler flips the pin's interrupt level each time, so both edges count), and when the flag is
  set it starts the channel through `0x1a3220` and the DMA object's method at `0x1c20f4`, which sets bits 30 and 31
  of the channel's command register and puts the channel on the list that line 26's handler (`0x15465c`) walks.
  The spike's kick started the channel behind the firmware's back, so the channel was on no list, and line 26's
  handler took the interrupt as spurious and re-initialised every channel: the loop it saw.
- After that, the existing APB DMA model is right: the channel's end-of-block status bit 30 and interrupt line 26,
  which is an FIQ on 1.2.1 (priority bits 26 and 27 set). Line 26's handler calls the channel's callback
  (`0x154738`) and forces line 39, whose handler (`0x170f58`, then `0x17864c`) runs the completion and releases
  the next block. Line 27's handler (`0x1545fc`) serves the other list and forces line 13.
- The emulator drives GPIO A0 with a 60 Hz square wave. That A0 is the LCD's frame signal and its rate are guesses
  (R at best): 1.2.1 only needs it to change. A player settles both.
- Pixels are RGB565 with their two bytes swapped (as Rockbox's `RGB565SWAPPED`), and the controller's lines run
  down the panel from its right edge; the spike's grey picture hid the first and got the second right.
- The bridge has to clear bit 29 when a block is complete: 1.2.1 sets it again with `orr` for the next block.
- The I2C device at `0x2a` is still not known. 1.2.1 addresses it now and then (`0x19f638`, data byte 4), gets no
  acknowledgement and carries on.

## Video (5.5G)

**Unchanged.** rainbow-emu reads `osos` at its dev offset plus `0x200`. On the 5.5G the image base is `0x800`: only
`0x800` reproduces the stored byte sums of `osos` and `rsrc` (V), as iPod5.5Firm's `docs/firmware-format.md` also
says (R). The first instruction rainbow-emu runs is therefore data, and the run never starts.

**What the spike changed and what each change showed** (V unless marked):

1. Image base `0x800`. The real reset code runs: `b 0x1f0`, which saves `r0`, `r2` and `r3` from the loader.
2. Fast RAM of 128 KiB, chip ID `"PP5022C "` and the tag at `0x4001ff18`, as for the mini.
3. A `sysinfo` record with more fields. Without them the start-up code at `0xc90` computes its memory layout from
   zeros and calls the assertion at `0x144cc8`, which ends in an ARM semihosting call (`swi 0x123456`) at
   `0xe9bb0`. With the SDRAM base at `+0x7c` and the size at `+0xe0` (offsets from siggifly/ipod-emulator's
   `research/02-retailos-boot.md`, R) the assertion passes.
4. The hardware revision at `sysinfo + 0x84`. The function at `0x265164` reads it there, not at `+0x128`, and the
   switch at `0x2653a4` gives model type 3 for `rev >> 16 == 0xb`. Without it a later call returns a null object and
   the CPU jumps through `0xea000078`.

**Where it stops.** After 10,821,750 steps, 0.135 s of virtual time, the firmware asks for a reset. The RTOS is
running by then. A handler at `0x22ec34` reads 7 bytes from an I2C device through `0x2837e0` (register `0x0a` or
`0x11`; on the PCF50605 `0x0a` is the clock's seconds register, R), compares one byte with a stored copy and,
because the callback pointer at `0x1081fefc` is still null, calls `0x281b28`. That function calls
`0x2823bc(1, 0, 1)` and `0xfb0(4)` and resets the chip through the device controller at `0x1630`. Why the callback
is not registered yet was not traced. The COP is asleep at `0xa057c` throughout. Nothing touches the BCM2722's window
at `0x30000000` before the reset.

**Since then.** Ticket 0238 found the cause and added `--model video`, and ticket 0239 added the 5G as
`--model video5g`, the WM8758 and the main menus; the README's "The Video" section describes both. The handler at `0x22ec34` belongs to a pin watcher for GPIO A3 (the object at `0x108796f4` names port
0, mask `0x08`). At start-up, `0x163ffc` calls each watcher once with its pin's level; A3 read 0, because nothing
drove it, and the A3 handler resets the player when the pin is low and no listener is registered. Low, it reads
the PCF50605's clock and passes minute changes on, so A3 looks like the PMU's interrupt line, which is high while
no interrupt is pending (V for the code, R for the line's role). With A3 high, 1.3 runs to 0.249 s and resets
again: its display server cannot create a layer, because the BCM2722's channel table was never found (`0x286ca8`
returns -1 without touching the chip, then `0x284518` resets). On a blank disk 1.3 never reads `rsrc`. On a disk
with the firmware partition at 2048-byte block 63 and a formatted FAT32 data partition it uploads `vmcs.bin` and
starts the chip, and with the BCM2722 and the DMA controller at `0x60008000` modelled it draws its Language menu
at 3.4 s of virtual time. The image base needs no model setting: the loader picks the base whose bytes sum to the
image's checksum. 1.3 also reads the hardware revision only at `sysinfo + 0x84`; `0xb0011` is a retail 5.5G's
(siggifly's research/17, R). The 5G runs the same `osos` at revision `0xb0005` (iPod5.5Firm's `re/search-5g.md`,
R): 1.3 counts disk blocks of 2048 bytes at revision `0x11` and up and 512 below (`0x2657c8`, V), so each board
needs its own disk layout. Both reach the main menu and play a testlib tone library through the I2S output.

**What was missing**, in the order the boot will need it (the first three done in 0238, the codec's headphone gain
and the 5G's 512-byte disk in 0239):

- Whatever registers that callback: most likely a task or a COP path that has not run yet, or another device the
  firmware polls. Then the rest of the PP5022 differences found on the mini.
- The `rsrc` image. `osos` reads fonts and the VideoCore program from it (R); rainbow-emu's loader stand-in loads
  only `osos`.
- The BCM2722. siggifly/ipod-emulator puts its host window at `0x30000000` with data, write address, read address
  and control registers `0x10000` apart, and mirrors at `0xb0000000` (R). RetailOS uploads `vmcs.bin` from `rsrc`
  and then talks to it through command and status channels; composited frames are RGB565, 320 by 240 (R).
- The WM8758 codec, the 5.5G's power management and the drive with the partition layout above (R for the parts).
- 64 MiB of SDRAM for the 60 and 80 GB models. rainbow-emu's SDRAM is 32 MiB and repeats every 32 MiB.

**Size.** 2 to 3 months to the main menu with a protocol-level BCM2722, assuming the mini's PP5022 work and the
Color's colour frame work come first. siggifly/ipod-emulator needed about four months and 139,000 lines of Rust to
reach menus and games without audio (R, its own figures).

## 3G

**Unchanged.** rainbow-emu refuses the image: "firmware format version 2 is not supported" (V, with `main`'s
binary). The directory otherwise has the same layout.

**Spike.** The branch accepts version 2 and maps 32 MiB of SDRAM at `0x28000000`, where `osos` loads. Apple's first
instruction is `mov pc, r0`, and the code after it copies itself relative to `r0`, so the spike enters at `+4` with
`r0` set to the load address. The code copies 16 bytes to `0x40010000` and jumps there. The copied code's
`ldr r2, [pc, #0xec8]` reads a literal outside the copied bytes, and the CPU runs into uninitialised fast RAM and
then the empty flash at address 0. The spike's entry convention is therefore wrong, and the right one is not known
yet (V).

**What is missing.** The PP5002 is a different board, not a variant of the PP5020. Apple's code uses the CPU ID at
`0xc4000000`, an interrupt controller at `0xcf004024` and the memory controller at `0xf000f008` and `0xf000f00c`
(V, from `osos`). Rockbox's `pp5002.h` puts the LCD at `0xc0001000`, I2S at `0xc0002500`, IDE at `0xc0003000`, USB
at `0xc0005000`, I2C at `0xc0008000`, GPIO at `0xcf000000`, interrupt status at `0xcf001000`, timers at
`0xcf001100`, CPU control at `0xcf004054` and device enable at `0xcf005000` (R). rainbow-emu maps none of these
today. The 3G also has a touch wheel with touch buttons, not the click wheel, and its own power and audio parts (R).
Everything above the CPU core and RAM is new: memory controller behaviour, interrupts, timers, mailbox and CPU
control, LCD, wheel, IDE, I2C and its devices, and the loader's hand-over.

**Size.** 4 to 8 weeks: a second board in rainbow-emu that shares only the CPU, the stepping and scheduling,
scripts, GDB and screenshots.

**Since then.** Ticket 0246 added `--model 3g`; the README's "The 3G" section describes it. Corrections to the
spike (V): the image base in format version 2 is 0, not `0x200`, so the spike read `osos` `0x200` bytes late, and
its "first instruction" `mov pc, r0` is the word at `osos+0x200`. The real first word is `b 0x188`, and both cores
enter there with no registers set; the reset code finds its own address from the PC. `0xcf004024` is the cache
control register, not an interrupt controller; the interrupt controller is at `0xcf001000`, laid out as the
PP5020's first bank. Beyond Rockbox's map, 2.3 needs a mailbox at `0xc8004000`, a FireWire link at `0x30000000`,
the chip's version string in `PP_VER1` to `PP_VER4`, the I2S word clock on GPIO D6, and a partition table on the
disk. It boots to its Language menu in 1.06 s and plays a tone library through the I2S output. Of the PP5002's
blocks the 3G shares the timers, interrupt controller, memory controller, mailbox, LCD bridge, I2C and IDE
controllers with the PP5020, so the size above was too high.

## Chips, screens and RAM at a glance

| | 4G mono | mini 2G | 4G Color | Video 5.5G | 3G |
| --- | --- | --- | --- | --- | --- |
| Chip | PP5020 | PP5022 (fast RAM V, part R) | PP5020 (V) | PP5022C per siggifly's chip ID read (R) | PP5002 (R) |
| Fast RAM | 96 KiB | 128 KiB (V) | 96 KiB (V) | 128 KiB (V) | 96 KiB (R) |
| `'IsyS'` tag | `0x40017f18` | `0x4001ff18` (V) | `0x40017f18` (V) | `0x4001ff18` (V) | `0x40017f18` (V, 0246) |
| SDRAM | 32 MiB at `0x10000000` | 32 MiB, boots (V) | 32 MiB, boots (V) | 32 or 64 MiB (R) | 32 MiB at `0x28000000` (R) |
| Screen | 160x128 mono, HD66753 behind `0x70003000` | 138x110 mono, same bridge (V) | 220x176 RGB565 through `0x70008a00` (V) | 320x240 through the BCM2722 (R) | 160x128 mono (R) |
| Hardware revision | `0x5xxxx` | `0x7xxxx` (V) | `0x6xxxx` (V) | `0xbxxxx`, at `sysinfo + 0x84` (V) | `0x3xxxx` (R) |
| Image base in the firmware file | `0x200` | `0x200` (V) | `0x200` (V) | `0x800` (V) | 0, format version 2 (V, 0246) |

## siggifly/ipod-emulator and the BCM2722

What it is (R, read from its repository on 2026-12-13; last push 2026-12-08): a Rust workspace of six crates, about
139,000 lines, with its own ARM7TDMI interpreter (`tools/arm7tdmi`). It emulates the 5G and 5.5G (PP5022) and boots
Apple's 5G 1.3 (`iPod_20.1.3`) and 5.5G 1.3 (`iPod_25.1.3`), either from a real 1 MiB NOR dump or from a synthesised
NOR whose hand-over is done in Rust, as rainbow-emu's `hle.rs` does. RetailOS reaches the language menu, the main
menu, Extras and the Games list, and plays Brick. Rockbox 4.0 boots to its menu. There is no audio and no USB, and it
runs at about a quarter of real time on one core. We found no promise of deterministic runs.

Its BCM2722 is a protocol model: it stores the `vmcs.bin` program RetailOS uploads, acknowledges it, never runs it,
and composites surfaces into a 320 by 240 RGB565 frame on a draw command. Its own bypass ledger lists that
synthesised BCM reply as the one known-wrong bypass still live on the retail path, and says retiring it would need
running the VideoCore program.

Licences (R): its code is GPL-3.0-or-later (its `README.md` and `docs/LICENSING.md`; the `LICENSE` file is the GPL-3
text). Everything under `research/` is CC BY-SA 4.0. rainbow-emu is GPL-3.0-only (`Cargo.toml`, `LICENSE`, V).

The three choices:

| | Use it | Learn from it | Add the BCM2722 to rainbow-emu |
| --- | --- | --- | --- |
| What it gives | A Video emulator now, to look at stock 1.3 and try a patched `osos` by hand | Register addresses, the `sysinfo` fields, the BCM2722 host protocol and the boot order, from its research notes | One emulator for every model: the same scripts, probes, GDB, deterministic runs and RainbOS's existing tests |
| What it lacks for RainbOS | Determinism, rainbow-emu's script and probe interface, audio and speed; a second tool to keep working | Nothing runs until rainbow-emu has the PP5022 and the BCM2722 | The work: 2 to 3 months for the Video in total |
| What GPL-3 means | Running it imposes nothing: the GPL covers copying and distributing the emulator, not the firmware run in it or RainbOS's repositories. Tests that call it as a separate program stay ours | Facts are not covered by copyright. Our rules forbid copying its code. As licences go, GPL-3.0-or-later code may be combined into GPL-3.0-only rainbow-emu if its notices stay, but that is a product owner decision and the rules say no. Quoting its CC BY-SA research text needs attribution and the same licence; CC BY-SA 4.0 is one-way compatible with GPLv3 | Our own GPL-3.0-only code written from facts, credited in the README's references as clicky is |

Recommendation: learn from it, and add a protocol-level BCM2722 to rainbow-emu once the PP5022 and the colour frame
path exist. Meanwhile use it as an outside reference for the Video, run as its own program, to compare register
traces and screens with ours, as rainbow-emu's README describes doing with clicky. Neither emulator runs the
VideoCore program, so a protocol model is the realistic target for both.

## Order

1. **mini 2G.** It already reaches its main menu with four small changes, and it brings the PP5022 differences (fast
   RAM, chip ID, `sysinfo` tag, the `0x7000003c` ready bit) that the Video needs too. It also makes rainbow-emu
   describe a board instead of assuming the 4G mono, which every later model needs.
2. **4G Color.** Same chip as the mono. The work is the colour LCD bridge, its DMA and colour screenshots, which the
   Video's frame path reuses.
3. **Video.** Builds on both. The next steps are the reset path at `0x22ec34`, then `rsrc`, then a protocol-level
   BCM2722 learned from siggifly's notes, then the codec. The largest and least certain.
4. **3G.** A second chip that gains nothing from the earlier steps except the board description. Last.

## Reproducing the spikes

```sh
cd /tmp/rainbos-0180/emu && cargo build --release --examples
E=target/release/rainbow-emu
$E --model mini2g --board 0x70000 --firmware ~/ipod-research/mini-2g/stock/Firmware-7.2.6.1 \
    --until-screen --quiet-steps 200000 --screenshot mini.png
SPIKE_LCD_KICK=1 SPIKE_LCD_COLMAJOR=1 $E --model color --board 0x60000 \
    --firmware ~/ipod-research/4g-color/stock/x-iPod_11.1.2.1/Firmware-11.4.2.1 --until-screen --screenshot color.png
$E --model video --board 0xb0005 --firmware ~/ipod-research/video/stock/Firmware-25.6.3 --steps 20000000
$E --model 3g --board 0x30001 --firmware ~/ipod-research/3g/stock/Firmware-2.2.3 --quiet --steps 3000
```

## Open questions

- The mini 2G's chip marking and codec. A player settles both; Rockbox's sources settle the codec.
- How the 4G Color's bridge signals the end of a block, and which controller type each revision has. Reading
  Apple's driver may settle it; a Color player settles it for sure.
- Which revision values Apple's flash loaders really write for each model, and what else they put in `sysinfo`. The
  spikes used Rockbox's revision values and siggifly's field offsets.
- The 3G loader's entry convention and the register values at entry.
