#!/bin/bash
# The Slippi online feed proof (live_out.rs part C; notes/slippi-online.md 19.6): an online match through the online
# select in one window per side (slippi_link::inprocess) against the loopback mock, and a mock Launcher-side client
# (`melee slp-spectate`, the Dolphin-connection consumer: connect_request, then start_game / game_event / end_game) on
# side A's feed. Loopback only, both peers hidden, test identities only (FEDA#001 / FEDB#002: no account, no user.json,
# no real server, never the real Launcher). The feed's port is a random one, never 51441.
#   plain: A asks for its feed (MELEE_SLIPPI_SPECTATE_PORT, as an agent run must), records (--slp); B asks for nothing
#          and must serve nothing (an agent run). The client's stream must be A's .slp event stream byte for byte.
#   clash: as plain, and A's netplay port names the feed's port: the netplay port moves (one log line), the feed stays.
# usage: menu_spectate_feed.sh OUTDIR plain|clash [--mm-port P]   (EXE=<melee binary>; GW_ISO_VANILLA set by the caller;
#   GDWS_LANE=<lane>: every game process goes through gdws `run_game` (net loopback, hidden, volume 0) instead)
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; repo="$(cd "$here/../../.." && pwd)"
B="${EXE:-$repo/rust/target/release/melee}"; O=$1; mode=$2; shift 2
mmp=43570
while [ $# -gt 0 ]; do case "$1" in --mm-port) mmp=$2; shift ;; esac; shift; done
[ -n "${GW_ISO_VANILLA:-}" ] || { echo "GW_ISO_VANILLA is not set"; exit 2; }
feed=$((52900 + RANDOM % 90))
M="$repo/tools/rust-port/menus"
rm -rf "$O"; mkdir -p "$O/slp-a"
python3 -I "$here/mock_mm.py" --port $mmp > "$O/mm.log" 2>&1 < /dev/null & mm=$!
pids=()
cleanup() { for p in "${pids[@]}"; do kill $p 2>/dev/null; done; kill $mm 2>/dev/null; }
trap cleanup EXIT
# launch NAME KEY=VALUE... -- ARGS...: a melee process, its log at $O/NAME.log; prints its pid
launch() {
  local name=$1; shift; local envs=(); while [ "$1" != "--" ]; do envs+=("$1"); shift; done; shift
  if [ -n "${GDWS_LANE:-}" ]; then
    python3 -I - "$GDWS_LANE" "$name" "$O/$name.log" "${envs[@]}" -- "$@" <<'PY'
import json, os, subprocess, sys
lane, name, log = sys.argv[1:4]
rest = sys.argv[4:]; k = rest.index("--"); envs, args = rest[:k], rest[k + 1:]
req = {"lane": lane, "scenario": f"feed-{name}", "args": args, "net": "loopback", "wait": False, "timeout_s": 600,
       "env": dict(e.split("=", 1) for e in envs)}
gd = os.path.expanduser("~/gdws")
r = json.loads(subprocess.run([f"{gd}/.venv/bin/python", f"{gd}/cli.py", "run_game", json.dumps(req)], capture_output=True, text=True).stdout)
os.symlink(os.path.join(r["run_dir"], "stdout.log"), log)
print(r["pid"])
PY
  else
    ( env "${envs[@]}" MELEE_INPUT=n MELEE_VOLUME=0 MELEE_WINDOW_HIDDEN=1 MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_UNFOCUSED=1 \
        MELEE_WINDOW_TITLE="feed:$name:$mode" timeout 420 "$B" "$@" > "$O/$name.log" 2>&1 < /dev/null & echo $! )
  fi
}
sleep 2
common=(MELEE_KEYBOARD=0 MELEE_RETAIL_FIRST=1 MELEE_CARD=0 MELEE_SLIPPI_SET_MAX_FRAMES=1500 MELEE_SLIPPI_MM_URL="ws://127.0.0.1:$mmp/v1/queue"
  MELEE_SLIPPI_NP_MAX_SECONDS=400 MELEE_SLIPPI_NP_PADGEN=7 MELEE_SLIPPI_TEST_STOCKS=1 MELEE_SLIPPI_SET_PAD_SCRIPT_G2= MELEE_SLIPPI_SET_PAD_SCRIPT_G3=)
anp=$((mmp + 100)); [ "$mode" = clash ] && anp=$feed
pa=$(launch a "${common[@]}" MELEE_SLIPPI_TEST_CODE="FEDA#001" MELEE_SLIPPI_NP_PORT=$anp MELEE_SLIPPI_NP_OUT="$O/a.csv" \
  MELEE_SLIPPI_SPECTATE_PORT=$feed MELEE_SLP_DIR="$O/slp-a" MELEE_PAD_SCRIPT="$M/slippi_online_unranked_css_1start.txt" -- \
  play --skip-intro --max-frames 9000 --slippi-menus on --slp auto); pids+=($pa)
# the Launcher dials once (it ends its broadcast when the feed goes): connect as soon as A's server is up, before any search
for _ in $(seq 100); do grep -q "Slippi spectate server on udp 127.0.0.1:$feed" "$O/a.log" 2>/dev/null && break; sleep 0.3; done
pc=$(launch client MELEE_FEED_CLIENT=1 -- slp-spectate --connect 127.0.0.1:$feed --out "$O/feed.slp" --games 1 --seconds 400); pids+=($pc)
sleep 1
pb=$(launch b "${common[@]}" MELEE_SLIPPI_TEST_CODE="FEDB#002" MELEE_SLIPPI_NP_PORT=$((mmp + 101)) MELEE_SLIPPI_NP_OUT="$O/b.csv" \
  MELEE_PAD_SCRIPT="$M/slippi_online_b_unranked_css_1start.txt" -- play --skip-intro --max-frames 9000 --slippi-menus on); pids+=($pb)
for _ in $(seq 1 140); do
  [ -n "$(ls "$O"/slp-a/*.slp 2>/dev/null)" ] && ! kill -0 $pc 2>/dev/null && break
  sleep 3
done
sleep 2; cleanup
fail=0; bad() { echo "FAIL: $*"; fail=1; }
echo "== a"; grep -ahE "^live:|netplay moves|gw: slp: [0-9]+ frames|^spectator:" "$O/a.log" | sed -E "s|$O|<out>|g" | cut -c1-170
echo "== b"; grep -ahE "^live:|^spectator:" "$O/b.log" | cut -c1-170
echo "== client"; grep -ahE "slp-spectate" "$O/client.log" | sed -E "s|$O|<out>|g" | cut -c1-170
for s in a b; do grep -aqE "double free|panicked|crash report written|SIGABRT|SIGSEGV" "$O/$s.log" && bad "$s: a crash or panic"; done
grep -q "Slippi online feed on udp 127.0.0.1:$feed" "$O/a.log" || bad "A: no online feed on $feed"
grep -q "^spectator: serving" "$O/a.log" && bad "A: the recording's spectator server serves too (one feed per run)"
grep -q "Slippi online feed off in an agent or scripted run" "$O/b.log" || bad "B: the agent-run rule did not turn the feed off"
grep -qE "Slippi spectate server|^spectator: serving" "$O/b.log" && bad "B (an agent run) served a feed"
if [ "$mode" = clash ]; then
  grep -q "the netplay port $feed is the Slippi spectator feed's" "$O/a.log" || bad "clash: A's netplay port did not move"
fi
grep -q "1 game(s) watched" "$O/client.log" || bad "the client did not watch the game to its end"
fa=$(ls "$O"/slp-a/*.slp 2>/dev/null | head -1)
if [ -n "$fa" ] && [ -f "$O/feed.slp" ]; then
  python3 -I - "$fa" "$O/feed.slp" <<'PY' || bad "the feed's stream is not A's .slp event stream"
import struct, sys
def raw(p):
    b = open(p, "rb").read(); h = b"{U\x03raw[$U#l"
    assert b.startswith(h), p
    n = struct.unpack(">I", b[len(h):len(h) + 4])[0]
    return b[len(h) + 4:len(h) + 4 + n]
a, f = raw(sys.argv[1]), raw(sys.argv[2])
print(f"A's .slp raw {len(a)} bytes, the feed's {len(f)} bytes, {'equal' if a == f else 'DIFFERENT'}")
sys.exit(0 if a == f and len(a) > 0 else 1)
PY
else
  bad "missing A's .slp or the feed's file"
fi
[ $fail = 0 ] && echo "PASS: $mode"
exit $fail
