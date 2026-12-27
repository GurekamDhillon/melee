#!/usr/bin/env python3
"""A made-up SSBM Nucleus on 127.0.0.1, for running the mod browsers without the real site.

    python fixture.py --port 8791 [--mods 120] [--slow-ms 0] [--costumes DIR] [--extra DIR]
    MELEE_NUCLEUS_API=http://127.0.0.1:8791 MELEE_NUCLEUS_DIR=<empty dir> melee play ...

Serves what rust/melee/src/nucleus asks for: /mods (limit, cursor, updated_since), /mods/removed, /mods/<id> and the
pictures and downloads. Every title, name, picture and file is generated here. Pictures carry the mod's number, so a card
can be checked against its row. --slow-ms delays every answer.

Downloads, by the number after the title:
  Slow Waltz (6, 14, 22...)  a silent music file. 6 and 22 replace ending.hps, the rest howto.hps, so two of them can't
                             both be on. 14 takes about eight seconds. 22 breaks off half way the first time.
  Clean Character Select 13  a zip with a GD mod in it (mods/fixture-13), which replaces nothing.
  costumes                   a file with a costume's name and no model: it installs, and the game does not take it. With
                             --costumes DIR, DIR's file of that name (from your own disc) with the mod's number in it:
                             a skin of its own, which works. 17 takes about four seconds.
  Sunset Battlefield         with --costumes DIR and a GrNBa.dat in it: that file, with the mod's number in it.
  --extra DIR                every file in DIR ("Pink Laser PlFx.dat") is a post of its own, 100001 and up, before the others.
                             Its last word is a stage's, a fighter's or an effects file.
  everything else            404, so it fails. Patches can't be installed at all.

The first rows in the default order (recently updated): 1 an 80-character title, 2 a Japanese title, 3 no picture,
4 a broken picture. The rest go round the categories. Searching "cool" finds 9, 21 and 41;
9 and 41 are Fox's.
"""
import argparse
import http.server
import io
import json
import os
import struct
import time
import urllib.parse
import zipfile
import zlib

LONG = "A Title Of Exactly Eighty Characters, Which Is As Long As The Catalogue Lets One"
JAPANESE = "\u30cd\u30aa\u30f3\u306e\u30ad\u30c4\u30cd"
EXTRA = 100001  # the first of --extra: past every --mods
AUTHORS = ["Example Author", "Pat Placeholder", "Somebody With A Rather Long Name", "Q"]
# type, title, file type, file name, character
KINDS = [
    ("costume", "Neon Fox", "character_dat", "PlFxNr.dat", "Fox"),
    ("costume", "Crystal Marth", "character_dat", "PlMsBk.dat", "Marth"),
    ("stage_skin", "Sunset Battlefield", "stage_dat", "GrNBa.dat", None),
    ("effects", "Green Fox Lasers", "other", "EfFxData.dat", None),
    ("other", "Clean Character Select", "other", "MnSlChr.usd", None),
    ("other", "Slow Waltz", "other", "waltz.hps", None),
    ("costume", "Midnight Falcon", "character_dat", "PlCaBu.dat", "Captain Falcon"),
    ("patch", "Practice Patch", "other", "practice.xdelta", None),
]
FONT = {
    "0": "111101101101111", "1": "010110010010111", "2": "111001111100111", "3": "111001111001111", "4": "101101111001001",
    "5": "111100111001111", "6": "111100111101111", "7": "111001001001001", "8": "111101111101111", "9": "111101111001111",
}


def png(n, w, h):
    """The mod's number, white on its own colour, with a dark border."""
    colour = bytes(60 + (n * k) % 160 for k in (53, 97, 151))
    px = [[colour] * w for _ in range(h)]
    for y in range(h):
        for x in range(w):
            if min(x, y, w - 1 - x, h - 1 - y) < 4:
                px[y][x] = b"\x20\x20\x20"
    text = str(n)
    s = min(w // (4 * len(text) + 2), h // 8)
    left, top = (w - (4 * len(text) - 1) * s) // 2, (h - 5 * s) // 2
    for i, c in enumerate(text):
        for k, bit in enumerate(FONT[c]):
            if bit == "1":
                for y in range(s):
                    for x in range(s):
                        px[top + k // 3 * s + y][left + (i * 4 + k % 3) * s + x] = b"\xff\xff\xff"

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    raw = b"".join(b"\0" + b"".join(row) for row in px)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


def costume(who):
    """An archive with one name in it, that of the fighter's costume, and 32 bytes for a model."""
    name = f"Ply{who.split()[0]}5KNr_Share_joint\0".encode().replace(b"Marth", b"Mars")
    return struct.pack(">8I", 0x20 + 32 + 8 + len(name), 32, 0, 1, 0, 0, 0, 0) + bytes(32) + struct.pack(">II", 0, 0) + name


def extra(a):
    return sorted(os.listdir(a.extra)) if a.extra else []


def extra_mod(n, name, base):
    title, last = name.rsplit(".", 1)[0].rsplit(" ", 1)
    m = mod(3, base)
    t = time.strftime("%Y-%m-%dT%H:%M:%S.000000Z", time.gmtime(START - n))
    m |= {"id": n, "type": "stage_skin" if last.startswith("Gr") else "effects", "title": title, "created_at": t, "updated_at": t, "page_url": f"{base}/post/{n}", "screenshots": [f"{base}/pic/{n}.png"]}
    m["files"][0] |= {"id": 10000 + n, "filename": name, "file_type": "stage_dat" if last.startswith("Gr") else "effect_dat"}
    return m


def download(n, costumes):
    typ, _, _, name, who = KINDS[(n - 1) % len(KINDS)]
    if costumes and os.path.exists(f"{costumes}/{name}"):
        with open(f"{costumes}/{name}", "rb") as f:
            data = f.read()
        return data[:0x14] + struct.pack(">I", n) + data[0x18:]  # the archive's version, which nothing reads
    if typ == "costume":
        return costume(who)
    if name == "waltz.hps":
        return b" HALPST\0" + bytes(400_000)
    if n == 13:
        z = io.BytesIO()
        with zipfile.ZipFile(z, "w") as f:
            f.writestr("mods/fixture-13/mod.json", json.dumps({"id": "fixture-13", "name": "Clean Character Select 13", "version": "1.0"}))
        return z.getvalue()


def mod(n, base):
    typ, title, ftype, name, who = KINDS[(n - 1) % len(KINDS)]
    if name == "waltz.hps":
        name = "ending.hps" if n in (6, 22) else "howto.hps"
    title = {1: LONG, 2: JAPANESE, 9: "Cool Fox", 21: "Cool Menus", 41: "A Very Cool Fox"}.get(n, f"{title} {n}")
    pic = f"{base}/pic/{n}.png"
    f = {"id": 10000 + n, "filename": name, "file_type": ftype, "character": who, "color": None, "csp_url": None, "stock_url": None}
    shots = [] if n == 3 else [pic]
    if typ == "costume" and n != 3:
        f["csp_url"], shots = pic, []
    # an hour older each: the default order is 1, 2, 3...
    t = time.strftime("%Y-%m-%dT%H:%M:%S.000000Z", time.gmtime(START - 86400 - n * 3600))
    return {
        "id": n, "type": typ, "title": title, "author": AUTHORS[n % len(AUTHORS)], "description": "Made up by fixture.py.", "stage": None, "tags": [],
        "created_at": t, "updated_at": t, "download_count": n * 7919 % 5000, "like_count": n * 31 % 97, "page_url": f"{base}/post/{n}", "screenshots": shots, "files": [f],
        "archive_files": ["mods/fixture-13/mod.json"] if n == 13 else [],
    }


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        a = self.server.args
        time.sleep(a.slow_ms / 1000)
        url = urllib.parse.urlsplit(self.path)
        q = {k: v[0] for k, v in urllib.parse.parse_qs(url.query).items()}
        base = f"http://127.0.0.1:{a.port}"
        part = url.path.strip("/").split("/")
        more_mods = extra(a)
        one = lambda n: extra_mod(n, more_mods[n - EXTRA], base) if n >= EXTRA else mod(n, base)
        if part == ["mods"]:
            at, limit = int(q.get("cursor", 0)), int(q.get("limit", 100))
            ids = [] if "updated_since" in q else [EXTRA + i for i in range(len(more_mods))] + list(range(1, a.mods + 1))
            more = at + limit < len(ids)
            return self.json({"data": [one(n) for n in ids[at:at + limit]], "next_cursor": str(at + limit) if more else None, "total": len(ids)})
        if part == ["mods", "removed"]:
            return self.json({"data": [], "next_cursor": None})
        if len(part) == 3 and part[0] == "mods" and part[2] == "download" and part[1].isdigit():
            n = int(part[1])
            if 0 <= n - EXTRA < len(more_mods):
                with open(f"{a.extra}/{more_mods[n - EXTRA]}", "rb") as f:
                    return self.stream(n, f.read())
            data = download(n, a.costumes)
            if data:
                return self.stream(int(part[1]), data)
        n = part[-1].removesuffix(".png")
        if len(part) == 2 and n.isdigit() and (0 < int(n) <= a.mods or 0 <= int(n) - EXTRA < len(more_mods)):
            n = int(n)
            if part[0] == "mods":
                return self.json({"data": one(n)})
            if part[0] == "pic" and n != 3:
                # portraits are tall, screenshots wide; 4 is cut short
                data = png(n, 136, 188) if n < EXTRA and KINDS[(n - 1) % len(KINDS)][0] == "costume" else png(n, 320, 180)
                return self.send(200, "image/png", data[:90] if n == 4 else data)
        self.send(404, "application/json", b"{}")

    def json(self, v):
        self.send(200, "application/json", json.dumps(v).encode())

    def stream(self, n, data):
        broken = n == 22 and n not in self.server.asked
        self.server.asked.add(n)
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        step = len(data) // 40 + 1
        try:
            for i in range(0, len(data) // 2 if broken else len(data), step):
                self.wfile.write(data[i:i + step])
                time.sleep({14: 0.2, 17: 0.1}.get(n, 0))
        except ConnectionError:
            print(f"download {n} stopped by the game", flush=True)

    def send(self, code, kind, data):
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


START = time.time()

if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--port", type=int, required=True)
    p.add_argument("--mods", type=int, default=120)
    p.add_argument("--slow-ms", type=int, default=0)
    p.add_argument("--costumes")
    p.add_argument("--extra")
    s = http.server.ThreadingHTTPServer(("127.0.0.1", p.parse_args().port), Handler)
    s.args, s.asked = p.parse_args(), set()
    print(f"fixture: {s.args.mods} mods on http://127.0.0.1:{s.args.port}", flush=True)
    s.serve_forever()
