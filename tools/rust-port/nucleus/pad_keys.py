#!/usr/bin/env python3
# A pad script with each line "type TEXT" as the presses that type it on Melee's name keyboard, from its A key.
import sys

KEYS = ["ABCDEFGHIJ", "KLMNOPQRST", "UVWXYZ    ", "0123456789", "-+=!?@%&$."]  # the four empty keys type a space


def presses(text):
    x = y = 0
    for c in text:
        row = next(i for i, keys in enumerate(KEYS) if c in keys)
        col = min((i for i, k in enumerate(KEYS[row]) if k == c), key=lambda i: abs(i - x))
        yield from [0x0002 if col > x else 0x0001] * abs(col - x)
        yield from [0x0004 if row > y else 0x0008] * abs(row - y)
        yield 0x0100
        x, y = col, row


for line in open(sys.argv[1]):
    if line.startswith("type "):
        line = "".join(f"3 {b:04x} 0 0\n5 0000 0 0\n" for b in presses(line[5:].strip()))
    print(line, end="")
