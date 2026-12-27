#!/usr/bin/env python3
"""The attic: code that left the branch but not the project.

  c        the retired C build: src/, libs/, extern/, most of pc/, and its own tools
  oracles  the generated tests that compare the Rust port with that C, and the hand-written tests built on them

Both are in git, whole, at the commit ATTIC. This script only copies files between that commit and your working tree: it
makes no commit and never touches your index.

  python tools/rust-port/attic.py status  [c|oracles]   what is here, missing or changed
  python tools/rust-port/attic.py restore [c|oracles]   put the missing files back, as any checkout writes them
  python tools/rust-port/attic.py clean   [c|oracles]   take them away again (a changed file is left alone)
  python tools/rust-port/attic.py list    [c|oracles]   print the paths

Reading the C needs no restore:  git grep ftCo_Wait 4bc093f0d -- src      git show 4bc093f0d:src/melee/ft/fighter.c

The marked sections of .gitignore (c) and rust/.gitignore (oracles) are the list. A file git tracks is never in the
attic, so `git add -f <file>` brings one back to the branch for good. What and why: docs/rust-port/notes/attic.md
"""
import contextlib
import os
import stat
import subprocess
import sys
import tempfile
from pathlib import Path, PurePosixPath

ATTIC = "4bc093f0db46a885da0130c74d15204bdc59711a"  # rust-port at 0.1.8 (2026-12-16), the last commit with the whole tree
HOME = "GurekamDhillon/melee"
ROOT = Path(__file__).resolve().parents[2]
LISTS = {"c": ".gitignore", "oracles": "rust/.gitignore"}
WHAT = {"c": "the retired C tree", "oracles": "the generated oracle tests"}
# A git hook sets these, and they would point git at another tree or index; this script means the checkout it is in.
ENV = {k: v for k, v in os.environ.items()
       if k not in {"GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_INDEX_FILE", "GIT_PREFIX", "GIT_NAMESPACE"}}


def run(*args, env=None, **kw):
    # differ() needs the refresh: without it a file with a fresh time stamp counts as changed
    return subprocess.run(["git", "-C", str(ROOT), "-c", "diff.autoRefreshIndex=true", *args], env={**ENV, **(env or {})}, **kw)


def git(*args, data=None, env=None, ok=(0,)):
    p = run(*args, env=env, input=data, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if p.returncode not in ok:
        sys.exit(f"attic: git {args[0]} failed ({p.returncode}): {p.stderr.decode(errors='replace').strip()}")
    return p.stdout.decode()


def have_commit():
    return run("cat-file", "-e", ATTIC + "^{tree}", stderr=subprocess.DEVNULL).returncode == 0


def fetch_commit():
    """ATTIC is an ancestor of the branch, so only a shallow clone can lack it."""
    remotes = [r.split()[:2] for r in git("remote", "-v").splitlines() if r.endswith("(fetch)")]
    depth = ["--depth=1"] if git("rev-parse", "--is-shallow-repository").strip() == "true" else []
    for name, _ in sorted(remotes, key=lambda r: HOME.lower() not in r[1].lower()):
        print(f"attic: fetching {ATTIC[:12]} from {name}", file=sys.stderr)
        run("fetch", "--no-tags", *depth, name, ATTIC)
        if have_commit():
            return
    sys.exit(f"attic: commit {ATTIC} is not in this clone and no remote has it; it is on https://github.com/{HOME}")


def members(part):
    """{path: (mode, blob)}: the files of ATTIC that this checkout's list puts in the attic."""
    if not have_commit():
        fetch_commit()
    name = LISTS[part]
    lines = (ROOT / name).read_text(encoding="utf-8").splitlines()
    try:
        first, last = lines.index(f"# >>> attic: {part}") + 1, lines.index("# <<< attic") + 1
    except ValueError:
        sys.exit(f"attic: {name} has lost its '# >>> attic: {part}' ... '# <<< attic' section")
    tree = {}
    for rec in filter(None, git("ls-tree", "-r", "-z", "--full-tree", ATTIC).split("\0")):
        meta, path = rec.split("\t", 1)
        tree[path] = tuple(meta.split()[::2])
    # -v names the rule that decided, so a file some other ignore rule matches is not mistaken for one of ours
    f = git("check-ignore", "-v", "-z", "--stdin", data="".join(p + "\0" for p in tree).encode(), ok=(0, 1)).split("\0")
    found = {path: tree[path] for src, line, rule, path in zip(f[0::4], f[1::4], f[2::4], f[3::4])
             if src == name and first < int(line) < last and not rule.startswith("!")}
    return found or sys.exit(f"attic: git matched no file with the list in {name}, so what is missing is unknown")


@contextlib.contextmanager
def index(files):
    """A private git index that holds just these files: comparing and checking out are then git's own work."""
    with tempfile.TemporaryDirectory() as d:
        env = {"GIT_INDEX_FILE": os.path.join(d, "index")}
        git("update-index", "-z", "--index-info", env=env,
            data="".join(f"{mode} {blob}\t{path}\0" for path, (mode, blob) in files.items()).encode())
        yield env


def differ(env):
    """(missing, changed) paths, compared with the archived content the way `git status` would."""
    f = git("diff", "--name-status", "--no-renames", "--no-ext-diff", "-z", env=env).split("\0")
    st = dict(zip(f[1::2], f[0::2]))
    return sorted(p for p, s in st.items() if s == "D"), sorted(p for p, s in st.items() if s != "D")


def refuse_links(files):
    """Writing or deleting through a linked folder would hit the tree it points to."""
    for d in {q for p in files for q in PurePosixPath(p).parents if q.name}:
        try:
            st = os.lstat(ROOT / d)
        except OSError:
            continue
        if stat.S_ISLNK(st.st_mode) or getattr(st, "st_reparse_tag", 0) == 0xA0000003:  # symlink, Windows junction
            sys.exit(f"attic: {d} is a link to another folder; remove the link first")


def say(part, text, changed):
    print(f"{part}: {text}")
    if changed:
        print(f"{part}: {len(changed)} changed since the archive, left alone:")
        for p in changed[:20]:
            print("   ", p)
        if len(changed) > 20:
            print(f"    ... and {len(changed) - 20} more")


def status(part, files, env):
    missing, changed = differ(env)
    say(part, f"{len(files)} files in the attic, {len(files) - len(missing)} here, {len(missing)} not", changed)


def restore(part, files, env):
    refuse_links(files)
    missing, changed = differ(env)
    if missing:
        git("checkout-index", "-z", "--stdin", data="".join(p + "\0" for p in missing).encode(), env=env)
        still, _ = differ(env)
        if still:
            sys.exit(f"attic: {len(still)} files could not be written, e.g. {still[0]}")
    say(part, f"{len(missing)} files put back, {len(files) - len(missing)} were here", changed)


def clean(part, files, env):
    refuse_links(files)
    missing, changed = differ(env)
    gone = [p for p in files if p not in set(missing) and p not in set(changed)]
    for p in gone:
        os.remove(ROOT / p)
    for d in sorted({q for p in gone for q in PurePosixPath(p).parents if q.name}, key=lambda q: -len(q.parts)):
        with contextlib.suppress(OSError):  # not empty: something else lives there
            os.rmdir(ROOT / d)
    say(part, f"{len(gone)} files taken away (python tools/rust-port/attic.py restore {part} puts them back)", changed)


def need(part):
    """For a script that reads the attic: stop and name the command when it is not here, instead of reading nothing."""
    gone = [p for p in members(part) if not os.path.exists(ROOT / p)]
    if gone:
        sys.exit(f"{os.path.basename(sys.argv[0])}: needs {WHAT[part]}, and {len(gone)} of its files are not in this checkout. Run:\n"
                 f"  python tools/rust-port/attic.py restore {part}")


def main():
    cmd, parts = (sys.argv[1] if len(sys.argv) > 1 else ""), sys.argv[2:] or list(LISTS)
    verbs = {"status": status, "restore": restore, "clean": clean}
    if cmd not in {*verbs, "list"} or any(p not in LISTS for p in parts):
        sys.exit(__doc__)
    for part in parts:
        files = members(part)
        if cmd == "list":
            print("\n".join(files))
            continue
        with index(files) as env:
            verbs[cmd](part, files, env)
    if cmd == "restore":
        print("git does not track these files: `git add -f` one you edit, or a branch switch or a clean can take the edit with it")


if __name__ == "__main__":
    main()
