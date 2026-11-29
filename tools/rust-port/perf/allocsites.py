#!/usr/bin/env python3
"""Rank the callers behind the arena allocations of a fight tick (notes/efficiency.md "Allocation callers").

Input: an effprof report written with MELEE_EFFPROF_ALLOCSITES=1 (its [allocsites] section: allocations per measured
tick, then the raw return addresses of each distinct call stack as exe offsets) and the exe that wrote it.

  python3 tools/rust-port/perf/allocsites.py REPORT EXE [--depth N] [--md]

Each stack is symbolized with `addr2line -f -C -i` (inline frames included). Frames of the allocator and the
standard library (alloc::, core::, std::, __rust_*, the arena, effprof, backtrace) are dropped; the first frame left is
the caller. Prints the callers ranked by allocations per tick, with the next N frames (default 3) for context.
"""
import collections
import re
import subprocess
import sys

DROP = re.compile(
    r"^(alloc::|core::|std::|<alloc::|<core::|<std::|__rust|__rdl|__rg_|melee_engine::arena|<melee_engine::arena|"
    r"melee_core::effprof|backtrace|_Unwind|__libc|hashbrown::|<hashbrown::|smallvec::|<smallvec::|<\[|\?\?$|<T as |"
    r"<I as |<F as |<&|<Box<|<Vec<|<\(|<melee::Hooked|<melee::DebugAlloc|melee::DebugAlloc|melee::Hooked|__GI___backtrace|backtrace)")


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    depth = 3
    if "--depth" in sys.argv:
        depth = int(sys.argv[sys.argv.index("--depth") + 1])
        args = [a for a in args if a != str(depth)]
    md = "--md" in sys.argv
    rep, exe = args[0], args[1]
    stacks = []
    ticks = None
    in_sec = False
    for line in open(rep):
        if line.startswith("[allocsites]"):
            in_sec = True
            m = re.search(r"ticks (\d+)", line)
            ticks = int(m.group(1)) if m else None
            continue
        if in_sec:
            if line.startswith("["):
                break
            f = line.split()
            if len(f) >= 2 and f[0] == "site":
                stacks.append((int(f[1]), [int(x, 16) for x in f[2:]]))
    if not stacks:
        sys.exit("allocsites: no [allocsites] section (run with MELEE_EFFPROF_ALLOCSITES=1)")
    addrs = sorted({a for _, s in stacks for a in s})
    # a return address points after the call: look up address - 1
    q = "\n".join(hex(a - 1) for a in addrs) + "\n"
    out = subprocess.run(["addr2line", "-f", "-C", "-i", "-a", "-e", exe], input=q, capture_output=True, text=True).stdout
    sym = {}
    cur = None
    lines = out.splitlines()
    i = 0
    while i < len(lines):
        l = lines[i]
        if l.startswith("0x"):
            cur = int(l, 16) + 1
            sym[cur] = []
            i += 1
            continue
        fn = l
        loc = lines[i + 1] if i + 1 < len(lines) else ""
        sym[cur].append((fn, loc.rsplit("/", 1)[-1]))
        i += 2
    total = sum(n for n, _ in stacks)
    by_caller = collections.Counter()
    ctx = collections.defaultdict(collections.Counter)
    for n, s in stacks:
        frames = [f for a in s for f in sym.get(a, [("??", "")])]
        keep = [f for f in frames if not DROP.match(f[0])]
        if not keep:
            keep = [("(allocator/std only)", "")]
        caller = keep[0][0]
        by_caller[caller] += n
        ctx[caller][" <- ".join(f"{fn.split('::')[-1] if '::' in fn else fn}" for fn, _ in keep[1:1 + depth])] += n
    per = (lambda n: n / ticks) if ticks else (lambda n: n)
    unit = "per tick" if ticks else "total"
    print(f"{total} allocations sampled, {per(total):.1f} {unit}, {len(stacks)} distinct stacks")
    if md:
        print(f"| # | caller (first non-allocator frame) | allocations {unit} | share | called from (most common) |")
        print("|---|---|---|---|---|")
    for k, (c, n) in enumerate(by_caller.most_common(40), 1):
        top = ctx[c].most_common(1)[0][0]
        if md:
            print(f"| {k} | `{c}` | {per(n):.1f} | {100 * n / total:.1f}% | {top} |")
        else:
            print(f"{k:3d} {per(n):9.1f} {100 * n / total:5.1f}%  {c}\n          <- {top}")


if __name__ == "__main__":
    main()
