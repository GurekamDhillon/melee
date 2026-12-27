#!/usr/bin/env python3
"""Generate rust/melee_link/src/gen_table.rs: install() points every `ext_fns!` hook at the canonical TU function.

Consolidation plan section 1.2 / step 4.  Usage:
  gen_link.py            regenerate gen_table.rs and unresolved.txt
  gen_link.py --report   print the counts only
Inputs : rust/<crate>/src/tu/**/*.rs (never src/raw), tools/rust-port/link/link_skip.txt (entries that do not link).
Outputs: rust/melee_link/src/gen_table.rs (install_all + HOOKS), the install crates rust/melee_link_p<N> (NPARTS of them,
         listed in rust/Cargo.toml), rust/melee_link/unresolved.txt

A hook entry NAME is linked when exactly one `tu/` file (other than the hook's own file) defines
`#[no_mangle] pub [unsafe] extern "C" fn NAME` with the same arity and the same return-ness, or when
several do and the C-function -> C-file map (docs/rust-port/trace/*.csv) picks one by file stem.
The generated adapter converts each argument and the result with `cast` (a size-checked transmute), so
`&mut T` / `*mut T`, `Option<fn>` / `Option<extern fn>` and i32/u32 pairs all connect.
Hooks that are not `pub mod hook` statics (the `$hook` form in ft_0899 and the EXT_HOOK form in melee_modes)
are listed in unresolved.txt as kind `other`.
"""
import glob, os, re, sys, collections

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..', '..'))
RUST = os.path.join(ROOT, 'rust')
LEAVES = ['melee_runtime', 'melee_world', 'melee_fighter', 'melee_chara', 'melee_items', 'melee_modes']


def blank(s):
    """Replace comments, strings and char literals by spaces (keeps offsets and newlines)."""
    out = list(s); i = 0; n = len(s)
    while i < n:
        c = s[i]
        if c == '/' and s[i:i+2] == '//':
            j = s.find('\n', i); j = n if j < 0 else j
            for k in range(i, j): out[k] = ' '
            i = j
        elif c == '/' and s[i:i+2] == '/*':
            depth = 1; j = i + 2
            while j < n and depth:
                if s[j:j+2] == '/*': depth += 1; j += 2
                elif s[j:j+2] == '*/': depth -= 1; j += 2
                else: j += 1
            for k in range(i, j):
                if s[k] != '\n': out[k] = ' '
            i = j
        elif c == 'r' and re.match(r'r#*"', s[i:i+4]) and (i == 0 or not (s[i-1].isalnum() or s[i-1] == '_')):
            m = re.match(r'r(#*)"', s[i:]); h = m.group(1); end = '"' + h
            j = s.find(end, i + len(m.group(0)));  j = n if j < 0 else j + len(end)
            for k in range(i, j):
                if s[k] != '\n': out[k] = ' '
            i = j
        elif c == '"':
            j = i + 1
            while j < n and s[j] != '"':
                j += 2 if s[j] == '\\' else 1
            j += 1
            for k in range(i, min(j, n)):
                if s[k] != '\n': out[k] = ' '
            i = j
        elif c == "'":
            m = re.match(r"'(\\.[^']*|[^\\'])'", s[i:i+12])
            if m:
                for k in range(i, i + len(m.group(0))): out[k] = ' '
                i += len(m.group(0))
            else:
                i += 1
        else:
            i += 1
    return ''.join(out)


def match_close(t, i, o='{', c='}'):
    depth = 0
    for j in range(i, len(t)):
        if t[j] == o: depth += 1
        elif t[j] == c:
            depth -= 1
            if depth == 0: return j
    return -1


def split_top(t, sep):
    parts = []; depth = 0; cur = 0
    for j, ch in enumerate(t):
        if ch in '([{': depth += 1
        elif ch in ')]}': depth -= 1
        elif ch == '<':
            depth += 0
        elif ch == sep and depth == 0:
            parts.append(t[cur:j]); cur = j + 1
    parts.append(t[cur:])
    return parts


def count_params(plist):
    """Top-level comma count honouring <> as well as ()[]{}."""
    s = plist.strip()
    if not s: return 0
    depth = 0; n = 1; prev = ''
    for ch in s:
        if ch in '([{<': depth += 1
        elif ch in ')]}': depth -= 1
        elif ch == '>' and prev != '-': depth -= 1
        elif ch == ',' and depth == 0: n += 1
        prev = ch
    if s.rstrip().endswith(','): n -= 1
    return n


def modpath_of(f):
    rel = os.path.relpath(f, RUST).replace('\\', '/')
    crate, _, rest = rel.partition('/src/')
    rest = rest[:-3]
    parts = rest.split('/')
    if parts[-1] == 'mod': parts = parts[:-1]
    return crate, '::'.join(parts)


def tu_files():
    for crate in LEAVES:
        for f in sorted(glob.glob(os.path.join(RUST, crate, 'src', '**', '*.rs'), recursive=True)):
            rel = os.path.relpath(f, os.path.join(RUST, crate, 'src')).replace('\\', '/')
            if rel.startswith('raw/'): continue
            yield crate, f, rel


# (crate, modpath, fn name) -> parameter list text of the indexed definitions (type-class check of a pick)
PLIST = {}

DEF_RE = re.compile(r'(?m)^[ 	]*pub\s+(?:unsafe\s+)?(?:extern\s+)?fn\s+(\w+)\s*\(')  # blank() erases the "C"


MOD_RE = re.compile(r'(?m)^[ 	]*(pub(?:\([a-z]+\))?\s+)?mod\s+(\w+)\s*\{')
BAD_MODS = {'ext', 'cb', 'tests', 'test', 'hook', 'oracle', 'oracles', 'c', 'mtu'}


def nested_defs(t):
    """Yield (name, mod_chain, open_paren_index) of `pub fn`s at the top level or inside nested `pub mod`s (not ext/cb/tests)."""
    mods = []  # (start, end, name, is_pub)
    for m in MOD_RE.finditer(t):
        e = match_close(t, m.end() - 1)
        if e > 0: mods.append((m.start(), e, m.group(2), bool(m.group(1))))
    for m in DEF_RE.finditer(t):
        enc = [x for x in mods if x[0] < m.start() < x[1]]
        enc.sort()
        if any((not x[3]) or x[2] in BAD_MODS or x[2].startswith('test') for x in enc): continue
        # braces of anything else (impl blocks, fn bodies) between the innermost mod and the def are not allowed
        lo = enc[-1][0] if enc else 0
        seg = t[lo:m.start()]
        base = seg.count('{') - seg.count('}')
        if enc and base != 1: continue
        if not enc and base != 0: continue
        yield m, [x[2] for x in enc]


_ALLF = {}
REEXP_CANDS = set()   # (name, crate, modpath, file) of the defs-table candidates that are re-exports, not definitions
_REEXP = []   # (crate, modpath, rel, exposed name, original name) of the top-level `pub use path::{orig [as exposed]}` lines


def _top_level_uses(t):
    """Yield (orig, exposed, start) for each top-level `pub use path::item;` / `pub use path::{a, b as c};` of blanked text `t`
    (several on one line are fine; nested modules, `self`, `*` and nested groups are skipped)."""
    if 'pub use' not in t and 'pub  use' not in t: return
    depth = [0] * (len(t) + 1)
    d = 0
    for i, ch in enumerate(t):
        if ch == '{': d += 1
        elif ch == '}': d -= 1
        depth[i] = d
    for m in re.finditer(r'(?<![\w])pub\s+use\s+([\w:]+)::(\{[^{}]*\}|\w+(?:\s+as\s+\w+)?)\s*;', t):
        if depth[m.start()] != 0: continue
        for n in m.group(2).strip('{}').split(','):
            n = n.strip()
            if not n or n == '*' or n.startswith('self'): continue
            if ' as ' in n:
                o, e = [x.strip() for x in n.split(' as ', 1)]
            else:
                o = e = n
            if e == '_': continue
            yield o, e, m.start()


def _all_sigs():
    """name -> [(nparams, hasret)] of every top-level `pub fn` of the leaf crates (any file), plus the re-export table."""
    if _ALLF: return _ALLF
    for crate, f, rel in tu_files():
        t = blank(open(f, encoding='utf8', errors='replace').read())
        for m, _chain in nested_defs(t):
            op = m.end() - 1
            cl = match_close(t, op, '(', ')')
            if cl < 0: continue
            plist = t[op+1:cl]
            if '...' in plist: continue
            after = t[cl+1:cl+80].lstrip()
            _ALLF.setdefault(m.group(1), []).append((count_params(plist), after.startswith('->') and not re.match(r'->\s*!', after)))
        c, mp = modpath_of(f)
        for o, e, _pos in _top_level_uses(t):
            _REEXP.append((c, mp, rel, e, o))
    return _ALLF


def reexport_sig(name, seen=None):
    """(nparams, hasret) of `name` when it is a function, or a chain of `pub use path::orig [as name]` re-exports (facade
    modules that replaced a forwarder by `pub use crate::tu::x::name_fp as name;`) ending in exactly one definition; else None."""
    _all_sigs()
    seen = set(seen or ()) | {name}
    sig = set(_ALLF.get(name, []))
    if len(sig) == 1: return next(iter(sig))
    if sig: return None
    found = set()
    for c, mp, rel, e, o in _REEXP:
        if e != name or o in seen: continue
        s = reexport_sig(o, seen)
        if s: found.add(s)
    return next(iter(found)) if len(found) == 1 else None


def add_reexport_defs(defs, tier_tu):
    """Add the re-exports of the tu/ files (tier_tu) or of the pre-consolidation modules (not tier_tu) as candidates."""
    _all_sigs()
    for c, mp, rel, e, o in _REEXP:
        is_tu = rel.startswith('tu/')
        if is_tu != tier_tu or 'test' in rel: continue
        if not is_tu and (rel.split('/')[0] in ('c2r', 'types', 'bin', 'tests', 'gen') or rel.startswith('tu_') or rel in ('lib.rs', 'compat.rs')): continue
        if any(d[1] == mp for d in defs.get(e, [])): continue
        sig = reexport_sig(o) if o != e else reexport_sig(e)
        if sig:
            defs[e].append((c, mp, sig[0], sig[1], rel))
            REEXP_CANDS.add((e, c, mp, rel))


def index_legacy():
    """Second-tier homes: the pre-consolidation modules outside tu/ (melee_world/src/ftlib.rs ...). Used only when no tu/
    file defines the name; step 21/23 of the plan folds them into their tu files."""
    defs = collections.defaultdict(list)
    for crate, f, rel in tu_files():
        if rel.startswith('tu/') or rel.split('/')[0] in ('c2r', 'types', 'bin', 'tests', 'gen'): continue
        if 'test' in rel or rel.startswith('tu_') or rel in ('lib.rs', 'compat.rs'): continue
        t = blank(open(f, encoding='utf8', errors='replace').read())
        c, mp = modpath_of(f)
        for m, chain in nested_defs(t):
            op = m.end() - 1
            cl = match_close(t, op, '(', ')')
            if cl < 0: continue
            plist = t[op+1:cl]
            if '...' in plist: continue
            if re.search(r'fn\s+\w+\s*<', t[m.start():op+1]): continue
            after = t[cl+1:cl+80].lstrip()
            hasret = after.startswith('->') and not re.match(r'->\s*!', after)
            defs[m.group(1)].append((c, '::'.join([mp] + chain), count_params(plist), hasret, rel))
            PLIST[(c, '::'.join([mp] + chain), m.group(1))] = plist
    add_reexport_defs(defs, False)
    return defs


def index_defs():
    defs = collections.defaultdict(list)   # name -> [(crate, modpath, nparams, hasret, file)]
    for crate, f, rel in tu_files():
        if not rel.startswith('tu/') or 'test' in rel: continue
        t = blank(open(f, encoding='utf8', errors='replace').read())
        for m, chain in nested_defs(t):
            op = m.end() - 1
            cl = match_close(t, op, '(', ')')
            if cl < 0: continue
            plist = t[op+1:cl]
            if '...' in plist: continue
            if '<' in t[m.start():op] and re.search(r'fn\s+\w+\s*<', t[m.start():op+1]): continue   # generic: no hook can call it
            after = t[cl+1:cl+80].lstrip()
            hasret = after.startswith('->') and not re.match(r'->\s*!', after)
            c, mp = modpath_of(f)
            defs[m.group(1)].append((c, '::'.join([mp] + chain), count_params(plist), hasret, rel))
            PLIST[(c, '::'.join([mp] + chain), m.group(1))] = plist
    # `pub use path::{a, b};` in a tu file re-exports a function defined outside tu/ (melee_world::gm ...): the hook can
    # be pointed at the re-export, with the signature of the original (found anywhere in the crates, if unique).
    allf = collections.defaultdict(list)
    for crate, f, rel in tu_files():
        t = blank(open(f, encoding='utf8', errors='replace').read())
        for m, _chain in nested_defs(t):
            op = m.end() - 1
            cl = match_close(t, op, '(', ')')
            if cl < 0: continue
            plist = t[op+1:cl]
            if '...' in plist: continue
            after = t[cl+1:cl+80].lstrip()
            allf[m.group(1)].append((count_params(plist), after.startswith('->') and not re.match(r'->\s*!', after)))
    for crate, f, rel in tu_files():
        if not rel.startswith('tu/') or 'test' in rel: continue
        t = blank(open(f, encoding='utf8', errors='replace').read())
        c, mp = modpath_of(f)
        for m in re.finditer(r'(?m)^pub\s+use\s+([\w:]+)::(\{[^}]*\}|\w+)\s*;', t):
            names = [x.strip() for x in m.group(2).strip('{}').split(',') if x.strip()]
            for n in names:
                if ' as ' in n or n == '*' or n.startswith('self'): continue
                if n in defs and any(d[1] == mp for d in defs[n]): continue
                sig = set(allf.get(n, []))
                if len(sig) == 1:
                    npar, hasret = next(iter(sig))
                    defs[n].append((c, mp, npar, hasret, rel))
                    REEXP_CANDS.add((n, c, mp, rel))
    add_reexport_defs(defs, True)
    return defs


def tclass(t):
    """Coarse class of a parameter type: 'gobj' (a GObj pointer), 'fighter', 'item', or None (anything else)."""
    t = re.sub(r'\s+', '', t)
    if 'GObj' in t or t in ('G', '*mutG', '*constG'): return 'gobj'
    if re.search(r'(^|[&*:])(mut)?(Fighter|F)$', t) or re.search(r'(&|\*mut|\*const)(mut)?(Fighter|F)$', t): return 'fighter'
    if re.search(r'(&|\*mut|\*const)(mut)?(Item|It)$', t): return 'item'
    return None


def class_mismatch(hook_ptypes, plist):
    """True when a hook parameter and the canonical parameter at the same position are different object classes (a GObj
    where the canonical takes the Fighter record, ...): a transmute cast between them reinterprets the pointer."""
    ct = _ptypes(plist)
    if not hook_ptypes or len(ct) != len(hook_ptypes): return False
    for a, b in zip(hook_ptypes, ct):
        ca, cb = tclass(a), tclass(b)
        if ca and cb and ca != cb: return True
    return False


def void_ptypes(ptypes, ptext, dflt):
    """An untyped `*mut c_void` parameter gets the class its default body reads it as: `_a0 as *mut HSD_GObj` (then
    `.user_data`) is a GObj, `_a0 as *mut Fighter` the Fighter record. Without this the class check sees no class and a
    typed canonical (`ftcommon_8007e2fc(fp: &mut Fighter)`) would get the GObj pointer bit-copied into its `&mut Fighter`
    (ft_0d31's `ftCommon_8007E2FC` hook: the fighter read its motion state from the GObj and faulted)."""
    names = [re.sub(r'^mut\s+', '', x.strip()).split(':')[0].strip() for x in split_top(ptext, ',') if x.strip()]
    out = list(ptypes)
    for i, (n, t) in enumerate(zip(names, ptypes)):
        if 'c_void' not in t or not n: continue
        m = re.search(r'(?<!\w)' + re.escape(n) + r'\s+as\s+\*(?:mut|const)\s+(\w+)', dflt or '')
        if m and tclass('*mut ' + m.group(1)): out[i] = '*mut ' + m.group(1)
    return out


ENTRY_HEAD = re.compile(r'\s*(?:(?P<hook>[A-Za-z_]\w*)\s+(?=[A-Za-z_]\w*\s*\()|fn\s+)?(?P<name>[A-Za-z_]\w*)\s*\(')


def _ptypes(text):
    out = []
    for x in split_top(text, ','):
        x = x.strip()
        if not x: continue
        m = re.match(r'^(?:mut\s+)?\w+\s*:\s*(.*)$', x, re.S)
        out.append(re.sub(r'\s+', ' ', (m.group(1) if m else x).strip()))
    return out


class _Swapped:
    """A regex match whose first two groups are exchanged (macros that take the C name before the static's name)."""
    def __init__(self, m): self.m = m
    def group(self, i): return self.m.group({1: 2, 2: 1}.get(i, i))
    def end(self): return self.m.end()


def parse_hooks():
    """Return list of dicts: crate, modpath(of invocation), name, nparams, hasret, todo, kind, path."""
    hooks = []
    for crate, f, rel in tu_files():
        raw = open(f, encoding='utf8', errors='replace').read()
        if 'ext_fns' not in raw and 'stubs!' not in raw and 'hooks!' not in raw and 'ext!' not in raw and 'extd!' not in raw: continue
        t = blank(raw)
        c, mp = modpath_of(f)
        # classify macro definitions in this file
        dm = re.search(r'macro_rules!\s+(?:ext_fns|stubs|hooks|extd?)\s*\{', t)
        kind = 'none'
        if dm:
            end = match_close(t, dm.end() - 1)
            body = t[dm.start():end]
            if 'pub mod hook' in body: kind = 'mod_hook'
            elif '$hook' in body or re.search(r'pub\s+static\s+mut\s+\$(?:stat|slot)\b', body): kind = 'static_hook'
            else: kind = 'other'
        else:
            kind = 'mod_hook' if re.search(r'ext_fns_[ch]\b', t) else 'external_macro'
        for im in re.finditer(r'(?<![A-Za-z_])(?:ext_fns(?:_[ch])?|stubs|hooks|extd?)!\s*\{', t):
            if dm and dm.start() <= im.start() <= match_close(t, dm.end() - 1): continue
            if t[max(0, im.start()-20):im.start()].strip().endswith('$crate::'): pass
            op = im.end() - 1
            cl = match_close(t, op)
            if cl < 0: continue
            # enclosing inline mod chain
            chain = []
            for mm in re.finditer(r'\bmod\s+(\w+)\s*\{', t[:im.start()]):
                o = mm.end() - 1
                e = match_close(t, o)
                if e < 0 or e > im.start(): chain.append(mm.group(1))
            body = t[op+1:cl]
            for ent in split_top(body, ';'):
                if not ent.strip(): continue
                ent = re.sub(r'^\s*extern\s+', ' ', ent)
                m = ENTRY_HEAD.match(ent)
                if not m: continue
                name = m.group('name'); hk = m.group('hook')
                if hk == 'fn': hk = None
                p0 = m.end() - 1
                p1 = match_close(ent, p0, '(', ')')
                if p1 < 0: continue
                _pt = ent[p0+1:p1]
                npar = count_params(_pt)
                rest = ent[p1+1:]
                rm = re.match(r'\s*->', rest)
                hasret = bool(rm)
                dflt = ''
                dm2 = re.search(r'(?<![=!<>])=>?(?![=>])', rest)
                if dm2: dflt = rest[dm2.end():]
                todo = ('todo!' in dflt or 'panic!' in dflt or 'unimplemented!' in dflt) or not dflt.strip()
                mod_chain = '::'.join([mp] + chain)
                if kind == 'mod_hook':
                    path = f'{mod_chain}::hook::{name}'
                elif kind == 'static_hook' and hk:
                    path = f'{mod_chain}::{hk}'
                else:
                    path = None
                rt = re.match(r'\s*->\s*(.+?)\s*(?:(?<![=!<>])=>?(?![=>])|$)', rest, re.S)
                hooks.append(dict(ptypes=void_ptypes(_ptypes(_pt), _pt, dflt), crate=c, file=rel, name=name, npar=npar, hasret=hasret, todo=todo,
                                  kind=kind, path=path, mod=mod_chain, ret=rt.group(1).strip() if rt else None,
                                  byname=(kind == 'external_macro' and crate == 'melee_modes')))
    # `lb_hook!(H_NAME, NAME, (a: T, ..) -> R [= default]);` (melee_runtime lb* TUs): the static is `<mods>::H_NAME`
    for crate, f, rel in tu_files():
        raw = open(f, encoding='utf8', errors='replace').read()
        if 'lb_hook!(' not in raw: continue
        t = blank(raw)
        c, mp = modpath_of(f)
        for im in re.finditer(r'(?<![\w!])lb_hook!\s*\(', t):
            if re.match(r'\s*\$h', t[im.end():im.end() + 8]): continue
            cl = match_close(t, im.end() - 1, '(', ')')
            body = t[im.end():cl]
            m = re.match(r'\s*(\w+)\s*,\s*(\w+)\s*,\s*\(', body)
            if not m: continue
            p1 = match_close(body, m.end() - 1, '(', ')')
            _pt = body[m.end():p1]
            npar = count_params(_pt)
            rest = body[p1 + 1:]
            hasret = bool(re.match(r'\s*->', rest))
            dm2 = re.search(r'(?<![=!<>])=(?![=>])', rest)
            dflt = rest[dm2.end():] if dm2 else ''
            chain = []
            for mm in re.finditer(r'\bmod\s+(\w+)\s*\{', t[:im.start()]):
                o = mm.end() - 1
                e = match_close(t, o)
                if e < 0 or e > im.start(): chain.append(mm.group(1))
            mod_chain = '::'.join([mp] + chain)
            todo = ('todo!' in dflt or 'panic!' in dflt or 'unimplemented!' in dflt) or not dflt.strip()
            hooks.append(dict(ptypes=_ptypes(_pt), crate=c, file=rel, name=m.group(2), npar=npar, hasret=hasret, todo=todo,
                              kind='lb_hook', path=f'{mod_chain}::{m.group(1)}', mod=mod_chain,
                              ret=(re.match(r'\s*->\s*(.+?)\s*(?:=|$)', rest, re.S).group(1).strip() if hasret else None)))
    # `hook!(H_NAME, name, (a: T, ..) [-> R] [, default_path]);` (melee_modes gm* TUs): static `<mods>::H_NAME`
    for crate, f, rel in tu_files():
        raw = open(f, encoding='utf8', errors='replace').read()
        if not re.search(r'(?<![\w!])hook!\s*\(', raw): continue
        t = blank(raw)
        dm = re.search(r'macro_rules!\s+hook\s*\{', t)
        swap_args = False
        if dm:
            mb = t[dm.start():match_close(t, dm.end() - 1)]
            first = re.search(r'\(\s*\$(\w+)\s*:\s*ident\s*,\s*\$(\w+)\s*:\s*ident', mb)
            st = re.search(r'pub\s+static\s+mut\s+\$(\w+)', mb)
            if first and st and st.group(1) == first.group(2): swap_args = True
        macro_cabi = bool(dm and re.search(r'Option<\s*unsafe\s+extern', t[dm.start():match_close(t, dm.end() - 1)]))
        if dm:
            if not re.search(r'pub\s+static\s+mut\s+\$\w+', t[dm.start():match_close(t, dm.end() - 1)]): continue
        elif not re.search(r'hookmac::(?:\{[^}]*\bhook\b[^}]*\}|hook\b)', t): continue
        c, mp = modpath_of(f)
        for im in re.finditer(r'(?<![\w!])hook!\s*\(', t):
            cl = match_close(t, im.end() - 1, '(', ')')
            body = t[im.end():cl]
            m = re.match(r'\s*([A-Za-z_]\w*)\s*,\s*([A-Za-z_]\w*)\s*,\s*\(', body)
            if not m or m.group(1).startswith('$'): continue
            if swap_args: m = _Swapped(m)
            p1 = match_close(body, m.end() - 1, '(', ')')
            _pt = body[m.end():p1]
            npar = count_params(_pt)
            rest = body[p1 + 1:]
            rm = re.match(r'\s*->\s*(.+?)\s*(?:,\s*[\w:]+\s*)?$', rest, re.S)
            hasret = bool(re.match(r'\s*->', rest))
            ret = rm.group(1).strip() if rm else None
            has_default = bool(re.search(r',\s*[A-Za-z_][\w:]*\s*$', rest))
            chain = []
            for mm in re.finditer(r'\bmod\s+(\w+)\s*\{', t[:im.start()]):
                o = mm.end() - 1
                e = match_close(t, o)
                if e < 0 or e > im.start(): chain.append(mm.group(1))
            mod_chain = '::'.join([mp] + chain)
            hooks.append(dict(ptypes=_ptypes(_pt), crate=c, file=rel, name=m.group(2), npar=npar, hasret=hasret, todo=not has_default,
                              kind='hook_macro', path=f'{mod_chain}::{m.group(1)}', mod=mod_chain, ret=ret, cabi=macro_cabi, ref='&' in body[m.end():p1]))
    # generic pass: `pub static mut NAME: Option<fn(..) [-> R]> = None;` directly inside any `mod hook { }` (hand-written
    # hook modules and macro forms that expand to one), when no earlier form already produced that path.
    have = {(h['crate'], h['path']) for h in hooks if h['path']}
    for crate, f, rel in tu_files():
        raw = open(f, encoding='utf8', errors='replace').read()
        if 'mod hook' not in raw: continue
        t = blank(raw)
        c, mp = modpath_of(f)
        for hm in re.finditer(r'(?:pub\s+)?mod\s+hook\s*\{', t):
            e = match_close(t, hm.end() - 1)
            if e < 0: continue
            chain = []
            for mm in re.finditer(r'(?:^|[^\w])mod\s+(\w+)\s*\{', t[:hm.start()]):
                o = mm.end() - 1
                e2 = match_close(t, o)
                if e2 < 0 or e2 > hm.start(): chain.append(mm.group(1))
            mod_chain = '::'.join([mp] + chain + ['hook'])
            for sm in re.finditer(r'pub\s+static\s+mut\s+(\w+)\s*:\s*Option<\s*(?:unsafe\s+)?(extern\s+)?fn\s*\(', t[hm.end():e]):
                name = sm.group(1)
                path = f'{mod_chain}::{name}'
                if (c, path) in have: continue
                op = hm.end() + sm.end() - 1
                cl = match_close(t, op, '(', ')')
                if cl < 0: continue
                _pt = t[op + 1:cl]
                npar = count_params(_pt)
                rest = t[cl + 1:cl + 200]
                rm = re.match(r'\s*->\s*(.+?)\s*>\s*=\s*None', rest, re.S)
                hooks.append(dict(ptypes=_ptypes(_pt), crate=c, file=rel, name=name, npar=npar, hasret=bool(rm), todo=True,
                                  kind='mod_hook_static', path=path, mod=mod_chain, ret=rm.group(1).strip() if rm else None, cabi=bool(sm.group(2)), ref='&' in t[op + 1:cl]))
    # `pub static mut H_name: Option<[unsafe] [extern "C"] fn(..) [-> R]> = None;` next to a function `name` (the
    # hand-written / generated `H_` form of melee_world and melee_runtime TUs)
    have = {(h['crate'], h['path']) for h in hooks if h['path']}
    for crate, f, rel in tu_files():
        raw = open(f, encoding='utf8', errors='replace').read()
        if 'static mut H_' not in raw: continue
        t = blank(raw)
        c, mp = modpath_of(f)
        for sm in re.finditer(r'pub\s+static\s+mut\s+H_(\w+)\s*:\s*Option<\s*(?:unsafe\s+)?(extern\s+)?fn\s*\(', t):
            name = sm.group(1)
            chain = []
            for mm in re.finditer(r'(?:^|[^\w])mod\s+(\w+)\s*\{', t[:sm.start()]):
                o = mm.end() - 1
                e2 = match_close(t, o)
                if e2 < 0 or e2 > sm.start(): chain.append(mm.group(1))
            path = '::'.join([mp] + chain + ['H_' + name])
            if (c, path) in have: continue
            op = sm.end() - 1
            cl = match_close(t, op, '(', ')')
            if cl < 0: continue
            _pt = t[op + 1:cl]
            npar = count_params(_pt)
            rm = re.match(r'\s*->\s*(.+?)\s*>\s*=\s*None', t[cl + 1:cl + 200], re.S)
            hooks.append(dict(ptypes=_ptypes(_pt), crate=c, file=rel, name=name, npar=npar, hasret=bool(rm), todo=True,
                              kind='h_static', path=path, mod='::'.join([mp] + chain), ret=rm.group(1).strip() if rm else None, cabi=bool(sm.group(2)), ref='&' in t[op + 1:cl]))
    # `pub static mut UPPER_NAME: Option<fn(..)> = None;` followed by `pub fn upper_name(..)` (case-insensitive name match)
    have = {(h['crate'], h['path']) for h in hooks if h['path']}
    for crate, f, rel in tu_files():
        raw = open(f, encoding='utf8', errors='replace').read()
        if not re.search(r'static\s+mut\s+[A-Z][A-Z0-9_]*\s*:\s*Option<', raw): continue
        t = blank(raw)
        c, mp = modpath_of(f)
        fnames = {}
        for fm in re.finditer(r'\bpub\s+(?:unsafe\s+)?(?:extern\s+)?fn\s+(\w+)\s*\(', t):
            fnames.setdefault(fm.group(1).upper().replace('_', ''), fm.group(1))
        for _o, ex, _pos in _top_level_uses(t):   # a `pub use crate::tu::x::name;` that replaced the forwarder `pub fn name`
            fnames.setdefault(ex.upper().replace('_', ''), ex)
        for sm in re.finditer(r'pub\s+static\s+mut\s+([A-Z][A-Z0-9_]*)\s*:\s*Option<\s*(?:unsafe\s+)?(extern\s+)?fn\s*\(', t):
            nm = fnames.get(sm.group(1).replace('_', ''))
            if not nm: continue
            chain = []
            for mm in re.finditer(r'(?:^|[^\w])mod\s+(\w+)\s*\{', t[:sm.start()]):
                o = mm.end() - 1
                e2 = match_close(t, o)
                if e2 < 0 or e2 > sm.start(): chain.append(mm.group(1))
            path = '::'.join([mp] + chain + [sm.group(1)])
            if (c, path) in have: continue
            op = sm.end() - 1
            cl = match_close(t, op, '(', ')')
            if cl < 0: continue
            _pt = t[op + 1:cl]
            npar = count_params(_pt)
            rm = re.match(r'\s*->\s*(.+?)\s*>\s*=\s*None', t[cl + 1:cl + 200], re.S)
            hooks.append(dict(ptypes=_ptypes(_pt), crate=c, file=rel, name=nm, npar=npar, hasret=bool(rm), todo=True,
                              kind='upper_static', path=path, mod='::'.join([mp] + chain), ret=rm.group(1).strip() if rm else None,
                              cabi=bool(sm.group(2)), ref='&' in t[op + 1:cl]))
    # `pub static mut Name: Option<fn(..) [-> R]> = None;` directly in an `ext` module (the hand-written form of the
    # older fighter / world TUs: `ext::Name.expect("TODO")`), linked by the static's own name
    have = {(h['crate'], h['path']) for h in hooks if h['path']}
    for crate, f, rel in tu_files():
        raw = open(f, encoding='utf8', errors='replace').read()
        if 'mod ext' not in raw: continue
        t = blank(raw)
        c, mp = modpath_of(f)
        for em in re.finditer(r'pub\s+mod\s+ext\s*\{', t):
            e = match_close(t, em.end() - 1)
            if e < 0: continue
            chain = []
            for mm in re.finditer(r'(?:^|[^\w])mod\s+(\w+)\s*\{', t[:em.start()]):
                o = mm.end() - 1
                e2 = match_close(t, o)
                if e2 < 0 or e2 > em.start(): chain.append(mm.group(1))
            mod_chain = '::'.join([mp] + chain + ['ext'])
            body = t[em.end():e]
            for sm in re.finditer(r'pub\s+static\s+mut\s+(\w+)\s*:\s*Option<\s*(?:unsafe\s+)?(extern\s+)?fn\s*\(', body):
                name = sm.group(1)
                if name.isupper() or name.startswith('H_'): continue
                path = f'{mod_chain}::{name}'
                if (c, path) in have: continue
                # skip statics nested in a deeper module of the ext block (hook / cb ...)
                depth = body[:sm.start()].count('{') - body[:sm.start()].count('}')
                if depth != 0: continue
                op = sm.end() - 1
                cl = match_close(body, op, '(', ')')
                if cl < 0: continue
                _pt = body[op + 1:cl]
                npar = count_params(_pt)
                rm = re.match(r'\s*->\s*(.+?)\s*>\s*=\s*None', body[cl + 1:cl + 200], re.S)
                hooks.append(dict(ptypes=_ptypes(_pt), crate=c, file=rel, name=name, npar=npar, hasret=bool(rm), todo=True,
                                  kind='ext_static', path=path, mod=mod_chain, ret=rm.group(1).strip() if rm else None,
                                  cabi=bool(sm.group(2)), ref='&' in body[op + 1:cl]))
    # `needed_hooks! { STAT fn_name(args) [-> R] = "TODO(group) CName"; }` of melee_fighter::hooks: no default, so
    # linked / answered under the C name the message ends with
    raw = open(os.path.join(RUST, 'melee_fighter', 'src', 'hooks.rs'), encoding='utf8', errors='replace').read()
    tb = raw
    for nm in re.finditer(r'needed_hooks!\s*\{', tb):
        cl = match_close(tb, nm.end() - 1)
        for em in re.finditer(r'(?m)^\s*([A-Z][A-Z0-9_]*)\s+(\w+)\s*\(', tb[nm.end():cl]):
            body = tb[nm.end():cl]
            op = nm.end() + em.end() - 1
            p1 = match_close(tb, op, '(', ')')
            if p1 < 0 or p1 > cl: continue
            _pt = tb[op + 1:p1]
            rest = tb[p1 + 1:p1 + 400]
            rm = re.match(r'\s*->\s*(.+?)\s*=\s*"', rest, re.S)
            mm = re.match(r'(?:\s*->\s*.+?)?\s*=\s*"[^"]*?(\w+)"\s*;', rest, re.S)
            cname = mm.group(1) if mm else em.group(2)
            hooks.append(dict(ptypes=_ptypes(_pt), crate='melee_fighter', file='hooks.rs', name=cname, npar=count_params(_pt),
                              hasret=bool(rm), todo=True, kind='needed_hook', path='hooks::' + em.group(1), mod='hooks',
                              ret=rm.group(1).strip() if rm else None, cabi=False, ref='&' in _pt))
    return hooks



def cfile_map():
    """C function name -> C file stem (lowercase) from the committed traces."""
    m = {}
    for p in glob.glob(os.path.join(ROOT, 'docs', 'rust-port', 'trace', '*.csv')):
        for ln in open(p, encoding='utf8', errors='replace').read().splitlines()[1:]:
            parts = ln.split(',')
            if len(parts) >= 2:
                m.setdefault(parts[0], os.path.splitext(os.path.basename(parts[1]))[0].lower())
    return m


_CSRC = {}


def c_source_stem(name):
    """Stem (lowercase) of the C file under src/ that DEFINES `name`, scanned once; None when not found."""
    if not _CSRC:
        sys.path.insert(0, os.path.join(ROOT, 'tools', 'rust-port'))
        import attic
        attic.need('c')
        pat = re.compile(r'(?m)^[A-Za-z_][\w 	*]*?\b(\w+)\s*\([^;{}]*\)\s*\n?\{')
        for f in glob.glob(os.path.join(ROOT, 'src', '**', '*.c'), recursive=True):
            stem = os.path.splitext(os.path.basename(f))[0].lower()
            try:
                txt = open(f, encoding='utf8', errors='replace').read()
            except OSError:
                continue
            for m in pat.finditer(txt):
                _CSRC.setdefault(m.group(1), stem)
    return _CSRC.get(name)


def choose(cands, name, cmap, own_file):
    cands = [c for c in cands if c[4] != own_file]
    if len(cands) == 1: return cands[0]
    if not cands: return None
    stem = cmap.get(name)
    if stem:
        pick = [c for c in cands if os.path.splitext(os.path.basename(c[4]))[0].lower() == stem
                or os.path.splitext(os.path.basename(c[4]))[0].lower().replace('_', '') == stem.replace('_', '')]
        if len(pick) == 1: return pick[0]
    stem = c_source_stem(name)
    if stem:
        norm = lambda s: s.lower().replace('_', '')
        pick = [c for c in cands if norm(os.path.splitext(os.path.basename(c[4]))[0]) == norm(stem)]
        if len(pick) == 1: return pick[0]
    # a definition beats re-exports of (other crates' copies of) the same name: facade modules re-export instead of forwarding
    real = [c for c in cands if (name, c[0], c[1], c[4]) not in REEXP_CANDS]
    if len(real) == 1 and len(real) < len(cands): return real[0]
    low = sorted(cands, key=lambda c: LEAVES.index(c[0]) if c[0] in LEAVES else 99)
    if low and (len(low) == 1 or low[0][0] != low[1][0]) and low[0][0] == 'melee_runtime':
        return low[0]
    return None


LB_FAMILY = {'lbArchive_LoadSymbols': ('LoadSymbols', 0), 'lbArchive_80016DBC': ('80016DBC', 0),
             'lbArchive_80017040': ('80017040', 1), 'lbArchive_800171CC': ('800171CC', 1)}


def variadic_adapter(h):
    """Body for a hook that spells out the variadic `lbArchive_*(file, symbols, name, ..., NULL)` family with a fixed
    parameter list or a slice: build the `rest` slice the native loader takes. None if the shape is not understood."""
    kind, has_dst = LB_FAMILY[h['name']]
    pt = h.get('ptypes')
    if pt is None or len(pt) < 1 + has_dst: return None
    npar = len(pt)
    def cls(t):
        t = t.replace('::core::ffi::c_char', 'i8').replace('core::ffi::c_char', 'i8').replace('c_char', 'i8')
        if re.fullmatch(r'\*(?:const|mut) (?:i8|u8)', t): return 'str'
        if re.fullmatch(r'\*mut \*mut [\w:]+', t): return 'dst'
        if re.fullmatch(r'\*(?:const|mut) (?:::)?(?:core::ffi::)?c_void', t): return 'ptr'
        if t in ('i32', 'u32', 'c_int'): return 'int'
        if re.fullmatch(r'&\[\*(?:const|mut) (?:::)?(?:core::ffi::)?c_void\]', t): return 'slice'
        if re.fullmatch(r'&\[\(\*mut c_void, \*const u8\)\]', t): return 'tuples'
        return None
    kinds = [cls(t) for t in pt]
    if None in kinds: return None
    i = 0
    dst = 'core::ptr::null_mut()'
    if has_dst:
        if kinds[0] != 'dst': return None
        dst = 'a0 as *mut *mut melee_types::HSD_Archive'
        i = 1
    if kinds[i] != 'str': return None
    file = f'a{i} as *const core::ffi::c_char'
    lines = ['let mut v: std::vec::Vec<*mut core::ffi::c_void> = std::vec::Vec::new();']
    for j in range(i + 1, npar):
        k = kinds[j]
        if k in ('str', 'ptr'): lines.append(f'v.push(a{j} as *mut core::ffi::c_void);')
        elif k == 'int': pass
        elif k == 'slice': lines.append(f'v.extend(a{j}.iter().map(|p| *p as *mut core::ffi::c_void));')
        elif k == 'tuples': lines.append(f'for (p, q) in a{j}.iter() {{ v.push(*p as *mut core::ffi::c_void); v.push(*q as *mut core::ffi::c_void); }}')
        else: return None
    lines.append('if v.last().map_or(true, |p| !p.is_null()) { v.push(core::ptr::null_mut()); }')
    call = {'LoadSymbols': f'melee_runtime::tu::lbarchive::lbArchive_LoadSymbols({file}, &v)',
            '80016DBC': f'melee_runtime::tu::lbarchive::lbArchive_80016DBC({file}, &v)',
            '80017040': f'melee_runtime::tu::lbarchive::lbArchive_80017040({dst}, {file}, &v)',
            '800171CC': f'melee_runtime::tu::lbarchive::lbArchive_800171CC({dst}, {file}, &v)'}[kind]
    if not h['hasret']: lines.append(f'let _ = {call};')
    else: lines.append(f'{call} as _')
    return ' '.join(lines)


def osreport_adapter(h):
    """Body for an `OSReport(fmt, ...)` hook that spells the C varargs as fixed parameters (`fn OSReport(a0: *mut c_char,
    a1: *mut c_char)` in sislib / sobjlib, `fn OSReport(message: &str, value: i32)` in synth). The canonical
    `os_error::OSReport(fmt, va: &[usize])` takes a slice, and a plain `cast` of a pointer or int into `&[usize]` is a
    size mismatch that panics the game (Envoy demo crash, site 79202). Build the register-width slice here instead;
    a parameter of an unknown shape is dropped (the format still prints), so this never panics."""
    pt = h.get('ptypes')
    if not pt or h['hasret']: return None
    norm = lambda t: re.sub(r'\s+', ' ', t.replace('::core::ffi::', '').replace('core::ffi::', '')).strip()
    f = norm(pt[0])
    pre = ''
    if re.fullmatch(r'\*(?:const|mut) (?:c_char|i8|u8)', f):
        msg = 'a0 as *const core::ffi::c_char'
    elif re.fullmatch(r"&(?:'\w+ )?str", f):
        pre = 'let m = std::format!("{}\\0", a0); '
        msg = 'm.as_ptr() as *const core::ffi::c_char'
    else:
        return None
    va = []
    for j, t in enumerate(pt[1:], 1):
        t = norm(t)
        if re.fullmatch(r'&\[usize\]', t): return None  # already the canonical shape: the plain cast links it
        if t.startswith(('*mut ', '*const ')) or t in ('usize', 'isize', 'u64', 'i64'): va.append(f'a{j} as usize')
        elif t in ('i32', 'c_int', 'i16', 'i8', 'c_long'): va.append(f'a{j} as i64 as usize')
        elif t in ('u32', 'c_uint', 'u16', 'u8', 'c_ulong'): va.append(f'a{j} as u64 as usize')
        elif t in ('f32', 'f64'): va.append(f'(a{j} as f64).to_bits() as usize')
    return f'{pre}melee_runtime::tu::os_error::OSReport({msg}, &[{", ".join(va)}])'


STATIC_DECL = re.compile(r'(?m)^[ \t]*pub[ \t]+static[ \t]+mut[ \t]+(\w+)\s*:\s*([^=;]+?)\s*(?:=|;)')


def static_index():
    """name -> [(crate, path, type text)] for the top-level (and pub-mod nested) `pub static mut NAME: T` of the tu files."""
    idx = collections.defaultdict(list)
    for crate, f, rel in tu_files():
        if not rel.startswith('tu/') and rel != 'shared.rs': continue
        if 'test' in rel: continue
        t = blank(open(f, encoding='utf8', errors='replace').read())
        c, mp = modpath_of(f)
        for m in STATIC_DECL.finditer(t):
            # not inside an `ext` / `cb` / `hook` module or a function body
            pre = t[:m.start()]
            depth = pre.count('{') - pre.count('}')
            if depth != 0: continue
            idx[m.group(1)].append((c, mp + '::' + m.group(1), re.sub(r'\s+', ' ', m.group(2)).strip()))
    return idx


NPARTS = 6       # install crates rust/melee_link_p<N> (each resolves only its own few thousand hook paths: notes/buildspeed.md)
NL = chr(10)
PER_FILE = 10    # install fns per module file (lets codegen units run in parallel)
HDR = ['// @generated by tools/rust-port/link/gen_link.py. Do not edit.',
       '#![allow(non_snake_case, unused_unsafe, clippy::all)]']


def part_cuts(counts, nparts=NPARTS):
    """Chunk index ranges of the parts: consecutive chunks, each cut at the chunk boundary nearest an equal hook share."""
    total = sum(counts); cum = [0]
    for c in counts: cum.append(cum[-1] + c)
    cuts = [0]
    for k in range(1, nparts):
        t = total * k / nparts
        i = min(range(cuts[-1] + 1, len(counts)), key=lambda j: abs(cum[j] - t))
        cuts.append(i)
    cuts.append(len(counts))
    return list(zip(cuts, cuts[1:]))


def emit_parts(chunks, tail, rust=RUST):
    """Write the install crates melee_link_p<N> (chunks = [(leaf crate, [hook lines])] in install order) and
    melee_link/src/gen_table.rs (install_all calling each part in order, then the `tail` lines: the HOOKS table)."""
    w = lambda path, lines: open(path, 'w', encoding='utf8', newline=NL).write(NL.join(lines) + NL)
    counts = [sum(1 for l in c[1] if l.startswith('    unsafe {')) for c in chunks]
    parts = part_cuts(counts)
    for p, (lo, hi) in enumerate(parts):
        pdir = os.path.join(rust, f'melee_link_p{p}')
        os.makedirs(os.path.join(pdir, 'src'), exist_ok=True)
        for old in glob.glob(os.path.join(pdir, 'src', 'f*.rs')): os.remove(old)
        deps = sorted(set(re.findall(r'\b(melee_[a-z]+)::', NL.join(l for c in chunks[lo:hi] for l in c[1]))))
        w(os.path.join(pdir, 'Cargo.toml'), ['# @generated by tools/rust-port/link/gen_link.py. Do not edit.', '[package]',
          f'name = "melee_link_p{p}"', 'version.workspace = true', 'edition.workspace = true', 'license.workspace = true',
          'publish.workspace = true', '', '[dependencies]', 'melee_link_abi.workspace = true'] + [f'{d}.workspace = true' for d in deps])
        files = sorted(set(ci // PER_FILE for ci in range(lo, hi)))
        for fi in files:
            fo = list(HDR) + ['use crate::cast;', '']
            for ci in range(max(lo, fi * PER_FILE), min(hi, (fi + 1) * PER_FILE)):
                fo += [f'// {chunks[ci][0]}', '#[inline(never)]', f'pub(super) fn c{ci:03}() {{'] + chunks[ci][1] + ['}', '']
            w(os.path.join(pdir, 'src', f'f{fi:02}.rs'), fo)
        lib = list(HDR) + [f'//! Install part {p} of {len(parts)} of melee_link (hooks of chunks {lo}..{hi}): called by `melee_link::install()`.',
               '#![allow(unused_imports)]', 'pub(crate) use melee_link_abi::{cabi, cast, va_word, va_words};', '']
        lib += [f'mod f{fi:02};' for fi in files] + ['', 'pub fn install() {'] + [f'    f{ci // PER_FILE:02}::c{ci:03}();' for ci in range(lo, hi)] + ['}']
        w(os.path.join(pdir, 'src', 'lib.rs'), lib)
    for stale in glob.glob(os.path.join(rust, 'melee_link_p*')):
        if not re.search(r'melee_link_p(\d+)$', stale) or int(re.search(r'(\d+)$', stale).group(1)) >= len(parts):
            print('stale part crate (remove it and its workspace entry):', stale)
    link_dir = os.path.join(rust, 'melee_link')
    for old in glob.glob(os.path.join(link_dir, 'src', 'gen_table', '*.rs')): os.remove(old)
    if os.path.isdir(os.path.join(link_dir, 'src', 'gen_table')): os.rmdir(os.path.join(link_dir, 'src', 'gen_table'))
    out = list(HDR) + ['', 'pub fn install_all() {'] + [f'    melee_link_p{p}::install();' for p in range(len(parts))] + ['}', '']
    w(os.path.join(link_dir, 'src', 'gen_table.rs'), out + tail)
    print('parts (chunks, hooks):', [(hi - lo, sum(counts[lo:hi])) for lo, hi in parts])


_LOWMAP = {}


def real_name(pick, name, defs, legacy):
    """The spelling the generated call uses: the first definition (tu/ files, then the older modules, in file order) of the pick
    whose name matches the hook's case-insensitively (the renamed `lower(C name)` fns of the port)."""
    if not _LOWMAP:
        for d in (defs, legacy):
            for k in d: _LOWMAP.setdefault(k.lower(), []).append((k, d))
    for k, d in _LOWMAP.get(name.lower(), []):
        if pick in d[k]: return k
    return name


def tc_bad(h, pick, defs, legacy):
    """True when a parameter of the hook and of the FUNCTION THE CALL WILL USE (same module, same position) are different object
    classes. A lower-cased typed sibling of another spelling (`it_802f2014(ip: &mut Item)` next to `it_802F2014(gobj: *mut HSD_GObj)`)
    is a different function and does not count."""
    real = real_name(pick, h['name'], defs, legacy)
    return any(class_mismatch(h.get('ptypes') or [], pl) for (kc, km, kn), pl in PLIST.items()
               if (kc, km) == (pick[0], pick[1]) and kn == real)


def bisect_limit(chunks, base_path, subset):
    """Debug switch for bisecting a table change (GEN_LINK_BASE=<an older single-file gen_table.rs>, GEN_LINK_SUBSET=<lo>:<hi>).
    An install entry whose code differs from the base's (site numbers ignored) is a change; the changes are numbered in
    hook-path order (the list goes to stderr) and only those with lo <= index < hi are kept. Any other change falls back
    to the base's entry, or is left out when the base had none (the hook keeps its default). Entries only in the base
    are installed first (an extra leading chunk): they set the same static as a re-exported old module name, so a kept
    change still wins. Takes and returns the install chunks [(leaf crate, [hook lines])]."""
    norm = lambda s: re.sub(r'cast::<_, _, \d+>', 'cast', s)
    keyre = re.compile(r'^    unsafe \{ (\S+) = Some\(')
    def entries(lines):
        d = {}
        for i, ln in enumerate(lines):
            m = keyre.match(ln)
            if m: d[m.group(1)] = (lines[i - 1], ln)
        return d
    base = entries(open(base_path, encoding='utf8').read().splitlines())
    new = entries([l for c in chunks for l in c[1]])
    changes = sorted(k for k, v in new.items() if k not in base or norm(base[k][1]) != norm(v[1]))
    lo, hi = (int(x) for x in (subset or f'0:{len(changes)}').split(':'))
    keep = set(changes[lo:hi])
    for i, k in enumerate(changes):
        sys.stderr.write(f'change {i} {"KEEP" if k in keep else "base"} {k}\n')
    res = []
    for crate, out in chunks:
        r = []
        i = 0
        while i < len(out):
            m = keyre.match(out[i + 1]) if i + 1 < len(out) else None
            if m and out[i].startswith('    // ') and m.group(1) in new and m.group(1) in changes and m.group(1) not in keep:
                if m.group(1) in base: r.extend(base[m.group(1)])
                i += 2
                continue
            r.append(out[i]); i += 1
        res.append((crate, r))
    only = []
    for k in sorted(set(base) - set(new)): only.extend(base[k])
    return ([('base_only', only)] if only else []) + res


def main():
    report = '--report' in sys.argv
    skip = set()
    sp = os.path.join(os.path.dirname(__file__), 'link_skip.txt')
    if os.path.exists(sp):
        skip = {l.split()[0] for l in open(sp) if l.strip() and not l.startswith('#')}
    aliases = {}
    ap = os.path.join(os.path.dirname(__file__), 'link_alias.tsv')
    if os.path.exists(ap):
        for ln in open(ap, encoding='utf8'):
            if ln.strip() and not ln.startswith('#'):
                k, v = ln.rstrip(chr(10)).split(chr(9), 1)
                aliases[k] = v
    defs = index_defs()
    legacy = index_legacy()
    statics = static_index()
    hooks = parse_hooks()
    cmap = cfile_map()
    linked = []; unresolved = []
    seen = set()
    for h in hooks:
        key = h['path'] or (h['file'] + '::' + h['name'])
        if key in seen: continue
        seen.add(key)
        why = None
        if h['name'] in LB_FAMILY and h['path'] and not (h.get('cabi') and h.get('ref')):
            ad = variadic_adapter(h)
            if ad:
                h['custom'] = ad
                linked.append(h)
                continue
        if h['name'] == 'OSReport' and h['path'] and h['npar'] >= 2 and not (h.get('cabi') and h.get('ref')):
            ad = osreport_adapter(h)
            if ad:
                h['custom'] = ad
                linked.append(h)
                continue
        if h['path'] is None:
            why = 'other'
        elif h.get('cabi') and h.get('ref'):
            why = 'cabiref'
        else:
            cands = defs.get(h['name'], [])
            if not cands:
                cands = [c for k, v in defs.items() if k.lower() == h['name'].lower() for c in v]  # ftColl_8007AF60 vs ftcoll_8007af60
            if not cands:
                cands = legacy.get(h['name'], [])  # pre-consolidation home outside tu/ (until steps 21 / 23)
            if not cands:
                cands = [c for k, v in legacy.items() if k.lower() == h['name'].lower() for c in v]  # ftLib_IncFighterRefCount vs ftlib_incfighterrefcount
            sc = statics.get(h['name'], [])
            if not cands and sc and h['npar'] == 0 and h['hasret'] and key not in skip:
                # a function-shaped hook for a C global (`HSD_GObj_JObjKind()`): read the canonical static
                scrate, spath, sty = sorted(sc, key=lambda x: LEAVES.index(x[0]) if x[0] in LEAVES else 99)[0]
                rty = (h.get('ret') or '').strip()
                norm = lambda s: re.sub(r'(?:core::ffi::|::core::ffi::)', '', re.sub(r'\s+', '', s))
                if rty.startswith('*') and norm(rty) != norm(sty):
                    h['custom'] = f'cast::<_, _, 0>(&raw mut {scrate}::{spath})'
                else:
                    h['custom'] = f'cast::<_, _, 0>({scrate}::{spath})'
                linked.append(h)
                continue
            if not cands: why = 'nodef'
            else:
                ok = [c for c in cands if c[2] == h['npar'] and (c[3] == h['hasret'] or (c[3] and not h['hasret']))]
                pick = choose(ok, h['name'], cmap, h['file'])
                if pick is None:
                    # a candidate that returns a value the hook does not (`ret::ft_800831cc` next to the void one) is the second choice
                    ok2 = [c for c in ok if c[3] == h['hasret']]
                    if len(ok2) < len(ok): pick = choose(ok2, h['name'], cmap, h['file'])
                if pick is None:
                    why = 'ambiguous' if len([c for c in ok if c[4] != h['file']]) > 1 else ('selfdef' if cands and all(c[4] == h['file'] for c in cands) else 'sigmismatch')
                elif key in skip or h['name'] in skip:
                    why = 'skipped'
                elif tc_bad(h, pick, defs, legacy):
                    # the case-insensitive match is a typed sibling (`ftcommon_8007e2fc(fp: &mut Fighter)`): try the pre-consolidation
                    # home under the hook's own spelling (`melee_chara::stubs::ftCommon_8007E2FC(g: G)`) before giving up
                    alt = [c for c in legacy.get(h['name'], []) if c[2] == h['npar'] and (c[3] == h['hasret'] or (c[3] and not h['hasret']))]
                    p2 = choose(alt, h['name'], cmap, h['file']) if alt else None
                    if p2 is not None and not tc_bad(h, p2, defs, legacy): h['canon'] = p2
                    else: why = 'typeclass'
                else:
                    h['canon'] = pick
        if (why in ('nodef', 'sigmismatch', 'ambiguous', 'cabiref') or aliases.get(h['name'], '').startswith(('variadicw:', '!'))) and h['name'] in aliases and h['path'] and not (h.get('cabi') and h.get('ref')):
            # hand-written closure from link_alias.tsv (an accessor spelled as a function, a variadic spread...)
            h['alias'] = aliases[h['name']].lstrip('!')
            linked.append(h)
            continue
        if why:
            unresolved.append((why, h))
        else:
            linked.append(h)
    for w, h in unresolved:
        if w == 'typeclass': print(f'  typeclass: {h["name"]} ({h["file"]}) hook types {h.get("ptypes")}')
    cnt = collections.Counter(w for w, _ in unresolved)
    print(f'hooks {len(seen)}: linked {len(linked)}; unresolved {dict(cnt)}')
    reached = set()
    for p in glob.glob(os.path.join(ROOT, 'docs', 'rust-port', 'trace', '*.csv')):
        for ln in open(p, encoding='utf8', errors='replace').read().splitlines()[1:]:
            reached.add(ln.split(',')[0])
    todo_unlinked = [h for w, h in unresolved if h['todo']]
    print(f'  of which default is todo/panic: {len(todo_unlinked)}; trace-reached: {sum(1 for h in todo_unlinked if h["name"] in reached)}')
    if report: return

    link_dir = os.path.join(RUST, 'melee_link')
    os.makedirs(os.path.join(link_dir, 'src'), exist_ok=True)
    CHUNK = 150          # hooks per install fn (keeps rustc's per-function passes small: notes/buildspeed.md)
    chunks = []          # (crate, [lines of one hook ...]) in install order
    out = []
    by_crate = collections.defaultdict(list)
    for h in linked: by_crate[h['crate']].append(h)
    site = 0
    for crate in LEAVES:
        for hi, h in enumerate(sorted(by_crate.get(crate, []), key=lambda x: x['path'])):
            if hi % CHUNK == 0:
                out = []
                chunks.append((crate, out))
            if h.get('alias'):
                out.append(f'    // {h["file"]}: link_alias.tsv')
                al = h["alias"]
                if al.startswith("variadic:") or al.startswith("variadicw:"):
                    # variadic:<canonical path>:<fixed args> -- the rest of the hook's parameters become the slice argument
                    _, cpath, nfix = al.split(":", 2)[0], al.split(":")[1] + "::" + al.split(":")[2] if False else None, None
                    wordy = al.startswith("variadicw:")
                    parts = al[al.index(":") + 1:].rsplit(":", 1)
                    cpath, nfix = parts[0], int(parts[1])
                    n = h["npar"]
                    ps = ", ".join(f"a{i}" for i in range(n))
                    site += 1
                    fixed = ", ".join((f"cast::<_, _, {site * 100 + i + 1}>(a{i})" if wordy else f"a{i}") for i in range(nfix))
                    rest = ", ".join((f"crate::va_word(a{i})" if wordy else f"a{i}") for i in range(nfix, n))
                    pts = h.get("ptypes") or []
                    if wordy and n == nfix + 1 and len(pts) == n and pts[-1].strip().startswith("&["):
                        # the hook already carries the variadic tail as a slice: its words, not the slice reference
                        tail = f"&crate::va_words(a{nfix})"
                    else:
                        tail = f"&[{rest}]"
                    call = f"{cpath}({fixed}, {tail})"
                    if wordy and h["hasret"]:
                        site += 1
                        call = f"cast::<_, _, {site * 100}>({call})"
                    elif wordy:
                        call = f"{{ let _ = {call}; }}"
                    al = f"|{ps}| unsafe {{ {call} }}"
                if h.get('cabi'):
                    out.append(f'    unsafe {{ {crate}::{h["path"]} = Some(crate::cabi::c{h["npar"]}({al})); }}')
                else:
                    out.append(f'    unsafe {{ {crate}::{h["path"]} = Some({al}); }}')
                continue
            if h.get('custom'):
                npar = h['npar']
                args = ', '.join(f'a{i}' for i in range(npar))
                out.append(f'    // {h["file"]}')
                if h.get('cabi'):
                    out.append(f'    unsafe {{ {crate}::{h["path"]} = Some(crate::cabi::c{npar}(|{args}| unsafe {{ {h["custom"]} }})); }}')
                else:
                    out.append(f'    unsafe {{ {crate}::{h["path"]} = Some(|{args}| unsafe {{ {h["custom"]} }}); }}')
                continue
            cc, cmod, npar, hasret, _ = h['canon']
            args = ', '.join(f'a{i}' for i in range(npar))
            site += 1
            S = site * 100
            call_args = ', '.join(f'cast::<_, _, {S + i + 1}>(a{i})' for i in range(npar))
            real = real_name(h['canon'], h['name'], defs, legacy)
            callee = f'{cc}::{cmod}::{real}'
            body = f'cast::<_, _, {S}>({callee}({call_args}))' if h['hasret'] else (f'let _ = {callee}({call_args});' if hasret else f'{callee}({call_args})')
            out.append(f'    // {h["file"]}')
            if h.get('cabi'):
                out.append(f'    unsafe {{ {crate}::{h["path"]} = Some(crate::cabi::c{npar}(|{args}| unsafe {{ {body} }})); }}')
            else:
                out.append(f'    unsafe {{ {crate}::{h["path"]} = Some(|{args}| unsafe {{ {body} }}); }}')
    tail = []
    tail.append('/// (hook path, linked) for every hook entry the generator saw; `todo` = default body is a todo!()/panic.')
    tail.append('pub static HOOKS: &[(&str, &str, bool, bool)] = &[')
    for h in sorted(linked, key=lambda x: (x['crate'], x['path'])):
        tail.append(f'    ("{h["name"]}", "{h["crate"]}::{h["path"]}", true, {str(h["todo"]).lower()}),')
    for w, h in sorted(unresolved, key=lambda x: (x[1]['crate'], x[1]['file'], x[1]['name'])):
        tail.append(f'    ("{h["name"]}", "{h["crate"]}::{h["path"] or h["file"]}", false, {str(h["todo"]).lower()}),')
    tail.append('];')
    if os.environ.get('GEN_LINK_BASE'):
        chunks = bisect_limit(chunks, os.environ['GEN_LINK_BASE'], os.environ.get('GEN_LINK_SUBSET', ''))
    emit_parts(chunks, tail)
    with open(os.path.join(link_dir, 'unresolved.txt'), 'w', newline='\n') as fh:
        fh.write('# kind name file todo(default is todo!/panic)  [regenerated by gen_link.py]\n')
        for w, h in sorted(unresolved, key=lambda x: (x[0], x[1]['file'], x[1]['name'])):
            fh.write(f'{w} {h["name"]} {h["crate"]}/{h["file"]} {int(h["todo"])}\n')
    # key list used by link_skip.txt
    with open(os.path.join(link_dir, 'linked_keys.txt'), 'w', newline='\n') as fh:
        for h in linked: fh.write(h['path'] + '\n')


if __name__ == '__main__':
    main()
