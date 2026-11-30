#!/usr/bin/env python3
"""Rollback-statics lint: a heap-owning static the rollback snapshot can rewind is a double free waiting to happen.

A rollback load restores every writable static of the executable (and the game arena). A static whose value owns
system-heap memory (Vec, String, Box, HashMap, ... behind a Mutex, RwLock or `static mut`) and is changed while a
rollback session runs gets an old header back, pointing at a buffer since freed: `free(): double free`
(retail_flow::transition_time, 2026-11-22). Such state belongs in `melee_engine::arena::SysStatic`, a thread_local,
or the game arena by design.

This lint lists every non-thread_local `static` in the host crates whose type is heap-owning and is not a
`SysStatic`, and fails on any that is not in rbstatics_allow.tsv (path, name, reason: why a rewind cannot hurt it).
Generated game translation units (`/tu/`) are game state and skipped, except the online select's files
(`melee_modes/src/tu/slippi_*.rs`), whose shared state host threads write.

A type is heap-owning when it names a heap type itself, or names a struct (defined in the scanned files) with a
heap-owning field, to any depth, when it is held inline behind a lock: `Mutex<Option<PortHold>>` (an `Arc` and a `JoinHandle` inside) and `Mutex<Online>`
(Strings inside) were missed by the type's own words (Nov 29 review). `HostCell` is melee_modes' form of `SysStatic`
(a pointer set once, the value off the image) and is skipped like it.

usage: rbstatics_lint.py [RUST_DIR]   (default: ../../rust from this file)
"""
import os
import re
import sys

CRATES = ["melee/src", "melee_engine/src", "melee_core/src", "melee_platform/src", "melee_net/src"]
HEAP = re.compile(r"\b(String|Vec<|Box<|HashMap|BTreeMap|VecDeque|HashSet|BTreeSet|PathBuf|Arc<|Rc<|JoinHandle)")
STATIC = re.compile(r"^\s*(?:pub(?:\([a-z]+\))?\s+)?static\s+(mut\s+)?([A-Z_][A-Z_0-9]*)\s*:\s*(.*)$")
STRUCT = re.compile(r"^\s*(?:pub(?:\([a-z]+\))?\s+)?struct\s+([A-Z][A-Za-z0-9_]*)\b[^;(]*\{\s*$")
# host-written files inside the game TUs (see the docstring)
EXTRA = re.compile(r"^melee_modes/src/tu/slippi_[a-z_]*\.rs$")

here = os.path.dirname(os.path.abspath(__file__))
root = sys.argv[1] if len(sys.argv) > 1 else os.path.normpath(os.path.join(here, "..", "..", "rust"))
allow = set()
with open(os.path.join(here, "rbstatics_allow.tsv")) as f:
    for line in f:
        if line.strip() and not line.startswith("#"):
            p, name = line.split("\t")[:2]
            allow.add((p, name))


def scanned():
    for crate in CRATES + ["melee_modes/src"]:
        for dp, _, files in os.walk(os.path.join(root, crate)):
            for fn in sorted(files):
                if not fn.endswith(".rs"):
                    continue
                path = os.path.join(dp, fn)
                rel = os.path.relpath(path, root).replace(os.sep, "/")
                game = "/tu/" in rel or rel.startswith("melee_modes/")
                if game and not EXTRA.match(rel):
                    continue
                yield rel, open(path, encoding="utf-8", errors="replace").read().split("\n")


files = list(scanned())

# struct name -> its fields' text (brace-bodied structs), then the heap-owning ones, to a fixpoint
fields = {}
for rel, lines in files:
    for i, l in enumerate(lines):
        m = STRUCT.match(l)
        if not m:
            continue
        body, depth = [], 1
        for l2 in lines[i + 1:]:
            depth += l2.count("{") - l2.count("}")
            if depth <= 0:
                break
            body.append(l2.split("//")[0])
        fields.setdefault(m.group(1), []).append(" ".join(body))
heapy = {n for n, bs in fields.items() if any(HEAP.search(b) for b in bs)}
while heapy:
    named = re.compile(r"\b(" + "|".join(sorted(heapy)) + r")\b")
    more = {n for n, bs in fields.items() if n not in heapy and any(named.search(b) for b in bs)}
    if not more:
        break
    heapy |= more
NAMED = re.compile(r"\b(" + "|".join(sorted(heapy)) + r")\b") if heapy else None


# the struct rule is for values held inline behind a lock (another thread writes them: a session, a keeper), not
# for pointers to them (`*mut`, `AtomicPtr`, `&'static`: rewinding a pointer set once gives the same pointer back)
LOCKED = re.compile(r"^\s*(?:std::sync::|core::sync::)?(?:Mutex|RwLock)<")


def heap_owning(ty):
    return HEAP.search(ty) or (NAMED is not None and LOCKED.match(ty) and NAMED.search(ty))


found, bad = [], []
for rel, lines in files:
    tl = 0  # inside a thread_local! { ... } block: TLS is not in a snapshot
    for i, l in enumerate(lines):
        if "thread_local!" in l:
            tl = 1
            continue
        if tl:
            tl += l.count("{") - l.count("}")
            if tl <= 0:
                tl = 0
            continue
        m = STATIC.match(l)
        if not m or "SysStatic" in l or "HostCell" in l:
            continue
        ty = m.group(3)
        if not heap_owning(ty):
            continue
        found.append((rel, m.group(2)))
        if (rel, m.group(2)) not in allow:
            bad.append(f"{rel}:{i + 1}: static {m.group(2)}: {ty.strip()[:90]}")

print(f"rbstatics: {len(found)} heap-owning statics outside SysStatic/thread_local, {len(found) - len(bad)} reviewed")
for b in bad:
    print("UNREVIEWED " + b)
if bad:
    print("Put each in melee_engine::arena::SysStatic (or a thread_local), or add it to tools/rust-port/rbstatics_allow.tsv "
          "with the reason a rollback load cannot rewind it into a double free.")
sys.exit(1 if bad else 0)
