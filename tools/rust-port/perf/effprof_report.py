#!/usr/bin/env python3
"""Summarise an effprof report (melee_core/src/effprof.rs, `--features effprof`, MELEE_EFFPROF=<file>) as markdown.

  python3 tools/rust-port/perf/effprof_report.py REPORT EXE [--top 10]

Names the retail step slots (GObj proc priorities; the fighter procs Fighter_Create registers), the gobj classes and
the proc callbacks (exe offsets resolved with `nm -C` on the same executable). docs/rust-port/notes/efficiency.md.
"""
import bisect
import subprocess
import sys

FT_SLOTS = {0: "procHitlag", 1: "procAnim", 2: "procCpu", 3: "procInput", 4: "procUpdate (physics, action state)",
            6: "procMap (ground collision)", 7: "procIK", 8: "procAccessory", 9: "procCollPos", 12: "procGrabColl",
            13: "procAttackColl (hitboxes)", 14: "procCollResolve", 16: "procDynamics", 18: "procCamera",
            22: "procPlayer"}
CLASSES = {3: "stage", 4: "fighter", 6: "item", 7: "itemlink", 8: "effect", 9: "sislib", 10: "fog", 11: "light",
           13: "ground", 14: "ui", 17: "text", 19: "camera", 23: "sound", 24: "memcard"}


def syms(exe):
    out = subprocess.run(["nm", "-C", "--defined-only", exe], capture_output=True, text=True).stdout
    t = []
    for line in out.splitlines():
        p = line.split(" ", 2)
        if len(p) == 3 and p[1] in "tTwW":
            try:
                t.append((int(p[0], 16), p[2]))
            except ValueError:
                pass
    t.sort()
    return [a for a, _ in t], [n for _, n in t]


def short(name, n=90):
    name = name.replace("melee_", "")
    return name if len(name) <= n else name[: n - 3] + "..."


def main():
    a = sys.argv[1:]
    top = 10
    if "--top" in a:
        i = a.index("--top"); top = int(a[i + 1]); del a[i:i + 2]
    rep, exe = a
    ev, regions, slots, cbs, tick, allocs = [], {}, [], [], "", ""
    for line in open(rep):
        f = line.rstrip("\n").split("\t")
        if f[0] == "[events]":
            ev = f[1:]
        elif f[0] == "region":
            regions[f[1]] = list(map(float, f[2:]))
        elif f[0] == "slot":
            slots.append((int(f[1]), int(f[2]), float(f[3]), list(map(float, f[4:]))))
        elif f[0] == "cb":
            cbs.append((int(f[1], 16), int(f[2]), int(f[3]), float(f[4]), list(map(float, f[5:]))))
        elif f[0].startswith("[tick_instructions]"):
            tick = line.strip()
        elif f[0].startswith("[allocs]"):
            allocs = line.strip()
        elif line.startswith("# effprof"):
            print(line.strip())
    tot = regions["tick"]
    ii, cy = ev.index("instructions"), ev.index("cycles")

    def row(label, v, calls=None):
        c = f"{calls:.2f} | " if calls is not None else ""
        return (f"| {label} | {c}{v[ii]:,.0f} | {v[ii] / tot[ii] * 100:.1f}% | {v[cy]:,.0f} | {v[ii] / max(v[cy], 1):.2f} | "
                + " | ".join(f"{v[k]:,.0f}" for k in range(2, len(ev))) + " |")
    hdr_ev = " | ".join(ev[2:])
    print(f"\n{tick}\n{allocs}\n")
    print(f"| tick part | instructions | share | cycles | IPC | {hdr_ev} |")
    print("|---|---|---|---|---|" + "---|" * (len(ev) - 2))
    other = [tot[k] - regions["procs"][k] - regions["render"][k] - regions["frame_post"][k] for k in range(len(ev))]
    for r, lab in (("procs", "HSD_GObj_RunProcs (logic procs)"), ("render", "HSD_GObj_80390FC0 (render-pass callbacks, headless)"),
                   ("frame_post", "Script_FramePost (NHV1 row: harness)")):
        print(row(lab, regions[r]))
    print(row("rest (pads, camera refresh, gm scene, audio, ...)", other))
    print(row("whole tick", tot))
    # per slot, classes merged and split
    print(f"\n| slot | class | step | calls/tick | instructions | share | cycles | IPC | {hdr_ev} |")
    print("|---|---|---|---|---|---|---|---|" + "---|" * (len(ev) - 2))
    for s, c, calls, v in sorted(slots, key=lambda x: (x[0], -x[3][ii])):
        step = FT_SLOTS.get(s, "") if c == 4 else ""
        print(f"| {s} | {CLASSES.get(c, c)} | {step} | " + row("", v, calls).split("| ", 2)[2])
    addrs, names = syms(exe)
    print(f"\n| # | proc callback | slot | class | calls/tick | instructions | share | cycles | IPC | {hdr_ev} |")
    print("|---|---|---|---|---|---|---|---|---|" + "---|" * (len(ev) - 2))
    for k, (off, s, c, calls, v) in enumerate(cbs[:top]):
        j = bisect.bisect_right(addrs, off) - 1
        nm = short(names[j]) if j >= 0 else hex(off)
        print(f"| {k + 1} | `{nm}` | {s} | {CLASSES.get(c, c)} | " + row("", v, calls).split("| ", 2)[2])


if __name__ == "__main__":
    main()
