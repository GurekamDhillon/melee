#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""One row per cell of np_dolphin_cells_linux.sh OUTDIR: picks (from the .slp), checksums compared, desyncs, rollbacks,
MELEE_SNAP_CHECK checks and its first mismatch, black frames, seed-bit frames, relay drops.

    python -I np_dolphin_cells_summary.py OUTDIR [UNSTRIPPED_EXE]   (the exe maps a snap-check RVA to its symbol via nm)
"""
import os
import re
import subprocess
import sys

COLS = ["cell", "rc", "slp_chars", "compared", "equal", "soft", "hard", "first_bad", "live_soft", "live_hard",
        "rollbacks", "max_depth", "resim", "snap_checks", "snap_loads", "snap_first", "black", "seed_frames",
        "dropped", "datagrams", "ticks_over_16ms"]


def rd(p):
    return open(p, errors="replace").read() if os.path.exists(p) else ""


def sym(exe, rva):
    if not exe:
        return ""
    try:
        out = subprocess.run(["nm", "-C", exe], capture_output=True, text=True, timeout=120).stdout
    except Exception:
        return ""
    best = None
    for ln in out.splitlines():
        p = ln.split(" ", 2)
        if len(p) == 3 and len(p[0]) == 16:
            a = int(p[0], 16)
            if a <= rva and (best is None or a > best[0]):
                best = (a, p[2])
    return f" {best[1]}+{rva - best[0]:#x}" if best else ""


def row(o, cell, exe):
    r = {k: "-" for k in COLS}
    r["cell"] = cell
    res, log = rd(os.path.join(o, "result.txt")), rd(os.path.join(o, "engine.log"))
    m = re.search(r"engine_rc=(\d+)", res)
    r["rc"] = m.group(1) if m else "-"
    m = re.search(r": (\d+)/(\d+) equal .*?, (\d+) soft, (\d+) hard", res)
    if m:
        r["equal"], r["compared"], r["soft"], r["hard"] = m.group(1), m.group(2), m.group(3), m.group(4)
    m = re.search(r"frame (\d+): dolphin", rd(os.path.join(o, "cmp.txt")))
    r["first_bad"] = m.group(1) if m else "-"
    m = re.search(r"(\d+) compared with the peer: (\d+) soft, (\d+) HARD", log)
    if m:
        r["live_soft"], r["live_hard"] = m.group(2), m.group(3)
    m = re.search(r"(\d+) of \d+ ticks over 16 ms", log)
    r["ticks_over_16ms"] = m.group(1) if m else "-"
    m = re.search(r"rollbacks (\d+) \(max depth (\d+), resim (\d+)", log)
    if m:
        r["rollbacks"], r["max_depth"], r["resim"] = m.groups()
    m = re.search(r"(\d+) loads \(\d+ full\).*?(\d+) checks \(", log)
    if m:
        r["snap_loads"], r["snap_checks"] = m.groups()
    m = re.search(r"MELEE_SNAP_CHECK: first differing byte at rva (0x[0-9a-f]+)", log)
    if m:
        r["snap_first"] = m.group(1) + sym(exe, int(m.group(1), 16))
    elif "MELEE_SNAP_CHECK: after" in log:
        r["snap_first"] = "mismatch (no rva line)"
    else:
        r["snap_first"] = "none"
    bl = re.findall(r"match presents: .*?(\d+) black", log)
    m = re.search(r"present check: match totals.*?(\d+) black", log)
    r["black"] = m.group(1) if m else (bl[-1] if bl else "-")
    m = re.search(r"(\d+) frames with non-zero seed bits", log)
    r["seed_frames"] = m.group(1) if m else "-"
    cap = rd(os.path.join(o, "cap.txt")).splitlines()
    r["datagrams"] = str(len(cap))
    r["dropped"] = str(sum(1 for ln in cap if re.match(r"\d+ [AB]>[AB]x ", ln)))
    r["slp_chars"] = slp_chars(o)
    return r


EXT = ["falcon", "dk", "fox", "gnw", "kirby", "bowser", "link", "luigi", "mario", "marth", "mewtwo", "ness", "peach",
       "pikachu", "ics", "jigglypuff", "samus", "yoshi", "zelda", "sheik", "falco", "ylink", "drmario", "roy", "pichu",
       "ganon"]


def slp_chars(o):
    """Port 1 / port 2 characters of the engine's .slp Game Start (as dolphin_peer_summary.py reads them)."""
    try:
        b = open(os.path.join(o, "engine.slp"), "rb").read()
        q = 16 + b[16]
        if b[q] != 0x36:
            return "-"
        c = [b[q + 0x65 + 0x24 * port] for port in range(2)]
        return "/".join(EXT[x] if x < len(EXT) else hex(x) for x in c)
    except (OSError, IndexError):
        return "-"


def main():
    o = sys.argv[1]
    exe = sys.argv[2] if len(sys.argv) > 2 else ""
    print("\t".join(COLS))
    for d in sorted(os.listdir(o)):
        p = os.path.join(o, d)
        if os.path.isdir(p) and os.path.exists(os.path.join(p, "mm.log")):
            print("\t".join(row(p, d, exe)[k] for k in COLS))


if __name__ == "__main__":
    main()
