#!/usr/bin/env python3
"""Check a pose rig frame dump (MELEE_POSE_RIG + MELEE_FRAME_DUMP) with no human in the loop.

The folder must hold exactly N files numbered 00001..N (one extension, no gap, nothing else), and every frame must
have exactly the expected number of silhouette blobs (8-connected regions not in the key colour, at least --min-area
pixels; smaller specks are reported, not counted).

Two inputs:
  * <n>.png    frames from a normal dump: the blobs are counted here (numpy + scipy, or Pillow alone, slower).
  * <n>.blobs  MELEE_FRAME_DUMP_FORMAT=blobs: the engine counted the blobs on the read-back frame and wrote the count
               (no image is written).

usage: pose_rig_check.py DIR [--frames N] [--blobs 4] [--key 00ff00] [--min-area 256]
exit 0 when every check passes, 1 otherwise.
"""
import argparse
import pathlib
import re
import sys


def count_png(path, key, min_area):
    import numpy as np
    from PIL import Image

    px = np.asarray(Image.open(path).convert("RGB"))
    fg = np.any(px != np.array(key, dtype=px.dtype), axis=2)
    try:
        from scipy import ndimage

        lab, n = ndimage.label(fg, structure=np.ones((3, 3), dtype=int))
        sizes = np.bincount(lab.ravel())[1:]
    except ImportError:
        sizes = flood_sizes(fg)
    big = int((sizes >= min_area).sum())
    return big, len(sizes) - big


def flood_sizes(fg):
    h, w = fg.shape
    seen = [[False] * w for _ in range(h)]
    sizes = []
    for y0 in range(h):
        for x0 in range(w):
            if seen[y0][x0] or not fg[y0, x0]:
                continue
            seen[y0][x0] = True
            stack, area = [(y0, x0)], 0
            while stack:
                y, x = stack.pop()
                area += 1
                for dy in (-1, 0, 1):
                    for dx in (-1, 0, 1):
                        ny, nx = y + dy, x + dx
                        if 0 <= ny < h and 0 <= nx < w and not seen[ny][nx] and fg[ny, nx]:
                            seen[ny][nx] = True
                            stack.append((ny, nx))
            sizes.append(area)
    import numpy as np

    return np.array(sizes, dtype=int)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("dir")
    ap.add_argument("--frames", type=int, help="expected N (default: whatever is there, still 1..N)")
    ap.add_argument("--blobs", type=int, default=4, help="blobs per frame (default 4: the default rig)")
    ap.add_argument("--key", default="00ff00", help="key colour of a PNG dump (default 00ff00)")
    ap.add_argument("--min-area", type=int, default=256, help="PNG: smallest blob in pixels (default 256: 64 at 1x, scale 2)")
    a = ap.parse_args()
    d = pathlib.Path(a.dir)
    files = sorted(p for p in d.iterdir() if p.is_file())
    errors = []
    exts = {p.suffix for p in files}
    if len(exts) != 1 or exts.pop() not in (".png", ".blobs"):
        errors.append(f"want one kind of file (.png or .blobs), found {sorted({p.suffix for p in files})}")
    nums = []
    for p in files:
        if not re.fullmatch(r"\d{5}", p.stem):
            errors.append(f"not a frame name: {p.name}")
        else:
            nums.append(int(p.stem))
    n = len(nums)
    if a.frames is not None and n != a.frames:
        errors.append(f"{n} files, want {a.frames}")
    if sorted(nums) != list(range(1, n + 1)):
        missing = sorted(set(range(1, max(nums, default=0) + 1)) - set(nums))
        errors.append(f"numbers are not 1..{n}: missing {missing[:20]}")
    key = [int(a.key[i:i + 2], 16) for i in (0, 2, 4)]
    hist, specks, bad = {}, 0, []
    for p in files:
        if p.suffix == ".blobs":
            m = re.match(r"blobs (\d+) specks (\d+)", p.read_text())
            if not m:
                bad.append((p.name, "unreadable"))
                continue
            big, small = int(m.group(1)), int(m.group(2))
        else:
            big, small = count_png(p, key, a.min_area)
        hist[big] = hist.get(big, 0) + 1
        specks += small
        if big != a.blobs:
            bad.append((p.name, big))
    if bad:
        errors.append(f"{len(bad)} frames without exactly {a.blobs} blobs, first: {bad[:10]}")
    print(f"{d}: {n} files, numbers 1..{n}: {'ok' if sorted(nums) == list(range(1, n + 1)) else 'NO'}; "
          f"blobs per frame {dict(sorted(hist.items()))}; specks (under min area) {specks}")
    for e in errors:
        print("FAIL:", e)
    print("PASS" if not errors else "FAILED")
    return 0 if not errors else 1


if __name__ == "__main__":
    sys.exit(main())
