"""Cross-object writes (union-audit.md, round 2, pass 4): writes through a view on a base that is not the object's own
(`(*new_ip)`, `(*item2)`...), the turnip shape.

  python3 tools/rust-port/unionaudit/xwrite.py <worktree> <unionaudit --out dir> Item_ItemVars [more unions]
"""
import sys, re
from pathlib import Path
from collections import defaultdict
WT = Path(sys.argv[1]); OUT = Path(sys.argv[2])
sys.path.insert(0, str(WT / "tools/rust-port/unionaudit"))
import unionaudit as ua
txt = ua.GEN_RS.read_text(encoding="utf8")
recs = ua.parse_records(txt, "gen"); gc = ua.parse_gc(txt); ua.ALIASES.update(ua.parse_aliases(txt))
size, native = ua.run_probe(OUT / "probe", recs, 8)
model = ua.Model(recs, gc, native)
for U in sys.argv[3:]:
    acc, stats, ufields, texts, bases = ua.scan_accesses(model, [U])
    wv = defaultdict(set)
    for (u, v, p), wr in acc.items():
        for x in wr["w"]: wv[(x, v)].add(p)
    SELF = re.compile(r"^\(?\*?(ip|it|item|ip2|gp|fp|f|this|self|v|vars|i|g|x|p)\)?$|GET_ITEM\((item_)?gobj\)|GET_GROUND\(gobj\)|GET_FIGHTER\(gobj\)|user_data|handle:")
    for (x, v), ps in sorted(wv.items()):
        bs = bases.get((U, x, v), set())
        odd = sorted(b for b in bs if not SELF.search(b))
        if odd:
            print(f"{U}.{v} written in {x.split('@')[0]}@{x.split('/')[-1]} via {odd[:4]} paths {sorted(ps)[:4]}")
