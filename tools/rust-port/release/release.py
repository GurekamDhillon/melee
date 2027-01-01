#!/usr/bin/env python3
"""melee.rs player releases: package, sign, publish (design: _research/melee-rs-download-and-updater-2026-12-10.md).

    release.py package  <ver> --platform windows-x64|linux-x64 [--exe PATH | --build] [--out DIR]
    release.py manifest <ver> --channel stable|test --archive PLATFORM=FILE[,url=URL] ... [--notes FILE]
                        [--required] [--min-netplay VER] [--key PEM] [--url-base URL] --out latest.json
    release.py publish  --channel C --manifest latest.json --archive FILE... --to staging|github [--dry-run]
    release.py ship     <ver> --channel stable|test [--linux-archive FILE] [--notes FILE] [--required]
                        [--min-netplay VER] [--exe PATH] --publish staging|github [--dry-run]

`ship` is the one release command: build (release, real-net, static CRT, remapped paths), package + audit, the gate's game
checks and speed guard on the unpacked package, sign the manifest with the update key, publish. `--publish github` creates the PUBLIC GitHub release on GurekamDhillon/melee
and mirrors the manifest to the site: run it only with the owner's approval. `--publish staging` uploads to the
staging site only (/download/files/ on the VPS).

The update key: --key, else $MELEE_UPDATE_SIGNING_KEY, else <workspace>/scratch/secrets/update-signing-ed25519.pem.
It never enters a repository. Signing needs `openssl` 3.x (as tools/rust-port/modhost/sign_mod.py).
"""
import argparse, base64, datetime, glob, gzip, hashlib, io, json, os, re, shutil, subprocess, sys, tarfile, tempfile, time, zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
WS = os.path.abspath(os.path.join(REPO, "..", ".."))  # worktrees/<lane> -> workspace; a main checkout overrides below
if not os.path.isdir(os.path.join(WS, "scratch")):
    WS = os.path.abspath(os.path.join(REPO, ".."))
PREFIX = b"melee-rs update v1\n"
GH_REPO = "GurekamDhillon/melee"
SITE_DIR = "/srv/melee-rs/download"
SSH_HOST = os.environ.get("MELEE_RELEASE_SSH", "vps")
STAGING_ORIGIN = "https://bracket.gsd.sh"
PLATFORMS = {"windows-x64": ("zip", "melee.exe"), "linux-x64": ("tar.gz", "melee")}
VER = re.compile(r"^\d{1,6}\.\d{1,6}\.\d{1,6}$")


def die(m):
    raise SystemExit(f"release: {m}")


def sha256(b):
    return hashlib.sha256(b).hexdigest()


def check_ver(v):
    if not VER.match(v):
        die(f"{v}: a release version is three numbers (Hero's release-versioning.md)")
    return v


def git(*a):
    return subprocess.check_output(["git", "-C", REPO, *a], text=True).strip()


def netplay_protocol():
    t = open(os.path.join(REPO, "rust", "melee_net", "src", "lib.rs"), encoding="utf-8").read()
    return int(re.search(r"pub const PROTOCOL_VERSION: u32 = (\d+);", t).group(1))


def slippi_version():
    t = open(os.path.join(REPO, "rust", "melee_net", "src", "slippi_mm.rs"), encoding="utf-8").read()
    return re.search(r'pub const SLIPPI_SEMVER: &str = "([^"]+)";', t).group(1)


def archive_name(v, plat):
    return f"melee-rs-{v}-{plat}.{PLATFORMS[plat][0]}"


# ---------------------------------------------------------------------------------------------------- build

def build_exe(plat):
    """The release exe: release profile, real-net, static CRT, build paths remapped (as the YouGame packager)."""
    target = os.environ.get("MELEE_RELEASE_TARGET_DIR", os.path.join(WS, "_build", "cargo-release"))
    env = dict(os.environ, CARGO_TARGET_DIR=target)
    env.pop("RUSTFLAGS", None)
    flags = []
    if plat == "windows-x64":
        flags += ["-Ctarget-feature=+crt-static", "-Clink-arg=/PDBALTPATH:melee.pdb"]
    home = os.path.expanduser("~")
    for frm, to in [(os.environ.get("CARGO_HOME", os.path.join(home, ".cargo")), "cargo"), (os.environ.get("RUSTUP_HOME", os.path.join(home, ".rustup")), "rustup"),
                    (REPO, "melee"), (target, "target"), (WS, "workspace")]:
        for f in {frm, frm.replace("\\", "/")}:
            flags.append(f"--remap-path-prefix={f}={to}")
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    env.setdefault("MELEE_LADDER_ISSUER", "https://auth.gsd.sh")
    env.setdefault("MELEE_LADDER_CLIENT_ID", "402799602538983427")
    env.setdefault("MELEE_LADDER_PROJECT_ID", "399827040758411267")
    jobs = os.environ.get("MELEE_RELEASE_JOBS", "8")
    subprocess.check_call(["cargo", "build", "-j", jobs, "--release", "-p", "melee", "--features", "real-net"], cwd=os.path.join(REPO, "rust"), env=env)
    exe = os.path.join(target, "release", PLATFORMS[plat][1])
    if not os.path.isfile(exe):
        die(f"no {exe}")
    if b"wss: needs a build with" in open(exe, "rb").read():
        die("the exe was built without real-net")
    return exe


# ---------------------------------------------------------------------------------------------------- package

README = """melee-rs {v}

Licence: GNU General Public License v3.0 or later (LICENSE.txt). Source: https://github.com/GurekamDhillon/melee/tree/v{v}
Third-party components: THIRD_PARTY_NOTICES.txt.
"""  # data and labels only until the owner approves wording (owner rule)

DISC_EXT = (".iso", ".gcm", ".rvz", ".ciso", ".gcz", ".wbfs", ".wia", ".dat", ".usd", ".hps", ".ssm", ".sem", ".thp", ".dol", ".gci")


def crate_notices():
    p = subprocess.run(["cargo", "metadata", "--format-version", "1"], cwd=os.path.join(REPO, "rust"), capture_output=True, text=True, encoding="utf-8", errors="replace")
    if p.returncode != 0:
        # (a stable cargo fails on the workspace's nightly-only trim-paths: put the rustup toolchain first on PATH)
        print(f"release: cargo metadata failed, THIRD_PARTY_NOTICES.txt is only a pointer to Cargo.lock: {p.stderr.strip()[-300:]}", file=sys.stderr)
        return "Third-party components: see Cargo.lock in the source.\n"
    m = json.loads(p.stdout)
    pk = {x["id"]: x for x in m["packages"]}
    ws = set(m["workspace_members"])
    nodes = {n["id"]: n for n in m["resolve"]["nodes"]}
    root = next(i for i in ws if pk[i]["name"] == "melee")
    seen, todo = set(), [root]
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        for d in nodes[i]["deps"]:
            if any(k["kind"] in (None, "normal") for k in d["dep_kinds"]):
                todo.append(d["pkg"])
    third = sorted((pk[i] for i in seen if i not in ws), key=lambda p: (p["name"], p["version"]))
    out = ["Third-party components linked into the game", "=" * 44, ""]
    for p in third:
        out.append(f"{p['name']} {p['version']}  licence: {p.get('license') or 'see file'}  {p.get('repository') or ''}".rstrip())
    out.append("")
    for p in third:
        d = os.path.dirname(p["manifest_path"])
        out.append("-" * 78)
        out.append(f"{p['name']} {p['version']} ({p.get('license') or 'licence file'})")
        for f in sorted(os.listdir(d)):
            if f.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "COPYRIGHT")) and os.path.isfile(os.path.join(d, f)):
                out.append(f"--- {f} ---")
                out.append(open(os.path.join(d, f), encoding="utf-8", errors="replace").read().rstrip())
        out.append("")
    return "\n".join(out) + "\n"


FONTS_DIR = os.path.join(REPO, "rust", "melee_gx", "assets", "fonts")
FONT_EXT = (".ttf", ".otf")


def font_licences(fonts_dir):
    """The fonts the exe embeds (every .ttf / .otf in `fonts_dir`, ui_font.rs include_bytes!) with their licence files:
    `<Family>-OFL.*` or `<Family>-LICENSE.*` beside them, Family = the font file's name up to its first '-'. Returns
    ({family: [licence file, ...]}, [font file without a licence, ...])."""
    names = sorted(os.listdir(fonts_dir))
    fams, missing = {}, []
    for n in names:
        if not n.lower().endswith(FONT_EXT):
            continue
        fam = n.split("-")[0]
        lic = [x for x in names if x.startswith(fam + "-") and x.split("-", 1)[1].upper().startswith(("OFL.", "LICENSE.", "LICENCE."))]
        if lic:
            fams[fam] = lic
        else:
            missing.append(n)
    return fams, missing


def font_notices(fonts_dir=FONTS_DIR, credits=os.path.join(REPO, "CREDITS.md")):
    """The embedded fonts' licences (SIL OFL: the licence goes with a binary that bundles the font), each under a heading
    naming the font, and CREDITS.md's font sections (a heading with "font" in it, to the next heading)."""
    fams, _ = font_licences(fonts_dir)
    out = ["", "Fonts embedded in the game", "=" * 26, ""]
    for fam in sorted(fams):
        for f in fams[fam]:
            out.append("-" * 78)
            out.append(f"Font: {fam} ({f})")
            out.append(open(os.path.join(fonts_dir, f), encoding="utf-8", errors="replace").read().rstrip())
            out.append("")
    if os.path.isfile(credits):
        sec, keep = [], False
        for line in open(credits, encoding="utf-8", errors="replace").read().splitlines():
            if line.startswith("#"):
                keep = "font" in line.lower()
            if keep:
                sec.append(line)
        if sec:
            out += ["-" * 78, "Font credits (CREDITS.md)", *sec, ""]
    return "\n".join(out) + "\n"


def ported_notices():
    """The licences of code we ported: every LICENSE-<project> beside a crate of ours."""
    out = ["", "Code ported into the game", "=" * 25, ""]
    for p in sorted(glob.glob(os.path.join(REPO, "rust", "*", "LICENSE-*"))):
        out += ["-" * 78, f"{os.path.basename(p)[8:].capitalize()} (see CREDITS.md in the source)", open(p, encoding="utf-8").read().rstrip(), ""]
    return "\n".join(out) + "\n"


def third_party_notices():
    return crate_notices() + ported_notices() + font_notices()


# The TEST-ONLY pad bot's own log strings (rust/melee/src/pad_bot.rs): only a `--features pad-bot` build carries them,
# and build_exe never sets that feature, so an exe with one of them is not a release
PAD_BOT_MARKERS = (b"pad bot drives port", b"MELEE_PAD_BOT_EXCURSION")


def audit(files, fonts_dir=None):
    """No disc data, no personal paths (the YouGame packager's audit, on the archive's members), no pad bot
    (PAD_BOT_MARKERS); with `fonts_dir`, no embedded font without its licence file (font_licences), so a new font cannot
    ship without one."""
    bad = []
    if fonts_dir is not None:
        bad += [f"{n}: an embedded font without a licence file (<Family>-OFL.* beside it)" for n in font_licences(fonts_dir)[1]]
    users = {u for u in {os.environ.get("USERNAME"), os.environ.get("USER")} if u and len(u) > 2}
    dat = re.compile(rb"\b(?:Pl[A-Z][a-z][A-Z][a-z]\.dat|Gr[A-Z][A-Za-z]{1,3}\.dat|MnSlChr\.usd|MnMaAll\.usd|IfAll\.usd|SdMenu\.usd|[a-z0-9_]{2,24}\.hps)\b")
    for name, b in files.items():
        n = name.lower()
        exe = n == "melee" or n.endswith(("melee.exe", "/melee"))  # linux-x64: the member is "melee"
        if n.endswith(DISC_EXT):
            bad.append(f"{name}: a disc-type file name")
        for off in range(0, min(len(b), 1 << 26), 0x8000):
            h = b[off:off + 0x20]
            if len(h) == 0x20 and (h[0x1C:0x20] == b"\xC2\x33\x9F\x3D" or h[0x18:0x1C] == b"\x5D\x1C\x9E\xA3"):
                bad.append(f"{name}: a GameCube/Wii disc header at {off:#x}")
                break
        if not exe and (b"GALE01" in b or dat.search(b)):
            bad.append(f"{name}: names disc data")
        if len(b) > 1 << 20 and not exe and not n.endswith(".txt"):
            bad.append(f"{name}: a large binary")
        low = b.lower()
        for u in users:
            for form in (f"\\users\\{u}", f"/users/{u}", f"/home/{u}"):
                if form.lower().encode() in low:
                    bad.append(f"{name}: a personal path")
        if b"melee workspace" in low:
            bad.append(f"{name}: a build-machine path")
        if any(m in b for m in PAD_BOT_MARKERS):
            bad.append(f"{name}: the test-only pad bot (a --features pad-bot build)")
    if bad:
        die("AUDIT FAIL\n  " + "\n  ".join(sorted(set(bad))))


def package(v, plat, exe, out):
    check_ver(v)
    ext, exe_name = PLATFORMS[plat]
    rev = git("rev-parse", "--short=10", "HEAD")
    files = {
        exe_name: open(exe, "rb").read(),
        "version.txt": f"melee-rs {v} ({rev})\ndate {datetime.date.today().isoformat()}\nnetplay_protocol {netplay_protocol()}\nslippi {slippi_version()}\n".encode(),
        "LICENSE.txt": open(os.path.join(REPO, "rust", "LICENSE"), "rb").read(),
        "THIRD_PARTY_NOTICES.txt": third_party_notices().encode(),
        "README.txt": README.format(v=v).encode(),
    }
    if plat == "windows-x64":
        # rollback needs the exe's host mask, and players have no PDB (melee_engine/src/snapmask.rs). 0.1.8 went out without
        # it: online play decoded GX in the tick, and a load restored every statics byte. Linux: in the exe
        subprocess.check_call([exe, "--write-snapmask"])
        files["melee.snapmask"] = open(os.path.splitext(exe)[0] + ".snapmask", "rb").read()
    files["MANIFEST.sha256"] = "".join(f"{sha256(files[k])}  {k}\n" for k in sorted(files)).encode()
    audit(files, FONTS_DIR)
    os.makedirs(out, exist_ok=True)
    path = os.path.join(out, archive_name(v, plat))
    fixed = (2026, 1, 1, 0, 0, 0)
    if ext == "zip":
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
            for k in sorted(files):
                zi = zipfile.ZipInfo(f"melee-rs/{k}", fixed)
                zi.compress_type = zipfile.ZIP_DEFLATED
                zi.external_attr = (0o755 if k == exe_name else 0o644) << 16
                z.writestr(zi, files[k])
    else:
        raw = io.BytesIO()
        with tarfile.open(fileobj=raw, mode="w", format=tarfile.USTAR_FORMAT) as t:
            for k in sorted(files):
                ti = tarfile.TarInfo(f"melee-rs/{k}")
                ti.size, ti.mode, ti.mtime = len(files[k]), 0o755 if k == exe_name else 0o644, 0
                t.addfile(ti, io.BytesIO(files[k]))
        with open(path, "wb") as f:
            with gzip.GzipFile(fileobj=f, mode="wb", mtime=0) as g:
                g.write(raw.getvalue())
    b = open(path, "rb").read()
    print(f"package: {path}\n  size {len(b)}\n  sha256 {sha256(b)}")
    return path


# ---------------------------------------------------------------------------------------------------- sign

def default_key():
    return os.environ.get("MELEE_UPDATE_SIGNING_KEY") or os.path.join(WS, "scratch", "secrets", "update-signing-ed25519.pem")


def sign(key, msg):
    if not os.path.isfile(key):
        die(f"no update signing key at {key} (it never lives in a repository)")
    with tempfile.TemporaryDirectory() as d:
        m, s = os.path.join(d, "m"), os.path.join(d, "s")
        open(m, "wb").write(msg)
        subprocess.check_call(["openssl", "pkeyutl", "-sign", "-inkey", key, "-rawin", "-in", m, "-out", s])
        sig = open(s, "rb").read()
    if len(sig) != 64:
        die("openssl gave no Ed25519 signature")
    return sig


def key_id(key):
    pub = subprocess.check_output(["openssl", "pkey", "-in", key, "-pubout", "-outform", "DER"])[-32:]
    return sha256(pub)[:16]


def make_manifest(v, channel, archives, notes, required, min_netplay, key, seq=None):
    """archives: {platform: (file path or None, url, size, sha256)}"""
    check_ver(v)
    if min_netplay:
        check_ver(min_netplay)
    payload = {
        "schema": 1, "product": "melee-rs", "channel": channel, "version": v,
        "date": datetime.date.today().isoformat(), "seq": int(seq if seq is not None else time.time()),
        "netplay_protocol": netplay_protocol(), "slippi": slippi_version(),
        "required": bool(required), "notes": notes or "",
        "source": f"https://github.com/{GH_REPO}/tree/v{v}",
        "platforms": {p: {"file": os.path.basename(f) if f else archive_name(v, p), "url": u, "size": n, "sha256": h} for p, (f, u, n, h) in archives.items()},
    }
    if min_netplay:
        # the oldest release this one still plays online with; below it the client calls the update required
        payload["min_netplay_version"] = min_netplay
    text = json.dumps(payload, separators=(",", ":"), sort_keys=True)
    sig = sign(key, PREFIX + text.encode())
    return {"schema": 1, "key": key_id(key), "payload": text, "sig": base64.b64encode(sig).decode()}


def archives_for(paths, url_base):
    out = {}
    for p in paths:
        name = os.path.basename(p)
        plat = next((k for k in PLATFORMS if name.endswith(f"-{k}.{PLATFORMS[k][0]}")), None)
        if not plat:
            die(f"{name}: not a release archive name")
        b = open(p, "rb").read()
        out[plat] = (p, f"{url_base.rstrip('/')}/{name}", len(b), sha256(b))
    return out


# ---------------------------------------------------------------------------------------------------- publish

def ssh(cmd, inp=None, dry=False):
    if dry:
        print(f"  [dry] ssh {SSH_HOST} {cmd}")
        return b""
    return subprocess.run(["ssh", "-o", "BatchMode=yes", SSH_HOST, cmd], input=inp, capture_output=True, check=True).stdout


def put(path_remote, data, dry):
    ssh(f"mkdir -p '{os.path.dirname(path_remote)}' && cat > '{path_remote}.tmp' && mv '{path_remote}.tmp' '{path_remote}'", data, dry)


def merged_releases(env, dry):
    try:
        cur = json.loads(ssh(f"cat {SITE_DIR}/releases.json 2>/dev/null || echo []", dry=dry) or b"[]")
    except Exception:
        cur = []
    pl = json.loads(env["payload"])
    keep = [e for e in cur if not (json.loads(e["payload"])["version"] == pl["version"] and json.loads(e["payload"])["channel"] == pl["channel"])]
    allv = [env] + keep
    allv.sort(key=lambda e: tuple(int(x) for x in json.loads(e["payload"])["version"].split(".")), reverse=True)
    return allv


def publish(env, archive_paths, to, dry):
    pl = json.loads(env["payload"])
    v, ch = pl["version"], pl["channel"]
    print(f"publish: {v} on {ch} -> {to}")
    if to == "github":
        cmd = ["gh", "release", "create", f"v{v}", "--repo", GH_REPO, "--target", git("rev-parse", "HEAD"), "--title", f"melee-rs {v}",
               "--notes", pl["notes"] or v, *(["--prerelease"] if ch == "test" else []), *archive_paths]
        if dry:
            print("  [dry] " + " ".join(cmd))
        else:
            subprocess.check_call(cmd)
    else:
        for p in archive_paths:
            put(f"{SITE_DIR}/files/{os.path.basename(p)}", open(p, "rb").read(), dry)
    put(f"{SITE_DIR}/{ch}/latest.json", json.dumps(env, indent=1).encode(), dry)
    put(f"{SITE_DIR}/releases.json", json.dumps(merged_releases(env, dry), indent=1).encode(), dry)
    print(f"publish: done ({'dry run' if dry else 'live'})")


# ---------------------------------------------------------------------------------------------------- cli

def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("package"); a.add_argument("version"); a.add_argument("--platform", required=True, choices=PLATFORMS)
    a.add_argument("--exe"); a.add_argument("--build", action="store_true"); a.add_argument("--out", default=os.path.join(WS, "_build", "release"))
    m = sub.add_parser("manifest"); m.add_argument("version"); m.add_argument("--channel", required=True, choices=["stable", "test"])
    m.add_argument("--archive", action="append", default=[]); m.add_argument("--url-base", default=f"https://github.com/{GH_REPO}/releases/download/v{{v}}")
    m.add_argument("--notes"); m.add_argument("--required", action="store_true"); m.add_argument("--min-netplay"); m.add_argument("--key", default=None)
    m.add_argument("--seq", type=int); m.add_argument("--out", required=True)
    p = sub.add_parser("publish"); p.add_argument("--manifest", required=True); p.add_argument("--archive", action="append", default=[])
    p.add_argument("--to", required=True, choices=["staging", "github"]); p.add_argument("--dry-run", action="store_true")
    s = sub.add_parser("ship"); s.add_argument("version"); s.add_argument("--channel", required=True, choices=["stable", "test"])
    s.add_argument("--linux-archive"); s.add_argument("--exe"); s.add_argument("--notes"); s.add_argument("--required", action="store_true")
    s.add_argument("--min-netplay"); s.add_argument("--key"); s.add_argument("--publish", required=True, choices=["staging", "github"])
    s.add_argument("--dry-run", action="store_true"); s.add_argument("--out", default=os.path.join(WS, "_build", "release"))
    o = ap.parse_args()

    if o.cmd == "package":
        exe = o.exe or (build_exe(o.platform) if o.build else die("--exe PATH or --build"))
        package(check_ver(o.version), o.platform, exe, o.out)
    elif o.cmd == "manifest":
        base = o.url_base.replace("{v}", o.version)
        arcs = archives_for(o.archive, base)
        env = make_manifest(o.version, o.channel, arcs, open(o.notes, encoding="utf-8").read().strip() if o.notes else "", o.required, o.min_netplay, o.key or default_key(), o.seq)
        open(o.out, "w", encoding="utf-8").write(json.dumps(env, indent=1))
        print(f"manifest: {o.out} ({o.version}, {o.channel}, key {env['key']})")
    elif o.cmd == "publish":
        publish(json.load(open(o.manifest, encoding="utf-8")), o.archive, o.to, o.dry_run)
    elif o.cmd == "ship":
        v = check_ver(o.version)
        rv = open(os.path.join(REPO, "rust", "RELEASE_VERSION")).read().strip()
        if rv != v:
            die(f"rust/RELEASE_VERSION is {rv}, not {v}: bump and commit it first (the exe reports that file)")
        if o.publish == "github" and not o.dry_run:
            if git("status", "--porcelain", "--untracked-files=no"):
                die("the tree has uncommitted changes")
        exe = o.exe or build_exe("windows-x64")
        out = os.path.join(o.out, v)
        paths = [package(v, "windows-x64", exe, out)]
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as d:  # what a player unpacks: no PDB beside the exe
            shutil.unpack_archive(paths[0], d)
            subprocess.check_call([shutil.which("bash"), "tools/rust-port/gate.sh", "--exe", os.path.join(d, "melee-rs", "melee.exe")], cwd=REPO)
        if o.linux_archive:
            if os.path.basename(o.linux_archive) != archive_name(v, "linux-x64"):
                die(f"{o.linux_archive}: expected {archive_name(v, 'linux-x64')}")
            paths.append(o.linux_archive)
        base = f"https://github.com/{GH_REPO}/releases/download/v{v}" if o.publish == "github" else f"{STAGING_ORIGIN}/download/files"
        notes = open(o.notes, encoding="utf-8").read().strip() if o.notes else ""
        env = make_manifest(v, o.channel, archives_for(paths, base), notes, o.required, o.min_netplay, o.key or default_key())
        open(os.path.join(out, f"latest-{o.channel}.json"), "w").write(json.dumps(env, indent=1))
        publish(env, paths, o.publish, o.dry_run)


if __name__ == "__main__":
    main()
