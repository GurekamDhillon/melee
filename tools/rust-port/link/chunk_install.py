#!/usr/bin/env python3
"""Split a generated retail install function into `#[inline(never)]` chunks (notes/buildspeed.md, port/linksplit2).

rustc type-checks a closure inside its parent function's body, so one `install_ms()` holding ~6,400 `cabi` closures was one
inference context: `type_check_crate` took about 65% of melee_link's compile. The generators (gen_retail_ms.py, gen_retail.py,
gen_retail_it.py) emit the flat form and pass it through `chunk()`, which cuts the body of
`pub fn NAME() { unsafe { ... } }` at statement boundaries into `fn NAME_NNN()` of at most LIMIT closures each, called in
order. Each chunk re-declares every `let` pointer seen so far, so the statements are unchanged, in the same order, at the same
8-space indent (wire_unresolved.py and gen_retail_ms.py --referee-only match on it). A body statement starts with exactly 8
spaces; deeper lines continue the previous statement.

    chunk_install.py FILE FN [FN ...]   chunk the named install fns of a committed file in place (no-op if already chunked)
"""
import re
import sys

LIMIT = 150


def chunk(text, fn, limit=LIMIT):
    """Return `text` with `pub fn {fn}()`'s flat body split into chunks. Text that is already chunked is returned as is."""
    if re.search(r'(?m)^fn %s_\d{3}\(\) \{$' % re.escape(fn), text):
        return text
    head = f'pub fn {fn}() {{\n    unsafe {{\n'
    a = text.find(head)
    if a < 0:
        raise SystemExit(f'chunk_install: no flat `pub fn {fn}()` body')
    tail = '\n    }\n}\n'
    b = text.find(tail, a + len(head))
    if b < 0:
        raise SystemExit(f'chunk_install: no end of `pub fn {fn}()`')
    body = text[a + len(head):b].split('\n')
    # statements: a line at exactly 8 spaces plus its deeper continuation lines
    stmts = []
    for line in body:
        if line.startswith('        ') and not line.startswith('         ') or not stmts:
            stmts.append([line])
        else:
            stmts[-1].append(line)
    lets = {}          # var -> its `let` line, in first-seen order (redeclared at the top of every chunk)
    chunks, cur, n = [], [], 0
    for s in stmts:
        k = sum(l.count('cabi::c') for l in s)
        m = re.match(r'        let (\w+) = ', s[0])
        if cur and n + k > limit and not m:
            chunks.append(cur)
            cur, n = [l for l in lets.values()], 0
        if m:
            lets[m.group(1)] = s[0]
        cur += s
        n += k
    chunks.append(cur)
    out = [f'pub fn {fn}() {{'] + [f'    {fn}_{i:03}();' for i in range(len(chunks))] + ['}']
    for i, c in enumerate(chunks):
        out += ['', '#[inline(never)]', f'fn {fn}_{i:03}() {{', '    unsafe {'] + c + ['    }', '}']
    return text[:a] + '\n'.join(out) + '\n' + text[b + len(tail):]


if __name__ == '__main__':
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    path = sys.argv[1]
    t = open(path, encoding='utf8').read()
    for f in sys.argv[2:]:
        t = chunk(t, f)
    open(path, 'w', encoding='utf8', newline='\n').write(t)
