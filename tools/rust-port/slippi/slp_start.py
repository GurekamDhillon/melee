"""Print a .slp's stage and fighters from its Game Start event: `stage=<ext id> p1=<ext char> p2=<ext char>`.

usage: slp_start.py FILE...   (Slippi spec: Game Start 0x36, stage u16 at +0x13, port n's character at +0x65 + 0x24 n,
its type at +0x66 + 0x24 n, 3 = empty)
"""
import struct
import sys


def start(path):
    b = open(path, "rb").read()
    i = b.index(b"$U#l") + 8  # the raw element's data
    assert b[i] == 0x35, "no Event Payloads first"
    n = b[i + 1]
    sizes = {b[i + 2 + k * 3]: struct.unpack(">H", b[i + 3 + k * 3: i + 5 + k * 3])[0] for k in range((n - 1) // 3)}
    j = i + 1 + n
    assert b[j] == 0x36, "no Game Start next"
    p = b[j: j + 1 + sizes[0x36]]
    stage = struct.unpack(">H", p[0x13:0x15])[0]
    chars = [p[0x65 + 0x24 * k] for k in range(4) if p[0x66 + 0x24 * k] != 3]
    return stage, chars


for f in sys.argv[1:]:
    s, c = start(f)
    print(f"{f} stage={s} " + " ".join(f"p{k + 1}={x}" for k, x in enumerate(c)))
