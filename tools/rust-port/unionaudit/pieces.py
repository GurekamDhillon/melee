"""GroundVars per stage piece: the C's StageCallbacks tables give each piece's four callbacks; the port's functions of
the same names plus their same-file callees (transitively) are the piece's code. A piece is a candidate when its code
touches one GC word through two views at different native offsets. Round 2, pass 3.

  python3 tools/rust-port/unionaudit/pieces.py <worktree> <unionaudit --out dir>
"""
import sys, re, pickle
from pathlib import Path
from collections import defaultdict
WT = Path(sys.argv[1]); OUT = Path(sys.argv[2])
sys.path.insert(0, str(WT / "tools/rust-port")); import attic; attic.need("c")  # reads the retired C tree (notes/attic.md)
sys.path.insert(0, str(WT / "tools/rust-port/unionaudit"))
import unionaudit as ua
txt = ua.GEN_RS.read_text(encoding="utf8")
recs = ua.parse_records(txt, "gen"); gc = ua.parse_gc(txt); ua.ALIASES.update(ua.parse_aliases(txt))
size, native = ua.run_probe(OUT / "probe", recs, 8)
model = ua.Model(recs, gc, native)
U = "GroundVars"
acc, stats, ufields, texts, bases = ua.scan_accesses(model, [U])
vl = dict(ua.view_leaves(model, U))
def leaves_of(v, p):
    inner = ua.norm_path(p.lstrip("."))
    out = []
    for path, go, gs, no, ns, kind in vl.get(v, []):
        if ua.related(inner, ua.norm_path(path.partition(".")[2])):
            out.append((path, go, gs, no, kind))
    return out
# fn@file -> [(view, path, 'w'/'r')]
fnacc = defaultdict(list)
for (u, v, p), wr in acc.items():
    for x in wr["w"]: fnacc[x].append((v, p, "w"))
    for x in wr["r"]: fnacc[x].append((v, p, "r"))
# rust function bodies in melee_world tu
fnbody = {}
for p, t in texts.items():
    rel = p.relative_to(ua.ROOT).as_posix()
    if "/melee_world/" not in rel: continue
    cur = None; buf = []
    for line in t.split("\n"):
        m = ua.FN_RE.match(line)
        if m:
            if cur: fnbody[(cur, rel)] = "\n".join(buf)
            cur, buf = m.group(1), []
        buf.append(line)
    if cur: fnbody[(cur, rel)] = "\n".join(buf)
byname = defaultdict(list)
for (n, rel) in fnbody: byname[n].append(rel)
ident = re.compile(r"\b(\w+)\s*\(")
def closure(name, rel):
    seen = set(); st = [(name, rel)]
    while st:
        k = st.pop()
        if k in seen or k not in fnbody: continue
        seen.add(k)
        for c in set(ident.findall(fnbody[k])):
            if (c, k[1]) in fnbody: st.append((c, k[1]))
    return seen
cbre = re.compile(r"\{\s*([A-Za-z_]\w*|NULL|0)\s*,\s*([A-Za-z_]\w*|NULL|0)\s*,\s*([A-Za-z_]\w*|NULL|0)\s*,\s*([A-Za-z_]\w*|NULL|0)\s*,")
for cf in sorted((WT / "src/melee/gr").glob("gr*.c")):
    ct = cf.read_text(errors="replace")
    for tm in re.finditer(r"StageCallbacks\s+(\w+)\[\]\s*=\s*\{(.*?)\n\};", ct, re.S):
        for i, m in enumerate(cbre.finditer(tm.group(2))):
            names = [n for n in m.groups() if n not in ("NULL", "0")]
            fns = set()
            for n in names:
                rels = byname.get(n, [])
                own = [r for r in rels if r.endswith("/" + cf.stem + ".rs")]
                for rel in (own or (rels if len(rels) == 1 else [])):
                    fns |= closure(n, rel)
            if not fns: continue
            words = defaultdict(set)  # gc word -> {(view, native word offset, path, rw, fn)}
            for (n, rel) in fns:
                for v, p, rw in fnacc.get(f"{n}@{rel}", []):
                    bs = bases.get((U, f"{n}@{rel}", v), set())
                    for path, go, gs, no, kind in leaves_of(v, p):
                        for w in range(go & ~3, go + max(gs, 1), 4):
                            words[w].add((v, no - go, path, rw, n, ",".join(sorted(bs))[:40]))
            for w, s in sorted(words.items()):
                nats = defaultdict(set)
                for (v, d, path, rw, n, b) in s: nats[d].add(v)
                if len(nats) < 2: continue
                vs = {v for (v, d, *_r) in s}
                if len(vs) < 2: continue
                rws = {(d, rw) for (v, d, path, rw, n, b) in s}
                # live: a write at one native position and a read at another
                live = any(rw1 == "w" and rw2 == "r" and d1 != d2 for (d1, rw1) in rws for (d2, rw2) in rws)
                print(f"{'LIVE' if live else 'dead'} {cf.name} {tm.group(1)}[{i}] ({','.join(names)}) GC+{w:#x}:")
                for (v, d, path, rw, n, b) in sorted(s, key=lambda x: (x[1], x[0], x[4])):
                    print(f"      nat{d:+#x} {rw} {path} in {n} via {b}")
