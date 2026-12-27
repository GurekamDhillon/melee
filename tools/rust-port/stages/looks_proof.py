#!/usr/bin/env python3
"""A stage's look, worn as in an online match, plays the same match as the disc's file, frame by frame.

    GW_ISO_VANILLA=... python looks_proof.py --exe melee.exe --files DIR --out DIR [--jobs N] [--only TEXT]

DIR holds looks named <stage>_<anything>.bin (GrNBa_123.bin). For each stage and each way of playing it, one match of
two bots is recorded on the disc's file (the exe needs the pad-bot feature) and played back with every look as the
stage's only one: a replay loads the disc's file with the look joined to it. The state hash (NHV1, the random seed in
it) of every frame must be the recorded one. Looks the check refuses are listed: the disc's file would answer for them,
so nothing is proven. Prints a table; exit 0: all the same.
The disc's path is never printed. The runs are headless and use no network.
"""
import argparse, concurrent.futures, os, pathlib, re, shutil, subprocess, sys

STAGES = {"GrNBa": 31, "GrNLa": 32, "GrSt": 8, "GrOp": 28, "GrPs": 3, "GrIz": 2}
# name: frames, options
WAYS = {"items": (3600, ["--items", "VERY HIGH"]), "no items": (3600, ["--items", "OFF"]),
        "frozen": (3600, ["--items", "VERY HIGH", "--codes", "frozen-stages"])}
LONG = {"GrPs": {"long": (12000, ["--items", "VERY HIGH"])}}  # until the stage has changed shape


def play(a, folder, options, env):
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    clean = {k: v for k, v in os.environ.items() if not k.startswith("MELEE_")}
    clean |= {"MELEE_CARD": "0", "MELEE_TURBO": "1", "MELEE_PAD_SCRIPT": str(a.out / "pad.txt"), "MELEE_NETPLAY_BIND": "127.0.0.1",
              "MELEE_LADDER_API_LOOPBACK": "9", "MELEE_LADDER_ACCOUNT": str(folder / "ladder-account.json"), "MELEE_SKIN_SEEDS": "0",
              "MELEE_LADDER_NO_BROWSER": "1", "MELEE_LADDER_ISSUER": "http://127.0.0.1:9",
              "MELEE_NUCLEUS_DIR": str(folder / "nucleus"), "MELEE_NUCLEUS_API": "http://127.0.0.1:9", "MELEE_HASH_LOG": str(folder / "hash.txt")} | env
    with open(folder / "run.log", "wb") as log:
        code = subprocess.run([a.exe, "play", "--iso", os.environ["GW_ISO_VANILLA"], "--headless", "--no-audio", *options],
                              cwd=folder, env=clean, stdout=log, stderr=subprocess.STDOUT, timeout=1800).returncode
    hashes = (folder / "hash.txt").read_text().split("\n")[:-1] if (folder / "hash.txt").is_file() else []
    return code, hashes, (folder / "run.log").read_text(errors="replace")


def record(a, stage, way, frames, options):
    folder = a.out / f"{stage}-{way.replace(' ', '-')}"
    # a match without end; the first ticks are the boot's
    code, hashes, _ = play(a, folder, ["--match", f"fox,falco,{STAGES[stage]}", "--stocks", "99", "--max-frames", str(frames + 200),
                                       "--record", str(folder / "match.mrpl"), *options], {"MELEE_PAD_BOT": "0,0,11;1,1,12"})
    if code or len(hashes) < frames:
        sys.exit(f"looks_proof: {folder.name}: exit {code}, {len(hashes)} frames recorded")
    return folder, hashes


def look(a, folder, hashes, stage, file):
    run = folder / file.stem
    mod = f"nucleus-1-stage-{stage.lower()}"
    mods = a.out / "mods" / file.stem
    files = mods / mod / "files"
    files.mkdir(parents=True, exist_ok=True)
    (mods / mod / "mod.json").write_text('{"kind": "stage", "nucleus": {"id": 1}}')
    for ext in ["dat"] + ["usd"] * (stage == "GrPs"):
        shutil.copyfile(file, files / f"{stage}.{ext}")
    code, got, log = play(a, run, ["--replay", str(folder / "match.mrpl"), "--mods", str(mods)], {})
    if why := re.search(r"stage looks: .* is left out: (.*)", log):
        return f"refused: {why[1]}"
    if f": {mod}" not in log or any(line in log for line in ["the disc's file loads", "the disc's stage loads", "stays as it is"]):
        return "NOT LOADED"
    bad = next((i for i, (x, y) in enumerate(zip(hashes, got)) if x != y), None)
    if bad is not None:
        return f"DIFFERENT from frame {bad}"
    return "same" if code == 0 and len(got) == len(hashes) else f"ENDED EARLY: exit {code}, {len(got)} frames"


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--exe", required=True, type=lambda s: str(pathlib.Path(s).resolve()))
    for name in ["--files", "--out"]:
        p.add_argument(name, required=True, type=lambda s: pathlib.Path(s).resolve())
    p.add_argument("--jobs", type=int, default=2)
    p.add_argument("--only", default="")
    a = p.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    (a.out / "pad.txt").write_text("60 0000 0 0\n")
    failed = 0
    print("| look | way | frames | result |\n|---|---|---|---|")
    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        for stage in STAGES:
            files = sorted(f for f in a.files.glob(f"{stage}_*.bin") if a.only in f.stem)
            for way, (frames, options) in (WAYS | LONG.get(stage, {})).items() if files else []:
                folder, hashes = record(a, stage, way, frames, options)
                for f, r in zip(files, pool.map(lambda f: look(a, folder, hashes, stage, f), files)):
                    failed += r != "same" and not r.startswith("refused")
                    print(f"| {f.stem} | {way} | {len(hashes)} | {r} |", flush=True)
    sys.exit(failed != 0)


main()
