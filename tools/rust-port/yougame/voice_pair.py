#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Proximity voice chat end to end (Hero's tools/voice_pair_check.py and `e2e.py --voice`, our harness): two hidden
games paired through the online menu by YouGame's rooms (the local fake, fake_rooms.py) on loopback, as rooms_pair.py
--case yougame does. Nothing is heard and no microphone is ever opened: player 1's microphone is a 440 Hz test tone
held on push to talk (MELEE_TEST_VOICE_TONE / MELEE_TEST_VOICE_TALK), player 2's a 880 Hz tone never pushed, every
run has MELEE_INPUT=n (which refuses a real microphone outright), and player 2's output goes to a file while no
device is opened (MELEE_AUDIO_DEVICE_DUMP, the game's own sound at 1%).

    python -I tools/rust-port/yougame/voice_pair.py OUTDIR [--off 0|1|2] [--slippi] [--rng HEX] [--frames N]

--off N: player N keeps voice chat off (nothing may be sent or received). --slippi: B searches Slippi's pool (the
local mock) while A blends: the pair is a Slippi match and voice must never start. --rng fixes the match's rng offset
(MELEE_SLIPPI_TEST_RNG_OFFSET) so two runs (voice on, voice off) play the same match: compare their a.csv.
Every game: MELEE_INPUT=n, MELEE_PAD_IGNORE_ADAPTER=1, MELEE_WINDOW_HIDDEN=1, MELEE_VOLUME=3, a titled window, a hard
timeout. Loopback only.
"""
import argparse, math, os, struct, subprocess, sys, time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path.insert(0, str(HERE))
from fake_rooms import Rooms, App, Stun  # noqa: E402
from rooms_pair import env_file  # noqa: E402


def read_float_wav(path):
    data = path.read_bytes() if path.exists() else b""
    if len(data) < 44 or data[:4] != b"RIFF":
        return 0, [], []
    ch, rate = struct.unpack_from("<HI", data, 22)
    body = data[44:]
    n = len(body) // 4
    s = struct.unpack(f"<{n}f", body[:n * 4])
    return rate, list(s[0::ch]), list(s[1::ch])


def tone_level(x, rate, hz):
    """Amplitude of the hz component (Goertzel over the block): what the 440 Hz voice adds, apart from the game's sound."""
    if not x:
        return 0.0
    k = 2 * math.cos(2 * math.pi * hz / rate)
    s1 = s2 = 0.0
    for v in x:
        s0 = v + k * s1 - s2
        s2, s1 = s1, s0
    p = s1 * s1 + s2 * s2 - k * s1 * s2
    return 2 * math.sqrt(max(p, 0.0)) / len(x)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--off", type=int, default=0, choices=[0, 1, 2])
    ap.add_argument("--slippi", action="store_true")
    ap.add_argument("--rng", default="")
    ap.add_argument("--frames", type=int, default=1500)
    ap.add_argument("--rooms-port", type=int, default=43290)
    ap.add_argument("--mm-port", type=int, default=43275)
    ap.add_argument("--exe", default=str(REPO.parent.parent / "_build/agents/voice/bin/melee.exe"))
    ap.add_argument("--tag", default="voice")
    a = ap.parse_args()
    out = Path(a.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    for f in ("a.csv", "b.csv", "heard.wav", "trace.csv"):
        (out / f).unlink(missing_ok=True)
    logf = open(out / "harness.log", "w")
    rooms = Rooms(a.rooms_port, logf).start()
    stun = Stun(a.rooms_port + 1, logf).start()
    mm = subprocess.Popen([sys.executable, "-I", str(REPO / "tools/rust-port/slippi/mock_mm.py"), "--port", str(a.mm_port)],
                          stdout=open(out / "mm.log", "w"), stderr=subprocess.STDOUT)
    time.sleep(1.5)
    base = dict(os.environ)
    base.update({k: v for k, v in env_file().items() if k.startswith("GW_ISO")})
    base.update(MELEE_INPUT="n", MELEE_VOLUME="3", MELEE_WINDOW_HIDDEN="1", MELEE_PAD_IGNORE_ADAPTER="1", MELEE_WINDOW_UNFOCUSED="1",
                MELEE_KEYBOARD="0", MELEE_RETAIL_FIRST="1", MELEE_CARD="0", MELEE_SLIPPI_MM_URL=f"ws://127.0.0.1:{a.mm_port}/v1/queue",
                MELEE_SLIPPI_NP_FRAMES=str(a.frames), MELEE_SLIPPI_NP_MAX_SECONDS="240", MELEE_SLIPPI_NP_PADGEN="7",
                MELEE_SLIPPI_SET_MAX_FRAMES="300")
    if a.rng:
        base["MELEE_SLIPPI_TEST_RNG_OFFSET"] = a.rng
    menus = REPO / "tools/rust-port/menus"

    def spawn(name, yougame, script, np_port, code, csv):
        e = dict(base)
        idx = 1 if name == "A" else 2
        e.update(MELEE_WINDOW_TITLE=f"{a.tag} agent: voice-{name}", MELEE_PAD_SCRIPT=str(menus / script),
                 MELEE_SLIPPI_NP_PORT=str(np_port), MELEE_SLIPPI_TEST_CODE=code, MELEE_SLIPPI_NP_OUT=str(out / csv),
                 MELEE_SETTINGS_CFG=str(out / f"settings-{name}.cfg"))
        (out / f"settings-{name}.cfg").write_text(f"voice_enabled={0 if a.off == idx else 1}\n")
        if name == "A":
            e.update(MELEE_TEST_VOICE_TONE="440", MELEE_TEST_VOICE_TALK="1")
        else:
            e.update(MELEE_TEST_VOICE_TONE="880", MELEE_AUDIO_DEVICE_DUMP=str(out / "heard.wav"), MELEE_AUDIO_DUMP_VOLUME="1",
                     MELEE_TEST_VOICE_TRACE=str(out / "trace.csv"))
        if yougame:
            data = out / f"ygdata-{name}"
            data.mkdir(exist_ok=True)
            e.update(MELEE_YOUGAME_STUN=f"127.0.0.1:{a.rooms_port + 1}", YOUGAME_STDIO="1", YOUGAME_DATA=str(data),
                     MELEE_YOUGAME_NO_WATCHDOG="1", MELEE_YOUGAME_TEST_SLIPPI_LOGIN="1")
        p = subprocess.Popen([a.exe, "play", "--skip-intro", "--max-frames", "3000", "--slippi-menus", "on"],
                             cwd=str(REPO / "rust"), env=e, stdin=subprocess.PIPE,
                             stdout=subprocess.PIPE if yougame else open(out / f"{name}-menu.log", "w"),
                             stderr=open(out / f"{name}-menu.err", "w"))
        if yougame:
            App(p, name.lower(), a.rooms_port, logf)
        return p

    procs = [spawn("A", True, "slippi_online_unranked_css.txt", a.mm_port + 100, "AAAA#001", "a.csv")]
    time.sleep(0.2 if a.slippi else 1.0)
    procs.append(spawn("B", not a.slippi, "slippi_online_b_unranked_css.txt", a.mm_port + 101, "BBBB#002", "b.csv"))
    for p in procs:
        try:
            p.wait(timeout=300)
        except subprocess.TimeoutExpired:
            p.kill()
    # a relaunched match window writes the CSVs after the menu process: bounded wait
    until = time.time() + 120
    while time.time() < until:
        rows = [len((out / f).read_text().split()) if (out / f).exists() else 0 for f in ("a.csv", "b.csv")]
        if min(rows) > a.frames or (a.slippi and rows[0] == 0):
            break
        time.sleep(2)
    mm.kill()
    errs = {n: (out / f"{n}-menu.err").read_text(errors="replace") if (out / f"{n}-menu.err").exists() else "" for n in "AB"}
    problems = []
    for n, t in errs.items():
        for line in t.splitlines():
            if line.startswith("voice:") or "device dump" in line or "came from" in line or "over 16 ms" in line or "HARD desync" in line:
                print(f"{n}: {line}")
        if "microphone open" in t and "(test tone)" not in t.split("microphone open", 1)[1][:15]:
            problems.append(f"{n} OPENED A REAL MICROPHONE")
    if "device dump" not in errs["B"]:
        problems.append("B's device was not the silent dump")
    # checksums: both sides' per-frame Slippi checksums equal
    try:
        A = (out / "a.csv").read_text().split()[1:]
        B = (out / "b.csv").read_text().split()[1:]
        d = [x for x, y in zip(A, B) if x != y]
        print(f"checksums: {min(len(A), len(B))} common frames, {len(d)} differ")
        if not A or d:
            problems.append("checksums differ or missing")
    except OSError as ex:
        problems.append(f"no checksum csv: {ex}")
    sess_on = {n: "voice: session on" in t for n, t in errs.items()}
    want_voice = a.off == 0 and not a.slippi
    rate, L, R = read_float_wav(out / "heard.wav")
    if want_voice:
        if not all(sess_on.values()):
            problems.append(f"voice session not on: {sess_on}")
        # loudness and side against the trace: per match frame, the placement's volume and pan; per 1/60 s of the
        # recording the 440 Hz level. Both are lined up by the session's first talking frame.
        tr = [l.split(",") for l in (out / "trace.csv").read_text().splitlines()[1:]] if (out / "trace.csv").exists() else []
        print(f"recording: {len(L) / max(rate, 1):.1f} s at {rate} Hz; trace rows {len(tr)}")
        if not tr or not L:
            problems.append("no trace or no recording")
        else:
            blk = rate // 60
            lv = [(tone_level(L[i:i + blk], rate, 440), tone_level(R[i:i + blk], rate, 440)) for i in range(0, len(L) - blk, blk)]
            talking = [i for i, (l, r) in enumerate(lv) if l + r > 1e-3]
            print(f"recording: 440 Hz present in {len(talking)} of {len(lv)} sixtieths")
            if len(talking) < 300:
                problems.append("player 1's tone barely in player 2's recording")
            # each trace row (a match frame, wall-clock stamped) against the recording at the same moment: the dump
            # thread logged its start time; the voice reaches the output ~LAG ms after it was spoken (jitter buffer)
            import re
            m = re.search(r"starts at unix ms (\d+)", errs["B"])
            t0 = int(m.group(1)) if m else 0
            LAG_MS = int(os.environ.get("VOICE_PAIR_LAG_MS", "120"))
            rows = []
            for row in tr:
                t = int(row[10]) - t0 + LAG_MS
                i = t * rate // 1000
                if 0 <= i and i + blk < len(L):
                    rows.append((float(row[7]), float(row[8]), tone_level(L[i:i + blk], rate, 440), tone_level(R[i:i + blk], rate, 440)))
            # the reference: the level where the formula says full volume, centred (close together): what the tone
            # comes out as through Opus at 100%; everything else is read against it
            full = [(l + r) / 2 for vol, pan, l, r in rows if vol > 0.97 and abs(pan) < 0.1]
            ref = sum(full) / max(len(full), 1)
            print(f"full volume, centred: 440 Hz level {ref:.4f} per ear (the tone is 0.25), {len(full)} sixtieths")
            buckets = {}
            for vol, pan, l, r in rows:
                buckets.setdefault(round(vol, 1), []).append((l, r, pan, vol))
            print("predicted volume -> recorded level per ear / menu level (left, right), predicted ears, mean pan, samples")
            worst = 0.0
            for b in sorted(buckets):
                xs = buckets[b]
                ml = sum(x[0] for x in xs) / len(xs) / max(ref, 1e-9)
                mr = sum(x[1] for x in xs) / len(xs) / max(ref, 1e-9)
                mp = sum(x[2] for x in xs) / len(xs)
                mv = sum(x[3] for x in xs) / len(xs)
                el = sum(x[3] * math.cos((x[2] + 1) * math.pi / 4) * math.sqrt(2) for x in xs) / len(xs)
                er = sum(x[3] * math.sin((x[2] + 1) * math.pi / 4) * math.sqrt(2) for x in xs) / len(xs)
                print(f"  {b:.1f} -> {ml:.3f} {mr:.3f}   predicted {el:.3f} {er:.3f}   pan {mp:+.2f}  n={len(xs)}")
                if len(xs) >= 20:
                    worst = max(worst, abs(ml - el), abs(mr - er))
            print(f"worst bucket error {worst:.3f} (of full scale 1.0)")
            side = [(l - r, pan) for vol, pan, l, r in rows if abs(pan) > 0.15 and l + r > 1e-3]
            agree = sum(1 for d, pan in side if (d < 0) == (pan > 0))
            print(f"side: {agree} of {len(side)} sixtieths louder on the fighter's side")
            if worst > 0.15:
                problems.append(f"loudness off the formula by {worst:.3f}")
            if side and agree < 0.9 * len(side):
                problems.append("side does not follow the pan")
    else:
        if any(sess_on.values()):
            problems.append(f"voice session on where it must not be: {sess_on}")
        sent = [l for t in errs.values() for l in t.splitlines() if "frames sent" in l and not l.split("(")[1].startswith("0 frames sent")]
        if sent:
            problems.append(f"frames sent: {sent}")
        if L:
            lvl = tone_level(L, rate, 440) + tone_level(R, rate, 440)
            print(f"recording: 440 Hz level {lvl:.6f} (must be ~0)")
            if lvl > 1e-3:
                problems.append("player 1's tone heard")
    print(f"fake STUN answered {stun.answered}; rooms events {len(rooms.events)}")
    print("PASS" if not problems else "FAIL: " + "; ".join(problems))


if __name__ == "__main__":
    main()
