# SPDX-License-Identifier: MIT
"""Record one CPU seed match on the console (the patched Slippi Dolphin of notes/dolphin-oracle.md, vanilla disc).
   python -I record.py CONFIG_JSON OUT.slp LANE_DIR [--timeout S] [--pacing slippi|online|none] [--probe FILE]
The disc boots straight into the configured VS match (gecko_boot.py) with Slippi's recording codes on; Dolphin
(headless, Null video, no audio, no window, Idle priority, no input of any kind) writes the .slp to LANE_DIR/replays.
When the file is closed (Game End written, UBJSON raw length filled in) this script ends that Dolphin process,
by its own PID: in recording mode nothing else stops the console (it goes on to the results screen).
--pacing (default slippi, or the config's "pacing"): Slippi Dolphin's own pacing codes, "Polling Drift Fix + VB" and
Normal Lag Reduction (gecko_boot.py); "none" records like the 2026-11-28 rec1128 set (a render skipped every ~1001
frames, notes/dolphin-oracle.md "Round 3").
--probe FILE: the oracle Dolphin's probe (MELEE_DOLPHIN_NHV1_PROBE_AT, which needs the NHV1 dump on) logs every engine
loop start (0x801A4DE4) and render start (0x801A5024) to FILE; `--count-skips FILE` then prints the loop iterations
that ran with no render after them (a skipped render), one line each, and their count.
The disc path comes from GW_ISO_VANILLA in the workspace .env and is never printed."""
import json, os, shutil, subprocess, sys, time

here = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, here)
import gecko_boot, dol  # noqa: E402

WS = os.environ.get("GW_WORKSPACE", "E:/Projects/Melee Workspace")
DOLPHIN = os.environ.get("DOLPHIN_ORACLE_DIR", os.path.join(WS, "_build", "dolphin-oracle"))
EXE = os.path.join(DOLPHIN, "src", "Binary", "x64", "dolphin-emu-nogui.exe")
NETPLAY_INI = os.path.join(DOLPHIN, "src", "Binary", "x64", "Sys", "GameSettings", "Netplay", "GALE01r2.ini")


def closed_slp(path):
    try:
        with open(path, "rb") as f:
            d = f.read()
    except OSError:
        return False
    return len(d) > 64 and d[11:15] != b"\0\0\0\0" and d.rstrip().endswith(b"}")


LOOP_START, RENDER_START = 0x801A4DE4, 0x801A5024  # gm_801A4D34: logic iteration start, render start


def count_skips(path):
    """Loop starts followed by another loop start with no render between: the skipped renders (in game only: the
    statelog's scene is not checked, so menus/boot add none because both run once per frame there too)."""
    prev, n, skips = None, 0, 0
    for line in open(path, encoding="utf-8", errors="replace"):
        if " pc=" not in line:
            continue
        pc = int(line.split(" pc=")[1].split()[0], 16)
        if pc == LOOP_START:
            n += 1
            if prev == LOOP_START:
                skips += 1
                print(f"skip: loop iteration {n} ({line.split()[1]})")
        prev = pc
    print(f"probe: {n} loop iterations, {skips} skipped render(s)")
    return 0


def main():
    if sys.argv[1] == "--count-skips":
        return count_skips(sys.argv[2])
    cfg = json.loads(sys.argv[1]) if sys.argv[1].startswith("{") else json.load(open(sys.argv[1]))
    out, lane = sys.argv[2], os.path.abspath(sys.argv[3])
    timeout = float(sys.argv[sys.argv.index("--timeout") + 1]) if "--timeout" in sys.argv else 600
    if "--pacing" in sys.argv:
        cfg["pacing"] = sys.argv[sys.argv.index("--pacing") + 1]
    cfg.setdefault("pacing", "slippi")
    user = os.path.join(lane, "user")
    rep = os.path.join(lane, "replays")
    shutil.rmtree(rep, ignore_errors=True)
    os.makedirs(os.path.join(user, "Config"), exist_ok=True)
    os.makedirs(os.path.join(user, "GameSettings"), exist_ok=True)
    os.makedirs(rep, exist_ok=True)
    ini = open(os.path.join(here, "..", "dolphin", "Dolphin.ini"), encoding="utf-8").read()
    ini += f"\n[Slippi]\nSaveReplays = True\nReplayMonthlyFolders = False\nReplayDir = {rep}\nEnableJukebox = False\nEnableSpectator = False\n"
    open(os.path.join(user, "Config", "Dolphin.ini"), "w").write(ini)
    shutil.copy(os.path.join(here, "..", "dolphin", "Logger.ini"), os.path.join(user, "Config", "Logger.ini"))
    open(os.path.join(user, "GameSettings", "GALE01.ini"), "w").write(gecko_boot.game_ini(cfg, NETPLAY_INI))
    env = dict(os.environ)
    for k in list(env):
        if k.startswith("MELEE_DOLPHIN"):
            del env[k]
    if "--probe" in sys.argv:
        pf = os.path.abspath(sys.argv[sys.argv.index("--probe") + 1])
        # the probe hook is installed only with the NHV1 dump on; a probe run's .slp is for the pacing count only
        env.update(MELEE_DOLPHIN_NHV1=pf + ".nhraw", MELEE_DOLPHIN_NHV1_PROBE=pf,
                   MELEE_DOLPHIN_NHV1_PROBE_AT=f"{LOOP_START:08X},{RENDER_START:08X}")
    err = open(os.path.join(lane, "dolphin.stderr.txt"), "w")
    p = subprocess.Popen([EXE, "-u", user, "-p", "headless", "-v", "Null", "-e", dol.iso_path()],
                         stdout=subprocess.DEVNULL, stderr=err, stdin=subprocess.DEVNULL, env=env,
                         creationflags=0x40 | 0x08000000)  # IDLE_PRIORITY_CLASS | CREATE_NO_WINDOW
    t0, got = time.time(), None
    while time.time() - t0 < timeout and p.poll() is None:
        time.sleep(1)
        for n in os.listdir(rep):
            if n.endswith(".slp") and closed_slp(os.path.join(rep, n)):
                got = os.path.join(rep, n)
        if got:
            break
    if p.poll() is None:
        p.kill()  # our own child, by its handle
        p.wait()
    if not got:
        print(f"RECORD error: no closed .slp after {time.time() - t0:.0f} s (exit {p.returncode})")
        return 1
    os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
    shutil.move(got, out)
    print(f"RECORD ok {os.path.getsize(out)} bytes in {time.time() - t0:.0f} s (pacing {cfg['pacing']})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
