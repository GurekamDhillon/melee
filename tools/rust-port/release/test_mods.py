"""mods.py on a made-up disc and a local folder (python3 -m unittest discover -s tools/rust-port/release -p 'test_*.py')."""
import io, json, os, random, struct, subprocess, sys, tempfile, unittest
from contextlib import redirect_stdout
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import mods

R = random.Random(1)
GRASS, SKY = R.randbytes(40000), R.randbytes(9000)
JPEG = b"\xff\xd8\xff\xc0\0\x11\x08" + struct.pack(">HH", 720, 1280) + bytes(20)


def disc(path):
    names, fst, at, text = b"GrA.dat\0MnB.usd\0op.hps\0", struct.pack(">III", 1 << 24, 0, 4), 0x1000, 0
    for name, b in (("GrA.dat", GRASS), ("MnB.usd", SKY), ("op.hps", bytes(64))):
        fst += struct.pack(">III", text, at, len(b))
        text, at = text + len(name) + 1, at + 0x10000
    d = bytearray(0x30000)
    d[:8], d[0x424:0x42C] = b"GALE01\0\x02", struct.pack(">II", 0x500, len(fst + names))
    d[0x500:0x500 + len(fst + names)] = fst + names
    d[0x1000:0x1000 + len(GRASS)], d[0x11000:0x11000 + len(SKY)] = GRASS, SKY
    open(path, "wb").write(d)


class Mods(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.dir = t.name
        disc(self.at("disc"))
        for k in ("key", "other"):
            subprocess.check_call(["openssl", "genpkey", "-algorithm", "ed25519", "-out", self.at(k)], stderr=subprocess.DEVNULL)

    def at(self, *p):
        return os.path.join(self.dir, *p)

    def mod(self, mid, ver, files, **listing):
        li = dict(kind="stage", about="A", min="0.1.16", auto=True, both=True, slippi="no") | listing
        for p, b in ({"mod.json": json.dumps(dict(name="A", version=ver, listing=li)).encode()} | files).items():
            os.makedirs(os.path.dirname(self.at(mid, p)), exist_ok=True)
            open(self.at(mid, p), "wb").write(b)
        return self.at(mid)

    def run_(self, *a, key="key"):
        with mock.patch.object(sys, "argv", ["mods.py", *a, "--to", self.at("site"), "--disc", self.at("disc"), "--key", self.at(key)]), redirect_stdout(io.StringIO()):
            mods.main()

    def list(self, channel="test"):
        return json.loads(json.load(open(self.at("site", "mods", channel, "list.json"), encoding="utf-8"))["payload"])

    def test_what_the_disc_has_is_not_sent(self):
        d = mods.Disc(self.at("disc"))
        new = R.randbytes(3000)
        b = GRASS[64:32064] + new + bytes(8) + SKY[:6400] + b"end"
        z = mods.pack(b, d)
        self.assertEqual(mods.unpack(z, dict(d.files).__getitem__), b)
        self.assertLess(len(z), 3400)
        self.assertEqual([x for x in range(0, len(b) - 32, 32) if b[x:x + 32] in z and b[x:x + 32] in GRASS + SKY], [])
        for b in (b"", b"x", SKY[:31], R.randbytes(5000), bytes(70000)):
            self.assertEqual(mods.unpack(mods.pack(b, d), dict(d.files).__getitem__), b)

    def test_publish_update_promote_withdraw(self):
        a = self.mod("grass", "1.0.0", {"files/GrA.dat": GRASS, ".forms/x.dat": SKY, "pics/a.jpg": JPEG}, both=False)
        self.run_("publish", a)
        (e,) = self.list()["mods"]
        self.assertEqual((e["id"], e["files"], len(e["pics"])), ("grass", 3, 1))
        m = json.load(open(self.at("site", "mods", "b", e["manifest"] + ".bin")))
        self.assertEqual(sorted(f["p"] for f in m["files"]), [".forms/x.dat", "files/GrA.dat", "mod.json"])
        self.assertEqual(e["size"], sum(f["bn"] for f in m["files"]))
        # changed files need a new version; then only what changed is new on the server
        open(self.at("grass", "files/GrA.dat"), "wb").write(GRASS[:-1] + b"!")
        with self.assertRaises(SystemExit):
            self.run_("publish", a)
        had = set(os.listdir(self.at("site", "mods", "b")))
        self.mod("grass", "1.0.1", {}, both=False)
        self.run_("publish", a, self.mod("sky", "1.0.0", {}, link="https://ssbmnucleus.com/mod/1"))
        self.assertEqual(len(set(os.listdir(self.at("site", "mods", "b"))) - had), 3)
        self.assertEqual([(m["id"], m["ver"], m["manifest"] != "") for m in self.list()["mods"]], [("sky", "1.0.0", False), ("grass", "1.0.1", True)])
        self.run_("promote", "grass")
        self.assertEqual(self.list("stable")["mods"], self.list()["mods"][1:])
        seq = self.list("stable")["seq"]
        self.run_("withdraw", "grass", "--channel", "stable")
        self.assertEqual(self.list("stable")["mods"], [])
        self.assertGreater(self.list("stable")["seq"], seq)

    def test_refused(self):
        for mid, files, li in (("Grass", {}, {}), ("nucleus-1-a", {}, {}), ("grass", {"files/con.dat": b"x"}, {}), ("grass2", {}, {"kind": "hat"}), ("grass4", {"files/a": b"x"}, {}),
                               ("grass3", {"pics/a.jpg": JPEG.replace(b"\x02\xd0", b"\x03\xc0")}, {})):
            with self.assertRaises(SystemExit, msg=mid):
                self.run_("publish", self.mod(mid, "1.0.0", files, **li))
        # a list on the server that somebody else signed is not added to
        self.run_("publish", self.mod("fine", "1.0.0", {}), key="other")
        with self.assertRaises(SystemExit):
            self.run_("publish", self.mod("fine", "1.0.0", {}))

    def test_an_unreachable_site_is_not_an_empty_list(self):
        with mock.patch.object(mods.release, "ssh", return_value=b""), self.assertRaises(SystemExit):
            mods.Site().get("mods/stable/list.json")


if __name__ == "__main__":
    unittest.main()
