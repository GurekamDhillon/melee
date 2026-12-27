#!/usr/bin/env python3
"""Stage looks, the parts of the fighters, songs, effects files and menu files in running games. page_check.sh runs it.

    GW_ISO_VANILLA=... python looks_check.py --exe melee --looks DIR --out DIR [stages rotation effects live looks-online]

DIR is a mods folder as the game writes it, with these in it (installed from the site; nothing of it goes into git):
  nucleus-1-stage-grnba to -4-stage-grnba   four looks for Battlefield that change only the look
  nucleus-5-stage-grnba                     one with other ground
  nucleus-1x-looks                          parts of fighters, two of them (or more) with Fox's laser
  nucleus-21-fx, -22-fx                     two of Fox's effects files
  nucleus-31-audio, -32-audio               two songs of the same name
  nucleus-41-menu                           a menu file

  effects       four matches of level 9 players, 3600 frames: the state hash of every frame is the same without a mod and
                with two stage looks on, with a look on every part, with a song and a menu file
  looks-online  GD netplay and Slippi on loopback, three games of 3600 frames each: looks on one side, then Fox against Fox
                with other lasers. The same hashes, each side shows its own looks, the shuffle moves once a game
  stages        a look with other ground is only a look online: both play on the disc's; mounted by hand it stops the
                search, and nothing is sent
  live          50 matches in one run, each with other looks, song and effects file: no crash, memory flat after ten
  rotation      two matches, a new start, two matches: all four looks

Headless, muted, loopback only. Prints ok or FAIL lines, exit 0 when all are ok. The disc's path is never printed.
"""
import argparse, json, os, pathlib, random, re, shutil, signal, socket, subprocess, sys, time

REPO = pathlib.Path(__file__).resolve().parents[3]
STAGES = [f"nucleus-{n}-stage-grnba" for n in range(1, 5)]
GROUND = "nucleus-5-stage-grnba"
BATTLEFIELD = 31
failed = False


def say(good, text):
    global failed
    failed |= not good
    print(("ok   " if good else "FAIL ") + text, flush=True)
    return good


class Side:
    """A mods folder of its own, and the games that use it."""

    def __init__(self, name, on=(), parts=None, mods=None):
        self.dir = A.out / name
        shutil.rmtree(self.dir, ignore_errors=True)
        self.mods = self.dir / "mods"
        self.mods.mkdir(parents=True)
        for m in mods if mods is not None else on:
            shutil.copytree(A.looks / m, self.mods / m)
        self.turn(on, parts)

    def turn(self, on, parts=None):
        (self.mods / ".looks").mkdir(exist_ok=True)
        (self.mods / ".looks" / "parts.json").write_text(json.dumps(parts or {}))
        new = self.mods / "enabled.new"
        new.write_text("\n".join(on) + "\n")
        new.rename(self.mods / "enabled.txt")

    def shown(self):
        f = self.mods / ".looks" / "stages.json"
        return json.loads(f.read_text())["GrNBa"]["shown"] if f.is_file() else []

    def env(self, **more):
        d = str(self.dir)
        env = {k: v for k, v in os.environ.items() if not k.startswith("MELEE_")}
        return env | {
            "MELEE_CARD": "0", "MELEE_VOLUME": "0", "MELEE_WINDOW_HIDDEN": "1", "MELEE_WINDOW_UNFOCUSED": "1", "MELEE_INPUT": "n",
            "MELEE_PAD_IGNORE_ADAPTER": "1", "MELEE_KEYBOARD": "0", "MELEE_NETPLAY_BIND": "127.0.0.1", "MELEE_LADDER_API_LOOPBACK": "9", "MELEE_LADDER_ACCOUNT": d + "/ladder-account.json",
            "MELEE_LADDER_NO_BROWSER": "1", "MELEE_LADDER_ISSUER": "http://127.0.0.1:9", "MELEE_SKIN_SEEDS": "0", "MELEE_NUCLEUS_API": "http://127.0.0.1:9", "MELEE_NUCLEUS_DIR": d + "/nucleus",
            "MELEE_PAD_SCRIPT": str(A.out / "none.txt"),
        } | more

    def start(self, log, args, **env):
        cmd = [A.exe, "play", "--iso", os.environ["GW_ISO_VANILLA"], "--headless", "--mods", str(self.mods), *map(str, args)]
        self.log = self.dir / log
        with open(self.log, "wb") as f:
            return subprocess.Popen(cmd, cwd=self.dir, env=self.env(**env), stdout=f, stderr=subprocess.STDOUT)

    def text(self):
        return self.log.read_text(errors="replace")


def rows(path):
    if not path.is_file():
        return {}
    return dict(re.split(r"[ ,]", line, maxsplit=2)[:2] for line in path.read_text().splitlines()[1:] if line)


def lasers():
    """Fox's lasers, by mod: the id of each in parts.json."""
    return [f"{f.parent.parent.name}/{f.name}" for f in sorted(A.looks.glob("nucleus-1?-looks/looks/Fx-0-*.dat"))]


def all_parts(ports):
    """The first look of every part, for these ports."""
    first = {}
    for f in sorted(A.looks.glob("nucleus-1?-looks/looks/*.dat")):
        pl, slot, _ = f.stem.split("-")
        first.setdefault(f"{pl} {slot}", f"{f.parent.parent.name}/{f.name}")
    return {f"{p} {k}": v for p in ports for k, v in first.items()}


def part_mods():
    return sorted(m.name for m in A.looks.glob("nucleus-1?-looks"))


def effects():
    parts = all_parts([1, 2])
    matches = {"falcon/cpu9,fox/cpu9,32": [], "marth/cpu9,sheik/cpu9,31": ["GrNBa"], "fox/cpu9,falco/cpu9,28": [], "peach/cpu9,samus/cpu9,8": []}
    for k, match in enumerate(matches):
        got = {}
        for name, on, picks in [("nothing", [], None), ("stage looks", STAGES[:2], None), ("parts", part_mods(), parts), ("a song and a menu file", ["nucleus-31-audio", "nucleus-41-menu"], None)]:
            s = Side(f"effects-{k}-{name.replace(' ', '-')}", on, picks)
            sound = [] if "song" in name else ["--no-audio"]
            code = s.start("run.log", ["--match", match, "--stocks", 99, "--items", "VERY HIGH" if k == 3 else "OFF", "--max-frames", 3800, *sound], MELEE_TURBO="1", MELEE_HASH_LOG=str(s.dir / "hash.txt")).wait(1800)
            lines = (s.dir / "hash.txt").read_text().splitlines()
            got[name] = lines
            used = {"nothing": "", "stage looks": ": nucleus-" if matches[match] else "", "parts": "effects: port ", "a song and a menu file": ""}[name]
            same = next((i for i, (x, y) in enumerate(zip(got["nothing"], lines)) if x != y), None) is None and len(lines) == len(got["nothing"]) >= 3600
            worn = len(set(re.findall(r"effects: port \d [^\n]*", s.text())))
            say(code == 0 and same and used in s.text(), f"{match}, {name}: {len(lines)} frames, {'the same' if same else 'OTHER'} hashes" + (f", {worn} fighters' looks given" if worn else ""))


def free_port():
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def calm_pads(path, seed):
    """Shots, jabs, hops, shields and small steps: a game that four stocks do not end early."""
    dice, lines = random.Random(seed), ["240 0000 0 0"]
    for _ in range(260):
        lines += [dice.choice(["3 0200 0 0", "3 0200 0 0", "3 0100 0 0", "3 0400 0 0", "12 0040 0 0", "4 0000 40 0\n4 0000 -40 0"]), f"{dice.randint(6, 20)} 0000 0 0"]
    path.write_text("\n".join(lines) + "\n")
    return str(path)


def pair(kind, name, host, guest, fighters, stage=BATTLEFIELD):
    """One game of two linked players; the frames both have, and how many differ."""
    a, b = free_port(), free_port()
    fight = REPO / "tools/rust-port/netplay"
    pads = [str(fight / "np_fight.txt"), str(fight / "np_fight2.txt")]
    if kind == "gd":
        common = ["--no-audio", "--stocks", 99, "--time-secs", 70, "--max-frames", 4500, "--np-lag-ms", 20, "--np-loss-pct", 2, "--np-bind", "127.0.0.1"]
        h = ["--netplay", "host", "--np-port", a, "--match", f"{fighters[0]},{stage}", "--np-seed", 4242]
        g = ["--netplay", "join", f"127.0.0.1:{a}", "--match", fighters[1]]
    else:
        pads = [calm_pads(A.out / f"calm{seed}.txt", seed) for seed in (1, 2)]
        ck = {"fox": 2, "falcon": 0, "marth": 9}
        common = ["--no-audio", "--slippi-lag-ms", 30, "--slippi-loss-pct", 1, "--slippi-frames", 3700, "--slippi-delay", 2]
        h = ["--slippi-host", "--slippi-peer", f"127.0.0.1:{b}", "--slippi-port", a, "--slippi-char", ck[fighters[0]], "--slippi-stage", stage]
        g = ["--slippi-peer", f"127.0.0.1:{a}", "--slippi-port", b, "--slippi-char", ck[fighters[1]]]
    p = host.start(f"{name}.log", common + h + ["--np-hash-out", host.dir / f"{name}.csv"], MELEE_PAD_SCRIPT=pads[0], MELEE_SLIPPI_TEST_RNG_OFFSET="1234")
    time.sleep(1)
    q = guest.start(f"{name}.log", common + g + ["--np-hash-out", guest.dir / f"{name}.csv"], MELEE_PAD_SCRIPT=pads[1], MELEE_SLIPPI_TEST_RNG_OFFSET="1234")
    q.wait(900), p.wait(900)
    x, y = rows(host.dir / f"{name}.csv"), rows(guest.dir / f"{name}.csv")
    both = x.keys() & y.keys()
    return len(both), sum(x[k] != y[k] for k in both)


def looks_online():
    laser = lasers()
    for kind in ["gd", "slippi"]:
        for what in ["one side", "both sides"]:
            fighters = ("fox", "marth") if what == "one side" else ("fox", "fox")
            # what was chosen for port 2 offline must not show on the other player
            host = Side(f"online-{kind}-{what[:4]}-host", STAGES + part_mods(), {"1 Fx 0": laser[0], "2 Fx 0": laser[1], "2 Ms trail": all_parts([2]).get("2 Ms trail", "")})
            guest = Side(f"online-{kind}-{what[:4]}-guest", part_mods() if what == "both sides" else [], {"1 Fx 0": laser[1], "2 Fx 0": laser[0]} if what == "both sides" else None)
            seen = []
            for game in range(1, 4):
                frames, other = pair(kind, f"game{game}", host, guest, fighters)
                logs = [s.text() for s in (host, guest)]
                worn = [sorted(set(re.findall(r"effects: port (\d) \S+: (?!the disc)", t))) for t in logs]
                rollbacks = [max(map(int, re.findall(r"(\d+) rollbacks|rollbacks (\d+)", t)[-1:] and [n for m in re.findall(r"(\d+) rollbacks|rollbacks (\d+)", t) for n in m if n]), default=0) for t in logs]
                seen.append(host.shown())
                look = re.findall(r"stage looks: match \d+, GrNBa: (\S+)", logs[0])
                good = frames >= 3600 and other == 0 and worn == [["1"], ["2"] if what == "both sides" else []] and "nucleus-" in "".join(look) and "GrNBa: nucleus-" not in logs[1]
                say(good, f"{kind}, looks on {what}, game {game}: {frames} frames in both, {other} other; looks in ports {worn}; the host's stage {look}; most rollbacks {max(rollbacks)}")
            say([len(s) for s in seen] == [1, 2, 3] and len(set(seen[-1])) == 3, f"{kind}, {what}: the shuffle moved once a game: {seen[-1]}")


def stages():
    # ticked, and it changes the ground: online the disc's stage wears the look, so its ground stays
    host, guest = Side("ground-host", [GROUND]), Side("ground-guest")
    frames, other = pair("slippi", "game", host, guest, ("fox", "marth"))
    t = host.text()
    say(frames >= 3600 and other == 0 and f"GrNBa: {GROUND}" in t and "left out" not in t, f"other ground online: only the look, {frames} frames in both, {other} other")
    for name, mod, says in [("search-ticked", GROUND, None), ("search-mounted", "my-stage", "Turn off My Stage to play on Slippi.")]:
        s = Side(name, [GROUND])
        if says:
            (s.mods / GROUND).rename(s.mods / mod)
            (s.mods / mod / "mod.json").write_text('{"name": "My Stage", "kind": "stage"}')
            s.turn([mod])
        port = free_port()
        with open(s.dir / "mm.log", "wb") as f:
            mm = subprocess.Popen([sys.executable, "-I", str(REPO / "tools/rust-port/slippi/mock_mm.py"), "--port", str(port)], stdout=f, stderr=subprocess.STDOUT)
        env = {"MELEE_RETAIL_FIRST": "1", "MELEE_PAD_SCRIPT": str(REPO / "tools/rust-port/menus/slippi_online_css.txt"), "MELEE_SLIPPI_MM_URL": f"ws://127.0.0.1:{port}/v1/queue", "MELEE_SLIPPI_NP_PORT": str(free_port()),
               "MELEE_SLIPPI_TEST_CODE": "AAAA#001", "MELEE_SLIPPI_DIRECT_CODE": "BBBB#002", "MELEE_SLIPPI_NP_MAX_SECONDS": "20"}
        try:
            code = s.start("run.log", ["--skip-intro", "--no-audio", "--max-frames", 3000, "--slippi-menus", "on"], **env).wait(400)
        finally:
            mm.terminate()
            mm.wait()
        heard = len(re.findall(r"join|connect|ticket|paired", (s.dir / "mm.log").read_text(errors="replace")))
        good = (says in s.text() and heard == 0) if says else (heard > 0 and "to play on Slippi" not in s.text())
        say(code == 0 and good, f"{mod} {'mounted by hand' if says else 'ticked'}: matchmaking heard {heard} lines" + (f', the select says "{says}"' if says else ""))


def menu_pads(matches, frames):
    """The real menus to Battlefield, that many times; the last lines wait on the stage select."""
    lines = [l.strip() for l in open(REPO / "tools/rust-port/play/fastpick_bf.txt") if l.strip() and l[0] != "#"]
    at = [i for i, l in enumerate(lines) if l == "100 0000 0 0"]
    again = ["100 0000 0 0", *lines[at[-1] + 1:-2], "until 2 0100 3 40", f"{frames} 0000 0 0", "3 1000 0 0", "17 0000 0 0", "45 1160 0 0", "until 8 1000 3 40", "60 0000 0 0", "until 9 1000 3 40"]
    return ["until 1 1000 3 40", "200 0000 0 0", "3 0004 0 0", "60 0000 0 0", "until 8 0100 3 60", *lines[at[0]:at[-1] - 1], "until 9 1000 3 40", *again * matches, "100 0000 0 0"]


def memory(text, matches):
    """MB of the game after that many matches: its arena and its system heap."""
    m = re.search(rf"mem after {matches} matches.*?arena used (\d+) KB.*?system heap (\d+) KB", text)
    return (int(m[1]) + int(m[2])) // 1024 if m else 0


def live(matches=50):
    laser, fx, song = lasers(), ["nucleus-21-fx", "nucleus-22-fx"], ["nucleus-31-audio", "nucleus-32-audio"]
    mods = STAGES + part_mods() + fx + song
    kit = lambda n: (STAGES + part_mods() + [fx[n % 2], song[n // 2 % 2]], {"1 Fx 0": laser[n % len(laser)], "2 Fx 0": laser[(n + 1) % len(laser)]})
    s, bare = Side("live", *kit(0), mods=mods), Side("live-without")

    def start(side):
        (side.dir / "pad.txt").write_text("\n".join(menu_pads(matches, 240)) + "\n")
        return side.start("run.log", ["--skip-intro", "--max-frames", matches * 800 + 2000], MELEE_TURBO="1", MELEE_ENGINE_LOG="1", MELEE_MEM_EVERY="60", MELEE_PAD_SCRIPT=str(side.dir / "pad.txt"))

    p, q = start(s), start(bare)
    seen = 0
    with open(s.log, errors="replace") as f:
        while p.poll() is None or f.tell() < os.path.getsize(s.log):
            line = f.readline()
            if not line.endswith("\n"):
                time.sleep(0.05)
            elif re.search(r"scene vs ", line) and "heartbeat" not in line:
                seen += 1
                s.turn(*kit(seen))
                # the game looks at enabled.txt after a second without work, and plays a match in less
                p.send_signal(signal.SIGSTOP)
                time.sleep(1.2)
                p.send_signal(signal.SIGCONT)
    q.wait(600)
    t = s.text()
    looks = re.findall(r"stage looks: match \d+, GrNBa: (\S+)", t)
    banks = set(re.findall(r"path /?EfFxData\.dat = entry (\d+)", t))
    say(p.returncode == 0 and seen >= matches and "panicked" not in t, f"{seen} matches, exit {p.returncode}")
    say({l for l in looks} == set(STAGES) and all(len(set(looks[i:i + 4])) == 4 for i in range(0, len(looks) - 3, 4)), f"{len(looks)} loads of Battlefield, every four of them all four looks")
    given = len(re.findall(r"effects: port 1 Fox: Laser", t))
    say(given >= matches * 9 // 10 and len(banks) >= 2, f"another laser given {given} times, {len(banks)} effects files used")
    mb = [[memory(x, n) for n in (1, 11, matches)] for x in (t, bare.text())]
    # a run without mods grows too: that is the measure
    say(all(sum(mb, [])) and (mb[0][2] - mb[0][1]) - (mb[1][2] - mb[1][1]) <= 16, f"memory after 1, 11 and {matches} matches: {mb[0]} MB, without mods {mb[1]} MB")


def rotation():
    s = Side("rotation", STAGES)
    (s.dir / "pad.txt").write_text("\n".join(menu_pads(2, 240)) + "\n")
    got = []
    for run in (1, 2):
        code = s.start(f"run{run}.log", ["--skip-intro", "--no-audio", "--max-frames", 9500], MELEE_TURBO="1", MELEE_PAD_SCRIPT=str(s.dir / "pad.txt")).wait(900)
        got.append(re.findall(r"stage looks: match \d+, GrNBa: (\S+)", s.text()))
    say([len(g) for g in got] == [2, 2] and set(sum(got, [])) == set(STAGES) and code == 0, f"two matches, a new start, two matches: {got}")


p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
p.add_argument("--exe", required=True, type=lambda s: str(pathlib.Path(s).resolve()))
for name in ["--looks", "--out"]:
    p.add_argument(name, required=True, type=lambda s: pathlib.Path(s).resolve())
CHECKS = {"stages": stages, "rotation": rotation, "effects": effects, "live": live, "looks-online": looks_online}
p.add_argument("checks", nargs="*", choices=[[], *CHECKS])
A = p.parse_args()
A.out.mkdir(parents=True, exist_ok=True)
(A.out / "none.txt").write_text("60 0000 0 0\n")
for c in A.checks or CHECKS:
    print(f"-- {c}", flush=True)
    CHECKS[c]()
sys.exit(failed)
