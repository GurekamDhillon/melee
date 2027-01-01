"""release.py's archive audit (python3 -I -m unittest discover -s tools/rust-port/release -p 'test_*.py').

The 0.1.0 linux-x64 package (Dec 12) failed its audit: the linux member is "melee", with no ".exe" and no "/", so the
exe-only exemptions (large binary, disc file names in the code) never applied to it.
"""
import importlib.util
import os
import unittest

_spec = importlib.util.spec_from_file_location("release", os.path.join(os.path.dirname(os.path.abspath(__file__)), "release.py"))
release = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(release)

# an exe's bytes: bigger than the 1 MiB cap for other members, and naming the disc files it loads by name
EXE = b"\x7fELF" + b"\0" * (2 << 20) + b"GALE01 GrBb.dat MnSlChr.usd 1p_qk.hps"


class Audit(unittest.TestCase):
    def test_linux_exe_member_named_melee_passes(self):
        release.audit({"melee": EXE, "version.txt": b"melee-rs 0.1.0\n"})

    def test_windows_exe_member_passes(self):
        release.audit({"melee.exe": EXE})

    def test_other_members_still_fail(self):
        for files in ({"notes.bin": EXE}, {"README.txt": b"see GrBb.dat"}, {"melee.dat": b"x"}, {"melee2": EXE}):
            with self.assertRaises(SystemExit, msg=str(list(files))):
                release.audit(files)

    def test_an_exe_with_a_disc_header_still_fails(self):
        hdr = bytearray(0x8000 + 0x20)
        hdr[0x8000 + 0x1C:0x8000 + 0x20] = b"\xC2\x33\x9F\x3D"
        with self.assertRaises(SystemExit):
            release.audit({"melee": bytes(hdr)})

    def test_an_exe_with_the_pad_bot_fails(self):
        """The pad bot is a `--features pad-bot` test build's only: its log strings in any member fail the audit."""
        for m in release.PAD_BOT_MARKERS:
            for name in ("melee", "melee.exe"):
                with self.assertRaises(SystemExit) as e:
                    release.audit({name: EXE + b"melee: guest: " + m + b" 2 against port 1"})
                self.assertIn("pad bot", str(e.exception))
        # the default build's notice that the bot is absent is not a marker
        release.audit({"melee": EXE + b"--padgen bot: pad bot not in this build; MELEE_PAD_BOT ignored"})

    def test_the_release_build_never_enables_the_pad_bot(self):
        import inspect
        src = inspect.getsource(release.build_exe)
        self.assertIn('"--features", "real-net"]', src)
        self.assertNotIn("pad-bot", src)


class Ported(unittest.TestCase):
    def test_aurora_is_in_the_notices(self):
        text = release.ported_notices()
        for line in ("Aurora", "Copyright (c) 2022 Luke Street", "The above copyright notice and this permission notice shall be included"):
            self.assertIn(line, text)


class Fonts(unittest.TestCase):
    """The embedded fonts' licences: in the notices, and a font without one fails the audit."""

    def test_every_tree_font_has_its_licence_in_the_notices(self):
        fams, missing = release.font_licences(release.FONTS_DIR)
        self.assertEqual(missing, [], "a font in the tree without a licence file")
        self.assertTrue(fams)
        text = release.font_notices()
        for fam, lics in fams.items():
            for f in lics:
                self.assertIn(f"Font: {fam} ({f})", text)
                body = open(os.path.join(release.FONTS_DIR, f), encoding="utf-8", errors="replace").read().strip()
                self.assertIn(body, text, f)
        for fam in ("BarlowCondensed", "BricolageGrotesque", "Hasklig", "Inter", "JetBrainsMono", "NotoEmoji", "SourceSans3"):
            self.assertIn(fam, fams)

    def test_a_font_without_a_licence_fails_the_audit(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            for n, b in (("Good-Regular.ttf", b"f"), ("Good-OFL.txt", b"SIL OPEN FONT LICENSE"), ("Bare-Bold.otf", b"f")):
                open(os.path.join(d, n), "wb").write(b)
            fams, missing = release.font_licences(d)
            self.assertEqual((fams, missing), ({"Good": ["Good-OFL.txt"]}, ["Bare-Bold.otf"]))
            with self.assertRaises(SystemExit) as e:
                release.audit({"melee": EXE}, d)
            self.assertIn("Bare-Bold.otf", str(e.exception))
            os.remove(os.path.join(d, "Bare-Bold.otf"))
            release.audit({"melee": EXE}, d)
            self.assertIn("Font: Good (Good-OFL.txt)", release.font_notices(d, os.path.join(d, "none.md")))


if __name__ == "__main__":
    unittest.main()
