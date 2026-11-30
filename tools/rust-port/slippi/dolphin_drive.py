#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Drive one local-test Slippi Dolphin (run_np_dolphin.ps1) through its pad pipe, closed loop on its state log.

No OS input: buttons go to the named pipe \\\\.\\pipe\\<Name>slippibot1 that Dolphin's pipe controller reads
(SLIPPI_PIPE_PREFIX). Progress is read back from MELEE_DOLPHIN_STATELOG (one line per frame: frame, the scene word at
0x80479D30, then the words of MELEE_DOLPHIN_STATELOG_ADDRS, which must be ADDRS below).

    python -I dolphin_drive.py --name A --state OUT/state_A.txt --char 2 [--pads padgen:SEED:PORT] [--frames N]

Steps: main menu -> 1P menu (Slippi's Online Play) -> Online submenu -> Direct -> online CSS -> the character
(cursor over its icon, A) -> START -> code entry (autocompleted from Slippi/direct-codes.json, else typed) -> START
(confirm) -> search; once the opponent is connected the game starts. In game, --pads feeds the session pad generator
(the same rb_gen as `melee slippi-netplay --padgen`) for this port, one pad per frame as the state log advances.
"""
import argparse
import os
import struct
import sys
import time

# words logged per frame (after frame and scene): MenuFlow (cur_menu, prev_menu, hovered_selection),
# r13-0x5060 (online mode, app state), r13-0x49AC (CSS: door count, scene request, character selected), the global
# frame counter, HSD_PadMasterStatus[0], mnCharSel_804A0BC0[0] (port 1's CSSCursorData), and that cursor's x and y
# (+0xC, +0x10). The cursor is heap-allocated at the same address on every boot of this build (deterministic), so
# its fields can be logged by address; css_goto needs them as the last two words.
ADDRS = "804a04f0,804d6640,804d6cf4,80479d60,804c1fac,804a0bc0,81155a8c,81155a90"


def log(m):
    print(f"drive: {m}", flush=True)


class Dolphin:
    def __init__(self, name, state, pipe=""):
        # Windows: the named pipe of SLIPPI_PIPE_PREFIX; Linux (--pipe): the FIFO <userdir>/Pipes/slippibot1
        self.pipe_name = pipe or rf"\\.\pipe\{name}slippibot1"
        self.state = state
        self.pipe = None
        self.fh = None
        self.last = None
        self.buf = ""

    def open(self, timeout=60):
        t = time.time()
        while time.time() - t < timeout:
            try:
                if os.name == "nt":
                    self.pipe = open(self.pipe_name, "wb", buffering=0)
                else:
                    # a FIFO: a non-blocking open fails (ENXIO) until Dolphin has opened its end, so a Dolphin
                    # that never boots cannot hang the driver
                    fd = os.open(self.pipe_name, os.O_WRONLY | os.O_NONBLOCK)
                    os.set_blocking(fd, True)
                    self.pipe = os.fdopen(fd, "wb", buffering=0)
                break
            except OSError:
                time.sleep(0.25)
        if not self.pipe:
            raise SystemExit("drive: pipe never appeared")
        while time.time() - t < timeout:
            try:
                self.fh = open(self.state)
                return
            except OSError:
                time.sleep(0.25)
        raise SystemExit("drive: no state log")

    def cmd(self, s):
        # bytes, LF only: a text-mode pipe writes CRLF, and Dolphin's pipe parser then drops every command
        self.pipe.write((s + "\n").encode())
        self.pipe.flush()

    def poll(self):
        """Newest state line as a list of ints (frame, scene, *ADDRS)."""
        d = self.fh.read()
        if d:
            self.buf += d
            lines = self.buf.split("\n")
            self.buf = lines[-1]
            for ln in reversed(lines[:-1]):
                p = ln.split()
                if len(p) >= 2:
                    self.last = [int(p[0])] + [int(x, 16) for x in p[1:]]
                    break
        return self.last

    def frames(self, n):
        s = self.poll()
        start = s[0] if s else 0
        t = time.time()
        while time.time() - t < 30:
            s = self.poll()
            if s and s[0] < start:
                start = s[0]  # the logged frame counter restarts at a scene change (the game's end)
            if s and s[0] >= start + n:
                return s
            time.sleep(0.004)
        raise SystemExit("drive: Dolphin stopped advancing")

    def tap(self, btn, hold=3, after=8):
        self.cmd(f"PRESS {btn}")
        self.frames(hold)
        self.cmd(f"RELEASE {btn}")
        self.frames(after)

    def until(self, pred, what, timeout=60):
        t = time.time()
        while time.time() - t < timeout:
            s = self.poll()
            if s and pred(s):
                return s
            time.sleep(0.01)
        raise SystemExit(f"drive: timed out waiting for {what} (state {self.fmt()})")

    def fmt(self):
        s = self.last
        return "none" if not s else " ".join([str(s[0])] + [f"{x:08x}" for x in s[1:]])


def major(s):
    return s[1] >> 24


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--name", required=True)
    ap.add_argument("--state", required=True)
    ap.add_argument("--pipe", default="", help="the pad pipe's path (Linux: <userdir>/Pipes/slippibot1)")
    ap.add_argument("--explore", default="", help="space-separated taps (A, B, START, D_DOWN...) then report")
    ap.add_argument("--play", default="", help="X,Y or a character name (CSS table): the full flow, picking that character")
    ap.add_argument("--pads", type=int, default=1, help="seed of the scripted in-game pads")
    ap.add_argument("--frames", type=int, default=3600, help="in-game frames to play (the game may end first)")
    ap.add_argument("--timeout", type=int, default=600)
    ap.add_argument("--mode", default="direct", choices=["direct", "unranked"])
    ap.add_argument("--games", type=int, default=1, help="games in a row (unranked/direct: the CSS comes back on the same link, START locks in again)")
    ap.add_argument("--lras", action="store_true", help="after --frames in-game frames, hold L+R+A+START until the game ends (LRAS: ends the game for both sides)")
    ap.add_argument("--sd", action="store_true", help="after --frames in-game frames, run off the stage (stick held to one side, no buttons; the side flips every 6 s) until the game ends on stocks")
    ap.add_argument("--css-timeout", type=int, default=180, help="seconds to wait for the CSS after a game")
    ap.add_argument("--hold", default="3,12", help="MIN,MAX: frames each random in-game pad is held (default 3,12; 1,2 changes "
                    "it almost every frame, so the peer's repeat-the-last-pad prediction misses and it rolls back deeper)")
    a = ap.parse_args()
    d = Dolphin(a.name, a.state, a.pipe)
    d.open()
    d.until(lambda s: major(s) in (1, 8), "main menu")
    d.frames(30)
    log(f"main menu: {d.fmt()}")
    if a.play:
        play(d, a)
        return
    for t in a.explore.split():
        if t == "direct":
            to_direct(d)
        elif t.startswith("w"):
            d.frames(int(t[1:]))
        elif t.startswith("G:"):  # G:x,y  steer the CSS hand there (needs the cursor x/y words as the last two)
            x, y = map(float, t[2:].split(","))
            n = len(d.poll())
            css_goto(d, x, y, n - 2, n - 1)
        elif t.startswith("S:"):  # S:x,y:N  hold the main stick at (x, y) for N frames, then centre it
            _, xy, n = t.split(":")
            d.cmd("SET MAIN " + xy.replace(",", " "))
            d.frames(int(n))
            d.cmd("SET MAIN 0.5 0.5")
            d.frames(4)
        else:
            d.tap(t)
        log(f"after {t}: {d.fmt()}")


# CSS hand position (CSSCursorData x, y) over each icon: the icon's hit box centre (mncharsel.c, mnCharSel_803F0A48's
# icons[], ICONBNDS_COL*/ICONROWHT_*) with the hand's hotspot offset. The old offset (+5.5, from Kirby: centre 0.1,9.5 ->
# hand 0,15) put the target on the top/mid row edge: in batch 3 (Nov 28) every Dolphin pick whose hand settled at y > 15.0
# took the icon one row up (Falco -> Dr. Mario, Fox -> Mario, ICs -> Bowser, Young Link -> Ganondorf; 11 of 18 sets, read
# from the .slp) and every one at y <= 15.0 took the mid row. The hit test is the token's, not the hand's: the token sits at
# hand + (2.7, -2.0) (mncharsel.rs, the 804A0BD0 model's x8/xC from the 804A0BC0 cursor's xC/x10), so the hand goes to
# the icon centre - (2.7, -2.0). Dr. Mario at hand x -27.0 was Mario (Nov 29, port/dolphinmatrix c01).
_COLS = [-30.0, -24.4, -17.4, -10.4, -3.4, 3.6, 10.6, 17.6, 24.4, 30.2]
_ROWS = {"top": (20.0, 13.0), "mid": (13.0, 6.0), "btm": (6.0, -1.0)}
_LAYOUT = {
    "top": ["drmario", "mario", "luigi", "bowser", "peach", "yoshi", "dk", "falcon", "ganon"],
    "mid": ["falco", "fox", "ness", "ics", "kirby", "samus", "zelda", "link", "ylink"],
    "btm": [None, "pichu", "pikachu", "jigglypuff", "mewtwo", "gnw", "marth", "roy", None],
}
# bottom-row edges that differ from the column grid: Pichu starts at -23.4, Roy ends at 23.6
_EDGE = {"pichu": (-23.4, -17.4), "roy": (17.6, 23.6)}
CSS = {}
for _row, _names in _LAYOUT.items():
    for _i, _n in enumerate(_names):
        if _n:
            _l, _r = _EDGE.get(_n, (_COLS[_i], _COLS[_i + 1]))
            _t, _b = _ROWS[_row]
            # the hand stops at x = 26 on the right (its token at 28.7, inside the last column)
            CSS[_n] = (min(round((_l + _r) / 2 - 2.7, 1), 25.8), round((_t + _b) / 2 + 2.0, 1))


def f32(w):
    return struct.unpack(">f", struct.pack(">I", w))[0]


def css_goto(d, x, y, xi, yi, tol=0.6):
    """Steer the CSS hand (CSSCursorData x at +0xC, y at +0x10; their words are columns xi, yi) to (x, y), then
    wait until it has settled there before the caller presses A (phase 4 picked the wrong character now and then:
    pipe commands take effect a frame or two late, so the hand was still moving). Near the target the stick is
    held just past the dead zone (a smaller deflection does not move the hand), and once centred the hand must stay
    inside the tolerance and still over 8 frames, else it is steered again."""
    def k(e, g):
        v = max(-0.5, min(0.5, e / g))
        if abs(e) >= tol * 0.5 and abs(v) < 0.16:
            v = 0.16 if v > 0 else -0.16
        return 0.5 + (v if abs(e) >= tol * 0.5 else 0.0)
    cx = cy = 0.0
    for _attempt in range(8):
        for _ in range(400):
            s = d.frames(1)
            cx, cy = f32(s[xi]), f32(s[yi])
            ex, ey = x - cx, y - cy
            if abs(ex) < tol * 0.5 and abs(ey) < tol * 0.5:
                break
            g = 16.0 if max(abs(ex), abs(ey)) < 4.0 else 8.0
            d.cmd(f"SET MAIN {k(ex, g):.3f} {k(ey, g):.3f}")
        d.cmd("SET MAIN 0.5 0.5")
        d.frames(4)
        prev = None
        ok = True
        for _ in range(8):
            s = d.frames(1)
            cx, cy = f32(s[xi]), f32(s[yi])
            if abs(x - cx) >= tol or abs(y - cy) >= tol or (prev and max(abs(cx - prev[0]), abs(cy - prev[1])) > 0.05):
                ok = False
                break
            prev = (cx, cy)
        if ok:
            log(f"hand settled at {cx:.2f},{cy:.2f} (target {x},{y})")
            return
    raise SystemExit(f"drive: the CSS hand did not settle at {x},{y} (last {cx:.2f},{cy:.2f})")


def in_game(s):
    # SCENE_ONLINE_IN_GAME: major 8, minor 2 (the scene word is cur major, pending major, prev major, minor)
    return major(s) == 8 and (s[1] & 0xFF) == 2


def play(d, a):
    to_mode(d, 1 if a.mode == "unranked" else 2)
    # Sheik has no icon: Slippi's online CSS (Online/Menus/CSS/InitSheikSelector.s, FN_SZThink) shows an "S"/"Z"
    # button under Zelda's card once Zelda is picked; A with the hand inside it toggles the selection to 0x13
    sheik = a.play == "sheik"
    x, y = CSS["zelda" if sheik else a.play] if (sheik or a.play in CSS) else map(float, a.play.split(","))
    for game in range(1, a.games + 1):
        if game > 1:
            # Slippi online: after a game the CSS comes back (unranked: idle, the fighter kept); START searches again
            d.until(lambda s: major(s) == 8 and not in_game(s) and (s[3] >> 24) in (1, 2), "the online CSS again", timeout=a.css_timeout)
            d.frames(90)
            log(f"game {game}: back at the CSS: {d.fmt()}")
        n = len(d.poll())
        if not d.poll()[4] & 0xFF:
            css_goto(d, x, y, n - 2, n - 1)
            d.tap("A", after=20)
            if not d.poll()[4] & 0xFF:
                raise SystemExit(f"drive: no character under the hand at {a.play}")
            if sheik:
                # the S button's bounds: x -16.28..-13.73, y -20.23..-18.45 (TPO_BOUNDS_BUTTON_S_TOP/HEIGHT/LEFT/RIGHT)
                css_goto(d, -15.0, -19.35, n - 2, n - 1, tol=0.5)
                d.tap("A", after=20)
                log("sheik: toggled the Zelda/Sheik selector")
        if a.mode == "unranked":
            # START: lock in and search (no code entry)
            d.tap("START", after=30)
        else:
            # START: lock in and open the code entry; Z takes the autocomplete suggestion (Slippi/direct-codes.json of
            # this throwaway user dir); START and A confirm; then the search runs
            d.tap("START", after=60)
            d.tap("Z", after=20)
            d.tap("START", after=20)
            d.tap("A", after=30)
        log(f"searching: {d.fmt()}")
        d.until(in_game, "the online game", timeout=a.timeout)
        s = d.poll()
        play_game(d, a, s, a.pads + 7919 * (game - 1))


def play_game(d, a, s, seed):
    log(f"in game at log frame {s[0]}: {d.fmt()}")
    # scripted pads: a new random pad every 3-12 frames, from --pads (a plain LCG, so a run is repeatable)
    rng = seed * 2654435761 & 0xFFFFFFFF
    def r(n):
        nonlocal rng
        rng = (rng * 1103515245 + 12345) & 0x7FFFFFFF
        return (rng >> 8) % n
    buttons = ["A", "B", "X", "Z", "L", "R"]
    hold_min, hold_max = (max(1, int(v)) for v in a.hold.split(","))
    start = s[0]
    held = set()
    while True:
        s = d.poll()
        if not in_game(s):
            log(f"left the game at log frame {s[0]} ({s[0] - start} frames in): {d.fmt()}")
            break
        if s[0] - start >= a.frames:
            log(f"played {a.frames} frames")
            if a.sd and not a.lras:
                for b in list(held):
                    d.cmd(f"RELEASE {b}")
                held.clear()
                d.cmd("SET C 0.5 0.5")
                log("running off the stage until the game ends")
                side, t0 = 0.0, time.time()
                while in_game(d.poll()):
                    if time.time() - t0 > 400:
                        raise SystemExit("drive: the game did not end while running off the stage")
                    d.cmd(f"SET MAIN {side:.2f} 0.5")
                    for _ in range(360):
                        if not in_game(d.poll()):
                            break
                        d.frames(1)
                    side = 1.0 - side
                s = d.poll()
                log(f"left the game at log frame {s[0]} (stocks out): {d.fmt()}")
            if a.lras:
                for b in list(held):
                    d.cmd(f"RELEASE {b}")
                held.clear()
                d.cmd("SET MAIN 0.5 0.5")
                d.cmd("SET C 0.5 0.5")
                for b in ("L", "R", "A", "START"):
                    d.cmd(f"PRESS {b}")
                    held.add(b)
                log("LRAS held")
                s = d.until(lambda s: not in_game(s), "the game's end after LRAS", timeout=60)
                log(f"left the game at log frame {s[0]} after LRAS: {d.fmt()}")
            break
        for b in list(held):
            d.cmd(f"RELEASE {b}")
        held.clear()
        if r(3):
            b = buttons[r(len(buttons))]
            if b != "L" or r(4) == 0:  # few shields
                d.cmd(f"PRESS {b}")
                held.add(b)
        d.cmd(f"SET MAIN {r(101) / 100:.2f} {r(101) / 100:.2f}")
        d.cmd(f"SET C {0.5 if r(4) else r(101) / 100:.2f} 0.5")
        d.frames(hold_min + r(hold_max - hold_min + 1))
    for b in held:
        d.cmd(f"RELEASE {b}")
    d.cmd("SET MAIN 0.5 0.5")


def to_direct(d):
    to_mode(d, 2)


def to_mode(d, want):
    """Online submenu (MenuFlow.cur_menu 8) -> Unranked (hovered 1) or Direct (2) -> the online CSS in that mode."""
    s = d.until(lambda s: (s[2] >> 24) == 8 and (s[3] >> 16) & 0xFF == 1, "online submenu, logged in")
    for _ in range(10):
        h = s[2] & 0xFFFF
        if h == want:
            break
        d.tap("D_DOWN" if h < want else "D_UP", after=10)
        s = d.poll()
    d.tap("A")
    d.until(lambda s: major(s) == 8 and (s[3] >> 24) == want, f"online CSS, mode {want}")
    d.frames(30)


if __name__ == "__main__":
    main()
