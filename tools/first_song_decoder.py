#!/usr/bin/env python3
"""Boots stock 3.1.1 at a range of boot waits, plays a playlist's first song and presses Next six times, and checks
that the first song's decoder opens and that each Next changes the song within 0.5 s (ticket 0106).

Before rainbow-emu's fix, a PIO read raised an interrupt after its last sector. At some boot waits 3.1.1's next
READ DMA took it as its own end and stopped the DMA, the first song's decoder (0x156b48) never opened, and each Next
took effect only about every 1.05 s.

    testlib --tracks 100 --audio --covers --late-album --out late.img    # rainbos-4g/tools/testlib
    tools/first_song_decoder.py --firmware Firmware-4.3.1.1 --disk late.img [--emu target/release/rainbow-emu]
        [--from 10000 --to 20000 --step 500] [-j 2]

Exits 1 if any run shows the stall. Each run's script and run.log go to --out (default first-song-runs).
"""
import argparse
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

DECODER_OPEN = 0x156B48
PLAYING_STORE = 0xA9210
NEXTS = 6


def script(boot_ms):
    # English, then Music, Playlists, Rainbow Test and its first song; play, then Next every 0.9 s.
    return (f"probe-at {DECODER_OPEN:#x} heap\nprobe-at {PLAYING_STORE:#x} heap\nwait {boot_ms}ms\n"
            + "press select\nwait 1s\n" * 4 + "press select\nwait 300ms\npress play\nwait 1s\n"
            + "press next\nwait 800ms\n" * NEXTS + "wait 1s\n")


def run(args, boot_ms):
    out = Path(args.out) / f"boot-{boot_ms}"
    out.mkdir(parents=True, exist_ok=True)
    (out / "script.txt").write_text(script(boot_ms))
    subprocess.run([args.emu, "--firmware", args.firmware, "--disk", args.disk, "--board", "0x50013", "--quiet",
                    "--power", "battery", "--script", str(out / "script.txt"), "--out", str(out)],
                   capture_output=True, check=True)
    log = (out / "run.log").read_text()
    opens = len(re.findall(rf"at {DECODER_OPEN:#010x}", log))
    lags, pressed = [], None
    for m in re.finditer(rf"([\d.]+) s\] (press next|CPU at {PLAYING_STORE:#010x})", log):
        t = float(m.group(1))
        if m.group(2) == "press next":
            pressed = t
        elif pressed is not None:
            lags.append(round(t - pressed, 2))
            pressed = None
    return boot_ms, opens, lags


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--firmware", required=True)
    p.add_argument("--disk", required=True)
    p.add_argument("--emu", default=str(Path(__file__).resolve().parent.parent / "target/release/rainbow-emu"))
    p.add_argument("--from", dest="lo", type=int, default=10000)
    p.add_argument("--to", dest="hi", type=int, default=20000)
    p.add_argument("--step", type=int, default=500)
    p.add_argument("-j", type=int, default=2)
    p.add_argument("--out", default="first-song-runs")
    args = p.parse_args()
    stalled = 0
    with ThreadPoolExecutor(args.j) as ex:
        for boot_ms, opens, lags in ex.map(lambda b: run(args, b), range(args.lo, args.hi + 1, args.step)):
            bad = opens == 0 or len(lags) != NEXTS or max(lags) > 0.5
            stalled += bad
            print(f"boot {boot_ms} ms: decoder opened {opens}x, Next to song change {lags} s"
                  f"{'  STALLED' if bad else ''}", flush=True)
    print(f"{stalled} stalled")
    sys.exit(1 if stalled else 0)


if __name__ == "__main__":
    main()
