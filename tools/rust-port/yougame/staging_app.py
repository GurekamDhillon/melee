#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""The YouGame app's side of one game's stdio bridge, against the real queue on staging.yougame.co.

The SDK's dev mode (sdk.js `findMatch` off YouGame, no slug): POST /api/multiplayer/ticket with a per-run `dev`
pool name and a test player id. No account, no token, no personal data; staging only (owner, Dec 10/11: "test
YouGame queueing against staging.yougame.co for real ... staging only, never yougame.co")."""
import json, threading, urllib.request, uuid

STAGING = "https://staging.yougame.co"


class StagingApp:
    def __init__(self, proc, user, pool, logf):
        self.proc, self.user, self.pool, self.logf = proc, user, pool, logf
        self.player = f"agent-{user}-{uuid.uuid4().hex[:8]}"
        self.tickets = 0
        threading.Thread(target=self._read, daemon=True).start()

    def log(self, m):
        self.logf.write(m + "\n")
        self.logf.flush()

    def ticket(self, q):
        body = {"player_id": self.player, "name": f"melee.rs agent {self.user.upper()}", "players": q.get("players", 2),
                "mode": q.get("mode", "singles"), "queue": "ranked" if q.get("ranked") else "casual", "dev": self.pool}
        for k_in, k_out in (("lobby", "lobby"), ("afterMatch", "after_match"), ("room", "room"), ("public", "public")):
            if q.get(k_in) is not None:
                body[k_out] = q[k_in]
        req = urllib.request.Request(STAGING + "/api/multiplayer/ticket", data=json.dumps(body).encode(),
                                     headers={"content-type": "application/json", "user-agent": "melee-rs-agent-test"}, method="POST")
        with urllib.request.urlopen(req, timeout=20) as r:
            return json.loads(r.read().decode())

    def _read(self):
        for raw in self.proc.stdout:
            line = raw.decode("utf-8", "replace").rstrip("\r\n")
            self.log(f"app<{self.user}: {line}")
            if not line.startswith("yg "):
                continue
            try:
                q = json.loads(line[3:])
            except ValueError:
                continue
            if "id" not in q:
                continue
            if q.get("type") == "mpTicket":
                self.tickets += 1
                try:
                    t = self.ticket(q)
                    a = {"re": q["id"], "ok": True, "result": {"url": t["url"], "ticket": t["ticket"], "room": t.get("room")}}
                    self.log(f"staging<{self.user}: ticket {self.tickets} for pool {self.pool}: url {t['url']}")
                except Exception as e:  # the game shows the refusal
                    a = {"re": q["id"], "ok": False, "error": f"staging ticket failed: {e}"[:120]}
                    self.log(f"staging<{self.user}: {a['error']}")
            else:
                a = {"re": q["id"], "ok": False, "error": "not offered by the test app"}
            try:
                self.proc.stdin.write(("yg " + json.dumps(a) + "\n").encode())
                self.proc.stdin.flush()
            except OSError:
                return
