"""Per-kind unions: reads of view V in a TU that never writes V, at a GC word where V's native offset differs from
another view's (the ftKb_Hat.kind shape: a TU reads another kind's view for an object of its own kind). Round 2, pass 2.

  python3 tools/rust-port/unionaudit/foreign.py <worktree> <unionaudit --out dir>   (needs orphans.py's scan.pkl)
"""
import sys, pickle
from pathlib import Path
from collections import defaultdict
WT = Path(sys.argv[1]); OUT = Path(sys.argv[2])
sys.path.insert(0, str(WT / "tools/rust-port/unionaudit"))
import unionaudit as ua
txt = ua.GEN_RS.read_text(encoding="utf8")
recs = ua.parse_records(txt, "gen"); gc = ua.parse_gc(txt); ua.ALIASES.update(ua.parse_aliases(txt))
size, native = ua.run_probe(OUT / "probe", recs, 8)
model = ua.Model(recs, gc, native)
acc = pickle.load(open(OUT / "scan.pkl", "rb"))
PK = ["Fighter_FighterVars", "Item_ItemVars", "GroundVars", "Fighter_MotionVars"]
for u in PK:
    vl = dict(ua.view_leaves(model, u))
    byword = defaultdict(set)  # gc word -> {(view, nat_word_offset)}
    for v, lv in vl.items():
        for path, go, gs, no, ns, kind in lv:
            for w in range(go & ~3, go + max(gs, 1), 4):
                byword[w].add((v, no - go))
    writes = defaultdict(set)
    for (uu, v, p), wr in acc.items():
        if uu == u:
            for x in wr["w"]: writes[v].add(x.split("@")[1])
    for (uu, v, p), wr in acc.items():
        if uu != u or v not in vl: continue
        inner = ua.norm_path(p.lstrip("."))
        for x in wr["r"]:
            fn, f = x.split("@")
            if f in writes[v]: continue
            for path, go, gs, no, ns, kind in vl[v]:
                pi = ua.norm_path(path.partition(".")[2])
                if not ua.related(inner, pi): continue
                drift = {ov for (ov, d) in byword[go & ~3] if ov != v and d != no - go}
                if drift:
                    print(f"{u}.{v}{p} read by {fn}@{f.split('/')[-1]} gc={go:#x} nat={no:#x}; differs from: {','.join(sorted(drift))[:120]}")
                break
