#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""The DOL referee's move matrix (docs/rust-port/notes/referee.md 10.18): the run plan and the aggregation.

`melee matrix` (rust/melee/src/matrix.rs, a `--features referee` build) runs one attacker's moves x victim situations
on a list of stages with the live referee comparing. This script plans the grid and folds the reports into the
goalpost's statuses.

   python -I matrix.py plan OUT_DIR [--attackers a,b] [--stages fd,bf,..] [--other-sits s,..] [--max N] [--spread N] [--iso DISC]
        one JSON line per attacker process: {"scenario", "args", "env"} for the workspace's run_game (bounded
        parallelism is the runner's: 3 at a time per lane, below-normal priority)
   python -I matrix.py agg GOALPOST.tsv OUT_DIR NEW_GOALPOST.tsv [SUMMARY.md] [--ignore FN,FN]
        GOALPOST.tsv: data/goalpost.tsv (the replay passes); OUT_DIR: the plan's output root (<attacker>/report.txt,
        <attacker>/cases.tsv, <attacker>/fail/*.txt). Writes the goalpost with the matrix folded in (status upgraded:
        unchecked / hooked-not-checkable -> covered -> compared; mismatching when a matrix call mismatched; ref_*
        counts summed; a `matrix` column: new-compared, new-covered, new-mismatching or empty) and prints the before /
        after numbers and the mismatches by function, attacker and move. --ignore: functions whose mismatches in
        reports made before a referee fix are that fixed artifact (their mismatching calls count as compared; the
        fix and the build it landed in are in referee.md 10.18)
"""
import collections, csv, glob, json, os, re, sys
from bisect import bisect_right

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

# the 26 legal fighters (Sheik and Zelda each start as themselves; the Ice Climbers pair is one attacker, Nana placed
# behind Popo)
FIGHTERS = ["mario", "fox", "falcon", "dk", "kirby", "bowser", "link", "sheik", "ness", "peach", "ics", "pikachu",
            "samus", "yoshi", "jigglypuff", "mewtwo", "luigi", "marth", "zelda", "younglink", "drmario", "falco",
            "pichu", "gw", "ganon", "roy"]
STAGES = ["fd", "bf", "dl", "ys", "fod", "ps"]


def plan(argv):
    out = argv[0]
    opt = dict(zip(argv[1::2], argv[2::2]))
    atk = opt.get("--attackers", ",".join(FIGHTERS)).split(",")
    stages = opt.get("--stages", ",".join(STAGES))
    other = opt.get("--other-sits", "stand_lo,shield_hi,ledge_hi")
    disc = opt.get("--iso") or os.environ.get("GW_ISO_VANILLA")
    if not disc:
        sys.exit("matrix.py plan: --iso DISC or GW_ISO_VANILLA")
    for a in atk:
        d = os.path.join(out, a).replace("\\", "/")
        args = ["matrix", "--attacker", a, "--stage", stages, "--iso", disc, "--out", d]
        if other:
            args += ["--other-sits", other]
        env = {"MELEE_REFEREE_NATIVE": d + "/report.txt", "MELEE_REFEREE_MAX": opt.get("--max", "300"),
               "MELEE_REFEREE_SPREAD": opt.get("--spread", "50")}
        print(json.dumps({"scenario": f"matrix {a}", "args": args, "env": env}))


def read_reports(root, ignore=()):
    S = collections.defaultdict(collections.Counter)
    caddr = set()
    n = 0
    for p in sorted(glob.glob(os.path.join(root, "*", "report*.txt"))):
        n += 1
        for l in open(p, encoding="utf-8", errors="replace"):
            f = l.rstrip("\n").split("\t")
            if f[0] == "S":
                for kv in f[2:]:
                    k, _, v = kv.partition(" ")
                    if k in ("calls", "compared", "match", "mismatch", "notcheck"):
                        S[f[1]]["match" if k == "mismatch" and f[1] in ignore else k] += int(v)
            elif f[0] == "C":
                caddr.add(int(f[1], 16))
    return S, caddr, n


def agg(argv):
    ignore = set()
    if "--ignore" in argv:
        i = argv.index("--ignore")
        ignore = set(argv[i + 1].split(","))
        argv = argv[:i] + argv[i + 2:]
    gp, root, out = argv[0], argv[1], argv[2]
    summ = argv[3] if len(argv) > 3 else None
    import reach  # noqa: E402  (symbols.txt path)
    rows = list(csv.DictReader(open(gp, encoding="utf-8"), delimiter="\t"))
    S, caddr, nrep = read_reports(root, ignore)
    sizes = {}
    for l in open(reach.D.SYM_PATH, encoding="utf-8"):
        m = re.match(r"(\S+) = \.(?:text|init):0x([0-9A-Fa-f]+); // type:function size:0x([0-9A-Fa-f]+)", l)
        if m:
            sizes[m.group(1)] = int(m.group(3), 16)
    funcs = sorted((int(r["address"], 16), r["function"]) for r in rows)
    starts = [a for a, _ in funcs]
    covered = set()
    for a in caddr:
        i = bisect_right(starts, a) - 1
        if i >= 0 and a < funcs[i][0] + sizes.get(funcs[i][1], 0):
            covered.add(funcs[i][1])
    rank = {"unchecked": 0, "unchecked: hooked, not checkable": 1, "covered by a compared parent": 2, "compared": 3, "mismatching": 4}
    before = collections.Counter(r["status"] for r in rows if r["status"] != "out of scope")
    for r in rows:
        r["matrix"] = ""
        s = S.get(r["function"])
        if s:
            for k, c in (("ref_calls", "calls"), ("ref_compared", "compared"), ("ref_mismatch", "mismatch")):
                r[k] = str(int(r[k] or 0) + s[c])
        if r["status"] == "out of scope":
            continue
        old = r["status"]
        new = old
        if s and s["mismatch"]:
            new = "mismatching"
        elif s and s["compared"] and rank[old] < 3:
            new = "compared"
        elif r["function"] in covered and rank[old] < 2:
            new = "covered by a compared parent"
        elif s and s["calls"] and old == "unchecked":
            new = "unchecked: hooked, not checkable"
        if new != old:
            r["status"] = new
            r["matrix"] = {"mismatching": "new-mismatching", "compared": "new-compared", "covered by a compared parent": "new-covered",
                           "unchecked: hooked, not checkable": "new-hooked-not-checkable"}[new]
        elif new == "mismatching" and s and s["mismatch"]:
            r["matrix"] = "mismatching-again"
    with open(out, "w", encoding="utf-8", newline="\n") as fo:
        w = csv.DictWriter(fo, fieldnames=list(rows[0]), delimiter="\t", lineterminator="\n")
        w.writeheader()
        w.writerows(rows)
    after = collections.Counter(r["status"] for r in rows if r["status"] != "out of scope")
    ins = sum(after.values())
    lines = [f"matrix reports: {nrep}; in scope: {ins}", "", "| status | before | after |", "|---|---:|---:|"]
    for k in ("compared", "mismatching", "covered by a compared parent", "unchecked: hooked, not checkable", "unchecked"):
        lines.append(f"| {k} | {before[k]:,} | {after[k]:,} |")
    chk = lambda c: c["compared"] + c["mismatching"] + c["covered by a compared parent"]  # noqa: E731
    lines.append(f"| checked (compared + mismatching + covered) | {chk(before):,} ({100 * chk(before) / ins:.1f}%) | {chk(after):,} ({100 * chk(after) / ins:.1f}%) |")
    # static-only (never observed in the replays) gained
    so = [r for r in rows if r["status"] != "out of scope" and not int(r["observed_calls"] or 0)]
    lines.append(f"\nstatic only (never observed in replays): {len(so):,}; checked after: {sum(1 for r in so if rank.get(r['status'], 0) >= 2):,}")
    mc = collections.Counter(r["matrix"] for r in rows if r["matrix"])
    lines.append("matrix changes: " + ", ".join(f"{k} {v}" for k, v in mc.most_common()))
    fam = collections.defaultdict(collections.Counter)
    for r in rows:
        if r["matrix"] in ("new-compared", "new-covered", "new-mismatching"):
            fam[r["family"]][r["matrix"]] += 1
    lines.append("\n| family | new compared | new covered | new mismatching |\n|---|---:|---:|---:|")
    for f, c in sorted(fam.items(), key=lambda kv: -sum(kv[1].values())):
        lines.append(f"| {f} | {c['new-compared']} | {c['new-covered']} | {c['new-mismatching']} |")
    # mismatches by function / attacker / move (fail files: <attacker>-<stage>-<move>-<situation>.txt)
    byfn, byatk, bymove, first = collections.Counter(), collections.Counter(), collections.Counter(), {}
    fncases = collections.defaultdict(set)
    for p in glob.glob(os.path.join(root, "*", "fail", "*.txt")):
        case = os.path.basename(p)[:-4]
        parts = case.split("-")
        atk, stage, sit = parts[0], parts[1], parts[-1]
        move = "-".join(parts[2:-1])
        for l in open(p, encoding="utf-8", errors="replace"):
            if l.startswith(("M\t", "P\t")):
                fn = l.split("\t")[1] if l.startswith("M") else "(panic)"
                if fn in ignore:
                    continue
                byfn[fn] += 1
                fncases[fn].add(case)
                byatk[(fn, atk)] += 1
                bymove[(fn, move)] += 1
                first.setdefault(fn, (case, l.rstrip("\n")[:300]))
    lines.append("\n| function | mismatching calls | cases | attackers | moves | first case |\n|---|---:|---:|---|---|---|")
    for fn, n in byfn.most_common():
        atks = sorted({a for (f, a) in byatk if f == fn})
        mv = sorted({m for (f, m) in bymove if f == fn})
        lines.append(f"| {fn} | {n} | {len(fncases[fn])} | {','.join(atks[:8])}{'...' if len(atks) > 8 else ''} | {','.join(mv[:6])}{'...' if len(mv) > 6 else ''} | {first[fn][0]} |")
    txt = "\n".join(lines)
    print(txt)
    if summ:
        with open(summ, "w", encoding="utf-8", newline="\n") as fo:
            fo.write(txt + "\n\nfirst line per function:\n" + "\n".join(f"{fn}: {first[fn][1]}" for fn in byfn) + "\n")


if __name__ == "__main__":
    {"plan": plan, "agg": agg}[sys.argv[1]](sys.argv[2:])
