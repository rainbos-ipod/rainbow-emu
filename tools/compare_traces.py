#!/usr/bin/env python3
"""Compare two device-access traces: rainbow-emu's and clicky's.

clicky runs on the host's wall clock, so values read from time registers
differ, and so does the number of times a polling loop goes round. This tool
removes those differences before diffing:

1. Both traces are cut at the same number of LCD bridge accesses.
2. Values read from time registers are masked, including the PCF50605's
   clock registers (0x0a-0x10) read through the I2C data registers.
3. A block of up to --max-period lines that repeats back to back is kept once.

4. Each core's accesses are split into interrupt-mode (IRQ and FIQ) and
   thread-mode streams, and each stream is compared on its own. Where the
   cores interleave, and where an interrupt lands, depend on timing too.

What is left is diffed, and each difference is printed with its context.

Ordering differences are expected wherever timing differs, so the tool also
lists the distinct accesses (pc, access, address, value) in one trace's window
that never occur anywhere in the other trace. Those are differences in
behaviour rather than in timing.

Last, for each register it compares the sequence of accesses and values the
register sees (repeats collapsed), over the length both traces share. A
register whose sequence diverges saw different behaviour, whatever the
interleaving.

usage: compare_traces.py OURS THEIRS [--lcd-accesses N] [--max-period K] [--context C]
"""

import argparse
import difflib
import sys

# Registers whose value is a time.
TIME_REGS = {
    0x60005004: "timer1 value",
    0x6000500C: "timer2 value",
    0x60005010: "microsecond counter",
    0x60005014: "RTC",
    0x60006038: "PLL counter",
}
LCD = range(0x70003000, 0x70003020)
I2C_DATA = 0x7000C00C
PCF_CLOCK = range(0x0A, 0x11)


def load(path, lcd_limit):
    out = []
    lcd = 0
    i2c_reg = None
    with open(path) as f:
        for line in f:
            p = line.split()
            if len(p) != 6 or p[0] not in ("CPU", "COP"):
                continue
            core, pc, op, addr, val, mode = p
            stream = core + (" interrupt" if mode in ("irq", "fiq") else " thread")
            a = int(addr, 16)
            if op.startswith("R") and a in TIME_REGS:
                val = "<time>"
            if op.startswith("W") and a == I2C_DATA:
                i2c_reg = int(val, 16)
            if op.startswith("R") and I2C_DATA <= a <= I2C_DATA + 12 and i2c_reg is not None:
                if i2c_reg + (a - I2C_DATA) // 4 in PCF_CLOCK:
                    val = "<time>"
            out.append((stream, f"{core} {pc} {op} {addr} {val}"))
            if a in LCD:
                lcd += 1
                if lcd_limit and lcd >= lcd_limit:
                    break
    return out


def collapse(lines, max_period):
    """Drops back-to-back repeats of any block of up to max_period lines."""
    out = []
    for line in lines:
        out.append(line)
        for k in range(1, max_period + 1):
            if len(out) >= 2 * k and out[-k:] == out[-2 * k : -k]:
                del out[-k:]
                break
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("ours")
    ap.add_argument("theirs")
    ap.add_argument("--lcd-accesses", type=int, default=0)
    ap.add_argument("--max-period", type=int, default=12)
    ap.add_argument("--context", type=int, default=2)
    ap.add_argument("--show", type=int, default=40, help="differences to print in full")
    args = ap.parse_args()

    ours = load(args.ours, args.lcd_accesses)
    theirs = load(args.theirs, args.lcd_accesses)
    total = 0
    for core in ("CPU thread", "CPU interrupt", "COP thread", "COP interrupt"):
        a = collapse([l for s, l in ours if s == core], args.max_period)
        b = collapse([l for s, l in theirs if s == core], args.max_period)
        sm = difflib.SequenceMatcher(None, a, b, autojunk=False)
        ops = [op for op in sm.get_opcodes() if op[0] != "equal"]
        same = sum(i2 - i1 for tag, i1, i2, _, _ in sm.get_opcodes() if tag == "equal")
        total += len(ops)
        print(f"{core}: {same} matching of {len(a)} (ours) / {len(b)} (theirs) after collapsing; {len(ops)} differences")
        for n, (tag, i1, i2, j1, j2) in enumerate(ops[: args.show]):
            print(f"--- {core} difference {n + 1}: {tag}, ours {i1}-{i2}, theirs {j1}-{j2}")
            for line in a[max(0, i1 - args.context) : i1]:
                print(f"    {line}")
            for line in a[i1:i2][:20]:
                print(f"  < {line}")
            if i2 - i1 > 20:
                print(f"  < ... {i2 - i1 - 20} more")
            for line in b[j1:j2][:20]:
                print(f"  > {line}")
            if j2 - j1 > 20:
                print(f"  > ... {j2 - j1 - 20} more")
            print()
    ours_all = set(l for _, l in load(args.ours, 0))
    theirs_all = set(l for _, l in load(args.theirs, 0))
    only_a = sorted(set(l for _, l in ours) - theirs_all)
    only_b = sorted(set(l for _, l in theirs) - ours_all)
    print(f"distinct accesses only in ours: {len(only_a)}")
    for line in only_a[: args.show]:
        print(f"  < {line}")
    print(f"distinct accesses only in theirs: {len(only_b)}")
    for line in only_b[: args.show]:
        print(f"  > {line}")

    def per_reg(lines):
        seqs = {}
        for _, l in lines:
            core, pc, op, addr, val = l.split()
            seq = seqs.setdefault(addr, [])
            item = (op, val)
            if not seq or seq[-1] != item:
                seq.append(item)
        return seqs

    ra, rb = per_reg(ours), per_reg(theirs)
    diverged = []
    for addr in sorted(set(ra) | set(rb)):
        sa, sb = ra.get(addr, []), rb.get(addr, [])
        n = min(len(sa), len(sb))
        for i in range(n):
            if sa[i] != sb[i]:
                diverged.append((addr, i, sa[i], sb[i]))
                break
    print(f"registers: {len(set(ra) | set(rb))}, with diverging value sequences: {len(diverged)}")
    for addr, i, x, y in diverged[: args.show]:
        print(f"  {addr} at access {i}: ours {x[0]} {x[1]}, theirs {y[0]} {y[1]}")
    return 0 if total == 0 and not only_a and not only_b and not diverged else 1


if __name__ == "__main__":
    sys.exit(main())
