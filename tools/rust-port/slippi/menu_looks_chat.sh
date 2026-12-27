#!/bin/bash
# The looks list's chat guard on the ONLINE select, live: two of our builds through
# mock_mm, loopback only, both hidden and muted, test identities only (AAAA#001 / BBBB#002; no account, no user.json,
# no real server). Modelled on menu_quick_chat.sh. Linux or Windows (Git Bash).
#
# Game 2's select (the set's link up, B not locked in yet): B picks a fighter and opens the list with A on its portrait,
# presses D-pad Up, Up (quick chat 0x88) and Z + Up (the controller chat keyboard) with it open, and keeps it open
# while A sends quick chat Up, Up (0x88); then B closes the list and sends quick chat Up, Right.
# Checks: B's list opened and closed cleanly; while it was open B opened no chat window, sent nothing and opened no
# keyboard; A's 0x88 reached B (a bubble from A's player while B's list was open or after) and A; after the close B's
# quick chat sent and A shows it; both games played, no crash, no desync.
# usage: menu_looks_chat.sh OUTDIR [--mm-port P]    (EXE=<melee exe>, GW_ISO_VANILLA from .env)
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
# never the real ladder, its account or the Nucleus site
export MELEE_LADDER_API_LOOPBACK=9 MELEE_LADDER_ACCOUNT="$O/none.json" MELEE_LADDER_NO_BROWSER=1 MELEE_LADDER_ISSUER=http://127.0.0.1:9 MELEE_SKIN_SEEDS=0
export MELEE_NUCLEUS_API=http://127.0.0.1:9
# no ladder here: its row is the first of the online menu since 0.1.3, and the scripts pick Unranked
export MELEE_LADDER_CLIENT_ID='?'
export MELEE_INPUT=n MELEE_VOLUME=0 MELEE_WINDOW_HIDDEN=1 MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_UNFOCUSED=1 MELEE_KEYBOARD=0
M="$repo/tools/rust-port/menus"
rm -rf "$O"/*.csv "$O"/*.log
py=python3; command -v $py >/dev/null 2>&1 || py=python
$py -I "$here/mock_mm.py" --port $mmp > "$O/mm.log" 2>&1 < /dev/null & mm=$!
sleep 2
side() { # side NAME CODE NPPORT SCRIPT BACKSCRIPT LINGER [env...]
  local s; s=$(echo $1 | tr AB ab)
  local n=$1 code=$2 np=$3 sc=$4 back=$5 linger=$6; shift 6
  ( cd "$repo/rust" && env "$@" MELEE_WINDOW_TITLE="${TITLE_PREFIX:-looks chat agent}: $n" MELEE_RETAIL_FIRST=1 MELEE_CARD=0 MELEE_PAD_SCRIPT="$sc" \
    MELEE_SLIPPI_SET_PAD_SCRIPT_G2="$back" MELEE_SLIPPI_SET_GAMES=3 MELEE_SLIPPI_SET_MAX_FRAMES=1500 \
    MELEE_SLIPPI_TEST_STOCKS=1 MELEE_SLIPPI_TEST_LINGER_MS=$linger \
    MELEE_SLIPPI_MM_URL="ws://127.0.0.1:$mmp/v1/queue" MELEE_SLIPPI_NP_PORT=$np MELEE_SLIPPI_TEST_CODE="$code" \
    MELEE_SLIPPI_NP_OUT="$O/$s.csv" MELEE_SLIPPI_NP_MAX_SECONDS=300 MELEE_SLIPPI_NP_PADGEN=7 \
    timeout 420 "$B" play --skip-intro --max-frames 4800 --slippi-menus on >> "$O/$s-menu.log" 2>&1 < /dev/null )
}
side A "AAAA#001" $((mmp + 100)) "$M/slippi_online_unranked_css_1start.txt" "$M/slippi_back_a_chat.txt" 5000 MELEE_SLIPPI_TEST_LOCK_HOLD_MS=8000 & pa=$!
sleep 1
side B "BBBB#002" $((mmp + 101)) "$M/slippi_online_b_unranked_css_1start.txt" "$M/slippi_back_b_looks.txt" 1500 & pb=$!
wait $pa; ra=$?; wait $pb; rb=$?
kill $mm 2>/dev/null; wait $mm 2>/dev/null
fail=0; bad() { echo "FAIL: $*"; fail=1; }
for s in a b; do echo "== $s"; grep -E "online css: (chat|entered|rematch)|^looks:|chat: controller|back to the select for game|match over at game frame|HARD desyncs|crash report|panicked|access violation|SIGSEGV" "$O/$s-menu.log" | sed 's/^/  /'; done
echo "exit: a $ra, b $rb"
[ $ra = 0 ] || bad "a: exit $ra (a crash or a hang)"
[ $rb = 0 ] || bad "b: exit $rb (a crash or a hang)"
for s in a b; do
  L="$O/$s-menu.log"
  grep -qiE "crash report|panicked|access violation|SIGSEGV" "$L" && bad "$s: crashed (log)"
  n=$(grep -c "match over at game frame" "$L"); [ "$n" -ge 2 ] || bad "$s: $n matches (want 2)"
  grep -q "back to the select for game 3" "$L" || bad "$s: not back on the select for game 3"
done
LB="$O/b-menu.log"; LA="$O/a-menu.log"
o=$(grep -n "^looks: open door" "$LB" | head -1 | cut -d: -f1)
c=$(grep -n "^looks: closed" "$LB" | head -1 | cut -d: -f1)
if [ -z "$o" ] || [ -z "$c" ] || [ "$c" -le "$o" ]; then bad "b: the list did not open and close on the online select (open line ${o:-none}, close ${c:-none})"; else
  win=$(sed -n "${o},${c}p" "$LB")
  echo "$win" | grep -q "online css: chat: window open" && bad "b: a quick chat window opened with the list open"
  echo "$win" | grep -q "online css: chat: send" && bad "b: quick chat sent with the list open"
  echo "$win" | grep -q "chat: controller [0-9] keyboard opened" && bad "b: the chat keyboard opened with the list open"
  # A's message, shown on B while B's list was open (or just after: one bubble a frame)
  na=$(sed -n "${o},\$p" "$LB" | grep -c "online css: chat: bubble row [0-9]*: player [0-9] message 0x88")
  echo "b: A's 0x88 bubbles from the list's open on: $na; inside the open window: $(echo "$win" | grep -c 'message 0x88')"
  [ "$na" -ge 1 ] || bad "b: A's quick chat did not reach B while its list was open"
  after=$(sed -n "${c},\$p" "$LB")
  sid=$(echo "$after" | grep -m1 -o "online css: chat: send 0x[0-9a-f]*" | grep -o "0x[0-9a-f]*")
  [ -n "$sid" ] || bad "b: quick chat did not send after the list closed"
  # (no positive control for the keyboard: on this harness the controller chat keyboard is never offered, the peer
  # "has not said it takes chat"; its guard is the same looks::port_busy, unit tested per port)
  grep -q "chat: controller [0-9] keyboard opened" "$LB" && echo "b: note: the keyboard was offered on this run"
  if [ -n "$sid" ]; then grep -q "online css: chat: bubble row [0-9]*: player [0-9] message $sid" "$LA" || bad "a: B's message $sid after the close not shown"; echo "b: sent $sid after the close"; fi
fi
grep -q "online css: chat: send 0x88" "$LA" || bad "a: its quick chat 0x88 not sent"
if grep -hE "HARD desyncs" "$LA" "$LB" | grep -qvE " 0 HARD desyncs"; then bad "a desync"; fi
grep -hE "HARD desyncs" "$LA" "$LB" | sed 's/^/  /'
if [ $fail = 0 ]; then echo "PASS"; exit 0; else echo "FAIL"; exit 1; fi
