"""Both players' set pages for the bracket procedure's fallback run (menu_bracket_procedure.sh fallback): polls the
local site's procedure for each side and makes that side's move when it is due (declares FIGHTER, strikes, bans or picks
the first open stage), as two players on melee.rs would. Loopback only. Ends when the set is done or after MAX seconds.

usage: bracket_web_moves.py PORT SET TOKEN_FILE_A FIGHTER_A TOKEN_FILE_B FIGHTER_B [MAX]
"""
import json
import sys
import time
import urllib.request

port, set_id = int(sys.argv[1]), int(sys.argv[2])
sides = [(json.load(open(sys.argv[3]))["access_token"], int(sys.argv[4]), "a"), (json.load(open(sys.argv[5]))["access_token"], int(sys.argv[6]), "b")]
deadline = time.time() + (int(sys.argv[7]) if len(sys.argv) > 7 else 900)
base = f"http://127.0.0.1:{port}/ladder/api/sets/{set_id}/procedure"


def call(tok, path="", body=None):
    req = urllib.request.Request(base + path, data=None if body is None else json.dumps(body).encode(), method="GET" if body is None else "POST")
    req.add_header("Authorization", f"Bearer {tok}")
    if body is not None:
        req.add_header("Content-Type", "application/json")
    try:
        with urllib.request.urlopen(req, timeout=10) as r:
            return json.loads(r.read() or b"null")
    except urllib.error.HTTPError as e:
        return {"error": e.code, "body": e.read().decode(errors="replace")[:200]}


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
