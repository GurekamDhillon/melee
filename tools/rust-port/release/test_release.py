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


if __name__ == "__main__":
    unittest.main()
