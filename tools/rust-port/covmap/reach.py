#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Static reachability of the fight scene in retail main.dol (docs/rust-port/notes/referee.md 10.17, the goalpost
denominator).

   python -I reach.py OUT.tsv [--why NAME ...]

Graph: one node per main.dol function (symbols.txt) and per initialised data object (.data / .rodata / .sdata /
.sdata2, split at symbol boundaries). Edges:
  - call: `bl` and a `b` that leaves the function (tail call);
  - address taken: an address built in code (`lis` + `addi` / `ori` / D-form load or store, or r13 / r2 relative)
    that is a function start (the function can be called through it) or lies in a data object;
  - data word: a word of a data object that is a function start or lies in another data object (callback tables:
    action-state tables, item / stage / collision callbacks, ftData per-kind tables, GObj proc pointers).
An address passed as the render callback of GObj_SetupGXLink / GObj_SetupGXLinkMax / GObj_SetupGXLinkMaxSorted (r4 at
the call) is a render-pass edge: kept separately and not followed from the logic roots.

Roots: the VS scene (GS_VS / GS_SUDDEN_DEATH share it): gm_Scene_Vs_OnEnter (match setup) and gm_Scene_Vs_OnFrame, plus
the engine's per-frame loop around it (gm_801A4D34 scene loop's logic half: HSD_PadRenewStatus, the GObj proc runner).
Cuts (a node is reached but not followed, and marked out of scope): agg.online()'s offline content (non-legal stages,
items not created by a moveset, single-player fighters, single-player modes / menus) and the CUT_TU families below.

Prints counts; writes one row per function: name, address, tu, reached (logic / render-only / cut / no), depth, a
parent on a shortest logic path, cut reason. Reads main.dol locally; writes names and addresses only."""
import collections, os, re, struct, sys
from bisect import bisect_right

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "dol_audit"))
sys.path.insert(0, HERE)
import dol as D  # noqa: E402
import agg  # noqa: E402

R13, R2 = 0x804DB6A0, 0x804DF9E0
ROOTS = ["gm_Scene_Vs_OnEnter", "gm_Scene_Vs_OnFrame", "gm_Scene_SuddenDeath_OnEnter", "gm_801A4D34"]
GXLINK = {"GObj_SetupGXLink", "GObj_SetupGXLinkMax", "GObj_SetupGXLinkMaxSorted"}
# reached but not followed: code that is not part of the fight's simulation by construction (each with its reason)
CUT_TU = [
    (r"^(melee/mn/|melee/gm/gmfrontend|melee/gm/gmscdata|melee/gm/gmresult|melee/gm/gm_1A45|melee/gm/gmtitle|melee/gm/gmmain|melee/db/|melee/vi/|melee/ty/|melee/mn)", "menus / scene graph / results / debug / cutscenes: other scenes, entered after game end"),
    (r"^(dolphin/(dvd|card|os/OSReset|os/OSRtc|os/OSFont|os/OSAudioSystem|exi|si|vi|ai|ar|ax|axfx|dsp|gx|mcc|odemu|hio|db|amcstubs|odenotstub|thp|pad)|melee/lb/lbcardgame|melee/lb/lbcardnew|melee/lb/lbmemory|melee/lb/lbdvd|melee/lb/lbsnap|melee/lb/lbheap|melee/lb/lbarchive|melee/lb/lbfile|melee/lb/lbaudio_ax|sysdolphin/baselib/(archive|memory|init|debug|axdriver|synth|devcom|hsd_3B2|dvd|leak|nodecontext|video))", "platform layer (DVD / card / OS / heap / archive / audio driver / GX / VI / pad hardware): replaced by the port's platform layer, no sim semantics"),
    (r"^melee/ft/ftcpu", "CPU player AI: Slippi online has no CPU players"),
    (r"^(TRK_MINNOW_DOLPHIN|MetroTRK|Runtime/__init_cpp|MSL/(printf|scanf|ansi_files|file_io|console_io|direct_io|abort_exit|alloc|misc_io|string|wchar_io|buffer_io|errno|signal))", "debugger / C runtime IO"),
]


def cut_reason(tu):
    if tu is None:
        return ""
    on, why = agg.online(tu)
    if not on:
        return why
    for rx, why in CUT_TU:
        if re.match(rx, tu):
            return why
    return ""


def main():
    out = sys.argv[1]
    why_names = sys.argv[sys.argv.index("--why") + 1:] if "--why" in sys.argv else []
    dol = D.Dol()
    funcs = D.load_functions()
    fstart = {f.addr: f for f in funcs}
    byname = {f.name: f for f in funcs}
    fstarts = [f.addr for f in funcs]
    # data objects (initialised sections), split at symbol boundaries
    dsyms = []
    for line in open(D.SYM_PATH, encoding="utf-8"):
        m = re.match(r"(\S+) = (\.data|\.rodata|\.sdata|\.sdata2|\.bss|\.sbss|\.sbss2):0x([0-9A-Fa-f]+);.*?type:(object|label)(?:.*size:0x([0-9A-Fa-f]+))?", line)
        if m and m.group(4) == "object":
            dsyms.append((int(m.group(3), 16), m.group(1), m.group(2), int(m.group(5) or "0", 16)))
    dsyms.sort()
    dstarts = [d[0] for d in dsyms]
    secs = sorted(dol.sections)

    def data_of(a):
        i = bisect_right(dstarts, a) - 1
        if i < 0:
            return None
        s, nm, sec, sz = dsyms[i]
        end = dstarts[i + 1] if i + 1 < len(dsyms) else s + max(sz, 4)
        if sz:
            end = min(end, s + sz) if sz else end
        return i if s <= a < max(end, s + 1) else None

    def func_at(a):
        i = bisect_right(fstarts, a) - 1
        return funcs[i] if i >= 0 and funcs[i].addr <= a < funcs[i].end else None

    def classify(a):
        if a in fstart:
            return ("f", fstart[a].name)
        i = data_of(a)
        if i is not None:
            return ("d", dsyms[i][1])
        return None

    logic = collections.defaultdict(set)   # node -> nodes (node = ("f"|"d", name))
    render = collections.defaultdict(set)
    for f in funcs:
        node = ("f", f.name)
        reg = {}
        refs = []  # (value, kind)
        for a in range(f.addr, f.end, 4):
            w = dol.word(a)
            if w is None:
                continue
            op = w >> 26
            Dr, A = (w >> 21) & 31, (w >> 16) & 31
            simm = D._s16(w & 0xFFFF)
            if op == 18:
                li = w & 0x03FFFFFC
                if li & 0x02000000:
                    li -= 0x04000000
                t = (li if w & 2 else a + li) & 0xFFFFFFFF
                link = w & 1
                if link or not (f.addr <= t < f.end):
                    tf = func_at(t)
                    if tf and tf.addr == t:
                        if link and tf.name in GXLINK and reg.get(4) in fstart:
                            render[node].add(("f", fstart[reg[4]].name))
                            refs = [r for r in refs if r != reg[4]]
                        logic[node].add(("f", tf.name))
                if link:
                    for r in [0] + list(range(3, 13)):
                        reg.pop(r, None)
                continue
            if op == 15:  # addis / lis
                if A == 0:
                    reg[Dr] = (w & 0xFFFF) << 16
                elif A in reg:
                    reg[Dr] = (reg[A] + ((w & 0xFFFF) << 16)) & 0xFFFFFFFF
                else:
                    reg.pop(Dr, None)
                continue
            if op == 14:  # addi
                base = R13 if A == 13 else R2 if A == 2 else reg.get(A) if A else 0
                if base is not None and A:
                    v = (base + simm) & 0xFFFFFFFF
                    reg[Dr] = v
                    refs.append(v)
                else:
                    reg.pop(Dr, None)
                continue
            if op == 24:  # ori
                if Dr in reg:  # ori rA, rS, uimm: dest is A
                    v = reg[Dr] | (w & 0xFFFF)
                    reg[A] = v
                    refs.append(v)
                else:
                    reg.pop(A, None)
                continue
            if 32 <= op <= 55 and A:  # D-form load / store
                base = R13 if A == 13 else R2 if A == 2 else reg.get(A)
                if base is not None:
                    refs.append((base + simm) & 0xFFFFFFFF)
                if op in (32, 33, 34, 35, 40, 41, 42, 43, 46):
                    reg.pop(Dr, None)
                continue
            # any other instruction that writes rD: forget it (conservative for the tracked constants)
            if op == 31 or op in (7, 8, 10, 11, 12, 13, 20, 21, 23, 28, 29):
                tgt = A if op in (28, 29, 20, 21, 23) or (op == 31 and ((w >> 1) & 0x3FF) in (24, 536, 792, 28, 60, 124, 284, 316, 412, 444, 476, 824, 26, 922, 954)) else Dr
                reg.pop(tgt, None)
        for v in refs:
            c = classify(v)
            if c and c != node:
                logic[node].add(c)
    # data words
    for i, (s, nm, sec, sz) in enumerate(dsyms):
        if sec in (".bss", ".sbss", ".sbss2"):
            continue
        end = dstarts[i + 1] if i + 1 < len(dsyms) else s + sz
        if sz:
            end = min(end, s + sz)
        node = ("d", nm)
        for a in range(s & ~3, end, 4):
            v = dol.word(a)
            if v is None or v < 0x80003000 or v >= 0x81800000:
                continue
            c = classify(v)
            if c and c != node:
                logic[node].add(c)

    tu = {f.name: f.tu for f in funcs}
    cut = {f.name: cut_reason(f.tu) for f in funcs}
    depth, parent = {}, {}
    q = collections.deque()
    for r in ROOTS:
        depth[("f", r)] = 0
        q.append(("f", r))
    while q:
        n = q.popleft()
        if n[0] == "f" and cut.get(n[1]) and n[1] not in ROOTS:
            continue
        for m in logic.get(n, ()):
            if m not in depth:
                depth[m] = depth[n] + 1
                parent[m] = n
                q.append(m)
    # render-only: reached from a render edge of a logic-reached function, not from logic
    rq = collections.deque()
    rdepth = {}
    for n in list(depth):
        if n[0] == "f" and not cut.get(n[1]):
            for m in render.get(n, ()):
                if m not in depth and m not in rdepth:
                    rdepth[m] = 0
                    rq.append(m)
    while rq:
        n = rq.popleft()
        if n[0] == "f" and cut.get(n[1]):
            continue
        for m in list(logic.get(n, ())) + list(render.get(n, ())):
            if m not in depth and m not in rdepth:
                rdepth[m] = rdepth[n] + 1
                rq.append(m)

    def path(n):
        p = []
        while n in parent:
            p.append(n[1])
            n = parent[n]
        p.append(n[1])
        return " <- ".join(p)

    if os.environ.get("REACH_EDGES"):
        with open(os.environ["REACH_EDGES"], "w", encoding="utf-8") as fe:
            for g, k in ((logic, "L"), (render, "R")):
                for n, ms in g.items():
                    for m in ms:
                        fe.write(f"{k}\t{n[0]}:{n[1]}\t{m[0]}:{m[1]}\n")
    for nm in why_names:
        print(nm, ":", path(("f", nm)) if ("f", nm) in depth else ("render-only" if ("f", nm) in rdepth else "not reached"))
    cnt = collections.Counter()
    with open(out, "w", encoding="utf-8", newline="\n") as fo:
        fo.write("function\taddress\ttu\treach\tdepth\tparent\tcut_reason\n")
        for f in funcs:
            n = ("f", f.name)
            if n in depth:
                st = "cut" if cut[f.name] and f.name not in ROOTS else "logic"
                d, p = depth[n], parent.get(n, ("", ""))[1]
            elif n in rdepth:
                st, d, p = "render", rdepth[n], ""
            else:
                st, d, p = "no", "", ""
            cnt[st] += 1
            fo.write(f"{f.name}\t{f.addr:08X}\t{f.tu or ''}\t{st}\t{d}\t{p}\t{cut[f.name] if st == 'cut' else ''}\n")
    print("functions:", len(funcs), dict(cnt))


if __name__ == "__main__":
    main()
