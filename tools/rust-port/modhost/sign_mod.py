#!/usr/bin/env python3
"""Sign first-party wasm mods (security audit M4): the exe grants UI_HOST, keyboard capture and sim/Lab input only to
a mod signed with the first-party key (melee_modhost/src/trust.rs holds the public half).

    sign_mod.py [--key PEM] MOD.wasm...

The signature is an Ed25519 signature over the module's bytes, appended as a trailing custom section `gd_sig`
(00 47 06 "gd_sig" + 64 bytes; wasm runtimes skip custom sections). An existing `gd_sig` section is replaced, so
signing twice gives the same file. The key: --key, else $GD_MOD_SIGNING_KEY, else
<workspace>/scratch/secrets/mod-signing-ed25519.pem. Without a key nothing is changed and the exit code is 3 (the
mods then load with the safe capabilities only). Needs the `openssl` command (3.x).
"""
import os
import subprocess
import sys
import tempfile

TAG = b"\x00\x47\x06gd_sig"
SIG_LEN = 64


def default_key():
    if os.environ.get("GD_MOD_SIGNING_KEY"):
        return os.environ["GD_MOD_SIGNING_KEY"]
    ws = os.environ.get("GW_WORKSPACE", "E:/Projects/Melee Workspace")
    return os.path.join(ws, "scratch", "secrets", "mod-signing-ed25519.pem")


def unsigned(b):
    if len(b) > len(TAG) + SIG_LEN and b[-(len(TAG) + SIG_LEN):-SIG_LEN] == TAG:
        return b[:-(len(TAG) + SIG_LEN)]
    return b


def sign(key, path):
    with open(path, "rb") as f:
        body = unsigned(f.read())
    if body[:4] != b"\x00asm":
        raise SystemExit(f"sign_mod: {path}: not a wasm module")
    fd, tmp = tempfile.mkstemp(suffix=".msg")
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(body)
        sig = subprocess.run(["openssl", "pkeyutl", "-sign", "-inkey", key, "-rawin", "-in", tmp],
                             check=True, capture_output=True).stdout
    finally:
        os.unlink(tmp)
    if len(sig) != SIG_LEN:
        raise SystemExit(f"sign_mod: {path}: openssl gave a {len(sig)}-byte signature (an Ed25519 key is needed)")
    with open(path + ".part", "wb") as f:
        f.write(body + TAG + sig)
    os.replace(path + ".part", path)


def main(argv):
    key = default_key()
    if argv[:1] == ["--key"]:
        key, argv = argv[1], argv[2:]
    if not argv:
        raise SystemExit(__doc__)
    if not os.path.isfile(key):
        print(f"sign_mod: no signing key ({key}); mods left unsigned", file=sys.stderr)
        return 3
    for p in argv:
        sign(key, p)
        print(f"signed {p}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
