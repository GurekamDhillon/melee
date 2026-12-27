#!/bin/bash
# Peer quick chat on the online select, on the first select and on the rematch select (owner crash, 0.1.0 Dec 12:
# an access violation drawing the first chat bubble, the opponent's message 0x88 on game 2's select after the
# in-memory link handoff). Two of our builds through mock_mm, loopback only, both hidden and muted, test identities
# only (AAAA#001 / BBBB#002; no account, no user.json, no real server). Linux or Windows (Git Bash).
#
# A holds its lock-in 4.5 s after the link is up on every select (MELEE_SLIPPI_TEST_LOCK_HOLD_MS, loopback test hook),
# so B, connected and locked in, has the select to itself: B sends quick chat Up, Up (0x88, "ggs") on game 1's select
# (slippi_online_b_unranked_css_chat.txt) and again on game 2's (slippi_back_b_chat.txt), after the set's link was
# handed over in memory. A lingers 2.5 s after each game, so B is back first and chats while A's select is up.
# Checks, each side: a bubble for 0x88 on both selects (A: B's message, player != A's; B: its own echo), both games
# played (2 matches, the select for game 3 reached), game 2's select took the link in memory, no crash, no desync.
# (These times are the game's: with MELEE_SPEED=4 a quarter of them.)
# usage: menu_quick_chat.sh OUTDIR [--mm-port P]    (EXE=<melee exe>, GW_ISO_VANILLA from .env)
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; repo="$(cd "$here/../../.." && pwd)"
ws="${GW_WORKSPACE:-$repo}"; set -a; . "$ws/.env" >/dev/null 2>&1; set +a
B="${EXE:-$repo/build/cargo/${PROFILE:-fast}/melee.exe}"; O=$1; shift; mkdir -p "$O"
# the sides run from rust/: a relative exe or out dir is taken from here
B="$(cd "$(dirname "$B")" && pwd)/$(basename "$B")"; O="$(cd "$O" && pwd)"
mmp=$((43470 + RANDOM % 200))
while [ $# -gt 0 ]; do case "$1" in --mm-port) mmp=$2; shift ;; esac; shift; done
# the one-window loop: the set's link is handed to the rematch select in memory (the owner's path), never a relaunch
unset MELEE_SLIPPI_INPROCESS
# no ladder here: its row is the first of the online menu since 0.1.3, and the scripts pick Unranked
export MELEE_LADDER_CLIENT_ID='?'
export MELEE_INPUT=n MELEE_VOLUME=0 MELEE_WINDOW_HIDDEN=1 MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_UNFOCUSED=1 MELEE_KEYBOARD=0
M="$repo/tools/rust-port/menus"
rm -rf "$O"/*.csv "$O"/*.log
py=python3; command -v $py >/dev/null 2>&1 || py=python
$py -I "$here/mock_mm.py" --port $mmp > "$O/mm.log" 2>&1 < /dev/null & mm=$!
for _ in $(seq 100); do grep -q listening "$O/mm.log" && break; sleep 0.1; done
side() { # side NAME CODE NPPORT SCRIPT BACKSCRIPT LINGER [env...]
  local s; s=$(echo $1 | tr AB ab)
  local n=$1 code=$2 np=$3 sc=$4 back=$5 linger=$6; shift 6
  ( cd "$repo/rust" && env "$@" MELEE_WINDOW_TITLE="${TITLE_PREFIX:-quick chat agent}: $n" MELEE_RETAIL_FIRST=1 MELEE_CARD=0 MELEE_PAD_SCRIPT="$sc" \
    MELEE_SLIPPI_SET_PAD_SCRIPT_G2="$back" MELEE_SLIPPI_SET_GAMES=3 MELEE_SLIPPI_SET_MAX_FRAMES=1500,200 \
    MELEE_SLIPPI_TEST_STOCKS=1 MELEE_SLIPPI_TEST_LINGER_MS=$linger \
    MELEE_SLIPPI_MM_URL="ws://127.0.0.1:$mmp/v1/queue" MELEE_SLIPPI_NP_PORT=$np MELEE_SLIPPI_TEST_CODE="$code" \
    MELEE_SLIPPI_NP_OUT="$O/$s.csv" MELEE_SLIPPI_NP_MAX_SECONDS=300 MELEE_SLIPPI_NP_PADGEN=7 \
    timeout 420 "$B" play --skip-intro --max-frames 4800 --slippi-menus on >> "$O/$s-menu.log" 2>&1 < /dev/null )
}
x=${MELEE_SPEED:-1}
side A "AAAA#001" $((mmp + 1)) "$M/slippi_online_unranked_css_1start.txt" "$M/slippi_back_a.txt" $((2500 / x)) MELEE_SLIPPI_TEST_LOCK_HOLD_MS=$((4500 / x)) & pa=$!
sleep 1
side B "BBBB#002" $((mmp + 2)) "$M/slippi_online_b_unranked_css_chat.txt" "$M/slippi_back_b_chat.txt" $((1500 / x)) & pb=$!
wait $pa; ra=$?; wait $pb; rb=$?
kill $mm 2>/dev/null; wait $mm 2>/dev/null
fail=0; bad() { echo "FAIL: $*"; fail=1; }
for s in a b; do echo "== $s"; grep -E "online css: (chat|entered|rematch)|back to the select for game|match over at game frame|HARD desyncs|crash report|panicked|access violation|SIGSEGV" "$O/$s-menu.log" | sed 's/^/  /'; done
echo "exit: a $ra, b $rb"
# each side ends by itself at its frame cap (exit 0); anything else is a crash, a hang (72, the hang watchdog; 124 the
# run's timeout), a signal (SIGSEGV 139, abort 134) or a missing exe
[ $ra = 0 ] || bad "a: exit $ra (a crash or a hang)"
[ $rb = 0 ] || bad "b: exit $rb (a crash or a hang)"
for s in a b; do
  L="$O/$s-menu.log"
  grep -qiE "crash report|panicked|access violation|SIGSEGV" "$L" && bad "$s: crashed (log)"
  n=$(grep -c "match over at game frame" "$L"); [ "$n" -ge 2 ] || bad "$s: $n matches (want 2)"
  grep -q "back to the select for game 3" "$L" || bad "$s: not back on the select for game 3"
  g2=$(grep -n "back to the select for game 2" "$L" | head -1 | cut -d: -f1)
  [ -n "$g2" ] || { bad "$s: no rematch select"; continue; }
  first=$(head -n "$g2" "$L" | grep -c "online css: chat: bubble row [0-9]*: player [0-9] message 0x88")
  second=$(sed -n "$g2,\$p" "$L" | grep -c "online css: chat: bubble row [0-9]*: player [0-9] message 0x88")
  echo "$s: 0x88 bubbles: $first on game 1's select, $second on game 2's"
  # game 2's select took the set's link in memory (the in-process handoff, as the owner's crash had it)
  # (logged as that select is set up, between game 1's end and game 2's)
  m1=$(grep -n "match over at game frame" "$L" | sed -n 1p | cut -d: -f1); m2=$(grep -n "match over at game frame" "$L" | sed -n 2p | cut -d: -f1)
  sed -n "${m1:-1},${m2:-\$}p" "$L" | grep -q "online css: link: handed to the select (in memory)" || bad "$s: game 2's select did not take the link in memory"
  [ "$first" -ge 1 ] || bad "$s: no 0x88 bubble on the first select (the scenario did not happen)"
  [ "$second" -ge 1 ] || bad "$s: no 0x88 bubble on the rematch select (the scenario did not happen)"
done
if grep -hE "HARD desyncs" "$O"/a-menu.log "$O"/b-menu.log | grep -qvE " 0 HARD desyncs"; then bad "a desync"; fi
if [ $fail = 0 ]; then echo "PASS"; exit 0; else echo "FAIL"; exit 1; fi
