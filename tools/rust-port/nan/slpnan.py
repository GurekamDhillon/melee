#!/usr/bin/env python3
"""Scan .slp replays for non-finite floats (NaN, +-inf) in the state the console recorded (notes/nan.md).

usage: slpnan.py [-j N] FILE_OR_DIR...
Every float field of every Pre-Frame (0x37), Post-Frame (0x38) and Item Update (0x3B) event is checked. A Slippi
recording copies these words out of the console's own game state each frame, so a NaN here is a NaN that reached
game state on a GameCube (or Dolphin) running retail code. Prints one line per non-finite word
(file, event, field, frame, bits) and a summary. Reads the files only; nothing is written. Standard library only.
"""
import os, struct, sys
from multiprocessing import Pool

# (event, field, offset including the command byte); a field past the event's size (older Slippi) is skipped
FIELDS = {
    0x37: [("pre.x", 0xD), ("pre.y", 0x11), ("pre.facing", 0x15), ("pre.joy_x", 0x19), ("pre.joy_y", 0x1D),
           ("pre.cstick_x", 0x21), ("pre.cstick_y", 0x25), ("pre.trigger", 0x29), ("pre.phys_l", 0x33),
           ("pre.phys_r", 0x37), ("pre.percent", 0x3C)],
    0x38: [("post.x", 0xA), ("post.y", 0xE), ("post.facing", 0x12), ("post.percent", 0x16), ("post.shield", 0x1A),
           ("post.state_frame", 0x22), ("post.misc_as", 0x2B), ("post.self_air_x", 0x35), ("post.self_y", 0x39),
           ("post.kb_x", 0x3D), ("post.kb_y", 0x41), ("post.self_ground_x", 0x45), ("post.hitlag", 0x49)],
    0x3B: [("item.facing", 0x8), ("item.vel_x", 0xC), ("item.vel_y", 0x10), ("item.x", 0x14), ("item.y", 0x18),
           ("item.expire", 0x1E)],
}


def scan(path):
    out, n = [], 0
    try:
        b = open(path, "rb").read()
    except OSError as e:
        return path, 0, [("error", str(e))]
    i = b.find(b"raw[$U#l")
    if i < 0:
        return path, 0, []
    ln = struct.unpack(">I", b[i + 8:i + 12])[0]
    raw = b[i + 12:i + 12 + ln] if ln else b[i + 12:]
    if not raw or raw[0] != 0x35:
        return path, 0, []
    psize = raw[1]
    sizes = {raw[k]: struct.unpack(">H", raw[k + 1:k + 3])[0] for k in range(2, 1 + psize, 3)}
    p = 1 + psize
    while p < len(raw):
        cmd = raw[p]
        sz = sizes.get(cmd)
        if sz is None:
            break
        f = FIELDS.get(cmd)
        if f:
            ev = raw[p:p + 1 + sz]
            for name, off in f:
                if off + 4 <= len(ev):
                    n += 1
                    w = struct.unpack_from(">I", ev, off)[0]
                    if (w & 0x7F800000) == 0x7F800000:
                        frame = struct.unpack_from(">i", ev, 1)[0]
                        out.append((name, frame, "%08X" % w))
        p += 1 + sz
    return path, n, out


def files(args):
    for a in args:
        if os.path.isdir(a):
            for d, _, fs in os.walk(a):
                for x in sorted(fs):
                    if x.endswith(".slp"):
                        yield os.path.join(d, x)
        else:
            yield a


def main():
    args, j = sys.argv[1:], 4
    if args[:1] == ["-j"]:
        j, args = int(args[1]), args[2:]
    nf = nw = nbad = 0
    kinds = {}
    with Pool(j) as pool:
        for path, n, out in pool.imap_unordered(scan, files(args), chunksize=4):
            nf += 1
            nw += n
            for name, frame, bits in out:
                nbad += 1
                kinds[(name, bits)] = kinds.get((name, bits), 0) + 1
                if kinds[(name, bits)] <= 5:
                    print("NONFINITE %s %s frame=%s bits=%s" % (os.path.basename(path), name, frame, bits), flush=True)
    print("SUMMARY files=%d float_words=%d nonfinite=%d" % (nf, nw, nbad))
    for (name, bits), c in sorted(kinds.items()):
        print("KIND %s %s %d" % (name, bits, c))


if __name__ == "__main__":
    main()
