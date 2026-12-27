#!/usr/bin/env python3
"""The merge checks (docs/rust-port/notes/gate.md). Run them through gate.sh, which loads the workspace's .env
(GW_ISO_VANILLA: needed, never printed).

  bash tools/rust-port/gate.sh [--only STEP,..] [--skip STEP,..] [--exe FILE] [--list]             (STEP may hold * and ?)

Builds the game and its tests once, then runs all checks side by side, as many at a time as the free memory allows, and
prints each result with its time. Logs and outputs stay in build/gate/<step>/. The goal is 3 minutes (BUDGET): a new
check goes into the table below only if it finds something the others cannot, and says so in one line.

The exe under test is the `fast` profile's (incremental; its output is byte-identical to release, notes/buildspeed.md).
--exe runs the game checks and the rollback speed guard on a finished exe: `release.py ship` does, in the unpacked package."""
import argparse, fnmatch, json, os, random, re, shutil, signal, subprocess, sys, threading, time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
WIN = os.name == "nt"
BASH = shutil.which("bash")  # by its path: Windows would start WSL's bash for the bare name
OUT = REPO / "build" / "gate"
TARGET = Path(os.environ.get("CARGO_TARGET_DIR") or REPO / "build" / "cargo")
# our own copy (Windows: with its PDB, the rollback mask): on Linux the tests' build puts another exe in its place
EXE = OUT / "build" / ("melee.exe" if WIN else "melee")
BUDGET = 180    # seconds
# a shipped exe knows melee.rs and the owner's sign-in: no ladder, no sign-in page, no account file, no skins from the site, and
# its uploads go to a dead port. For games only: auth.rs builds the client id and the issuer into the exe when cargo has them
OFFLINE = {"MELEE_LADDER_CLIENT_ID": "?", "MELEE_LADDER_ISSUER": "http://127.0.0.1:9", "MELEE_LADDER_NO_BROWSER": "1",
           "MELEE_LADDER_ACCOUNT": (OUT / "no-account.json").as_posix(), "MELEE_LADDER_API_LOOPBACK": "9",
           "MELEE_SKIN_SEEDS": "0",
           "MELEE_SPEED": "4"}  # and their clock runs four times as fast: in real time a match mostly waits (--exe: real time)
KEEP_MB = int(os.environ.get("GATE_KEEP_MB", 2000))  # left free for the machine's other programs
GAMES = int(os.environ.get("GATE_GAMES", 99))        # game checks at a time, of one or two games each
# several checkouts on one machine: a command that prints a line once our games may run, and ends their turn when its input closes
TURN = os.environ.get("GATE_TURN")
# builds through a compiler wrapper (notes/fastbuild.md): it starts more than one compile, for all of them, only into free memory
WRAPPED = os.environ.get("RUSTC_WORKSPACE_WRAPPER", (REPO / "rust/.cargo/config.toml").is_file())

GOLDEN = '"$EXE" golden --engine tu --iso "$GW_ISO_VANILLA" --out "$OUT/a.csv" --scenario {0} --frames {1}'
SAME = GOLDEN + ' && "$PY" "$T/compare_golden.py" docs/rust-port/golden/{0}.csv "$OUT/a.csv"'
SLP = 'bash "$T/slippi/own_slp_check.sh" "$OUT" $PORT'
CARGO = "cd rust && cargo"
# the crates whose own tests need no C oracle (the oracle suites: attic.py restore oracles). Always with -p melee: without it
# cargo picks other features and builds every crate again
TESTS = ("test --no-run --message-format=json-render-diagnostics --profile fast --lib --bins --test all --test script_host --test asset_lookalike "
         "-p melee -p melee_net -p melee_gx -p melee_platform -p melee_engine -p melee_core -p melee_ladder -p melee_modes")

# name, memory at its peak in MB, command. In a command: $EXE; $OUT, the step's own directory; $PORT, the first of its
# eight UDP ports; $T, tools/rust-port; $PY.
GAME = [
    # the long ones and those that take much memory come first: beside small ones they would never find enough
    # scripted netplay plays the same game whatever the timing and the GX decode path (rv25)
    ("np-play", 3300, 'bash "$T/netplay/np_det_check.sh" "$EXE" "$OUT" play'),
    # a rollback run with render interpolation: no crash, no mismatch, a flat system heap (rv26)
    ("interp-sync", 1100, 'bash "$T/interp_rollback_check.sh" "$EXE" "$OUT" sync'),
    ("interp-async", 1100, 'bash "$T/interp_rollback_check.sh" "$EXE" "$OUT" async'),
    # our online and offline recordings play back exactly
    *((f"own-offline-{c}", 600, f'bash "$T/slippi/own_offline_slp_check.sh" "$OUT" {c}') for c in ("mario-fox", "ics-zelda")),
    # scripted netplay again, over the Slippi wire in the real play loop: two runs equal, the script fed once per frame in order (rv30)
    ("slippi-d2", 3000, 'bash "$T/slippi/slippi_script_check.sh" "$EXE" "$OUT" d2'),
    ("slippi-asym", 3000, 'bash "$T/slippi/slippi_script_check.sh" "$EXE" "$OUT" asym'),
    ("interp-pair", 2200, 'bash "$T/interp_rollback_check.sh" "$EXE" "$OUT" pair'),
    # the first bubble of a peer's quick chat faulted (owner crash, Dec 12); also the only run through matchmaking, a
    # best-of-3 set and its rematch select
    ("slippi-chat", 1500, 'bash "$T/slippi/slippi_script_check.sh" "$EXE" "$OUT" chat'),
    ("slippi-d0", 1500, 'bash "$T/slippi/slippi_script_check.sh" "$EXE" "$OUT" d0'),
    *((f"own-slp-{c}", 1300, f"{SLP} {c}") for c in ("bf", "fd", "fod", "ys", "dl", "ps")),
    # headless pairs: each delay, native and Slippi wire (rv32, rv36)
    *((f"np-{c}", 1200, f'bash "$T/netplay/np_det_check.sh" "$EXE" "$OUT" hl-{c}')
      for c in ("netplay-d2", "netplay-d0", "slippi-d2", "slippi-d0", "slippi-d0v2", "slippi-d2v4")),
    # the C build's recorded per-frame hashes
    ("golden-falcon-fox", 200, SAME.format("pad_falcon_fox_fd", 1801)),
    ("golden-marth-sheik", 200, SAME.format("pad_marth_sheik_bf", 1801)),
    ("golden-fox-falco", 200, SAME.format("cpu_fox_falco_dl", 3601)),
    ("golden-peach-samus", 200, SAME.format("cpu_peach_samus_ys_items", 3601)),
    ("synctest", 600, '"$EXE" synctest --engine tu --depth 4 --frames 240 --golden docs/rust-port/golden/pad_falcon_fox_fd.csv'),
    # peers' and files' settings refused or clamped; mutated retail archives through the parser (src/hardening.rs)
    ("hardening", 300, '"$EXE" hardening-check --iso "$GW_ISO_VANILLA" --fuzz-iters 400'),
    ("gx-tickets", 500, '"$EXE" gx-ticket-check'),
    ("interp-switch", 100, '"$EXE" interp-switch-check'),
    ("gx-mode", 500, 'bash "$T/gx_mode_check.sh" "$EXE" "$OUT"'),
    # the game's own sound calls mix to exactly the C build's capture; no sound without a voice or its bank
    ("audio", 200, GOLDEN.format("pad_falcon_fox_fd", 1800) + ' --audio --audio-preroll 29 --audio-wav "$OUT/a.wav" '
                   '&& [ "$("$PY" "$T/wavhash.py" "$OUT/a.wav" | tee /dev/stderr)" = "6106 0xf4956676e79a4037" ]'),
    ("sfx", 700, 'OUT="$OUT/sfx" bash "$T/sfx/sfx_check.sh"'),
]
# read the sources only
LINTS = [
    ("lint-logic", 200, '"$PY" "$T/lint_logic.py"'),          # game logic only in src/tu/, no new second copy
    ("lint-rbstatics", 100, '"$PY" "$T/rbstatics_lint.py"'),  # no unreviewed static a rollback load could rewind
    ("lint-viewlogic", 100, '"$PY" "$T/viewlogic_lint.py"'),  # no unreviewed read of a window-dependent camera value
]


class Step:
    def __init__(self, name, mb, cmd, after=(), env=None, cwd=REPO, limit=600, quiet=False):
        self.name, self.mb, self.cmd, self.after, self.env, self.cwd = name, mb, cmd, after, env or {}, cwd
        self.limit, self.quiet, self.ok = limit, quiet, None
        if WRAPPED and name.startswith("build"):
            self.mb = 1000

    def start(self, port):
        self.dir = OUT / self.name.replace("/", "_")
        shutil.rmtree(self.dir, ignore_errors=True)
        self.dir.mkdir(parents=True)
        self.log = self.dir / "log.txt"
        env = {**os.environ, "EXE": EXE.as_posix(), "OUT": self.dir.as_posix(), "PORT": str(port), "PY": Path(sys.executable).as_posix(),
               "T": (REPO / "tools/rust-port").as_posix(), "MELEE_DESYNC_DIR": (self.dir / "desyncs").as_posix(), **self.env}
        cmd = [BASH, "-c", self.cmd] if isinstance(self.cmd, str) else self.cmd
        build = self.name.startswith("build")
        kw = {"creationflags": 0x08000000 | (0x4000 if build else 0)} if WIN else {"start_new_session": True}  # no window; builds below normal
        self.t0 = time.monotonic()
        with open(self.log, "wb") as f:
            self.p = subprocess.Popen(cmd, cwd=self.cwd, env=env, stdin=subprocess.DEVNULL, stdout=f, stderr=subprocess.STDOUT, **kw)

    def stop(self):
        if self.p.poll() is None:
            if WIN:
                subprocess.run(["taskkill", "/T", "/F", "/PID", str(self.p.pid)], capture_output=True)
            else:
                os.killpg(self.p.pid, signal.SIGKILL)
            self.p.wait()

    def finish(self):
        self.s = time.monotonic() - self.t0
        text = self.log.read_text("utf-8", "replace")
        lines = [l for l in text.splitlines() if l.strip()]
        self.ok = self.p.returncode == 0
        if not self.ok:
            print(f"FAIL {self.name:<20} {self.s:5.1f} s  exit {self.p.returncode}, see {self.log.relative_to(REPO).as_posix()}")
            told = [l for l in lines if any(w in l for w in ("FAIL", "panicked", "error:", "error[", "MISMATCH"))]
            for l in (told or lines)[-8:]:
                print("     " + l[:220])
        elif not self.quiet:
            print(f"ok   {self.name:<20} {self.s:5.1f} s  {lines[-1].strip()[:110] if lines else ''}")
        sys.stdout.flush()
        return text


def free_mb():
    """What new processes can take: free RAM, on Windows also what is left of the commit limit."""
    if not WIN:
        return next(int(l.split()[1]) for l in open("/proc/meminfo") if l.startswith("MemAvailable")) // 1024
    import ctypes
    m = (ctypes.c_ulonglong * 8)()
    ctypes.cast(m, ctypes.POINTER(ctypes.c_uint))[0] = 64
    ctypes.windll.kernel32.GlobalMemoryStatusEx(m)
    return min(m[2], m[4]) >> 20


def unit_steps(log, known):
    """One step per test program that cargo has linked by now and that is not in `known`. Each test runs in its own process
    (.cargo/config.toml): the engine's, which load the disc, four at a time."""
    out = []
    for line in log.read_text("utf-8", "replace").split("\n")[:-1]:  # (the last one may not be complete)
        m = json.loads(line) if line.startswith('{"reason":"compiler-artifact"') else {}
        if m.get("executable") and m["profile"]["test"] and m["executable"] not in known:
            known.add(m["executable"])
            pkg = Path(m["manifest_path"]).parent
            big = pkg.name in ("melee", "melee_engine", "melee_modes")
            out.append(Step(f"unit-{pkg.name}/{m['target']['name']}", 200, [m["executable"]], quiet=True, cwd=pkg,
                            # its frame-time limits (acquire.rs) fail beside other work; on Windows it goes before all other work
                            after=("*",) if m["target"]["name"] == "melee_platform" and not WIN else (),
                            env={"CARGO_MANIFEST_DIR": str(pkg), "RUST_TEST_THREADS": "4" if big else "8"}))
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--only", default="*")
    ap.add_argument("--skip", default="")
    ap.add_argument("--exe", type=Path)
    ap.add_argument("--list", action="store_true")
    a = ap.parse_args()
    # agents' game windows are invisible, and no check leaves this machine
    os.environ.update(MELEE_WINDOW_HIDDEN="1", MELEE_WINDOW_UNFOCUSED="1", MELEE_NETPLAY_BIND="127.0.0.1")
    if WIN and "CARGO_TARGET_DIR" in os.environ and REPO not in TARGET.parents and not os.environ.get("ALLOW_SHARED_TARGET"):
        sys.exit(f"gate: CARGO_TARGET_DIR={TARGET} is outside this worktree (notes/buildspeed.md; ALLOW_SHARED_TARGET=1 allows it)")

    steps = [Step("build", 5000, f'{CARGO} build -p melee --profile fast && cp "{(TARGET / "fast").as_posix()}"/{"melee.{exe,pdb}" if WIN else "melee"} "$OUT"', limit=3600),
             # what ships has the real-net feature: its code compiles only here, and from the sources as they are (the wrapper's
             # copies can hide that a file lacks an import). The same call writes the MIR the console-arithmetic lint reads
             Step("build-check", 4000, '"$PY" "$T/semantics_lint.py"', limit=3600, env={"QUICKBUILD": "exact"}),
             *(Step(*l) for l in LINTS),
             Step("build-tests", 6000, f"{CARGO} {TESTS}", after=("build",), limit=3600),
             *(Step(*g, after=("build",), env=OFFLINE) for g in GAME)]
    if a.exe:
        global EXE
        EXE = a.exe.resolve(strict=True)
        OFFLINE["MELEE_SPEED"] = "1"
        steps = [s for s in steps if s.name in {g[0] for g in GAME}]
        steps.append(Step("snapguard", 700, 'bash "$T/perf/snapguard.sh" --exe "$EXE"', after=("*",)))  # timed: runs alone
    pick = lambda n, pats: any(fnmatch.fnmatch(n, p) for p in pats.split(","))
    want = lambda s: pick(s.name, a.only) and not pick(s.name, a.skip)
    todo = [s for s in steps if want(s)]
    for p in filter(None, f"{a.only},{a.skip}".split(",")):  # (the test programs' steps are known only after their build)
        if not p.startswith("unit") and not any(pick(s.name, p) for s in steps):
            sys.exit(f"gate: no step is called {p} (--list)")
    if a.list:
        print("\n".join(f"{s.name:<20} {s.cmd}" for s in todo))
        return 0
    if not os.environ.get("GW_ISO_VANILLA"):
        sys.exit("gate: GW_ISO_VANILLA not set")

    t0, live, done, tests, programs = time.monotonic(), [], [], 0, set()
    turn, answer, idle = None, [], 0.0
    ports = 20000 + 256 * random.randrange(100)  # eight per step, below the ports the system hands out
    # a commit marked as not ready must not reach rust-port: 05170ab54 did (2026-11-23) and online fights flickered
    git = lambda *c: subprocess.run(["git", *c], cwd=REPO, capture_output=True, text=True).stdout
    base = git("rev-parse", "-q", "--verify", "pub/rust-port") or git("rev-parse", "-q", "--verify", "origin/rust-port")
    log = git("log", "--format=%h %s", f"{base.strip()}..HEAD") if base else ""
    wip = "\n".join(l for l in log.splitlines() if re.search(r"^\w+ (WIP|DO NOT MERGE)( |:|$)|\(NOT merge-ready\)|NOT MERGE-READY", l))
    if wip:
        print("FAIL wip: commits marked not merge-ready are on this branch:\n" + wip)
    lost = []  # a package's test files are one program (tests/all.rs): one that no `mod` line names would never run
    for tests_dir in (f.parent for f in REPO.glob("rust/*/tests/all.rs")):
        files = list(tests_dir.glob("*.rs"))
        named = "".join(f.read_text("utf-8") for f in [*files, tests_dir.parent / "Cargo.toml"])
        lost += [f for f in files if not re.search(rf'^(mod {f.stem};|name = "{f.stem}")', named, re.M)]
    if lost:
        print("FAIL tests: missing in their tests/all.rs: " + ", ".join(f.relative_to(REPO).as_posix() for f in lost))
    try:
        while todo or live:
            over = [s for s in live if s.p.poll() is not None or time.monotonic() - s.t0 > s.limit]
            for s in live:
                if s.name == "build-tests":  # its programs run while it links the next ones
                    todo += filter(want, unit_steps(s.log, programs))
            for s in over:
                s.stop()
                live.remove(s)
                done.append(s)
                text = s.finish()
                if s.name == "build-tests" and s.ok and not programs:
                    s.ok = False
                    print(f"FAIL {s.name}: cargo names no test program")
                elif s.name.startswith("unit-"):
                    tests += sum(int(l.split()[3]) for l in text.splitlines() if l.startswith("test result: ok."))
            if turn and not any(s.env is OFFLINE for s in todo + live):
                turn.stdin.close()
            failed = {s.name for s in done if not s.ok}
            waiting = {s.name for s in todo + live}
            for s in list(todo):
                if failed & set(s.after):
                    todo.remove(s)
                    s.ok = False
                    done.append(s)
                    print(f"skip {s.name}: {' '.join(s.after)} failed")
                    continue
                if "*" in s.after and waiting != {s.name} or waiting & set(s.after):
                    continue
                if TURN and s.env is OFFLINE:
                    if not turn:
                        turn = subprocess.Popen([BASH, "-c", TURN], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                                creationflags=0x08000000 if WIN else 0)  # no window
                        threading.Thread(target=lambda: answer.append(turn.stdout.readline()), daemon=True).start()
                    if not answer:
                        continue
                    if not answer[0]:
                        sys.exit(f"gate: the games got no turn from {TURN}")
                # a game takes its memory in its first seconds; a compiler's peak comes late, so a build's stays reserved.
                # Two builds at once, or games beside one, only when there is room for all of it
                coming = sum(x.mb for x in live if x.name.startswith("build") or time.monotonic() - x.t0 < 8)
                if live and free_mb() - coming - KEEP_MB < s.mb or s.env is OFFLINE and sum(x.env is OFFLINE for x in live) >= GAMES:
                    continue
                s.start(ports)
                ports += 8
                todo.remove(s)
                live.append(s)
            idle += 0 if live or not todo else 0.05  # nothing to do but wait for the games' turn
            time.sleep(0.05)
    finally:
        for s in live:
            s.stop()
        if turn:
            turn.stdin.close()
    if tests:
        print(f"ok   {'unit':<20} {tests} tests pass")
    took = time.monotonic() - t0 - idle
    slow = ", ".join(f"{s.name} {s.s:.0f} s" for s in sorted((s for s in done if hasattr(s, "s")), key=lambda s: -s.s)[:5])
    ok = not wip and not lost and all(s.ok for s in done)
    print(f"{'GATE OK' if ok else 'GATE FAILED'} in {took:.0f} s" + (f", over its {BUDGET} s (slowest: {slow})" if took > BUDGET else "")
          + (f", after {idle:.0f} s of waiting for the games' turn" if idle > 1 else ""))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
