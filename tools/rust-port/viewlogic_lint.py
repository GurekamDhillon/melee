#!/usr/bin/env python3
"""Window-shape lint: game code must not read a window-dependent camera value unless it is reviewed.

On the PC port every perspective CObj that CObjLoad makes is `view_auto` (Hor+): HSD_CObjUpdateView, reached through
HSD_CObjGetProjectionType / GetAspect / GetPerspective / GetLeft / GetRight / lbVector_WorldToScreen, sets its aspect
to the authored aspect x View_ProjectionScaleBits (the session's sim view, from the window). The console projects at
the authored aspect. A logic caller of such a value makes the simulation depend on the window's shape: a replay
desync against the console and an online desync between players with different windows (port/psfloor: the Pokemon
Stadium monitor's grStadium_801D32D0; port/aspectaudit: the audit of every caller, notes/regress-set.md).

This lint lists every call of the window-dependent APIs below in the game crates and fails on a (file, enclosing fn,
api) that is not in viewlogic_allow.tsv. Each allowed entry carries its verdict: `render` (presentation only, never
reaches game state), `authored` (runs at the authored aspect: HSD_CObjWithAspect / a view_auto-off copy /
the authored getter), `menu` (a scene with no simulation: results, trophies, frontend) or `audio`.
Direct reads of `perspective.aspect` are listed as the pseudo-api `perspective.aspect`.
A new logic caller must project inside HSD_CObjWithAspect (melee_runtime tu/cobj.rs) or use
Camera_LogicToScreen / Camera_LogicBounds, then be listed as `authored`.

usage: viewlogic_lint.py [RUST_DIR] [--list]   (default: ../../rust from this file; --list prints every site)
"""
import os
import re
import sys

CRATES = ["melee_world/src", "melee_fighter/src", "melee_items/src", "melee_modes/src", "melee_runtime/src"]
APIS = [
    "lbVector_WorldToScreen", "Camera_ProjectToScreen", "Camera_80030BBC", "Camera_80030CD8", "Camera_80030CFC",
    "Camera_800307D0", "HSD_CObjGetAspect", "HSD_CObjGetPerspective", "HSD_CObjGetLeft", "HSD_CObjGetRight",
    "HSD_CObjGetTop", "HSD_CObjGetBottom", "View_AspectBits", "View_ProjectionScaleBits",
    "HSD_CObjViewScale",
]
CALL = re.compile(r"(?<![A-Za-z0-9_])(" + "|".join(APIS) + r")\s*\(")
# a direct read of a CObj's perspective aspect (after HSD_CObjUpdateView it is the window's); writes are not reads
FIELD = re.compile(r"\bperspective\.aspect\b(?!\s*=[^=])")
FN = re.compile(r"^\s*(?:pub(?:\([a-z]+\))?\s+)?(?:unsafe\s+)?(?:extern\s+\"C\"\s+)?fn\s+([A-Za-z0-9_]+)")

here = os.path.dirname(os.path.abspath(__file__))
args = [a for a in sys.argv[1:] if not a.startswith("--")]
root = args[0] if args else os.path.normpath(os.path.join(here, "..", "..", "rust"))
allow = {}
with open(os.path.join(here, "viewlogic_allow.tsv"), encoding="utf-8") as f:
    for line in f:
        if line.strip() and not line.startswith("#"):
            p, fn, api, verdict = line.rstrip("\n").split("\t")[:4]
            allow[(p, fn, api)] = verdict

found = set()
for crate in CRATES:
    for dp, _, files in os.walk(os.path.join(root, crate)):
        if "/tests" in dp.replace(os.sep, "/"):
            continue
        for fname in files:
            if not fname.endswith(".rs") or fname.endswith("_gen.rs"):
                continue
            path = os.path.join(dp, fname)
            rel = os.path.relpath(path, root).replace(os.sep, "/")
            cur = "?"
            for l in open(path, encoding="utf-8", errors="replace"):
                code = l.split("//", 1)[0]
                m = FN.match(code)
                if m:
                    cur = m.group(1)
                for c in CALL.finditer(code):
                    api = c.group(1)
                    pre = code[: c.start()]
                    # declarations, hook slots and the API's own forwarders are not callers
                    if re.search(r"\bfn\s*$", pre) or "hook::" in code or "=> unsafe" in code or cur == api:
                        continue
                    found.add((rel, cur, api))
                if FIELD.search(code):
                    found.add((rel, cur, "perspective.aspect"))

if "--list" in sys.argv:
    for k in sorted(found):
        print("\t".join(k + (allow.get(k, "NEW"),)))
bad = sorted(k for k in found if k not in allow)
stale = sorted(k for k in allow if k not in found)
for k in bad:
    print("viewlogic_lint: NEW window-dependent camera read %s %s -> %s (review it: notes/regress-set.md aspect audit; "
          "logic must run at the authored aspect, then list it in viewlogic_allow.tsv)" % k)
for k in stale:
    print("viewlogic_lint: stale allow entry %s %s %s (remove it)" % k)
if bad or stale:
    sys.exit(1)
print("ok   viewlogic lint: %d window-dependent camera reads, all reviewed" % len(found))
