# Visual QC with Python & OpenCV ("Give the AI a Ruler")

Instead of burning vision tokens sending full-resolution renders back and forth across a dozen rounds, let a local Python + OpenCV script **measure, diff, and crop** the images first — then hand the AI **one compact diagnostic image + exact pixel numbers**.

> OpenCV handles **measurement and defect hunting**. Vision/human review handles **taste, vibe, and art direction** (e.g., whether a UI element feels diegetic to 2001 Melee).

---

## The Core Loop

```
Change (code / shader / 3D model)
  └─> Render fixed view(s) (same camera, FOV, resolution, lighting)
        └─> Python/OpenCV computes metrics + diff heatmap + zoomed crops
              └─> AI inspects 1 combined diagnostic sheet + numbers
                    └─> Fix exact measured deltas -> repeat (capped iterations)
```

---

## The 4 Practical Techniques

### 1. Black-and-white silhouette detection
Strip background, materials, colors, and lighting to leave a binary silhouette mask.
- Compare reference vs. current mask and compute **IoU (intersection over union)** and pixel discrepancy.
- Immediately reveals proportion drift, curves, and shape errors without shading distractions.
- *In `MELEE-RS`:* custom stage silhouettes, Toybox wardrobe piece fit, and FX card shapes (`reflector.fx`, `prism.fx`, `flame.fx`, etc.).

### 2. Difference heatmaps
Compute the absolute pixel difference between two aligned frames and color-map discrepancies.
- Catches 1–2 px glitches, seams, clipping, or unintended shifts invisible to a quick glance.
- With a depth buffer, also highlights geometry intersections and z-fighting.
- *In `MELEE-RS`:* golden-frame regressions on menus, shader VM parity checks, and frame-to-frame FX comparisons.

### 3. Close-ups of localized defects
Find the bounding box of the largest error cluster, crop tightly around it, and zoom in side-by-side (**before | after | diff**).
- Avoids re-sending an entire 1280×720 or 4K frame just to check a 40×20 px corner.
- *In `MELEE-RS`:* catching label clipping (e.g. `Main Menu` touching a bezel edge), cursor overlap, and anti-aliasing artifacts.

### 4. Multi-angle contact sheets (for 3D)
Stitch **front / 45° / side / back** renders into a single before-and-after grid.
- Prevents fixing one view while silently breaking another angle.
- *In `MELEE-RS`:* custom stages and character/wardrobe accessories.

---

## Setup

```powershell
pip install opencv-python numpy
```

*(For pure PNG diffs, bounding boxes, and contact sheets without OpenCV's extra features, `pillow` + `numpy` is enough.)*

Keep one-off scripts and generated diagnostic PNGs outside the repo (e.g. `D:\MELEE-RS-cache\tools\` and `D:\MELEE-RS-cache\shots\`).

---

## Two Pitfalls to Avoid

1. **Overfitting to one view:** Hold out 2–3 angles or lighting setups exclusively for a final check (like a test split in ML). Don't tune against them every round.
2. **Token creep:** Do all heavy math locally in Python. Send only **1–2 compact combined diagnostic images** per round and cap the number of iterations.

---

## Reusable Prompt Template

```text
Set up an automated visual QC loop with Python + OpenCV for this task.
After each change:
1. Keep camera, FOV, resolution, and lighting fixed so frames align pixel-for-pixel.
2. Compute binary silhouette masks (when applicable) and report IoU + pixel delta.
3. Generate a difference heatmap highlighting regressions, seams, clipping, or overlaps.
4. Auto-crop and zoom the largest changed/defective region into a before | after | diff strip.
5. For 3D work, stitch front, 45°, side, and back views into one comparison grid.
6. Only adjust the asset/code itself — never move the camera or hide flaws.
7. Report exact numbers and inspect only 1–2 combined diagnostic images per round.
8. Verify against held-out views before declaring done.
```

---

## Minimal Starter Script (`diff_sheet.py`)

```python
import sys
import cv2
import numpy as np

before = cv2.imread(sys.argv[1])
after = cv2.imread(sys.argv[2])
out_path = sys.argv[3]

assert before is not None and after is not None, "failed to load image"
assert before.shape == after.shape, f"size mismatch: {before.shape} vs {after.shape}"

diff = cv2.absdiff(before, after)
gray = cv2.cvtColor(diff, cv2.COLOR_BGR2GRAY)
changed = gray > 8
pct = 100.0 * changed.mean()

# Locate largest changed bounding box for auto-crop.
ys, xs = np.where(changed)
if len(xs) == 0:
    print("IDENTICAL (0.00% pixels changed)")
    sys.exit(0)

pad = 24
h, w = gray.shape
x0, x1 = max(0, int(xs.min()) - pad), min(w, int(xs.max()) + pad)
y0, y1 = max(0, int(ys.min()) - pad), min(h, int(ys.max()) + pad)
print(f"changed={pct:.2f}% bbox=({x0},{y0})-({x1},{y1}) size={x1-x0}x{y1-y0}")

heat = cv2.applyColorMap(np.clip(gray * 4, 0, 255).astype(np.uint8), cv2.COLORMAP_INFERNO)
strip = np.hstack([before[y0:y1, x0:x1], after[y0:y1, x0:x1], heat[y0:y1, x0:x1]])
cv2.imwrite(out_path, strip)
```

Usage:

```powershell
python diff_sheet.py before.png after.png diagnostic.png
```
