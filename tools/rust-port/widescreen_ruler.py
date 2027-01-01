#!/usr/bin/env python3
"""The widescreen ruler: how far the 16:9 picture is from what Melee itself draws, in percent of the picture.

  python tools/rust-port/widescreen_ruler.py --melee EXE --replay FILE.slp [--replay ...] [--from N --to N] [--out DIR]

Each replay is played four times by `melee clip` and the same ticks are compared (rust/melee/src/ruler.rs):
  middle  the 16:9 picture's middle against the plain 4:3 picture, HUD included
  world   the whole 16:9 picture against the 4:3 game seen through a taller lens from the same eye, HUD hidden
  sides   the part of `world` outside the 4:3 picture
  holes   the 16:9 picture outside the 4:3 one where nothing is drawn, on ticks where the 4:3 picture is covered
A number is the mean over the sampled ticks (worst tick in brackets). Nothing here knows a stage or an effect by name.
Measure replays of every kind of client: a replay carries its client's own codes (slp::widescreen_code).
Exit 1 when any number is over --limit, or `middle` over 3 on any tick. Needs GW_ISO_VANILLA and ffmpeg. The sheets in DIR hold disc art: keep them out of git.
"""
import argparse, os, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import numpy as np
from PIL import Image

W, H = 1280, 720
MID = round(H * 73 / 60)                # the 4:3 picture's width in the 16:9 one (cameras are authored 73:60)
TALL = round(W * 60 / 73)               # the tall picture's height when it is W wide
K = 4                                   # compared in KxK blocks: edges alias differently, positions must not
RUNS = {"wide": ("wide", "1280x720", []), "std": ("std", "960x720", []),
        "wide_nohud": ("wide", "1280x720", ["--hide-hud"]), "tall": ("tall", "1280x960", ["--hide-hud"])}


def render(a, replay, name, out):
    mode, size, extra = RUNS[name]
    f = out / f"{name}.mp4"
    env = dict(os.environ, MELEE_RULER=mode, MELEE_WIDESCREEN="1" if mode == "wide" else "0")
    cmd = [a.melee, "clip", "--replay", replay, "--from", str(a.frm), "--to", str(a.to), "--out", str(f), "--size", size, "--codec", "lossless",
           "--music", "off", "--verified", "--include-cpu", "--msaa", "4", *extra, *(["--camera-script", str(a.camera)] if a.camera else [])]
    p = subprocess.run(cmd, env=env, capture_output=True, text=True, errors="replace")
    if not f.exists():
        sys.exit(f"{name}: no picture\n" + "\n".join((p.stdout + p.stderr).splitlines()[-4:]).replace(os.environ["GW_ISO_VANILLA"], "DISC"))
    w, h = map(int, size.split("x"))
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", str(f), "-vf", f"select=not(mod(n\\,{a.every}))", "-vsync", "0", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
                         capture_output=True).stdout
    f.unlink()
    return np.frombuffer(raw, np.uint8).reshape(-1, h, w, 3)


def scaled(img, w, h):
    return np.asarray(Image.fromarray(img).resize((w, h), Image.LANCZOS))


def blocks(img):
    h, w = img.shape[0] // K, img.shape[1] // K
    return img[:h * K, :w * K].reshape(h, K, w, K, -1).mean((1, 3))


def differs(x, y, limit=24):
    """Blocks of x found nowhere within one block in y, and the other way round."""
    def one(a, b):
        p = np.pad(b, ((1, 1), (1, 1), (0, 0)), mode="edge")
        n = [p[i:i + a.shape[0], j:j + a.shape[1]] for i in range(3) for j in range(3)]
        return np.maximum(a - np.max(n, 0), np.min(n, 0) - a).max(-1) > limit
    return one(x, y) | one(y, x)


def holes(img):
    return (img[..., 0] > 245) & (img[..., 1] < 12) & (img[..., 2] > 245)


def measure(a, replay, label):
    out = a.out / label
    out.mkdir(parents=True, exist_ok=True)
    with ThreadPoolExecutor(2) as ex:
        v = dict(zip(RUNS, ex.map(lambda n: render(a, replay, n, out), RUNS)))
    res, l, top = {k: [] for k in ("middle", "world", "sides", "holes")}, (W - MID) // 2, (TALL - H) // 2
    for wide, std, clean, tall in zip(*v.values()):
        std, tall = scaled(std, MID, H), scaled(tall, W, TALL)[top:top + H]
        mid = differs(blocks(wide[:, l:l + MID]), blocks(std))
        world = differs(blocks(clean), blocks(tall)) & (blocks(holes(tall)[..., None]) == 0)[..., 0]   # a painting that ends is `holes`' business
        side = np.r_[0:l // K, (l + MID) // K:W // K]
        hole = holes(wide)
        got = {"middle": mid.mean(), "world": world.mean(), "sides": world[:, side].mean(), "holes": hole[:, np.r_[0:l, l + MID:W]].mean() if holes(std).mean() < 1e-3 else 0.0}
        for k, x in got.items():
            res[k].append(100 * x)
        score = got["middle"] + got["world"] + got["holes"]
        if score >= res.setdefault("_", (-1,))[0]:
            mark = lambda img, m: np.where(np.kron(m, np.ones((K, K), bool))[..., None], [255, 0, 0], img // 2).astype(np.uint8)
            full = np.zeros((H, W), bool)[::K, ::K]
            full[:, l // K:l // K + mid.shape[1]] = mid
            res["_"] = (score, np.vstack([np.hstack([wide, mark(wide, full)]), np.hstack([clean, mark(clean, world)]), np.hstack([tall, np.pad(std, ((0, 0), (l, W - MID - l), (0, 0)))])]))
    _, sheet = res.pop("_")
    Image.fromarray(sheet).resize((W, H * 3 // 2)).save(out.with_suffix(".jpg"), quality=88)
    out.rmdir() if not any(out.iterdir()) else None
    return label, res


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--melee", required=True)
    p.add_argument("--replay", action="append", required=True, help="[LABEL=]FILE.slp")
    p.add_argument("--from", dest="frm", type=int, default=60)
    p.add_argument("--to", type=int, default=1260)
    p.add_argument("--camera", type=Path, help="a director script (melee clip --camera-script) in place of the game's camera")
    p.add_argument("--every", type=int, default=40)
    p.add_argument("--limit", type=float, default=1.0)
    p.add_argument("--out", type=Path, default=Path("ruler"))
    a = p.parse_args()
    bad = False
    print(f"{'':14}" + "".join(f"{k:>18}" for k in ("middle", "world", "sides", "holes")))
    jobs = [r.split("=", 1) if "=" in r else (Path(r).stem, r) for r in a.replay]
    for label, res in (measure(a, r, l) for l, r in jobs):
        over = any(np.mean(x) > a.limit for x in res.values()) or max(res["middle"]) > 3
        bad |= over
        print(f"{label:14}" + "".join(f"{np.mean(x):9.2f} ({max(x):5.1f})" for x in res.values()) + ("  OVER" if over else ""), flush=True)
    sys.exit(int(bad))


if __name__ == "__main__":
    main()
