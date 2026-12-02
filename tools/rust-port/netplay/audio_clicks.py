#!/usr/bin/env python3
"""Listen-free check of rollback netplay audio (the doubled-SFX bug of Nov 2026).

usage: audio_clicks.py [--log PEER.log ...] [WAV ...] [--compare BEFORE.wav AFTER.wav]

A peer run with `MELEE_AUDIO_CAPTURE_WAV=<file>` (a headless `play --netplay`) writes its mix; its log has
`audio: rollback sound:` lines every 1200 new frames (melee_audio::sim::net_frame_begin).
- --log: fails when a peer's last ledger line says repeated starts were PLAYED AGAIN (resimulated frames starting their
  sounds a second time; `MELEE_NP_OLD_RESIM_AUDIO=1` brings that back for the before measurement).
- WAV: RMS, clipped samples, and seams (5 ms sub-frame boundaries where the waveform steps more than twice as far as
  anywhere in the sub-frames around it: a splice).
- --compare: the same match before and after (same seed, pads, lag): sub-frames that differ and the RMS of each. Doubled
  voices make the before run louder.
"""
import math
import re
import struct
import sys
import wave

SUB = 320  # s16 samples per stereo 5 ms sub-frame


def samples(path):
    w = wave.open(path, "rb")
    d = w.readframes(w.getnframes())
    return struct.unpack("<%dh" % (len(d) // 2), d), w.getframerate()


def rms(x):
    return math.sqrt(sum(v * v for v in x) / max(len(x), 1))


def stats(path):
    x, rate = samples(path)
    seams = 0
    for ch in (0, 1):
        c = x[ch::2]
        for b in range(160, len(c) - 160, 160):
            inner = max(max(abs(c[i] - c[i - 1]) for i in range(b - 159, b)), max(abs(c[i] - c[i - 1]) for i in range(b + 1, b + 160)))
            if abs(c[b] - c[b - 1]) > 2 * inner + 64:
                seams += 1
    mins = len(x) / 2 / rate / 60 or 1
    clipped = sum(1 for v in x if abs(v) >= 32767)
    print(f"{path}: {len(x) // SUB} sub-frames, rms {rms(x):.0f}, clipped {clipped}, seams {seams} ({seams / mins:.0f}/min)")


def compare(a, b):
    x, _ = samples(a)
    y, _ = samples(b)
    n = min(len(x), len(y))
    diff = sum(1 for i in range(0, n - SUB + 1, SUB) if x[i:i + SUB] != y[i:i + SUB])
    print(f"compare: {diff} of {n // SUB} sub-frames differ; rms {rms(x[:n]):.0f} -> {rms(y[:n]):.0f}")


def check_log(path):
    last = None
    for line in open(path, encoding="utf-8", errors="replace"):
        if "audio: rollback sound:" in line:
            last = line.strip()
    if last is None:
        print(f"{path}: no rollback sound line (a match under 1200 frames, or not a rollback game)")
        return True
    print(f"{path}: {last}")
    m = re.search(r"(\d+) repeated starts PLAYED AGAIN", last)
    return not (m and int(m.group(1)) > 0)


ok = True
args = sys.argv[1:]
while args:
    a = args.pop(0)
    if a == "--log":
        ok &= check_log(args.pop(0))
    elif a == "--compare":
        compare(args.pop(0), args.pop(0))
    else:
        stats(a)
sys.exit(0 if ok else 1)
