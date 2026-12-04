#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""The referee goalpost's denominator and status (docs/rust-port/notes/referee.md 10.17).

   python -I goalpost.py REACH.tsv EDGES.tsv COUNTS.tsv REF_DIR OUT.tsv

REACH.tsv / EDGES.tsv  reach.py output (REACH_EDGES=EDGES.tsv): static reachability from the VS scene
COUNTS.tsv             docs/rust-port/notes/data/covmap_counts.tsv (calls per retail function, 1,045 online replays)
REF_DIR                live referee reports (MELEE_REFEREE_NATIVE, *.txt) of one pass

In scope ("fight scene, online-reachable"): a main.dol function reached from the VS scene's roots through calls,
address-taken code and data callback tables (reach.py), or observed in the online count whose static callers do not
all lie out of scope (a graph gap: called through a pointer the static pass cannot see), minus the out-of-scope
classes below. Each in-scope function gets one status:
  compared        the live referee compared at least one of its calls (S line, compared > 0)
  mismatching     compared, and at least one compared call mismatched (also counted in compared)
  covered         not compared on its own, but its retail code ran inside a compared call of a hooked function
                  (C lines: the branch counts are recorded only for calls that were compared, live_referee.rs), so
                  every byte it wrote there was compared as the parent's
  unchecked       hooked but never comparable / never reached in this pass, or not hooked
Out of scope (reason in the row): offline content (agg.online), platform / menus / debug (reach.CUT_TU), render-only
(only reached as a GObj render callback, or a render TU), audio, before the fight scene (boot, scene graph, mode
setup: only reached from there), the debug text overlay."""
import collections, csv, glob, os, re, sys
from bisect import bisect_right

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import agg  # noqa: E402
import reach  # noqa: E402

AUDIO_TU = r"^(sysdolphin/baselib/(synth|axdriver)|dolphin/(ax|axfx|ai|dsp|ar)/|melee/lb/lbaudio_ax|melee/sfx/)"
# agg.RENDER_TU without cobj / wobj: the camera objects are read by logic (Camera_LogicToScreen, the Stadium monitor;
# tools/rust-port/viewlogic_lint.py), so they stay in scope
RENDER_TU = agg.RENDER_TU.replace("cobj|", "").replace("|wobj", "")
DEBUG_TU = r"^melee/if/(textdraw|textlib|textlib_1)\.c"
BOOT = {"main", "gm_801A4014", "gm_801A4BD4", "preloadState", "bootOnLoad", "bootOnLeave", "HSD_PadInit"}


def main():
    reach_p, edges_p, counts_p, ref_dir, out = sys.argv[1:6]
    R = {r["function"]: r for r in csv.DictReader(open(reach_p, encoding="utf-8"), delimiter="\t")}
    C = {}
    for l in open(counts_p, encoding="utf-8"):
        if l.startswith(("#", "function")):
            continue
        n, _, o = l.rstrip("\n").split("\t")
        C[n] = int(o)
    inc = collections.defaultdict(set)
    for l in open(edges_p, encoding="utf-8"):
        k, a, b = l.rstrip("\n").split("\t")
        inc[b].add(a)
    # referee pass
    S = collections.defaultdict(collections.Counter)
    reasons = collections.defaultdict(collections.Counter)
    caddr = set()
    nref = 0
    for p in sorted(glob.glob(os.path.join(ref_dir, "*.txt"))):
        nref += 1
        for l in open(p, encoding="utf-8", errors="replace"):
            f = l.rstrip("\n").split("\t")
            if f[0] == "S":
                for kv in f[2:]:
                    k, _, v = kv.partition(" ")
                    if k in ("calls", "compared", "match", "mismatch", "notcheck"):
                        S[f[1]][k] += int(v)
            elif f[0] == "N" and len(f) >= 5:
                reasons[f[1]][re.sub(r"[0-9A-F]{8}", "X", f[4])[:80]] += int(f[2])
            elif f[0] == "C":
                caddr.add(int(f[1], 16))
    funcs = sorted((int(r["address"], 16), n) for n, r in R.items())
    starts = [a for a, _ in funcs]
    sizes = {}
    for l in open(reach.D.SYM_PATH, encoding="utf-8"):
        m = re.match(r"(\S+) = \.(?:text|init):0x([0-9A-Fa-f]+); // type:function size:0x([0-9A-Fa-f]+)", l)
        if m:
            sizes[m.group(1)] = int(m.group(3), 16)
    covered = set()
    for a in caddr:
        i = bisect_right(starts, a) - 1
        if i >= 0:
            s, n = funcs[i]
            if a < s + sizes.get(n, 0):
                covered.add(n)

    def tu(n):
        return R[n]["tu"] or None

    def out_reason(n):
        t = tu(n) or ""
        st = R[n]["reach"]
        if R[n]["cut_reason"]:
            return R[n]["cut_reason"]
        c = reach.cut_reason(t or None)
        if c:
            return c
        if re.match(AUDIO_TU, t):
            return "audio: writes the sound driver only"
        if re.match(DEBUG_TU, t):
            return "debug text overlay (DevText): render-only"
        if st == "render":
            return "render-only: reached only as a GObj render callback (GObj_SetupGXLink*)"
        if re.match(RENDER_TU, t) and n not in S:
            return "render TU (GX / display / material / shadow): no sim state"
        return ""

    memo = {}

    def unreached_class(n):
        """observed but not statically reached: walk the static callers back; out of scope when every path ends
        out of scope or at boot / mode setup; in scope (a graph gap) when some path ends at a function or data
        object with no callers that is itself in scope"""
        if n in memo:
            return memo[n]
        seen, stack, why = {("f:" + n)}, ["f:" + n], collections.Counter()
        gap = False
        while stack:
            x = stack.pop()
            kind, nm = x.split(":", 1)
            if kind == "f" and nm in BOOT:
                why["before the fight scene: boot / scene graph / mode setup"] += 1
                continue
            if kind == "f" and nm != n:
                r = out_reason(nm) if nm in R else ""
                if r:
                    why[r] += 1
                    continue
                if R.get(nm, {}).get("reach") == "logic":
                    gap = True
                    break
            callers = inc.get(x, set())
            if not callers:
                if kind == "d" and nm in ("modes",):
                    why["before the fight scene: boot / scene graph / mode setup"] += 1
                    continue
                gap = True
                break
            for c in callers:
                if c not in seen:
                    seen.add(c)
                    stack.append(c)
        memo[n] = "" if gap else (why.most_common(1)[0][0] if why else "before the fight scene: boot / scene graph / mode setup")
        return memo[n]

    rows = []
    for n, r in R.items():
        obs = C.get(n, 0)
        static = r["reach"] in ("logic", "cut", "render")
        if not static and not obs:
            continue  # neither reached nor observed: not part of the fight scene
        why = out_reason(n)
        if not why and r["reach"] == "no":
            why = unreached_class(n)
        s = S.get(n)
        if why:
            status = "out of scope"
        elif s and s["mismatch"]:
            status = "mismatching"
        elif s and s["compared"]:
            status = "compared"
        elif n in covered:
            status = "covered by a compared parent"
        elif s and s["calls"]:
            status = "unchecked: hooked, not checkable"
        else:
            status = "unchecked"
        rows.append({"function": n, "address": r["address"], "tu": r["tu"], "family": agg.family(tu(n)),
                     "static": r["reach"], "observed_calls": obs, "status": status, "out_reason": why,
                     "ref_calls": s["calls"] if s else 0, "ref_compared": s["compared"] if s else 0,
                     "ref_mismatch": s["mismatch"] if s else 0,
                     "top_notcheck": reasons[n].most_common(1)[0][0] if reasons.get(n) else ""})
    rows.sort(key=lambda x: (x["status"], -x["observed_calls"]))
    with open(out, "w", encoding="utf-8", newline="\n") as fo:
        w = csv.DictWriter(fo, fieldnames=list(rows[0]), delimiter="\t", lineterminator="\n")
        w.writeheader()
        w.writerows(rows)
    ins = [x for x in rows if x["status"] != "out of scope"]
    st = collections.Counter(x["status"] for x in ins)
    tot_calls = sum(x["observed_calls"] for x in ins) or 1
    print(f"referee reports: {nref}")
    print(f"candidates (reached or observed): {len(rows)}; in scope: {len(ins)} "
          f"(static {sum(1 for x in ins if x['static'] == 'logic')}, observed {sum(1 for x in ins if x['observed_calls'])}, "
          f"static only {sum(1 for x in ins if not x['observed_calls'])}, observed only {sum(1 for x in ins if x['static'] != 'logic')})")
    for k in ("compared", "mismatching", "covered by a compared parent", "unchecked: hooked, not checkable", "unchecked"):
        c = sum(x["observed_calls"] for x in ins if x["status"] == k)
        print(f"  {k:<34} {st[k]:>5} ({100 * st[k] / len(ins):5.1f}%)  observed calls {100 * c / tot_calls:6.2f}%")
    oc = collections.Counter(x["out_reason"] for x in rows if x["status"] == "out of scope")
    print("out of scope:", sum(oc.values()))
    for k, v in oc.most_common():
        print(f"  {v:>5}  {k}")
    fam = collections.defaultdict(collections.Counter)
    for x in ins:
        fam[x["family"]][x["status"]] += 1
        fam[x["family"]]["all"] += 1
    print("\nfamily\tin scope\tcompared(+mism)\tmismatching\tcovered\tunchecked")
    for f, c in sorted(fam.items(), key=lambda kv: -kv[1]["all"]):
        print(f"{f}\t{c['all']}\t{c['compared'] + c['mismatching']}\t{c['mismatching']}\t{c['covered by a compared parent']}\t"
              f"{c['unchecked'] + c['unchecked: hooked, not checkable']}")


if __name__ == "__main__":
    main()
