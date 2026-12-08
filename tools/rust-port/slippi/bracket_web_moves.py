"""Both players' set pages for the bracket procedure's fallback run (menu_bracket_procedure.sh fallback): polls the
local site's procedure for each side and makes that side's move when it is due (declares FIGHTER, strikes, bans or picks
the first open stage), as two players on melee.rs would. Ends when the set is done or after MAX seconds.

usage: bracket_web_moves.py [--site URL] PORT SET TOKEN_FILE_A FIGHTER_A TOKEN_FILE_B FIGHTER_B [MAX]

Without --site: the loopback site on 127.0.0.1:PORT. With --site https://bracket.gsd.sh (the staging site; https only,
or http to a loopback host): that site, PORT ignored (pass 0). Each TOKEN_FILE is a ladder-account.json (the game's
signed-in account file: its access_token is sent as the bearer and never printed); `-` leaves that side to its player
(the owner moving his own side on the site by hand, the agent's alt account driven from here).
"""
import ipaddress
import json
import sys
import time
import urllib.parse
import urllib.request

argv = sys.argv[1:]
site = None
if len(argv) >= 2 and argv[0] == "--site":
    site, argv = argv[1].rstrip("/"), argv[2:]
    u = urllib.parse.urlparse(site)
    loop = False
    try:
        loop = u.hostname == "localhost" or ipaddress.ip_address(u.hostname or "").is_loopback
    except ValueError:
        pass
    if not u.hostname or u.path or u.params or u.query or u.fragment or u.username or u.password or not (u.scheme == "https" or (u.scheme == "http" and loop)):
        sys.exit(f"--site: https://HOST (or http to a loopback host) with no path, not {site!r}")
if len(argv) < 6:
    sys.exit(__doc__)


def bearer(path):
    with open(path, encoding="utf-8") as f:
        tok = json.load(f).get("access_token")
    if not tok:
        sys.exit(f"{path}: no access_token (sign in on the game's ladder first)")
    return tok


port, set_id = int(argv[0]), int(argv[1])
sides = [(bearer(f), int(fighter), name) for f, fighter, name in ((argv[2], argv[3], "a"), (argv[4], argv[5], "b")) if f != "-"]
if not sides:
    sys.exit("no side to move (both TOKEN_FILEs are -)")
deadline = time.time() + (int(argv[6]) if len(argv) > 6 else 900)
base = f"{site or f'http://127.0.0.1:{port}'}/ladder/api/sets/{set_id}/procedure"
print(f"web: {site or 'loopback'} set {set_id}, moving side(s) {', '.join(n for _, _, n in sides)}", flush=True)


def call(tok, path="", body=None):
    req = urllib.request.Request(base + path, data=None if body is None else json.dumps(body).encode(), method="GET" if body is None else "POST")
    # unredirected: a redirect (another host, https -> http) never carries the bearer
    req.add_unredirected_header("Authorization", f"Bearer {tok}")
    if body is not None:
        req.add_header("Content-Type", "application/json")
    try:
        with urllib.request.urlopen(req, timeout=10) as r:
            return json.loads(r.read() or b"null")
    except urllib.error.HTTPError as e:
        return {"error": e.code, "body": e.read().decode(errors="replace")[:200].replace(tok, "<token>")}
    except (urllib.error.URLError, OSError, ValueError) as e:
        # a site run goes over the internet: a dropped request is retried on the next poll
        return {"error": type(e).__name__}


while time.time() < deadline:
    done = False
    for tok, fighter, name in sides:
        st = call(tok, "?wait=0")
        if not isinstance(st, dict) or "phase" not in st:
            continue
        if st["phase"] == "done":
            done = True
            break
        step = st.get("step") or {}
        mine = step.get("who") == "me" or (step.get("who") == "both" and st["characters"]["me"] is None)
        if st["phase"] != "procedure" or not mine:
            continue
        kind = step["kind"]
        if kind == "character":
            value = fighter
        elif kind in ("strike", "ban", "pick"):
            value = next((s["id"] for s in st["stages"] if s["state"] == "open"), None)
            if value is None:
                continue
        else:
            continue
        r = call(tok, "/moves", {"rev": st["rev"], "game_no": st["game_no"], "kind": kind, "value": value})
        print(f"web {name}: game {st['game_no']} {kind} {value}: {'ok' if 'phase' in (r or {}) else r}", flush=True)
    if done:
        print("web: the set is done", flush=True)
        break
    time.sleep(1)
