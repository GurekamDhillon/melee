"""Orphan reads (union-audit.md, round 2, pass 1): a union leaf read through view V that no function writes through V,
while another view writes the same GC word (split when at a different native offset).

  python3 tools/rust-port/unionaudit/orphans.py <worktree> <unionaudit --out dir>   (writes orphans.json, scan.pkl there)
"""
import sys, json, pickle, re
from pathlib import Path
from collections import defaultdict
WT = Path(sys.argv[1]); OUT = Path(sys.argv[2])
sys.path.insert(0, str(WT / "tools/rust-port/unionaudit"))
import unionaudit as ua
cache = OUT / "scan.pkl"
txt = ua.GEN_RS.read_text(encoding="utf8")
recs = ua.parse_records(txt, "gen"); gc = ua.parse_gc(txt); ua.ALIASES.update(ua.parse_aliases(txt))
hand = {}
for c in ua.TU_CRATES:
    for p in sorted((ua.ROOT / "rust" / c / "src").rglob("*.rs")):
        for n, r in ua.parse_records(p.read_text(encoding="utf8", errors="replace"), p.relative_to(ua.ROOT).as_posix()).items():
            if n not in recs: hand[n] = r
allrecs = dict(recs); allrecs.update(hand)
size, native = ua.run_probe(OUT / "probe", recs, 8)
model = ua.Model(allrecs, gc, native)
unions = sorted(n for n, r in allrecs.items() if r["kind"] == "union" and r["fields"])
acc, stats, ufields, texts, bases = ua.scan_accesses(model, unions)
by_view = defaultdict(list)
for (u, v, p), wr in acc.items(): by_view[(u, v)].append((p, wr))
def touch(u, v, inner):
    inner = ua.norm_path(inner); w, r = set(), set()
    for p, wr in by_view.get((u, v), []):
        if ua.related(inner, p.lstrip(".")): w |= wr["w"]; r |= wr["r"]
    return w, r
rows = []
for u in unions:
    try: vl = ua.view_leaves(model, u)
    except KeyError: continue
    leaves = []
    for vf, lv in vl:
        for path, go, gs, no, ns, kind in lv:
            if gs <= 0: continue
            inner = path.partition(".")[2]
            w, r = touch(u, vf, inner)
            leaves.append((vf, path, go, gs, no, ns, kind, w, r))
    for (vf, path, go, gs, no, ns, kind, w, r) in leaves:
        if not r or w: continue
        # other views writing an overlapping GC range
        srcs = []
        for (vf2, p2, go2, gs2, no2, ns2, k2, w2, r2) in leaves:
            if vf2 == vf or not w2: continue
            if go2 < go + gs and go < go2 + gs2:
                same = (no2 - go2) == (no - go)
                srcs.append((same, p2, go2, no2, sorted(w2)))
        if not srcs: continue
        rows.append({"union": u, "leaf": path, "gc": go, "nat": no, "kind": kind, "readers": sorted(r),
                     "split": any(not s[0] for s in srcs),
                     "srcs": [{"same_native": s[0], "leaf": s[1], "gc": s[2], "nat": s[3], "writers": s[4]} for s in srcs]})
json.dump(rows, open(OUT / "orphans.json", "w"), indent=1)
pickle.dump({k: {"w": sorted(v["w"]), "r": sorted(v["r"])} for k, v in acc.items()}, open(cache, "wb"))
n = sum(r["split"] for r in rows)
print(len(rows), "orphan reads with another view writing the GC word;", n, "of them split")
for r in rows:
    if not r["split"]: continue
    sp = [s for s in r["srcs"] if not s["same_native"]]
    print(f"{r['union']} {r['leaf']} gc={r['gc']:#x} nat={r['nat']:#x} R={','.join(x.split('@')[0] for x in r['readers'])[:200]}")
    for s in sp[:8]:
        print(f"     <- {s['leaf']} gc={s['gc']:#x} nat={s['nat']:#x} W={','.join(x.split('@')[0] for x in s['writers'])[:160]}")
    if len(sp) > 8: print(f"     ... {len(sp)-8} more")
