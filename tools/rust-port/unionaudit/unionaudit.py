"""Union audit: GameCube words that two views of one union reach at different NATIVE offsets in the Rust port.

A union view holding a pointer is 8 bytes natively and 4 on the GameCube, so every later leaf of that view moves. Two
leaves of different views that are one GameCube word can then be different native bytes (written through one view,
read through the other, the value is lost: Kongo's barrel rate u.kongo/u.kongo3 .xE8, itPeachTurnip xDE8_scl vs
itBombhei xDE8), and two different GameCube words can share native bytes (a write clobbers a neighbour).

Unlike mv_layout_audit.py (which lays the C headers out twice with libclang) this reads the port's own types:
  - GC model: the generator's GcLayout tables in rust/melee_types/src/gen.rs (GC_FIELDS: name, GC offset, GC size);
  - native model: the generated Rust records as compiled, gen/native_unions.py patches included. A probe crate
    (written under --out, not committed) prints `offset_of!` / `size_of` for every generated record field, so the
    native offsets are rustc's, not a re-derivation. The hand-written unions in the TU crates (melee_world,
    melee_items, melee_fighter, melee_modes, melee_chara) have no GcLayout: they are laid out by this script's own
    repr(C) model twice (4- and 8-byte pointers), a model checked against the probe on every generated record.
Then it scans the TU crates for accesses through the views and marks a drifting pair "live" when the port writes
one side and reads the other, naming the functions. Read only: it changes no file in the repo.

  python3 tools/rust-port/unionaudit/unionaudit.py [--out DIR] [--jobs 8] [--no-probe] [--tsv FILE] [--json FILE]
Notes and results: docs/rust-port/notes/union-audit.md.
"""
import argparse
import json
import os
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
GEN_RS = ROOT / "rust/melee_types/src/gen.rs"
TU_CRATES = ["melee_world", "melee_items", "melee_fighter", "melee_modes", "melee_chara"]
PRIM = {"u8": 1, "i8": 1, "u16": 2, "i16": 2, "u32": 4, "i32": 4, "f32": 4, "u64": 8, "i64": 8, "f64": 8,
        "usize": 8, "isize": 8, "bool": 1, "c_void": 1}
ARRAY_EXPAND = 64  # arrays of records / pointers longer than this stay one leaf (a blind spot, counted)


# ---------------------------------------------------------------------------------------------------------- parsing

REC_RE = re.compile(r"#\[repr\(C(?:, align\((\d+)\)|, (packed))?\)\]\s*(?:#\[derive[^\]]*\]\s*)?"
                    r"pub (struct|union) (\w+) \{(\n.*?)\n\}|pub (?:struct|union) \w+ \{[^\n]*\}", re.S)
FIELD_RE = re.compile(r"^\s*pub (?:r#)?(\w+):\s*(.+?),\s*$", re.M)
GCL_RE = re.compile(r"impl GcLayout for (\w+) \{.*?GC_SIZE: u32 = (0x[0-9A-Fa-f]+|\d+);.*?GC_FIELDS: &'static \[GcField\] = &\[(.*?)\];", re.S)
GCF_RE = re.compile(r'GcField::new\("(\w+)", (0x[0-9A-Fa-f]+|\d+), (\d+), "([^"]*)"\)')


def strip_comments(body):
    return "\n".join(l for l in body.split("\n") if not l.strip().startswith("//"))


def parse_records(txt, origin):
    recs = {}
    for m in REC_RE.finditer(txt):
        al, packed, kind, name, body = m.groups()
        if kind is None:
            continue  # one-line opaque record
        fields = [(f, t.strip()) for f, t in FIELD_RE.findall(strip_comments(body))]
        recs[name] = {"kind": kind, "align": int(al or 1), "packed": bool(packed), "fields": fields, "origin": origin}
    return recs


ALIASES = {}  # `pub type X = Y;` (enum and primitive typedefs), filled by main


def parse_aliases(txt):
    return {m.group(1): m.group(2).strip() for m in re.finditer(r"^pub type (\w+) = ([^;]+);", txt, re.M)}


def parse_gc(txt):
    gc = {}
    for m in GCL_RE.finditer(txt):
        gc[m.group(1)] = {"size": int(m.group(2), 0),
                          "fields": {f: (int(o, 0), int(s), ct) for f, o, s, ct in GCF_RE.findall(m.group(3))}}
    return gc


# -------------------------------------------------------------------------------------------------- repr(C) model

class Layout:
    """repr(C) layout of the parsed records with a given pointer size (4: the GameCube, 8: native)."""

    def __init__(self, recs, ptr):
        self.recs, self.ptr, self.memo = recs, ptr, {}

    def ty(self, t):
        t = t.strip()
        if t in PRIM:
            return PRIM[t], PRIM[t]
        if t.startswith(("*", "&", "Option<", "unsafe extern", "extern", "fn(")) or t in ("GcPtr",):
            return self.ptr, self.ptr
        am = re.fullmatch(r"\[(.+);\s*([0-9a-fA-Fx_]+)\]", t)
        if am:
            s, a = self.ty(am.group(1))
            return s * int(am.group(2).replace("_", ""), 0), a
        t = t.split("::")[-1]
        if t in ALIASES:
            return self.ty(ALIASES[t])
        if t in self.recs:
            return self.rec(t)[:2]
        raise KeyError(t)

    def rec(self, name):
        if name in self.memo:
            return self.memo[name]
        r = self.recs[name]
        al, off, offs = r["align"], 0, {}
        for f, t in r["fields"]:
            s, a = self.ty(t)
            if r["packed"]:
                a = 1
            al = max(al, a)
            if r["kind"] == "union":
                offs[f] = 0
                off = max(off, s)
            else:
                off = (off + a - 1) // a * a
                offs[f] = off
                off += s
        out = ((off + al - 1) // al * al, al, offs)
        self.memo[name] = out
        return out


# ---------------------------------------------------------------------------------------------------- the probe

def write_probe(out, recs):
    pdir = out / "probe"
    (pdir / "src").mkdir(parents=True, exist_ok=True)
    (pdir / "Cargo.toml").write_text(
        '[package]\nname = "unionaudit_probe"\nversion = "0.0.0"\nedition = "2021"\n\n[workspace]\n\n'
        f'[dependencies]\nmelee_types = {{ path = "{(ROOT / "rust/melee_types").as_posix()}" }}\n')
    lines = ["#![allow(non_camel_case_types, unused_imports)]", "use melee_types::*;", "use core::mem::{offset_of, size_of};",
             "fn main() {"]
    for name, r in recs.items():
        if r["origin"] != "gen" or not r["fields"] or r["fields"][0][0] == "_opaque":
            continue
        lines.append(f'    println!("S\\t{name}\\t{{}}", size_of::<{name}>());')
        if r["kind"] == "struct":
            for f, _ in r["fields"]:
                rf = f"r#{f}" if f in RUST_KW else f
                lines.append(f'    println!("F\\t{name}\\t{f}\\t{{}}", offset_of!({name}, {rf}));')
    lines.append("}")
    (pdir / "src/main.rs").write_text("\n".join(lines) + "\n")
    return pdir


RUST_KW = set("as break const continue crate else enum extern false fn for if impl in let loop match mod move mut pub ref "
              "return static struct super trait true type unsafe use where while async await dyn abstract become box do "
              "final macro override priv typeof unsized virtual yield try gen".split())


def run_probe(out, recs, jobs):
    pdir = write_probe(out, recs)
    env = dict(os.environ, CARGO_TARGET_DIR=str(out / "target"), CARGO_INCREMENTAL="0", CARGO_PROFILE_DEV_DEBUG="0")
    subprocess.run(["cargo", "build", "-q", "-j", str(jobs)], cwd=pdir, env=env, check=True)
    res = subprocess.run([str(out / "target/debug/unionaudit_probe")], capture_output=True, text=True, check=True)
    size, offs = {}, defaultdict(dict)
    for l in res.stdout.splitlines():
        p = l.split("\t")
        if p[0] == "S":
            size[p[1]] = int(p[2])
        else:
            offs[p[1]][p[2]] = int(p[3])
    return size, offs


# ------------------------------------------------------------------------------------------------------- leaves

def elem(t):
    am = re.fullmatch(r"\[(.+);\s*([0-9a-fA-Fx_]+)\]", t.strip())
    return (am.group(1).strip(), int(am.group(2).replace("_", ""), 0)) if am else (None, 0)


def has_ptr(lay, t):
    """does the type's layout depend on the pointer size?"""
    return lay[4].ty(t)[0] != lay[8].ty(t)[0]


class Model:
    def __init__(self, recs, gc, native_offs):
        self.recs, self.gc, self.nat = recs, gc, native_offs
        self.lay = {4: Layout(recs, 4), 8: Layout(recs, 8)}
        self.blind = defaultdict(int)

    def gc_field(self, rec, f):
        """(GC offset, GC size) of rec.f: the GcLayout table, else the 4-byte-pointer model (hand-written records)."""
        g = self.gc.get(rec)
        if g is not None:
            v = g["fields"].get(f)
            return (v[0], v[1]) if v else None
        if rec not in self.recs:
            return None
        t = dict(self.recs[rec]["fields"])[f]
        return self.lay[4].rec(rec)[2][f], self.lay[4].ty(t)[0]

    def nat_field(self, rec, f):
        if rec in self.nat and f in self.nat[rec]:
            return self.nat[rec][f]
        return self.lay[8].rec(rec)[2][f]

    def leaves(self, t, path, gc0, nat0, gcsz, out, depth=0):
        """flatten type t at (gc0, nat0) into leaves (path, gc_off, gc_size, nat_off, nat_size, kind)."""
        t = t.strip().split("::")[-1] if not t.strip().startswith(("*", "[")) else t.strip()
        et, n = elem(t)
        if et is not None:
            gs, ns = self.lay[4].ty(et)[0], self.lay[8].ty(et)[0]
            simple = et in PRIM or not has_ptr(self.lay, et) and et not in self.recs
            if simple or (n > ARRAY_EXPAND):
                if n > ARRAY_EXPAND and not simple and has_ptr(self.lay, et):
                    self.blind["long pointer-holding array kept whole"] += 1
                out.append((path, gc0, gcsz if gcsz else gs * n, nat0, ns * n, "array"))
                return
            if gcsz and n and gcsz // n:
                gs = gcsz // n
            for i in range(n):
                self.leaves(et, f"{path}[{i}]", gc0 + i * gs, nat0 + i * ns, gs, out, depth + 1)
            return
        if t in self.recs and self.recs[t]["fields"] and self.recs[t]["fields"][0][0] != "_opaque":
            r = self.recs[t]
            for f, ft in r["fields"]:
                g = self.gc_field(t, f)
                if g is None:
                    # a native-only field (gen/native_unions.py) or a GC table gap: no GC bytes to alias
                    self.blind["native-only field (no GC offset)"] += 1
                    continue
                self.leaves(ft, f"{path}.{f}", gc0 + g[0], nat0 + self.nat_field(t, f), g[1], out, depth + 1)
            return
        ns = self.lay[8].ty(t)[0] if (t in PRIM or t in ALIASES or t.startswith(("*", "Option<", "unsafe extern", "extern")) or t in self.recs) else 0
        kind = "ptr" if t.startswith(("*", "Option<", "unsafe extern", "extern")) else "scalar"
        out.append((path, gc0, gcsz or ns, nat0, ns or gcsz, kind))


def is_pad(seg):
    return seg.startswith(("pad", "_")) or seg in ("unk_pad",)


# ------------------------------------------------------------------------------------------------- drift words

# One entity is one kind: two per-kind views (Item_ItemVars.bombhei / .peachturnip, GroundVars.kongo / .kongo3) only
# carry a value across when code reaches an object of one kind through the other kind's view (a spawner writing the
# spawned item's vars, a stage gobj that is two pieces). The per-state unions (ftCommon_MotionVars, ftFox_MotionVars...)
# are one object's successive states: every pair can carry a value. Used only to rank confidence, never to drop a pair.
PER_KIND = {"Item_ItemVars", "GroundVars", "Fighter_FighterVars", "Fighter_MotionVars"}


def view_leaves(model, uname):
    views = []
    for vf, vt in model.recs[uname]["fields"]:
        if is_pad(vf):
            continue
        lv = []
        g = model.gc_field(uname, vf)
        model.leaves(vt, vf, 0, 0, g[1] if g else 0, lv)
        lv = [l for l in lv if not any(is_pad(s.split("[")[0]) for s in l[0].split(".")[1:])]
        views.append((vf, lv))
    return views


def drift_words(model, uname):
    """per GC word of union uname: the native offsets its views put it at. A "split" word is one GameCube word that two
    views reach at different native offsets; a "clobber" word is one native word that two views use for different
    GameCube words. Returns (splits, clobbers): {word: {native_or_gc_offset: [(view, leafpath)]}}."""
    by_gc = defaultdict(lambda: defaultdict(list))
    by_nat = defaultdict(lambda: defaultdict(list))
    for vf, lv in view_leaves(model, uname):
        for path, go, gs, no, ns, kind in lv:
            if gs <= 0:
                continue
            words = range(go & ~3, go + gs, 4)
            for w in words:
                if kind == "ptr":
                    nw = no  # the 4-byte GC pointer word is the whole 8-byte native pointer
                    nws = [no, no + 4]
                else:
                    nw = no + (w - go) if w >= go else no - (go - w)
                    nws = [nw & ~3] if ns else []
                by_gc[w][nw].append((vf, path))
                for n in nws:
                    by_nat[n][w].append((vf, path))
    def multi(d):
        out = {}
        for w, m in d.items():
            if len(m) < 2:
                continue
            views = [{v for v, _ in lst} for lst in m.values()]
            # two different views must disagree (one view holding a word twice, an array tail, is no drift)
            if any(a != b for i, va in enumerate(views) for vb in views[i + 1:] for a in va for b in vb):
                out[w] = m
        return out
    return multi(by_gc), multi(by_nat)


# ------------------------------------------------------------------------------------------------------- access scan

IDX_RE = re.compile(r"\[[^\[\]]*\]")
FN_RE = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?(?:extern\s+\"C\"\s+)?fn\s+(\w+)")
WRITE_AFTER = re.compile(r"^\)*\s*(?:=(?!=)|[-+*/%|&^]=|<<=|>>=)")
MUT_BEFORE = re.compile(r"(?:&\s*mut\s+|&raw\s+mut\s+|addr_of_mut!\s*\(\s*)[\w\s().*]*$")
REF = r"(?:&(?:'\w+\s+)?mut\s+|&(?:'\w+\s+)?|\*mut\s+|\*const\s+)"


def base_before(line, start):
    """the expression the access hangs off: `(*gp)` in `(*gp).u.kongo.xE8`, `(*GET_GROUND(plat))`, `ip`."""
    i = start
    while i > 0 and line[i - 1] == " ":
        i -= 1
    j = i
    if j > 0 and line[j - 1] == ")":
        depth = 0
        while j > 0:
            j -= 1
            if line[j] == ")":
                depth += 1
            elif line[j] == "(":
                depth -= 1
                if depth == 0:
                    break
    while j > 0 and (line[j - 1].isalnum() or line[j - 1] in "_.[]"):
        j -= 1
    return re.sub(r"\s+", "", line[j:i])


def norm_path(p):
    return re.sub(r"\[\d+\]", "[]", p)


def scan_accesses(model, union_names):
    """{(union, view, inner_path): {"w": {fn@file}, "r": {fn@file}}}.

    Accesses counted: `.ufield.view.path` (ufield: a field holding the union, `)` allowed between for a pointer field),
    and through handles of a distinctive view or union type (one no non-union record uses as a field: the per-kind and
    per-state var records, never Vec): params / typed lets / helper fns returning &mut T or *mut T / `as *mut T` casts,
    and lets bound to `&mut <expr>.ufield.view`. A plain `=` after the path is a write, `op=` is a write
    and a read of the old value; `&mut` / addr_of_mut! of it counts as both; anything else is a read.

    A by-value copy or shared borrow bound to a path (`let ye = f.mv.co.yoshiegg;`) is not a read of the whole view:
    each later `ye.<path>` is a read of that leaf, a store through it changes the copy only, and a bare use (`f(ye)`)
    reads all of it. Write ordering: a read of a leaf that a plain store (`=` / `op=`) on the same base set earlier in
    the same function, in a block that is still open, is not a read of the old value (brace depth stands in for
    dominance; `x = x + 1` on one line still reads)."""
    ufields = defaultdict(set)
    used_outside = set()
    for rn, r in model.recs.items():
        for f, t in r["fields"]:
            base = re.sub(r"^(?:\*mut|\*const)\s+", "", t.strip()).split("::")[-1]
            et, _ = elem(base)
            base = et or base
            if base in union_names:
                ufields[base].add(f)
            if r["kind"] != "union":
                used_outside.add(base)
    view_of_type = defaultdict(set)
    for u in union_names:
        for vf, vt in model.recs[u]["fields"]:
            vt = vt.strip().split("::")[-1]
            if not is_pad(vf) and vt in model.recs and vt not in used_outside:
                view_of_type[vt].add((u, vf))
    union_type = {u for u in union_names if u not in PRIM}
    acc = defaultdict(lambda: {"w": set(), "r": set()})
    files = []
    for c in TU_CRATES:
        files += sorted((ROOT / "rust" / c / "src").rglob("*.rs"))
    direct = []
    for u in union_names:
        if not ufields[u]:
            continue
        views = [vf for vf, _ in model.recs[u]["fields"] if not is_pad(vf)]
        rx = re.compile(r"\.(?:%s)\)*\.(%s)\b((?:\.\w+|\[\])*)" % ("|".join(map(re.escape, sorted(ufields[u]))),
                                                                "|".join(map(re.escape, sorted(views, key=len, reverse=True)))))
        direct.append((u, rx))
    texts = {p: p.read_text(encoding="utf8", errors="replace") for p in files}
    helper_rx = re.compile(r"fn\s+(\w+)\s*(?:<[^>]*>)?\s*\([^)]*\)\s*->\s*%s(\w+)" % REF)
    helpers = {}
    for t in texts.values():
        for m in helper_rx.finditer(t):
            if m.group(2) in view_of_type or m.group(2) in union_type:
                helpers[m.group(1)] = m.group(2)
    bind_rx = re.compile(r"let\s+(?:mut\s+)?(\w+)\s*(?::\s*%s(\w+))?\s*=\s*([^;]*);" % REF)
    param_rx = re.compile(r"(\w+)\s*:\s*%s(\w+)" % REF)
    chain_rx = re.compile(r"(?:\(\s*\*\s*(\w+)\s*\)|\b(\w+)\s*\([^()]*\)|\b(\w+))((?:\.\w+|\[\])+)")
    stats = {"files": len(files), "direct": 0, "handle": 0, "helpers": len(helpers), "copy_bindings": 0,
             "copy_uses": 0, "copy_writes_dropped": 0, "reads_after_write": 0}
    bases = defaultdict(set)  # (union, fn@file, view) -> base expressions it is reached through

    def kind_of(ty):
        # handle kinds: (kind, union, view or None, path prefix inside the view, by-value copy)
        if ty in view_of_type:
            return {("view", u, v, "", False) for u, v in view_of_type[ty]}
        if ty in union_type:
            return {("union", ty, None, "", False)}
        return set()

    def depth_scan(line):
        """running brace depth over a line: (depth at each index relative to the line start, minimum prefix depth at
        each index). Brace characters in strings are not told apart (a cheap model)."""
        d, lo, dep, mins = 0, 0, [], []
        for ch in line:
            dep.append(d)
            mins.append(lo)
            if ch == "{":
                d += 1
            elif ch == "}":
                d -= 1
                lo = min(lo, d)
        dep.append(d)
        mins.append(lo)
        return dep, mins

    def covers(wp, rp):
        """a write to path wp sets every byte a read of rp sees: wp is rp or a prefix of it."""
        if "[]" in wp:
            return False  # indices are normalised away: a store to one element says nothing about another
        a, b = [x for x in wp.split(".") if x], [x for x in rp.split(".") if x]
        return len(a) <= len(b) and b[:len(a)] == a

    for p, t in texts.items():
        rel = p.relative_to(ROOT).as_posix()
        fn, handles = "?", {}
        stores = defaultdict(list)  # (union, view, base) -> [(path, block depth)]: plain stores earlier in this fn
        pending = []  # this line's stores; they cover reads from the next line on (`x = x + 1` reads the old value)
        line_dep = line_min = None
        depth = 0

        def record(u, v, inner, line, end, start, base=None, copy=False):
            path = norm_path(inner)
            key = (u, v, path)
            b = base if base is not None else base_before(line, start)
            rest = line[end:]
            wm = WRITE_AFTER.match(rest)
            w = bool(wm)
            rmw = w and wm.group(0).strip(") \t") != "="  # `+=`, `<<=`, ...: a read-modify-write
            m = bool(MUT_BEFORE.search(line[:start]))
            if copy:
                # through a by-value copy of the view (`let ye = f.mv.co.yoshiegg;`): a store changes the copy only,
                # a read reads the leaf as it was at the copy
                if w and not m and not rmw:
                    stats["copy_writes_dropped"] += 1
                    return
                w = m = rmw = False
            bases[(u, f"{fn}@{rel}", v)].add(b)
            here = f"{fn}@{rel}"
            if w or m:
                acc[key]["w"].add(here)
            if w and not m:
                pending.append(((u, v, b), path, depth + line_dep[start]))
            if not w or m or rmw:  # `op=` reads the old value before it stores
                # write ordering: a read after a plain store to the same leaf on the same base, earlier in this
                # function and in a block still open, reads the stored value, not the old one
                lo = min(0, line_min[start])
                if not m and any(covers(wp, path) and wd <= depth + lo for wp, wd in stores.get((u, v, b), ())):
                    stats["reads_after_write"] += 1
                    return
                acc[key]["r"].add(here)

        for raw in t.split("\n"):
            code = raw.split("//")[0]
            fm = FN_RE.match(code)
            if fm:
                fn, handles = fm.group(1), {}
                stores = defaultdict(list)
                for pm in param_rx.finditer(code):
                    k = kind_of(pm.group(2))
                    if k:
                        handles[pm.group(1)] = k
            nc = code
            while True:
                n2 = IDX_RE.sub("[]", nc)
                if n2 == nc:
                    break
                nc = n2
            line_dep, line_min = depth_scan(nc)
            pending = []
            skip = set()  # (union, start) of the direct accesses that are a copy binding's source
            defs = set()  # names bound on this line (their `let` is not a use)
            for bm in bind_rx.finditer(nc):
                name, ty, rhs = bm.groups()
                defs.add(name)
                hit = kind_of(ty) if ty else set()
                cm = re.search(r"as\s+\*(?:mut|const)\s+(\w+)\s*\)*\s*$", rhs)
                if cm:
                    hit = kind_of(cm.group(1)) or hit
                hm = re.match(r"\s*(?:unsafe\s*\{\s*)?(\w+)\s*\(", rhs)
                if hm and hm.group(1) in helpers:
                    hit = kind_of(helpers[hm.group(1)])
                copies = set()
                for u, rx in direct:
                    dm = rx.search(rhs)
                    if not dm or not re.fullmatch(r"[\s)}]*", rhs[dm.end():]):
                        continue
                    # a copy or a shared borrow of the place itself: the text before `.ufield.view` is a base
                    # expression with balanced parens (`f`, `(*gp)`, `&(*GET_GROUND(plat))`), not a call that the
                    # place is an argument of (`foo((*gp)`), and no `&mut` / `addr_of_mut!` / raw borrow
                    pre = rhs[:dm.start()]
                    by_value = (not cm and pre.count("(") == pre.count(")") and not MUT_BEFORE.search(pre)
                                and not re.search(r"&\s*(?:mut|raw)\b|addr_of", pre))
                    if by_value:
                        # a whole-view (or sub-record) copy: reads only what is later used through the binding
                        copies.add(("view", u, dm.group(1), norm_path(dm.group(2)), True))
                        skip.add((u, bm.start(3) + dm.start()))
                    elif not dm.group(2):
                        hit = {("view", u, dm.group(1), "", False)}
                if copies:
                    stats["copy_bindings"] += 1
                    hit = copies
                if hit:
                    handles[name] = hit
                elif name in handles:
                    del handles[name]  # shadowed
            for u, rx in direct:
                for dm in rx.finditer(nc):
                    if (u, dm.start()) in skip:
                        continue
                    stats["direct"] += 1
                    record(u, dm.group(1), dm.group(2), nc, dm.end(), dm.start())
            if handles or helpers:
                for hm in chain_rx.finditer(nc):
                    name = hm.group(1) or hm.group(3)
                    kinds = handles.get(name) if name else None
                    if not kinds and hm.group(2) in helpers:
                        kinds = kind_of(helpers[hm.group(2)])
                    if not kinds:
                        continue
                    if hm.start() > 0 and nc[hm.start() - 1] == ".":
                        continue  # a field that has the handle's name (`x.ye.a`), not the handle
                    segs = hm.group(4)
                    for k, u, v, pre, copy in kinds:
                        if k == "view":
                            stats["handle"] += 1
                            stats["copy_uses"] += copy
                            record(u, v, pre + segs, nc, hm.end(), hm.start(), base=f"handle:{name or hm.group(2)}", copy=copy)
                        else:
                            mm = re.match(r"\.(\w+)((?:\.\w+|\[\])*)", segs)
                            if mm and any(mm.group(1) == vf for vf, _ in model.recs[u]["fields"]):
                                stats["handle"] += 1
                                record(u, mm.group(1), mm.group(2), nc, hm.end(), hm.start(), base=f"handle:{name or hm.group(2)}")
                # a copy binding used whole (`f(ye)`, `let a = ye;`): a read of everything it copied
                for name, kinds in handles.items():
                    if not any(c for *_, c in kinds):
                        continue
                    for um in re.finditer(r"(?<![\w.:])%s\b(?!\s*(?:[.\[]|::))" % re.escape(name), nc):
                        if name in defs and re.search(r"let\s+(?:mut\s+)?$", nc[:um.start()]):
                            continue
                        for k, u, v, pre, copy in kinds:
                            if copy:
                                stats["copy_uses"] += 1
                                record(u, v, pre, nc, um.end(), um.start(), base=f"handle:{name}", copy=True)
            for k, path, wd in pending:
                stores[k].append((path, wd))
            depth += line_dep[-1]
            lo = depth - line_dep[-1] + line_min[-1]
            for k in list(stores):
                stores[k] = [(wp, wd) for wp, wd in stores[k] if wd <= lo]  # a store's block closed: it no longer dominates
    return acc, stats, ufields, texts, bases


def related(a, b):
    """leaf path a and access path b (normalised, relative to the view) touch the same bytes: one is a prefix of the other."""
    a, b = [s for s in a.split(".") if s], [s for s in b.split(".") if s]
    n = min(len(a), len(b))
    return a[:n] == b[:n]


# --------------------------------------------------------------------------------------------------------------- main

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(ROOT / "build/unionaudit"), help="probe crate + target dir (default build/unionaudit, gitignored)")
    ap.add_argument("--jobs", type=int, default=8)
    ap.add_argument("--no-probe", action="store_true", help="use the script's repr(C) model for native offsets too")
    ap.add_argument("--tsv", help="write every drifting word here")
    ap.add_argument("--json", help="write the summary and the live candidates here")
    a = ap.parse_args()
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)

    txt = GEN_RS.read_text(encoding="utf8")
    recs = parse_records(txt, "gen")
    gc = parse_gc(txt)
    ALIASES.update(parse_aliases(txt))
    hand = {}
    for c in TU_CRATES:
        for p in sorted((ROOT / "rust" / c / "src").rglob("*.rs")):
            for n, r in parse_records(p.read_text(encoding="utf8", errors="replace"), p.relative_to(ROOT).as_posix()).items():
                if n not in recs:
                    hand[n] = r
    allrecs = dict(recs)
    allrecs.update(hand)

    native = {}
    model_check = {"checked": 0, "size_mismatch": [], "field_mismatch": []}
    if not a.no_probe:
        size, native = run_probe(out, recs, a.jobs)
        lay8 = Layout(allrecs, 8)
        for n, s in size.items():
            try:
                ms, _, mo = lay8.rec(n)
            except KeyError:
                continue
            model_check["checked"] += 1
            if ms != s:
                model_check["size_mismatch"].append(n)
            for f, o in native.get(n, {}).items():
                if mo.get(f) != o:
                    model_check["field_mismatch"].append(f"{n}.{f}")
    lay4 = Layout(allrecs, 4)
    gc_check = {"checked": 0, "mismatch": []}
    for n, g in gc.items():
        if n not in recs or not recs[n]["fields"]:
            continue
        try:
            _, _, mo = lay4.rec(n)
        except KeyError:
            continue
        gc_check["checked"] += 1
        if any(f in mo and mo[f] != o for f, (o, s, ct) in g["fields"].items()):
            gc_check["mismatch"].append(n)

    model = Model(allrecs, gc, native)
    unions = sorted(n for n, r in allrecs.items() if r["kind"] == "union" and r["fields"])
    words = {}
    for u in unions:
        try:
            words[u] = drift_words(model, u)
        except KeyError as e:
            model.blind[f"union holding a type with no layout ({e})"] += 1
            words[u] = ({}, {})
    acc, stats, ufields, texts, bases = scan_accesses(model, unions)
    by_view = defaultdict(list)
    for (u, v, p), wr in acc.items():
        by_view[(u, v)].append((p, wr))

    def touch(u, leafpath):
        v, _, inner = leafpath.partition(".")
        inner = norm_path(inner)
        w, r = set(), set()
        for p, wr in by_view.get((u, v), []):
            if related(inner, p.lstrip(".")):
                w |= wr["w"]
                r |= wr["r"]
        return w, r

    filetext = {p.relative_to(ROOT).as_posix(): re.sub(r"_", "", t.lower()) for p, t in texts.items()}
    view_files = defaultdict(set)  # (union, view) -> TUs touching it
    for (u, v, p), wr in acc.items():
        for x in wr["w"] | wr["r"]:
            view_files[(u, v)].add(x.split("@")[1])

    fn_views = defaultdict(set)  # (union, fn@file) -> views it touches
    for (u, v, p), wr in acc.items():
        for x in wr["w"] | wr["r"]:
            fn_views[(u, x)].add(v)
    mixers = defaultdict(set)  # (union, view a, view b) -> functions reaching both through ONE base expression
    for (u, x), vs in fn_views.items():
        for va in vs:
            for vb in vs:
                if va != vb and bases[(u, x, va)] & bases[(u, x, vb)]:
                    mixers[(u, va, vb)].add(x)

    def confidence(u, wview, rview, writers, readers):
        """high: one function writes one view and reads the other, or the writing function reaches both views through
        one base expression (one object: `(*gp).u.kongo3` and `(*gp).u.kongo`; not grIzumi_801CBE64's `(*gp).u.izumi` and
        `(*GET_GROUND(plat)).u.izumi3`) and the reader is in its TU (Kongo: grkongo.rs's barrel init stores u.kongo3 and u.kongo.xE8, the anim reads u.kongo3.xE8). medium: one TU writes one
        view and reads the other (a tagged union's TU, often different objects), or the views are states of one object (per-state union,
        or mv.co against a character's mv), or the writer's TU names the reader's kind (It_Kind_BombHei in
        itpeachturnip.rs). low: per-kind views in TUs that never meet."""
        wf = {x.split("@")[1] for x in writers}
        rf = {x.split("@")[1] for x in readers}
        mixw = set(writers) & mixers[(u, wview, rview)]
        if {x.split("@")[1] for x in mixw} & rf:
            return "high"  # the writer itself uses both views (one object: grkongo's barrel init stores u.kongo3 and u.kongo.xE8)
        both = view_files[(u, wview)] & view_files[(u, rview)]
        if wf & rf & both:
            return "medium"
        if u not in PER_KIND or (u == "Fighter_MotionVars" and "co" in (wview, rview)):
            return "medium"
        stem = lambda v: re.sub(r"\d+$", "", v.split("[")[0]).lower().replace("_", "")
        if any(f"kind{stem(rview)}" in filetext.get(f, "") for f in wf) or any(f"kind{stem(wview)}" in filetext.get(f, "") for f in rf):
            return "medium"
        return "low"

    cands = []
    dual = [0]
    leafkind = {}
    for u in unions:
        try:
            for vf, lv in view_leaves(model, u):
                for l in lv:
                    leafkind[(u, l[0])] = l[5]
        except KeyError:
            pass
    for u in unions:
        splits, clobbers = words[u]
        for kind, table in (("split", splits), ("clobber", clobbers)):
            for w, m in sorted(table.items()):
                groups = sorted(m.items())
                touched = {}
                for pos, lst in groups:
                    for v, path in lst:
                        touched[(pos, v, path)] = touch(u, path)
                flows = []
                for (p1, v1, l1), (w1, _) in touched.items():
                    if not w1:
                        continue
                    for (p2, v2, l2), (_, r2) in touched.items():
                        if p2 == p1 or v2 == v1 or not r2:
                            continue
                        if kind == "clobber" and not (w1 and r2):
                            continue
                        w2 = touched[(p2, v2, l2)][0]
                        if w1 <= w2:
                            dual[0] += 1  # every writer of this side also writes the other (the port's dual writes)
                            continue
                        conf = confidence(u, v1, v2, w1, r2)
                        if conf == "high" and (leafkind.get((u, l1)) == "ptr") != (leafkind.get((u, l2)) == "ptr"):
                            conf = "medium"  # a pointer on one side, a number on the other: two kinds of piece (pura.xC8 timer / pura2.xC8 jobj)
                        n1, n2 = (re.sub(r"\[\d+\]", "", x.split(".")[-1]) for x in (l1, l2))
                        same = n1 == n2 and bool(re.fullmatch(r"x[0-9A-Fa-f]+(?:_\w+)?", n1))  # offset names only, not .x/.y
                        flows.append({"same_name": same, "writer_leaf": l1, "writer_pos": p1, "writers": sorted(w1), "reader_leaf": l2,
                                      "reader_pos": p2, "readers": sorted(r2),
                                      "confidence": conf})
                rank = {"high": 0, "medium": 1, "low": 2}
                flows.sort(key=lambda f: (rank[f["confidence"]], not f["same_name"]))
                cands.append({"union": u, "kind": kind, "word": w,
                              "groups": [[pos, sorted({f"{v}:{path}" for v, path in lst})] for pos, lst in groups],
                              "touched_views": len({v for (pos, v, path), (wr, rd) in touched.items() if wr or rd}),
                              "flows": flows, "confidence": flows[0]["confidence"] if flows else None,
                              # the decomp gave both views' leaves one name (an offset name: kongo.xE8 / kongo3.xE8):
                              # the C means them as one field
                              "same_name": bool(flows) and flows[0]["same_name"] and flows[0]["confidence"] == "high"})

    live = [c for c in cands if c["flows"]]
    summary = {
        "records": len(recs), "hand_records": len(hand), "unions": len(unions),
        "hand_unions": [u for u in unions if allrecs[u]["origin"] != "gen"],
        "unions_with_drift": sum(1 for u in unions if words[u][0] or words[u][1]),
        "split_words": sum(c["kind"] == "split" for c in cands), "clobber_words": sum(c["kind"] == "clobber" for c in cands),
        "split_words_two_views_touched": sum(c["kind"] == "split" and c["touched_views"] >= 2 for c in cands),
        "live_split": {k: sum(c["kind"] == "split" and c["confidence"] == k for c in live) for k in ("high", "medium", "low")},
        "live_clobber": {k: sum(c["kind"] == "clobber" and c["confidence"] == k for c in live) for k in ("high", "medium", "low")},
        "flows_dropped_as_dual_write": dual[0],
        "live_split_high_same_name": sum(c["kind"] == "split" and c["same_name"] for c in live),
        "per_union_split": {u: len(words[u][0]) for u in unions if words[u][0]},
        "native_model_check": {"checked": model_check["checked"], "size_mismatch": len(model_check["size_mismatch"]),
                               "field_mismatch": len(model_check["field_mismatch"]),
                               "examples": (model_check["size_mismatch"] + model_check["field_mismatch"])[:10]},
        "gc_model_check": {"checked": gc_check["checked"], "mismatch": len(gc_check["mismatch"]), "examples": gc_check["mismatch"][:10]},
        "scan": stats, "blind": dict(model.blind),
        "unions_without_container": len([u for u in unions if not ufields[u]]),
    }
    if a.tsv:
        with open(a.tsv, "w", encoding="utf8") as f:
            f.write("union\tkind\tword\tplacements\tconfidence\n")
            for c in cands:
                pl = " | ".join(f"{pos:#x}: {', '.join(vs[:4])}{' ...' if len(vs) > 4 else ''}" for pos, vs in c["groups"])
                f.write(f"{c['union']}\t{c['kind']}\t{c['word']:#x}\t{pl}\t{c['confidence'] or ''}\n")
    if a.json:
        Path(a.json).write_text(json.dumps({"summary": summary, "live": live}, indent=1))
    print(json.dumps(summary, indent=1))
    for c in live:
        if c["confidence"] != "high":
            continue
        print(f"\nLIVE[{c['confidence']}] {c['union']} {c['kind']} {'GC' if c['kind'] == 'split' else 'native'}+{c['word']:#x}")
        for pos, vs in c["groups"]:
            print(f"   at {pos:#x}: {', '.join(vs[:6])}{' ...' if len(vs) > 6 else ''}")
        for fl in c["flows"][:4]:
            print(f"   [{fl['confidence']}] {fl['writer_leaf']} -> {fl['reader_leaf']}")
            print(f"      w: {', '.join(fl['writers'][:4])}{' ...' if len(fl['writers']) > 4 else ''}")
            print(f"      r: {', '.join(fl['readers'][:4])}{' ...' if len(fl['readers']) > 4 else ''}")


if __name__ == "__main__":
    main()
