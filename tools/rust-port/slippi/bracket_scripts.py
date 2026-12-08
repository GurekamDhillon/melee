"""Pad scripts for the bracket procedure's end-to-end run (menu_bracket_procedure.sh): one per side and game.

usage: bracket_scripts.py OUTDIR SIDE FIRST [--skip-strikes N]
  SIDE   a | b (b moves the cursor right once more: another fighter)
  FIRST  1: this side strikes first in game 1 (the site's coin), else 0
  --fallback: the set page's procedure (the select only locks in at `ready`)
  --skip-strikes N: this side lets its first N game-1 strike turns time out (the site strikes at random); the first
                    mover only (its turns are apart: the next cue is the other side's turn or `ready`)
Writes OUTDIR/<side>-g1.txt, <side>-g2.txt, <side>-g3.txt. The scripts follow the procedure's cues (`untilp`, `seekpress`:
melee_platform/src/script.rs), so they hold whatever the other side does and however long the site takes.
"""
import sys

CUE_MY_CHAR, CUE_MY_STAGE, CUE_READY, CUE_DONE = 1, 2, 4, 8


def fighter(side):
    s = ["24 0000 0 100", "10 0000 0 0"]
    if side == "b":
        s += ["16 0000 100 0", "10 0000 0 0"]
    return s + ["2 0100 0 0", "30 0000 0 0"]


def stage_turn(skip=False):
    if skip:
        # the turn is shown and left to its clock: wait until it is no longer this side's (the site's random one)
        return [f"untilp {CUE_MY_STAGE}", "# left to time out", "60 0000 0 0", f"untilp {CUE_READY | 128}"]
    # steer to an open stage and press A on it until the move went out (seekpress: melee_platform/src/script.rs)
    return [f"untilp {CUE_MY_STAGE}", "seekpress 2 20 1200", "20 0000 0 0"]


def fallback(out, side):
    # the set page runs the procedure (bracket_web_moves.py plays both pages): the select waits for `ready`, then Start
    # locks in (the chooser's stage is the site's, applied by itself) until the match
    lock = [f"untilp {CUE_READY}", "30 0000 0 0", "until 2 1000 2 60", "600 0000 0 0"]
    g1 = [f"# bracket procedure, side {side}, fallback, game 1", "until 8", "150 0000 0 0", *fighter(side), *lock]
    for g, lines in ((1, g1), (2, [f"# fallback, game 2", *lock]), (3, [f"# fallback, game 3", *lock])):
        with open(f"{out}/{side}-g{g}.txt", "w", newline="\n") as f:
            f.write("\n".join(lines) + "\n")


def main():
    out, side, first = sys.argv[1], sys.argv[2], sys.argv[3] == "1"
    if "--fallback" in sys.argv:
        return fallback(out, side)
    skip = int(sys.argv[sys.argv.index("--skip-strikes") + 1]) if "--skip-strikes" in sys.argv else 0
    # 1-2-1: each side makes two strike moves (the first mover one, then the last; the other two in a row)
    turns = 2
    g1 = [
        f"# bracket procedure, side {side}, game 1 (first mover: {first}): the ladder opens the select by itself",
        "until 8",
        "150 0000 0 0",
        *fighter(side),
        f"untilp {CUE_MY_CHAR}",
        f"untilp !{CUE_MY_CHAR} 1000 3 30",
    ]
    for k in range(turns):
        g1 += stage_turn(skip=k < skip)
    g1 += [f"untilp {CUE_READY | CUE_DONE}", "600 0000 0 0"]
    # the select comes back with the fighter kept and goes on to the stage select by itself: no menu presses here (the
    # script swaps in while the select may already be on the stage select)
    later = lambda g: [
        f"# bracket procedure, side {side}, game {g}: ban or pick, then the declaration (winner first)",
        *stage_turn(),
        f"untilp {CUE_MY_CHAR}",
        f"untilp !{CUE_MY_CHAR} 1000 3 30",
        f"untilp {CUE_READY | CUE_DONE}",
        "600 0000 0 0",
    ]
    for g, lines in ((1, g1), (2, later(2)), (3, later(3))):
        with open(f"{out}/{side}-g{g}.txt", "w", newline="\n") as f:
            f.write("\n".join(lines) + "\n")


main()
