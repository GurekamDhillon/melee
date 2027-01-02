#!/usr/bin/env python3
"""Our mods: pack, sign, publish (design: docs/superpowers/specs/2027-01-01-our-mods-design.md).

    mods.py publish  <folder>... [--channel test|stable]   pack the mods, then add them to the list or replace them in it
    mods.py promote  <id>...                               the test list's entry, as it is, to the stable list
    mods.py withdraw <id>... [--channel test|stable]       off the list: it leaves every game
    mods.py show     [--channel test|stable]

`--to DIR` works on a local copy of the server's folder (tests); without it, on the site: only with the owner's OK, each
time. `--dry-run` writes nothing. `--disc` or $GW_ISO_VANILLA is a clean NTSC 1.02 disc; what a file shares with it is not sent.

A mod's folder is what the game gets as `mods/<id>/`, and its name is the id. Its mod.json has, besides what the game reads
(name, version, kind), `"listing": {"kind", "about", "min", "auto", "both", "slippi", "link"}`. Its `pics/*.jpg` are for the
page and stay out of the game. `link` is its post on SSBM Nucleus; with no files beside it, the mod is only on the page.
"""
import argparse, base64, datetime, io, json, os, re, struct, subprocess, sys, tarfile, tempfile, time, zlib

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import release
from release import check_ver, sha256

PREFIX = b"melee-rs mods v1\n"
PRODUCT = "melee-rs-mods"
KINDS = ("stage", "skin", "music", "effect", "menu", "fighter", "mode")
MAGIC = b"MRMP\x01"
OURS = 0xFFFF
# the game's limits (rust/melee/src/updater/mods.rs)
MAX_FILE, MAX_FILES, MAX_LIST = 64 << 20, 2000, 1 << 20
ID = re.compile(r"(?!nucleus-|skins-)[a-z0-9][a-z0-9-]{1,39}")
PART = re.compile(r"(?!(?i:con|prn|aux|nul|com\d|lpt\d)(\.|$))[A-Za-z0-9._ ()+-]*[A-Za-z0-9_()+-]")


def die(m):
    raise SystemExit(f"mods: {m}")


# ---------------------------------------------------------------------------------------------------- what the disc has

def blocks(b):
    return np.frombuffer(b, "<u8", len(b) // 32 * 4).reshape(-1, 4)


def mix(w):
    return (w * np.array([0x9E3779B97F4A7C15, 0xC2B2AE3D27D4EB4F, 0x165667B19E3779F9, 0xD6E8FEB86659FD93], "u8")).sum(1)


class Disc:
    """The disc's archives, and where each 32 bytes of them are."""

    def __init__(self, path):
        with open(path, "rb") as f:
            head = f.read(0x440)
            if head[:8] != b"GALE01\0\x02":
                die("the disc is not NTSC 1.02")
            at, n = struct.unpack(">II", head[0x424:0x42C])
            f.seek(at)
            fst = f.read(n)
            count = struct.unpack(">I", fst[8:12])[0]
            self.files = []
            for i in range(1, count):
                name, at, n = struct.unpack(">III", fst[12 * i:12 * i + 12])
                name = fst[12 * count + (name & 0xFFFFFF):].split(b"\0", 1)[0].decode("ascii")
                if not name_is_dir(fst, i) and name.endswith((".dat", ".usd")):
                    f.seek(at)
                    self.files.append((name, f.read(n)))
        sizes = [len(b) // 32 for _, b in self.files]
        self.first = np.cumsum([0] + sizes)
        self.words = np.concatenate([blocks(b) for _, b in self.files])
        h = mix(self.words)
        self.order = np.argsort(h, kind="stable")
        self.hash = h[self.order]

    def find(self, b):
        """For each 32 bytes of `b`, which of the disc's blocks it is, or -1. A run stays in one file where it can."""
        w = blocks(b)
        h = mix(w)
        at = np.minimum(np.searchsorted(self.hash, h), len(self.hash) - 1)
        hit = self.order[at]
        hit = np.where((self.words[hit] == w).all(1) & (w != w[:, :1]).any(1), hit, -1)
        for i in range(1, len(hit)):
            n = hit[i - 1] + 1
            if 0 < n < len(self.words) and hit[i] != n and n not in self.first and (self.words[n] == w[i]).all():
                hit[i] = n
        return hit

    def steps(self, b):
        """[(file number or None, offset, length)] that make `b`."""
        hit, runs, i = self.find(b), [], 0
        while i < len(hit):
            j = i + 1
            while j < len(hit) and (hit[j] == hit[j - 1] + 1 and hit[j] not in self.first if hit[i] >= 0 else hit[j] < 0):
                j += 1
            f = None if hit[i] < 0 else int(np.searchsorted(self.first, hit[i], "right")) - 1
            runs.append([f, 0 if f is None else int(hit[i] - self.first[f]) * 32, (j - i) * 32])
            i = j
        runs.append([None, 0, len(b) % 32])
        # a file that gives next to nothing is not worth reading
        gives = {}
        for f, _, n in runs:
            gives[f] = gives.get(f, 0) + n
        out = []
        for f, at, n in runs:
            f, at = (f, at) if f is not None and gives[f] >= 1024 else (None, 0)
            if f is None and out and out[-1][0] is None:
                out[-1][2] += n
            elif n:
                out.append([f, at, n])
        return out


def name_is_dir(fst, i):
    return fst[12 * i] != 0


def pack(b, disc):
    steps = disc.steps(b) if disc and len(b) > 4096 else [[None, 0, len(b)]]
    used = sorted({f for f, _, _ in steps if f is not None})
    out, own, at = [struct.pack(">H", len(used))], [], 0
    for f in used:
        name = disc.files[f][0].encode()
        out.append(bytes([len(name)]) + name)
    out.append(struct.pack(">I", len(steps)))
    for f, src, n in steps:
        out.append(struct.pack(">HII", OURS if f is None else used.index(f), src, n))
        if f is None:
            own.append(b[at:at + n])
        at += n
    z = zlib.compressobj(9, zlib.DEFLATED, -15)
    return MAGIC + z.compress(b"".join(out + own)) + z.flush()


def unpack(p, read):
    """What the game makes of it. `read`: one of the disc's files by its name."""
    if p[:5] != MAGIC:
        die("not a packed file")
    d = zlib.decompress(p[5:], -15)
    n, at, names = struct.unpack(">H", d[:2])[0], 2, []
    for _ in range(n):
        names.append(d[at + 1:at + 1 + d[at]].decode())
        at += 1 + d[at]
    n, at = struct.unpack(">I", d[at:at + 4])[0], at + 4
    steps, at, out = list(struct.iter_unpack(">HII", d[at:at + 10 * n])), at + 10 * n, []
    for f, src, n in steps:
        out.append(d[at:at + n] if f == OURS else read(names[f])[src:src + n])
        at += n if f == OURS else 0
    return b"".join(out)


# ---------------------------------------------------------------------------------------------------- a mod

def compact(x):
    return json.dumps(x, ensure_ascii=False, separators=(",", ":")).encode()


def jpeg_size(b):
    at = 2
    while b[:2] == b"\xff\xd8" and at + 9 < len(b) and b[at] == 0xFF:
        kind, n = b[at + 1], struct.unpack(">H", b[at + 2:at + 4])[0]
        if 0xC0 <= kind <= 0xC2:
            return struct.unpack(">HH", b[at + 5:at + 9])[::-1]
        at += 2 + n
    die("a picture is not a JPEG")


def entry_of(folder, disc):
    """(its entry in the list, {path on the server: bytes})"""
    mid = os.path.basename(os.path.abspath(folder))
    if not ID.fullmatch(mid):
        die(f"{mid}: an id is small letters, digits and dashes, and not one of Nucleus's")
    meta = json.load(open(os.path.join(folder, "mod.json"), encoding="utf-8"))
    li = meta["listing"]
    e = dict(id=mid, name=meta["name"], ver=check_ver(meta["version"]), date=datetime.date.today().isoformat(), kind=li["kind"], about=li["about"].strip(), min=check_ver(li["min"]),
             auto=li["auto"], both=li["both"], slippi=li["slippi"], link=li.get("link", ""), size=0, files=0, manifest="", pics=[])
    if e["kind"] not in KINDS or e["slippi"] not in ("no", "direct", "yes") or not all(isinstance(e[k], bool) for k in ("auto", "both")):
        die(f"{mid}: kind, slippi, auto or both in its listing")
    blobs, files, seen = {}, [], set()
    # one on Nucleus whose folder has no files is only on the page
    page_only = e["link"] and set(os.listdir(folder)) <= {"mod.json", "pics"}
    for root, dirs, names in os.walk(folder):
        dirs.sort()
        for name in sorted(names):
            path = os.path.join(root, name)
            if page_only and name == "mod.json":
                continue
            p, b = os.path.relpath(path, folder).replace(os.sep, "/"), open(path, "rb").read()
            if p.startswith("pics/"):
                w, h = jpeg_size(b)
                if abs(w * 9 - h * 16) > 16:
                    die(f"{mid}: {p} is {w}x{h}, not 16:9")
                blobs[f"mods/p/{sha256(b)}.jpg"] = b
                e["pics"].append(sha256(b))
            else:
                if not all(PART.fullmatch(x) for x in p.split("/")) or p == ".ours" or p.lower() in seen or len(b) > MAX_FILE:
                    die(f"{mid}: {p} cannot be sent")
                seen.add(p.lower())
                z = pack(b, disc)
                if unpack(z, lambda n: next(x for f, x in disc.files if f == n)) != b:
                    die(f"{mid}: {p} does not come out as it went in")
                blobs[f"mods/b/{sha256(z)}.bin"] = z
                files.append(dict(p=p, n=len(b), h=sha256(b), b=sha256(z), bn=len(z)))
    if files:
        m = compact(dict(schema=1, id=mid, ver=e["ver"], files=files))
        blobs[f"mods/b/{sha256(m)}.bin"] = m
        e.update(manifest=sha256(m), files=len(files), size=sum(f["bn"] for f in files))
    # a mounted mod is compared between two players: whoever has it a day earlier could play nobody
    if files and e["auto"] and e["both"] and any(f["p"][0] != "." and f["p"] != "mod.json" for f in files):
        die(f"{mid}: both players need it, so it cannot arrive turned on")
    if len(files) > MAX_FILES:
        die(f"{mid}: too many files")
    return e, blobs


# ---------------------------------------------------------------------------------------------------- the list

class Local:
    def __init__(self, root):
        self.root = root

    def get(self, p):
        p = os.path.join(self.root, p)
        return open(p, "rb").read() if os.path.exists(p) else None

    def has(self, paths):
        return {p for p in paths if os.path.exists(os.path.join(self.root, p))}

    def put(self, files):
        for p, b in files.items():
            p = os.path.join(self.root, p)
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p + ".tmp", "wb") as f:
                f.write(b)
            os.replace(p + ".tmp", p)


class Site:
    """The live server. Trouble reaching it is an error, never an empty list."""

    def get(self, p):
        p = f"{release.SITE_DIR}/{p}"
        b = release.ssh(f"if [ -e '{p}' ]; then echo yes; cat '{p}'; else echo no; fi")
        return b[4:] if b[:4] == b"yes\n" else None if b == b"no\n" else die("the site did not answer")

    def has(self, paths):
        out = release.ssh(f"cd '{release.SITE_DIR}' && while read -r p; do [ -e \"$p\" ] && echo \"$p\"; done; true", "\n".join(sorted(paths) + [""]).encode())
        return set(out.decode().split())

    def put(self, files):
        """All of them over one connection, and in their places only once all have arrived."""
        tar = io.BytesIO()
        with tarfile.open(fileobj=tar, mode="w") as t:
            for p, b in files.items():
                i = tarfile.TarInfo(p)
                i.size = len(b)
                t.addfile(i, io.BytesIO(b))
        release.ssh(f"set -e; cd '{release.SITE_DIR}'; t=$(mktemp -d .new.XXXXXX); trap 'rm -rf \"$t\"' EXIT; tar -xm -C \"$t\"; "
                    "(cd \"$t\"; find . -type f) | while read -r p; do mkdir -p \"${p%/*}\"; mv \"$t/$p\" \"$p\"; done", tar.getvalue())


def list_path(channel):
    return f"mods/{channel}/list.json"


def signed_by(key, msg, sig):
    with tempfile.TemporaryDirectory() as d:
        m, s = os.path.join(d, "m"), os.path.join(d, "s")
        open(m, "wb").write(msg)
        open(s, "wb").write(sig)
        return subprocess.run(["openssl", "pkeyutl", "-verify", "-inkey", key, "-rawin", "-in", m, "-sigfile", s], capture_output=True).returncode == 0


def load(place, channel, key):
    """The channel's list. Only one that we signed is added to: the server is not to get its own entries signed."""
    raw = place.get(list_path(channel))
    if raw is None:
        return dict(schema=1, product=PRODUCT, channel=channel, seq=0, date="", mods=[])
    env = json.loads(raw)
    if not signed_by(key, PREFIX + env["payload"].encode(), base64.b64decode(env["sig"])):
        die(f"the {channel} list there is not signed by this key")
    return json.loads(env["payload"])


def save(place, pl, key):
    pl.update(seq=max(int(time.time()), pl["seq"] + 1), date=datetime.date.today().isoformat())
    text = compact(pl).decode()
    raw = compact(dict(schema=1, key=release.key_id(key), payload=text, sig=base64.b64encode(release.sign(key, PREFIX + text.encode())).decode()))
    if len(raw) > MAX_LIST:
        die("the list is too long for the game")
    place.put({list_path(pl["channel"]): raw})


def merged(mods, new):
    """`new` in their places in the list, or at its start."""
    fresh = {e["id"]: e for e in new}
    old = [fresh.pop(m["id"], m) for m in mods]
    return [e for e in new if e["id"] in fresh] + old


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("do", choices=["publish", "promote", "withdraw", "show"])
    ap.add_argument("what", nargs="*")
    ap.add_argument("--channel", choices=["test", "stable"], default="test")
    ap.add_argument("--to")
    ap.add_argument("--min", type=check_ver, help="promote: only games from this version on get them")
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--disc", default=os.environ.get("GW_ISO_VANILLA"))
    ap.add_argument("--key", default=release.default_key())
    a = ap.parse_args()
    place = Local(a.to) if a.to else Site()
    pl = load(place, "stable" if a.do == "promote" else a.channel, a.key)
    blobs = {}
    if a.do == "publish":
        disc = Disc(a.disc) if a.disc else die("which disc? --disc or $GW_ISO_VANILLA")
        new = []
        for folder in a.what:
            e, b = entry_of(folder, disc)
            old = next((m for m in pl["mods"] if m["id"] == e["id"]), None)
            if old and old["manifest"] != e["manifest"] and tuple(map(int, old["ver"].split("."))) >= tuple(map(int, e["ver"].split("."))):
                die(f"{e['id']}: its files changed, so its version must go up from {old['ver']}")
            if old and old["ver"] == e["ver"]:
                e["date"] = old["date"]
            new.append(e)
            blobs.update(b)
        pl["mods"] = merged(pl["mods"], new)
    elif a.do == "promote":
        test = {m["id"]: m for m in load(place, "test", a.key)["mods"]}
        pl["mods"] = merged(pl["mods"], [(test.get(i) or die(f"{i} is not on the test list")) | ({"min": a.min} if a.min else {}) for i in a.what])
    elif a.do == "withdraw":
        if missing := set(a.what) - {m["id"] for m in pl["mods"]}:
            die(f"not on the {a.channel} list: {', '.join(sorted(missing))}")
        pl["mods"] = [m for m in pl["mods"] if m["id"] not in a.what]
    todo = sorted(set(blobs) - place.has(blobs)) if blobs else []
    for m in pl["mods"]:
        print(f"{m['id']:32} {m['ver']:8} {m['kind']:8} {m['files']:4} files {m['size'] / 1e6:6.1f} MB {len(m['pics']):3} pictures{'  ' + m['link'] if m['link'] else ''}")
    print(f"{pl['channel']}: {len(pl['mods'])} mods; {len(todo)} new files, {sum(len(blobs[p]) for p in todo) / 1e6:.1f} MB")
    if a.do == "show" or a.dry_run:
        return
    if todo:
        place.put({p: blobs[p] for p in todo})
    # last: until now nothing points at the new files
    save(place, pl, a.key)
    print("published")


if __name__ == "__main__":
    main()
