"""skin_line.py LINE OUT: one line of our skins, as its maker hands it over, made into a mod for mods.py.

LINE is a folder named by the mod's id: `line.json` {"name", "about", "skins": [{"fighter", "name", "sha256", "partner_sha256"}]},
`<fighter>.dat` for each (Popo's with `nana.dat`, Zelda's with `sheik.dat`), `<fighter>.csp.png` 136x188, maybe
`<fighter>.stock.png` 24x24, and `pics/`. The mod is OUT/<id>; a second run needs a higher --version if a file changed.
A skin says it is ours (skins_host `OURS`), so a player who has the line sees it on an opponent."""
import argparse, json, os, re, shutil, struct

import numpy as np
from PIL import Image

from release import sha256

OURS, GAME = 0xFFFFFFFF, "0.1.17"
TARGET = dict(falcon="captain", dk="donkey", bowser="koopa", puff="purin", marth="mars", younglink="clink", gw="gamewatch", ganon="ganon", roy="emblem")
PARTNER = dict(popo="nana", zelda="sheik")


def die(m):
    raise SystemExit(f"skin_line: {m}")


def symbols(dat):
    """(joint, matanim or None): the names of a costume archive's public roots, sorted out as skin_store.rs `write_mod` does."""
    _, data, reloc, pub, _ = struct.unpack(">5I", dat[:20])
    at = 32 + data + 4 * reloc
    text = at + 8 * pub + 8 * struct.unpack(">I", dat[16:20])[0]
    names = [dat[text + struct.unpack(">I", dat[at + 8 * i + 4:at + 8 * i + 8])[0]:].split(b"\0", 1)[0].decode() for i in range(pub)]
    return next(n for n in names if re.fullmatch(r"Ply\w+5K(Nr)?_Share_joint", n)), next((n for n in names if n.endswith("_Share_matanim_joint")), None)


def gxtex(png, size):
    """skin_art.rs `gxtex_rgb5a3`: a 64-byte header, then RGB5A3 in tiles of 4x4."""
    im = Image.open(png).convert("RGBA")
    if im.size != size:
        die(f"{png} is {im.size}, not {size}")
    p = np.asarray(im).astype(int)
    a = (p[..., 3] * 7 + 127) // 255
    five, four = (p[..., :3] * 31 + 127) // 255, (p[..., :3] * 15 + 127) // 255
    v = np.where(a == 7, 0x8000 | five[..., 0] << 10 | five[..., 1] << 5 | five[..., 2], a << 12 | four[..., 0] << 8 | four[..., 1] << 4 | four[..., 2])
    w, h = size
    t = v.reshape(h // 4, 4, w // 4, 4).swapaxes(1, 2).astype(">u2").tobytes()
    return struct.pack(">4s10I20x", b"GXTX", 1, 5, w, h, 0xFFFFFFFF, 0, len(t), 0, 64, 64 + len(t)) + t


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("line")
    ap.add_argument("out")
    ap.add_argument("--version", default="1.0.0")
    a = ap.parse_args()
    mid = os.path.basename(os.path.abspath(a.line))
    line = json.load(open(os.path.join(a.line, "line.json"), encoding="utf-8"))
    files, costumes = {}, []
    for s in line["skins"]:
        if s["fighter"] in PARTNER.values():
            continue  # Sheik and Nana: one skin with Zelda's and Popo's
        f, at = s["fighter"], f"skins/{mid}/{s['fighter']}"
        if not re.fullmatch(r"[ -~]{1,23}", s["name"]):
            die(f"{f}: the select has room for 23 plain characters, not {s['name']!r}")

        def one(who, want, name):
            b = open(os.path.join(a.line, f"{who}.dat"), "rb").read()
            if sha256(b) != want:
                die(f"{who}.dat is not the file that was checked")
            files[f"{at}/{name}.dat"] = b
            joint, matanim = symbols(b)
            return dict(file=f"{at}/{name}.dat", joint=joint, **(dict(matanim=matanim) if matanim else {}))

        c = dict(target=dict(retail=TARGET.get(f, f)), name=s["name"], like=0, **one(f, s["sha256"], "skin"))
        c["source"] = dict(nucleus_mod=OURS, nucleus_file=1, sha256=s["sha256"])
        if f in PARTNER:
            c["partner"] = one(PARTNER[f], s["partner_sha256"], "partner")
            c["source"].update(partner_file=1, partner_sha256=s["partner_sha256"])
        for key, size in (("csp", (136, 188)), ("stock", (24, 24))):
            png = os.path.join(a.line, f"{f}.{key}.png")
            if os.path.exists(png):
                c[key] = f"{at}/{key}.gxtex"
                files[c[key]] = gxtex(png, size)
        costumes.append(c)
    out = os.path.join(a.out, mid)
    shutil.rmtree(out, ignore_errors=True)
    for p, b in files.items():
        os.makedirs(os.path.dirname(os.path.join(out, "files", p)), exist_ok=True)
        open(os.path.join(out, "files", p), "wb").write(b)
    shutil.copytree(os.path.join(a.line, "pics"), os.path.join(out, "pics"))
    listing = dict(kind="skin", about=line["about"], min=GAME, auto=True, both=False, slippi="yes" if line.get("link") else "no", link=line.get("link", ""))
    meta = dict(name=line["name"], version=a.version, author="Melee.rs", kind="skin", listing=listing, skin=dict(format=1, costumes=costumes))
    json.dump(meta, open(os.path.join(out, "mod.json"), "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    print(f"{out}: {len(costumes)} skins, {sum(map(len, files.values())) / 1e6:.1f} MB")


if __name__ == "__main__":
    main()
