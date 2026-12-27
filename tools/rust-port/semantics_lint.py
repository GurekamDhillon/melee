#!/usr/bin/env python3
"""Console arithmetic lint for the game crates (docs/rust-port/notes/semantics.md). Run by gate.sh.

  python tools/rust-port/semantics_lint.py            exit 1 on any violation not in semantics_allow.tsv
  python tools/rust-port/semantics_lint.py --list     print every violation (allowed ones marked)

Rules (reported as `rule<TAB>file:line<TAB>detail`):
  M1 disallowed method   rust/clippy.toml's disallowed-methods: f32/f64::mul_add, host libm (sqrt, sin, cos, atan2, powf,
                         exp, ln, ...), float min/max/clamp/round/rem_euclid. Use melee_core::fp / the melee_runtime
                         MSL ports / the C comparison.
  I1 int div/rem         `/` or `%` on integers with a non-literal (or 0 / -1) divisor: melee_core::ppc::Ppc::pdiv/prem
  I2 int shift           `<<` / `>>` with a non-literal amount: Ppc::pshl/pshr (slw/srw/sraw, low 6 bits of rB)
  I3 float -> int        any `as` cast from f32/f64 to an integer: ppc::fctiwz_f32 / fctiwz / fcvt_u32 (all widths,
                         u32 included, so every conversion site is explicit)
All four come from the crates' MIR (exact spans, literal operands already folded; I1-I3 via int_audit.mir_sites). The
`cargo check` that writes it is also the gate's check of what ships: the code behind `real-net` compiles only there.
Scope: every file of CRATES below except raw/, c2r/, tests/, melee_core/src/{ppc,fp}.rs (the helpers), and the
host files listed in semantics_allow.tsv (`<rule or *>\t<path glob>\t<reason>`; one row per intentional exception)."""
import argparse, fnmatch, json, os, re, subprocess, sys, tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
RUST = REPO / "rust"
sys.path.insert(0, str(HERE))
import int_audit  # noqa: E402

CRATES = ["melee_core", "melee_types", "melee_runtime", "melee_world", "melee_fighter", "melee_chara", "melee_items",
          "melee_modes"]
HELPERS = {"rust/melee_core/src/ppc.rs", "rust/melee_core/src/fp.rs"}
ALLOW = HERE / "semantics_allow.tsv"


def rel(f):
    f = f.replace("\\", "/")
    i = f.find("melee")
    # spans are relative to rust/ (cargo cwd) or absolute
    p = Path(f) if os.path.isabs(f) else RUST / f
    try:
        return p.resolve().relative_to(REPO).as_posix()
    except ValueError:
        return f[i:] if i >= 0 else f


def in_scope(r):
    if not r.startswith("rust/"):
        return False
    parts = r.split("/")
    if len(parts) < 3 or parts[1] not in CRATES or parts[2] != "src":
        return False
    if any(x in ("raw", "c2r", "tests") for x in parts) or r in HELPERS:
        return False
    return True


def load_allow():
    rows = []
    if ALLOW.exists():
        for line in ALLOW.read_text().splitlines():
            if not line.strip() or line.startswith("#"):
                continue
            rule, glob, *_ = line.split("\t") + [""]
            rows.append((rule.strip(), glob.strip()))
    return rows


_LINES = {}


def marked(path, line):
    """`// semantics: allow(...)` on the flagged line (or the line above it)."""
    if path not in _LINES:
        try:
            _LINES[path] = (REPO / path).read_text(encoding="utf-8", errors="replace").splitlines()
        except OSError:
            _LINES[path] = []
    L = _LINES[path]
    return any(0 <= k < len(L) and "semantics: allow" in L[k] for k in (line - 1, line - 2))


def allowed(rule, path, allow, line=0):
    if line and marked(path, line):
        return True
    return any((r == "*" or r == rule) and fnmatch.fnmatch(path, g) for r, g in allow)


MIR = ["--emit=mir", "-Zno-codegen", "-Zmir-include-spans=on", "-Zdump-mir-exclude-alloc-bytes", "-Zinline-mir=no", "-Copt-level=3",
       "-Cdebug-assertions=off", "-Coverflow-checks=off"]
SITE = [b" = Div(", b" = Rem(", b" = Shl(", b" = Shr(", b"(FloatToInt)", b"<impl f32>::", b"<impl f64>::"]


def crates_mir():
    """{crate: its MIR file}, from one `cargo check` of what ships: cargo compiles only what changed. The game crates get MIR as
    the workspace's default, not by name: by name their build scripts would get it too and not be built."""
    cargo = lambda *a: subprocess.run(["cargo", *a], cwd=RUST, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    uses = {p["name"]: {d["name"] for d in p["dependencies"] if not d["kind"]}
            for p in json.loads(cargo("metadata", "--no-deps", "--format-version=1").stdout)["packages"]}
    below = set(CRATES)  # and all they use, whose MIR theirs needs
    for _ in uses:
        below |= {d for c in below for d in uses.get(c, ())}
    keep = ["-Zalways-encode-mir"]
    flags = {"rustflags": MIR, "build-override.rustflags": [], 'package."*".rustflags': keep,
             **{f"package.{p}.rustflags": keep if p in below else [] for p in uses if p not in CRATES}}
    p = cargo("check", "-p", "melee", "--features", "real-net", "--message-format=json-render-diagnostics", "-Zprofile-rustflags",
              *(f"--config=profile.dev.{k}={json.dumps(v)}" for k, v in flags.items()))
    if p.returncode:
        raise SystemExit("FAIL semantics lint: cargo check -p melee --features real-net failed")
    out = {}
    for m in map(json.loads, p.stdout.splitlines()):
        name = m.get("target", {}).get("name")
        if name in CRATES and m["reason"] == "compiler-artifact":
            f = Path(m["filenames"][0])
            out[name] = f.parent / (f.stem.removeprefix("lib") + ".mir")
    return out


def items(path):
    """The items (a function, a const) of a MIR file that may hold a site: a small part of its text."""
    rest = b""
    with open(path, "rb") as f:
        while block := f.read(1 << 24):
            *done, rest = (rest + block).replace(b"\r", b"").split(b"\n}\n")
            yield from (t.decode("utf-8", "replace") for t in done if any(k in t for k in SITE))


def mir_sites():
    ban = tomllib.loads((RUST / "clippy.toml").read_text(encoding="utf-8"))["disallowed-methods"]
    ban = re.compile(r"<impl (f32|f64)>::(" + "|".join(sorted({m["path"].split("::")[1] for m in ban})) + r")\b")
    out = []
    for c, path in crates_mir().items():
        for text in items(path):
            for line in text.splitlines():
                m = ban.search(line)
                sm = m and int_audit.SPAN.search(line)
                if sm:
                    out.append(("M1", rel(sm.group(1)), int(sm.group(2)), f"{m.group(1)}::{m.group(2)}"))
            # not in a const or static: evaluated at compile time (an out-of-range shift there is a compile error)
            for fn, f, l1, c1, l2, c2, cls, detail in mir_all(text) if "\nfn " in "\n" + text else ():
                rule = {"div": "I1", "rem": "I1", "shl": "I2", "shr": "I2", "fptoi": "I3"}[cls]
                out.append((rule, rel(f), l1, f"{cls} {detail} in {fn}"))
                RAW.append((c, fn, rel(f), l1, c1, l2, c2, cls, detail))
    return out


RAW = []  # int_audit rmir rows (with spans) for --fix
U32CAST = re.compile(r"\s+(_\d+|\(.*\)) = (.*) as (u32|u64|usize) \(FloatToInt\);\s*$")


def mir_all(text):
    """int_audit.mir_sites plus the float -> u32/u64/usize casts it leaves out."""
    rows = list(int_audit.mir_sites(text))
    for line in text.splitlines():
        sm = int_audit.SPAN.search(line)
        if not sm:
            continue
        m = U32CAST.match(line.split("//")[0])
        if m:
            f = sm.group(1).replace("\\", "/")
            ts, _ = int_audit.operand_type(m.group(2), {})
            rows.append(("?", f, int(sm.group(2)), int(sm.group(3)), int(sm.group(4)), int(sm.group(5)), "fptoi",
                         f"{ts if ts in ('f32', 'f64') else 'f32'}->{m.group(3)}"))
    return rows


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--fix", action="store_true", help="rewrite the I1-I3 violations with int_audit's fixer")
    a = ap.parse_args()
    allow = load_allow()
    sites = sorted(set(mir_sites()))
    bad = 0
    counts = {}
    for rule, f, line, d in sites:
        if not in_scope(f):
            continue
        ok = allowed(rule, f, allow, line)
        counts[(rule, ok)] = counts.get((rule, ok), 0) + 1
        if not ok:
            bad += 1
        if a.list or not ok:
            print(f"{rule}\t{f}:{line}\t{d}{'  [allowed]' if ok else ''}")
    if a.fix:
        import csv, tempfile, types
        keep = [r for r in RAW if in_scope(r[2]) and not allowed({"div": "I1", "rem": "I1", "shl": "I2", "shr": "I2",
                                                                  "fptoi": "I3"}[r[7]], r[2], allow, r[3])]
        with tempfile.NamedTemporaryFile("w", suffix=".csv", delete=False, newline="") as fo:
            w = csv.writer(fo)
            w.writerow(["crate", "func", "file", "l1", "c1", "l2", "c2", "class", "detail", "scope"])
            w.writerows([*r, "game"] for r in sorted(set(keep)))
        int_audit.fix(types.SimpleNamespace(csv=fo.name, dry=False))
        return 0
    summary = ", ".join(f"{r}{'' if not ok else ' allowed'} {n}" for (r, ok), n in sorted(counts.items())) or "no sites"
    if bad:
        print(f"FAIL semantics lint: {bad} violation(s) ({summary})")
        return 1
    print(f"ok   semantics lint: 0 violations ({summary})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
