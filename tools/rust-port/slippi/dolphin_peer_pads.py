#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Pad scripts (MELEE_PAD_SCRIPT) that take our build from its main menu to the Unranked online select, put the CSS
hand on one character and lock in, for dolphin_peer.sh. No OS input: these are the engine's own scripted pads.

    python -I dolphin_peer_pads.py CHAR OUTDIR [--direct] -> pads_g1.txt (boot -> Unranked or Direct -> pick -> Start)
                                                      OUTDIR/pads_gn.txt (a set's next select: Start locks in again)

The hand starts at (-31, -21.5) on our online select and moves 1.24 units a frame at full deflection on either axis
(measured with MELEE_SLIPPI_CSS_TRACE, 976a7b995). Targets are the icon centres of dolphin_drive.py's CSS table (the same
retail coordinates), so the hand lands within 0.62 of a centre: well inside an icon (about 7 x 7).
A set's later select keeps the fighter (Slippi's CSS does too), so its script only waits for the select and presses
Start; dolphin_peer.sh checks the agreed scene of every game, so a wrong pick shows up in the summary.
"""
import importlib.util
import os
import sys

START = (-31.0, -21.5)
SPEED = 1.24
# the main menu -> 1P -> Online -> Unranked (tools/rust-port/menus/slippi_online_unranked_css_1start.txt)
NAV = """# dolphin_peer_pads.py: main menu -> 1P -> Online -> Unranked
60 0000 0 0
2 0100 0 0
40 0000 0 0
6 0000 0 -100
20 0000 0 0
6 0000 0 -100
20 0000 0 0
2 0100 0 0
60 0000 0 0
60 0000 0 0
2 0100 0 0
60 0000 0 0
150 0000 0 0
"""


def css_table():
    here = os.path.dirname(os.path.abspath(__file__))
    spec = importlib.util.spec_from_file_location("dolphin_drive", os.path.join(here, "dolphin_drive.py"))
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m.CSS


def main():
    direct = "--direct" in sys.argv
    args = [a for a in sys.argv[1:] if a != "--direct"]
    if len(args) != 2:
        raise SystemExit(__doc__)
    name, out = args
    nav = NAV.rstrip("\n")
    if direct:
        # Direct is one row below Unranked (tools/rust-port/menus/slippi_online_css.txt): one more down before its A
        old = "60 0000 0 0\n60 0000 0 0\n2 0100 0 0\n"
        assert nav.count(old) == 1
        nav = nav.replace(old, "60 0000 0 0\n60 0000 0 0\n6 0000 0 -100\n20 0000 0 0\n2 0100 0 0\n").replace("-> Unranked", "-> Direct")
    css = css_table()
    if name not in css:
        raise SystemExit(f"dolphin_peer_pads: unknown character {name} (one of {' '.join(sorted(css))})")
    tx, ty = css[name]
    nx = round((tx - START[0]) / SPEED)
    ny = round((ty - START[1]) / SPEED)
    lines = [nav, f"# {name}: hand to {tx},{ty}"]
    if nx:
        lines.append(f"{abs(nx)} 0000 {100 if nx > 0 else -100} 0")
        lines.append("6 0000 0 0")
    if ny:
        lines.append(f"{abs(ny)} 0000 0 {100 if ny > 0 else -100}")
    lines += ["10 0000 0 0", "2 0100 0 0", "30 0000 0 0"]
    # Direct: the session's first game goes to the stage select for slot 0, later ones for the loser
    # (slippi_css.rs; Slippi's rule). Start once a second until that select opens (the winner's first Start locks in
    # and its select never opens), then seek Dream Land and pick it, as tools/rust-port/menus/slippi_set_a_g1.txt does
    sss = ["until 9 1000 2 60", "30 0000 0 0"]
    sss += ["seek 28 100 0 1 12 360", "seek 28 -100 0 1 12 720", "seek 28 0 100 3 30 30"] * 8
    sss += ["10 0000 0 0", "3 0100 0 0", "until 8", "30000 0000 0 0"]
    lines += sss if direct else ["2 1000 0 0", "30000 0000 0 0"]
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, "pads_g1.txt"), "w", newline="\n") as f:
        f.write("\n".join(lines) + "\n")
    with open(os.path.join(out, "pads_gn.txt"), "w", newline="\n") as f:
        f.write("# dolphin_peer_pads.py: a set's next select (the fighter is kept): wait for it, Start locks in\n"
                "until 8\n90 0000 0 0\n" + ("\n".join(sss) if direct else "2 1000 0 0\n30000 0000 0 0") + "\n")


if __name__ == "__main__":
    main()
