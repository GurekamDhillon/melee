#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""DOL referee leaf hooks from one list (tools/rust-port/referee/leaf_hooks.tsv; notes/referee.md section 10.5).

   python -I tools/rust-port/referee/gen_leaf_hooks.py           write rust/melee_runtime/src/referee_leaf.rs and the hook lines
   python -I tools/rust-port/referee/gen_leaf_hooks.py --check   exit 1 when anything would change (or a name is not retail)

val rows: a by-value Rust function gets, as its first statement,
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::<fn>(<params>) { return r; }
and referee_leaf.rs gets <fn>: when the live checker is on, it copies the inputs into pointer-ABI records, calls
ck_<retail>(..) under `referee_native!` (retail runs on the copies first) and returns the Rust result it computed there.
ptr rows: a pointer-ABI Rust function gets `melee_core::referee_leaf!(..)` (capture + live) as its first statement; an
existing capture-only `referee_hook!` line for the same name is turned into it. nat rows: the same with
`referee_native!` only (live; an `R(record)` argument the capture form cannot carry).
Without the `referee` feature every hook line compiles to nothing (the module is cfg'd out; the macros expand to nothing)."""
import os, re, sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
LIST = os.path.join(HERE, "leaf_hooks.tsv")
OUT = os.path.join(ROOT, "rust", "melee_runtime", "src", "referee_leaf.rs")

PARAM = {"M": "&Mtx", "M3": "&[[f32; 4]]", "V": "&Vec3", "Q": "&Quaternion", "f": "f32"}
PTR = {"M": ("Mtx", 48), "M3": ("Mtx", 48), "V": ("Vec3", 12), "Q": ("Quaternion", 16)}
RES = {"M": ("Mtx", 48, "[[0.0; 4]; 3]"), "OM": ("Mtx", 48, "[[0.0; 4]; 3]"), "M44": ("Mtx44", 64, "[[0.0; 4]; 4]"),
       "V": ("Vec3", 12, "Vec3 { x: 0.0, y: 0.0, z: 0.0 }")}



def leaf_fn(fn):
    """The leaf wrapper's name: a Rust fn named as the C function (PSMTXCopy) gets a lower-case leaf, so
    lint_logic.py (R1/R2) does not see a second body of the C name."""
    return 'leaf_' + fn.lower() if fn[:1].isupper() else fn

def symbols():
    s = set()
    for l in open(os.path.join(ROOT, "config/GALE01/symbols.txt"), encoding="utf-8"):
        m = re.match(r"(\S+) = \S+:0x[0-9A-F]+; // type:function", l)
        if m:
            s.add(m.group(1))
    return s


def rows():
    for l in open(LIST, encoding="utf-8"):
        if l.startswith("#") or not l.strip():
            continue
        yield l.rstrip("\n").split("\t")


def modpath(f):
    p = f.split("/src/", 1)[1][:-3].replace("/", "::")
    return "crate::" + p


def fn_open(lines, fn):
    """index of the line ending the signature of `fn` (the one ending in `{`), or None; `mod::name` looks inside
    `mod <mod>` only (mtx_pc.rs has a by-value PSMTXCopy and a pointer-ABI raw::PSMTXCopy)"""
    start = 0
    if "::" in fn:
        m, fn = fn.rsplit("::", 1)
        start = next((i for i, l in enumerate(lines) if re.match(r"^\s*pub mod " + re.escape(m) + r"\b", l)), None)
        if start is None:
            return None
    rx = re.compile(r"^\s*pub (unsafe )?fn " + re.escape(fn) + r"\s*\(")
    for i, l in enumerate(lines):
        if i >= start and rx.match(l):
            j = i
            while not lines[j].rstrip().endswith("{"):
                j += 1
            return i, j
    return None


def gen_val(r):
    name, _, f, fn, params, res, order = r
    ps = [p for p in params.split(",") if p]
    mp = modpath(f)
    sig = ", ".join(f"p{i}: {PARAM[t]}" for i, t in enumerate(ps))
    ret_t = {"M": "Mtx", "OM": "Option<Mtx>", "M44": "Mtx44", "V": "Vec3", "f": "f32"}[res]
    L = [f"/// `{name}` ({mp}::{fn}).", f"pub fn {leaf_fn(fn)}({sig}) -> Option<{ret_t}> {{",
         "    if !melee_core::referee::active() || INSIDE.get() {", "        return None;", "    }"]
    for i, t in enumerate(ps):
        if t == "M3":
            L.append(f"    let mut p{i}: Mtx = [p{i}[0], p{i}[1], p{i}[2]];")
        elif t != "f":
            L.append(f"    let mut p{i} = *p{i};")
    if res in RES:
        L.append(f"    let mut out: {RES[res][0]} = {RES[res][2]};")
    cargs = []
    for tok in order.split(","):
        if tok == "out":
            cargs.append("&mut out")
        else:
            i = int(tok[1:])
            cargs.append(f"p{i}" if ps[i] == "f" else f"&mut p{i}")
    call = f"ck_{name}({', '.join(cargs)})"
    g = f"guarded(|| unsafe {{ {call} }})"
    if res == "f":
        L += [f"    Some({g})", "}"]
    elif res == "OM":
        L += [f"    let ok = {g};", "    Some((ok != 0).then_some(out))", "}"]
    else:
        L += [f"    {g};", "    Some(out)", "}"]
    # the checked pointer-ABI form
    cps, rargs, inner = [], [], []
    for tok in order.split(","):
        if tok == "out":
            ty, n = RES[res][0], RES[res][1]
            cps.append(f"out: *mut {ty}")
            rargs.append(f"P(out, {n})")
            cn = "out"
        else:
            i = int(tok[1:])
            t = ps[i]
            if t == "f":
                cps.append(f"p{i}: f32")
                rargs.append(f"F(p{i})")
            else:
                ty, n = PTR[t]
                cps.append(f"p{i}: *mut {ty}")
                rargs.append(f"P(p{i}, {n})")
    for i, t in enumerate(ps):
        inner.append(f"p{i}" if t == "f" else f"&*p{i}")
    ck_ret = {"f": " -> f32", "OM": " -> u32"}.get(res, "")
    rk = {"f": "f", "OM": "i"}.get(res, "v")
    body = f"{mp}::{fn}({', '.join(inner)})"
    L += ["", f"unsafe fn ck_{name}({', '.join(cps)}){ck_ret} {{",
          f"    melee_core::referee_native!({name}, [{', '.join(rargs)}], {rk}, ck_{name}({', '.join(c.split(':')[0] for c in cps)}));"]
    if res == "f":
        L.append(f"    {body}")
    elif res == "OM":
        L += [f"    match {body} {{", "        Some(m) => {", "            *out = m;", "            1", "        }", "        None => 0,", "    }"]
    else:
        L.append(f"    *out = {body};")
    L.append("}")
    return L


def eol(text):
    """the file's line ending: "\r" (CRLF files: the split lines keep it) or "" """
    return "\r" if text.count("\r\n") * 2 > text.count("\n") else ""


def hook_val(text, r):
    name, _, f, fn = r[:4]
    lines = text.split("\n")
    cr = eol(text)
    o = fn_open(lines, fn)
    if o is None:
        raise SystemExit(f"{name}: fn {fn} not found in {f}")
    i, j = o
    sig = " ".join(lines[i:j + 1])
    args = re.sub(r"->.*", "", sig.split("(", 1)[1]).rsplit(")", 1)[0]
    names = [a.split(":")[0].strip() for a in args.split(",") if ":" in a]
    want = [f"    #[cfg(feature = \"referee\")]", f"    if let Some(r) = crate::referee_leaf::{leaf_fn(fn)}({', '.join(names)}) {{", "        return r;", "    }"]
    k = j + 1
    if "melee_core::ct!" in lines[k]:
        k += 1
    if [l.rstrip("\r") for l in lines[k:k + 4]] == want:
        return text
    if any(f"crate::referee_leaf::{leaf_fn(fn)}(" in l for l in lines):
        raise SystemExit(f"{name}: a stale referee_leaf::{fn} line in {f}; remove it and rerun")
    lines[k:k] = [w + cr for w in want]
    return "\n".join(lines)


def hook_ptr(text, r):
    name, form, f, fn, args, ret, call = r
    mac = "referee_native" if form == "nat" else "referee_leaf"
    line = f"melee_core::{mac}!({name}, [{args}], {ret}, {call});"
    lines = text.split("\n")
    cr = eol(text)
    rx = re.compile(r"^(\s*)melee_core::referee_(hook|leaf|native)!\(\s*" + re.escape(name) + r"\s*,")
    for k, l in enumerate(lines):
        m = rx.match(l)
        if m:
            lines[k] = m.group(1) + line + ("\r" if l.endswith("\r") else "")
            return "\n".join(lines)
    o = fn_open(lines, fn)
    if o is None:
        raise SystemExit(f"{name}: fn {fn} not found in {f}")
    k = o[1] + 1
    if "melee_core::ct!" in lines[k]:
        k += 1
    ind = re.match(r"^(\s*)", lines[o[0]]).group(1) + "    "
    lines[k:k] = [ind + line + cr]
    return "\n".join(lines)


def main():
    check = "--check" in sys.argv
    syms = symbols()
    R = list(rows())
    bad = [r[0] for r in R if r[0] not in syms]
    if bad:
        raise SystemExit(f"not retail functions (symbols.txt): {bad}")
    out = ["// @generated by tools/rust-port/referee/gen_leaf_hooks.py from leaf_hooks.tsv: do not edit.",
           "//! DOL referee (notes/referee.md section 10.5): live checks of the by-value math leaves. Each function returns",
           "//! None unless the native-records checker is on (and no leaf copy is already running); then it copies the",
           "//! inputs into pointer-ABI records and runs `ck_<retail>`, whose `referee_native!` decides whether this call is",
           "//! checked (retail on the copies first), and returns the Rust result computed there. Built only with the",
           "//! `referee` feature.",
           "#![allow(non_snake_case, clippy::missing_safety_doc, unused_mut)]",
           "use crate::mtx::{Mtx, Mtx44, Quaternion, Vec3};", "",
           "thread_local! {",
           "    /// set while a leaf's checked copy runs: the Rust value it computes (and the value functions that one calls)",
           "    /// take the plain path. thread_local, not a static: never part of a rollback snapshot.",
           "    static INSIDE: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };",
           "}", "",
           "fn guarded<R>(f: impl FnOnce() -> R) -> R {",
           "    let prev = INSIDE.replace(true);",
           "    let r = f();",
           "    INSIDE.set(prev);",
           "    r",
           "}", ""]
    files = {}
    for r in R:
        if r[1] == "val":
            out += gen_val(r) + [""]
        p = os.path.join(ROOT, "rust", r[2])
        files.setdefault(p, open(p, encoding="utf-8", newline="").read())
        files[p] = hook_val(files[p], r) if r[1] == "val" else hook_ptr(files[p], r)
    files[OUT] = "\n".join(out).rstrip("\n") + "\n"
    changed = []
    for p, t in files.items():
        old = open(p, encoding="utf-8", newline="").read() if os.path.exists(p) else None
        if old != t:
            changed.append(os.path.relpath(p, ROOT))
            if not check:
                open(p, "w", encoding="utf-8", newline="").write(t)
    print(f"{len(R)} hooks ({sum(r[1] == 'val' for r in R)} val, {sum(r[1] == 'ptr' for r in R)} ptr); "
          f"{'would change' if check else 'changed'}: {changed or 'nothing'}")
    if check and changed:
        sys.exit(1)


if __name__ == "__main__":
    main()
