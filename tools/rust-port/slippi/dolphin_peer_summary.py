#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Summary of one dolphin_peer.sh set: both sides' desync verdicts, the offline compare, rollbacks, disconnects, and
the network check.

    python -I dolphin_peer_summary.py OUTDIR [--games N] [--tsv]

Our side (ours.log): per game the match's agreed scene, "N final checksums, C compared with the peer: S soft, H HARD
desyncs", stale-checksum lines, the rollback total of the last status line, and any link-down / disconnect line.
Dolphin's side: d_checksums.txt (SLIPPI_CHECKSUM_LOG: every pad packet's (checksum frame, checksum), TX = its own,
RX = ours) split into games where the frame number restarts. Its verdict is recomputed by the ASM rule
(StartEngineLoop.asm: frames <= 84 skipped; low halves as s16 more than 1 apart = Hard, else a differing word = Soft):
the game's own compare is in the ASM and logs nothing, so d_peer.txt's REPORT line (end method 7, winner -2 = ended on
a Hard) is its own record of a Hard. Dolphin's rollbacks: d_peer.txt LOAD lines (savestate loads) per game, and the
.slp's repeated frames (slp_rollbacks.py). Offline: our finalized checksums (ours*.csv) against Dolphin's TX, every
common frame. Network: netwatch.txt must show only loopback TCP peers and loopback-bound UDP endpoints.
"""
import glob
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))


def s16(v):
    v &= 0xFFFF
    return v - 0x10000 if v & 0x8000 else v


def verdict(a, b):
    """'eq', 'soft' or 'hard' for two checksum words, by the ASM rule."""
    if a == b:
        return "eq"
    return "hard" if abs(s16(a) - s16(b)) > 1 else "soft"


def dolphin_games(path):
    """[{'tx': {cf: cs}, 'rx': {cf: cs}}] split where the pad frame restarts (a new game starts at frame 1). Each
    direction counts its own restarts: at a high round trip the old game's TX lines still come after the new game's
    first RX lines, and one shared "last frame" split those into extra games."""
    games = []
    if not os.path.exists(path):
        return games
    gi, last = {"tx": -1, "rx": -1}, {"tx": None, "rx": None}
    for ln in open(path, errors="replace"):
        p = ln.split()
        if len(p) < 8 or p[4] != "cf":
            continue
        d, frame, cf, cs = ("tx" if p[0] == "TX" else "rx"), int(p[3]), int(p[5]), int(p[7], 16)
        if gi[d] < 0 or (last[d] is not None and frame < last[d] - 60):
            gi[d] += 1
            while len(games) <= gi[d]:
                games.append({"tx": {}, "rx": {}, "txl": [], "rxl": []})
        last[d] = frame
        if cf > 1:
            games[gi[d]][d][cf] = cs
            games[gi[d]][d + "l"].append((cf, cs))
    return games


def tx_stale(lines, truth, endf):
    """The TX stale-checksum check (slippi-online.md 18.2): every pad packet's (checksum frame, checksum) against the
    sender's true finalized checksums. A packet is stale when its value is wrong for its frame but is the sender's own
    value of one of the 3 frames before (TriggerSendInput.asm FIND_CHECKSUM_LOOP leaving the previous packet's
    TXB_FINALIZED_FRAME_CHECKSUM under a new TXB_FINALIZED_FRAME). Returns (packets checked, stale, other wrong,
    first stale frames)."""
    n, stale, wrong, first = 0, 0, 0, []
    for cf, cs in lines:
        if cf <= 84 or cf > endf or cf not in truth:
            continue
        n += 1
        if cs == truth[cf]:
            continue
        if any(truth.get(cf - k) == cs for k in (1, 2, 3)):
            stale += 1
            if len(first) < 5:
                first.append(cf)
        else:
            wrong += 1
    return n, stale, wrong, first
    for ln in open(path, errors="replace"):
        p = ln.split()
        if len(p) < 8 or p[4] != "cf":
            continue
        d, frame, cf, cs = p[0], int(p[3]), int(p[5]), int(p[7], 16)
        if cur is None or (last is not None and frame < last - 60):
            cur = {"tx": {}, "rx": {}}
            games.append(cur)
        last = frame
        if cf > 1:
            cur["tx" if d == "TX" else "rx"][cf] = cs
    return games


# .slp Game Start external character ids (0x65 + 0x24 * port), in the names dolphin_drive.py's CSS table uses
EXT = ["falcon", "dk", "fox", "gnw", "kirby", "bowser", "link", "luigi", "mario", "marth", "mewtwo", "ness", "peach",
       "pikachu", "ics", "jigglypuff", "samus", "yoshi", "zelda", "sheik", "falco", "ylink", "drmario", "roy", "pichu",
       "ganon"]


def slp_chars(path):
    """The characters of a .slp's Game Start (players not empty), sorted; None if unreadable."""
    try:
        b = open(path, "rb").read()
        n = b[16]
        q = 16 + n
        if b[q] != 0x36:
            return None
        out = []
        for port in range(4):
            c, t = b[q + 0x65 + 0x24 * port], b[q + 0x66 + 0x24 * port]
            if t != 3:
                out.append(EXT[c] if c < len(EXT) else hex(c))
        return sorted(out)
    except (OSError, IndexError):
        return None


def ours_csvs(o):
    out = []
    first = os.path.join(o, "ours.csv")
    if os.path.exists(first):
        out.append(first)
    for g in range(2, 20):
        p = os.path.join(o, f"ours-g{g}.csv")
        if os.path.exists(p):
            out.append(p)
    res = []
    for p in out:
        m = {}
        for ln in open(p).read().split("\n")[1:]:
            if ln:
                f, c = ln.split(",")
                m[int(f)] = int(c, 16)
        res.append(m)
    return res


def peer_log(path):
    games, cur = [], None
    if not os.path.exists(path):
        return games
    for ln in open(path, errors="replace"):
        if ln.startswith("GAME_START"):
            cur = {"loads": 0, "report": None}
            games.append(cur)
        elif ln.startswith("LOAD") and cur is not None:
            cur["loads"] += 1
        elif ln.startswith("REPORT"):
            kv = dict(zip(ln.split()[1::2], ln.split()[2::2]))
            if cur is None:
                cur = {"loads": 0, "report": None}
                games.append(cur)
            cur["report"] = kv
    return games


def ours_games(path):
    txt = open(path, errors="replace").read() if os.path.exists(path) else ""
    lines = txt.splitlines()
    games, cur = [], None
    issues = []
    for ln in lines:
        m = re.search(r'match agreed after [0-9.]+s: "([^"]*)"', ln) or re.search(r"(Slippi match started.*)", ln)
        if m:
            if cur is not None and cur.get("finals") is None and "scene" in cur and not cur["scene"].startswith("Slippi"):
                cur["scene2"] = m.group(1)
                continue
            cur = {"scene": m.group(1), "finals": None, "compared": None, "soft": None, "hard": None, "stale": 0,
                   "rollbacks": None, "maxdepth": None, "slow": None}
            games.append(cur)
            continue
        if cur is None:
            continue
        m = re.search(r"Slippi: (\d+) final checksums, (\d+) compared with the peer: (\d+) soft, (\d+) HARD desyncs; "
                      r"tick work max (\d+) us, (\d+) of (\d+) ticks over 16 ms", ln)
        if m:
            cur.update(finals=int(m.group(1)), compared=int(m.group(2)), soft=int(m.group(3)), hard=int(m.group(4)),
                       slow=int(m.group(6)))
        if "stale remote checksum" in ln:
            cur["stale"] += 1
        m = re.search(r"rollbacks [0-9.]+/s \(total (\d+), max (\d+) frames\)", ln) or             re.search(r"final hashes \(through game frame \d+\), rollbacks (\d+) \(max depth (\d+)", ln)
        if m:
            cur["rollbacks"], cur["maxdepth"] = int(m.group(1)), int(m.group(2))
        m = re.search(r"Slippi: (\d+) frames with non-zero seed bits \((\d+) read the peer's pad byte, (\d+) the peer's own rolls\)", ln)
        if m:
            cur["seed"], cur["seed_pb"], cur["seed_pr"] = int(m.group(1)), int(m.group(2)), int(m.group(3))
        m = re.search(r"stalls (\d+), waits", ln)
        if m:
            cur["stalls"] = int(m.group(1))
    for ln in lines:
        if re.search(r"link is down|opponent disconnected|opponent left|taken over \((Disconnected|Failed)\)|"
                     r"could not start|no clean compare|DISCONNECT|desync|DESYNC|panicked|error", ln, re.I) and \
                "0 soft, 0 HARD" not in ln and "MELEE_DESYNC" not in ln:
            issues.append(ln.strip()[:240])
    return games, issues


def slp_rollbacks(path):
    try:
        r = subprocess.run([sys.executable, "-I", os.path.join(HERE, "slp_rollbacks.py"), path], capture_output=True,
                           text=True, timeout=120)
        m = re.search(r"rollbacks (\d+) max_depth (\d+)", r.stdout)
        return (int(m.group(1)), int(m.group(2))) if m else None
    except Exception:
        return None


def slp_diff(dolphin_slp, ours_slp):
    """slp_inputs_diff.py (it finds the one-frame numbering shift itself): (pre-frame differing, post-frame text)."""
    try:
        r = subprocess.run([sys.executable, "-I", os.path.join(HERE, "slp_inputs_diff.py"), dolphin_slp, ours_slp],
                           capture_output=True, text=True, timeout=300)
        pre = re.search(r"pre-frame: common port-frames (\d+), differing (\d+)", r.stdout)
        post = re.search(r"post-frame: (.*)", r.stdout)
        return (int(pre.group(1)), int(pre.group(2))) if pre else None, (post.group(1).strip() if post else r.stdout.strip()[-120:])
    except Exception as e:
        return None, f"slp_inputs_diff failed: {e}"


def netcheck(path, dolphin_pid):
    """(rows, problems, wildcard UDP binds of our build). A TCP peer must be loopback (a connected socket's extra
    "0.0.0.0:0 Bound" row is Windows bookkeeping); every Dolphin UDP endpoint must be bound to 127.0.0.1, so it cannot
    send off the machine. Our build's UDP socket may be bound to 0.0.0.0 (it only sends to the addresses the loopback
    mock gave it, and asks no STUN): listed apart."""
    bad, wild, n = [], set(), 0
    if not os.path.exists(path):
        return None, ["no netwatch.txt"], wild
    for ln in open(path, errors="replace"):
        p = ln.split()
        if len(p) < 5:
            continue
        n += 1
        pid = p[2]
        if p[3] == "TCP":
            remote = p[6] if len(p) > 6 else ""
            state = p[7] if len(p) > 7 else ""
            rip = remote.rsplit(":", 1)[0]
            if rip in ("127.0.0.1", "::1") or (rip in ("0.0.0.0", "::") and state in ("Bound", "Listen")):
                continue
            bad.append(ln.strip())
        elif p[3] == "UDP":
            lip = p[4].rsplit(":", 1)[0]
            if lip in ("127.0.0.1", "::1"):
                continue
            if pid == dolphin_pid:
                bad.append(ln.strip())
            else:
                wild.add(f"pid {pid} UDP {p[4]}")
    return n, bad, wild


def main():
    o = sys.argv[1]
    want = int(sys.argv[sys.argv.index("--games") + 1]) if "--games" in sys.argv else None
    og, issues = ours_games(os.path.join(o, "ours.log"))
    dg = dolphin_games(os.path.join(o, "d_checksums.txt"))
    pg = peer_log(os.path.join(o, "d_peer.txt"))
    oc = ours_csvs(o)
    dslp = sorted(glob.glob(os.path.join(o, "dslp", "*.slp")), key=os.path.getmtime)
    args = open(os.path.join(o, "args.txt")).readline().strip() if os.path.exists(os.path.join(o, "args.txt")) else o
    print(f"== {args}")
    m = re.match(r"dolphin_peer: (\w+) vs Dolphin (\w+),", args)
    want_chars = sorted([m.group(1), m.group(2)]) if m else None
    tot = dict(games=0, compared=0, o_soft=0, o_hard=0, o_stale=0, d_soft=0, d_hard=0, off=0, off_bad=0, o_rb=0, d_rb=0)
    n = max(len(og), len(dg), len(pg))
    for i in range(n):
        g = og[i] if i < len(og) else {}
        d = dg[i] if i < len(dg) else {"tx": {}, "rx": {}, "txl": [], "rxl": []}
        pl = pg[i] if i < len(pg) else {"loads": None, "report": None}
        # Dolphin's view: our reported checksums (RX) against its own (TX)
        # only up to the frame Dolphin's game ended on (its report), where it stops simulating
        endf = int(rep0["frames"]) if (rep0 := (pl.get("report") or {})).get("frames") else 1 << 30
        dv = [verdict(d["tx"][f], c) for f, c in d["rx"].items() if 84 < f <= endf and f in d["tx"]]
        ds, dh = dv.count("soft"), dv.count("hard")
        # offline: our finalized checksums against Dolphin's own, every common frame
        ours = oc[i] if i < len(oc) else {}
        common = sorted(f for f in set(ours) & set(d["tx"]) if f <= endf)
        offv = [verdict(d["tx"][f], ours[f]) for f in common]
        offbad = [f for f, v in zip(common, offv) if v != "eq"]
        oslp = os.path.join(o, "ours.slp" if i == 0 else f"ours-{i + 1}.slp")
        rb = slp_rollbacks(dslp[i]) if i < len(dslp) else None
        sd = slp_diff(dslp[i], oslp) if i < len(dslp) and os.path.exists(oslp) else (None, "no pair of .slp files")
        rep = pl.get("report") or {}
        print(f"  game {i + 1}: scene \"{g.get('scene', '-')}\"")
        # the pick check: the characters the .slp recorded must be the ones the set asked for (the Nov 28 batches took
        # the icon one row up on Dolphin's side in 11 of 18 sets without anything noticing)
        got = slp_chars(oslp) if os.path.exists(oslp) else None
        if want_chars:
            ok_pick = got == want_chars
            tot["pick_bad"] = tot.get("pick_bad", 0) + (0 if ok_pick else 1)
            print(f"    picks: asked {' + '.join(want_chars)}, .slp has {' + '.join(got) if got else '-'}"
                  + ("" if ok_pick else "  WRONG PICK"))
        print(f"    ours: {g.get('finals')} finals, {g.get('compared')} compared live, soft {g.get('soft')}, hard {g.get('hard')}, "
              f"stale {g.get('stale')}, rollbacks {g.get('rollbacks')} (max {g.get('maxdepth')}), stalls {g.get('stalls')}, slow ticks {g.get('slow')}")
        print(f"    dolphin: {len(dv)} compared (RX vs TX), soft {ds}, hard {dh}; savestate loads {pl.get('loads')}; "
              f".slp rollbacks {rb[0] if rb else '-'} (max {rb[1] if rb else '-'}); report end_method {rep.get('end_method', '-')} "
              f"winner {rep.get('winner', '-')} frames {rep.get('frames', '-')}")
        pre, post = sd
        slp_bad = (pre is None) or pre[1] > 0 or post != "no difference"
        tot["slp_bad"] = tot.get("slp_bad", 0) + (1 if slp_bad else 0)
        print(f"    .slp vs .slp: pre-frame {('%d/%d differing' % (pre[1], pre[0])) if pre else '-'}, post-frame {post}")
        print(f"    offline: {len(common) - len(offbad)}/{len(common)} of our finals equal Dolphin's"
              + (f"; first differing frames {offbad[:5]}" if offbad else ""))
        # TX stale check: Dolphin's packets against our finals (equal to its own where the offline compare passes);
        # ours (Dolphin's RX) against Dolphin's own TX values
        dts = tx_stale(d["txl"], ours, endf)
        ots = tx_stale(d["rxl"], d["tx"], endf)
        print(f"    tx stale check: Dolphin {dts[0]} packets, {dts[1]} stale, {dts[2]} other wrong"
              + (f" (first stale {dts[3]})" if dts[3] else "")
              + f"; ours {ots[0]} packets, {ots[1]} stale, {ots[2]} other wrong" + (f" (first stale {ots[3]})" if ots[3] else ""))
        tot["d_txstale"] = tot.get("d_txstale", 0) + dts[1]
        tot["o_txstale"] = tot.get("o_txstale", 0) + ots[1]
        tot["o_txwrong"] = tot.get("o_txwrong", 0) + ots[2]
        print(f"    seed bits: ours logged {g.get('seed', '-')} frames with non-zero seed bits ({g.get('seed_pb', '-')} read the "
              f"peer's byte, {g.get('seed_pr', '-')} the peer's rolls); "
              f"max rollback depth ours {g.get('maxdepth')}")
        tot["seed"] = tot.get("seed", 0) + (g.get("seed") or 0)
        tot["seed_pb"] = tot.get("seed_pb", 0) + (g.get("seed_pb") or 0)
        tot["seed_pr"] = tot.get("seed_pr", 0) + (g.get("seed_pr") or 0)
        tot["maxdepth"] = max(tot.get("maxdepth", 0), g.get("maxdepth") or 0)
        tot["games"] += 1 if g.get("finals") is not None or d["tx"] else 0
        tot["compared"] += len(common)
        tot["off"] += len(common)
        tot["off_bad"] += len(offbad)
        for k, v in (("o_soft", g.get("soft")), ("o_hard", g.get("hard")), ("o_stale", g.get("stale")),
                     ("o_rb", g.get("rollbacks")), ("d_rb", pl.get("loads"))):
            tot[k] += v or 0
        tot["d_soft"] += ds
        tot["d_hard"] += dh
    dpid = ""
    ap = os.path.join(o, "args.txt")
    if os.path.exists(ap):
        m = re.search(r"dolphin pid (\d+)", open(ap).read())
        dpid = m.group(1) if m else ""
    nn, bad, wild = netcheck(os.path.join(o, "netwatch.txt"), dpid)
    disc = [x for x in issues if re.search(r"link is down|disconnect|left|taken over|could not start", x, re.I)]
    print(f"  issues in ours.log ({len(issues)}):")
    for x in issues[:12]:
        print(f"    {x}")
    drive = open(os.path.join(o, "drive.log"), errors="replace").read().strip().splitlines() if os.path.exists(os.path.join(o, "drive.log")) else []
    print(f"  drive: {drive[-1] if drive else '-'}")
    print(f"  network: {nn} socket rows, {len(bad)} not loopback" + ("".join(f"\n    {b}" for b in bad[:5]))
          + (f"; our build's wildcard UDP binds: {', '.join(sorted(wild))}" if wild else ""))
    ok = (want is None or tot["games"] >= want) and tot["o_hard"] == 0 and tot["d_hard"] == 0 and tot["off_bad"] == 0 \
        and not disc and not bad and tot["o_soft"] == 0 and tot["d_soft"] == 0 and tot.get("slp_bad", 0) == 0 \
        and tot.get("o_txstale", 0) == 0 and tot.get("o_txwrong", 0) == 0 and tot.get("pick_bad", 0) == 0
    row = (f"ROW\tgames {tot['games']}/{want if want else '-'}\tframes compared {tot['compared']}\t"
           f"ours soft {tot['o_soft']} hard {tot['o_hard']} stale {tot['o_stale']}\tdolphin soft {tot['d_soft']} hard {tot['d_hard']}\t"
           f"offline differing {tot['off_bad']}\ttx stale dolphin {tot.get('d_txstale', 0)} ours {tot.get('o_txstale', 0)}\t"
           f"seed-bit frames {tot.get('seed', 0)} (peer byte {tot.get('seed_pb', 0)}, peer rolls {tot.get('seed_pr', 0)}) max depth {tot.get('maxdepth', 0)}\twrong picks {tot.get('pick_bad', 0)}\tslp games differing {tot.get('slp_bad', 0)}\trollbacks ours {tot['o_rb']} dolphin {tot['d_rb']}\tdisconnects {len(disc)}\t"
           f"non-loopback sockets {len(bad)}\t{'PASS' if ok else 'FAIL'}")
    print(row)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
