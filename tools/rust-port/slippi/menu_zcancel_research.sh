#!/bin/bash
# Z cancels a search, then Start searches again at once (Nov 29 reviews: the cancelled search's thread stayed queued
# on the service, held the netplay port and later released the new search's port hold). Two of our builds through
# mock_mm (which drops a closed connection's ticket, as Slippi's service does), loopback only, hidden, test identities
# (AAAA#001 / BBBB#002; no account, no user.json, no real server). A queues alone, presses Z after 2 s, Start 3 frames
# later (taken only once the old search has ended) and again 1 s later; B queues ~12 s after A starts. Pass: A's first
# ticket leaves the queue right after its Z, A joins again, and A's second search pairs with B (both lock in) on the
# same netplay port with no bind error.
# usage: menu_zcancel_research.sh OUTDIR [--mm-port P]
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; repo="$(cd "$here/../../.." && pwd)"
ws="${GW_WORKSPACE:-E:/Projects/Melee Workspace}"; set -a; . "$ws/.env" >/dev/null 2>&1; set +a
B="${EXE:-$repo/build/cargo/${PROFILE:-fast}/melee.exe}"; O=$1; shift; mkdir -p "$O"
mmp=43390
while [ $# -gt 0 ]; do case "$1" in --mm-port) mmp=$2; shift ;; esac; shift; done
export MELEE_INPUT=n MELEE_VOLUME=3 MELEE_WINDOW_HIDDEN=1 MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_UNFOCUSED=1 MELEE_KEYBOARD=0
M="$repo/tools/rust-port/menus"
rm -f "$O"/*.log
python -I "$here/mock_mm.py" --port $mmp > "$O/mm.log" 2>&1 < /dev/null & mm=$!
sleep 2
side() { # side NAME CODE NPPORT SCRIPT FRAMES
  local s; s=$(echo $1 | tr AB ab)
  ( cd "$repo/rust" && env MELEE_WINDOW_TITLE="${TITLE_PREFIX:-zcancel agent}: $1 Z then Start" MELEE_RETAIL_FIRST=1 MELEE_CARD=0 MELEE_PAD_SCRIPT="$4" \
    MELEE_SLIPPI_MM_URL="ws://127.0.0.1:$mmp/v1/queue" MELEE_SLIPPI_NP_PORT=$3 MELEE_SLIPPI_TEST_CODE="$2" MELEE_SLIPPI_NP_MAX_SECONDS=120 \
    timeout 300 "$B" play --skip-intro --max-frames $5 --slippi-menus on >> "$O/$s-menu.log" 2>&1 < /dev/null )
}
side A "AAAA#001" $((mmp + 100)) "$M/slippi_zcancel_research_a.txt" 2400 & pa=$!
sleep 12
side B "BBBB#002" $((mmp + 101)) "$M/slippi_online_b_unranked_css_1start.txt" 1500 & pb=$!
wait $pa $pb
kill $mm 2>/dev/null; wait $mm 2>/dev/null
grep -hE "join from|left the queue|pairing|client closed" "$O/mm.log" | sed -E 's/keys \[.*//'
echo "== a"; grep -E "online (css|search)|slippi: netplay port|os error" "$O/a-menu.log" | grep -v "panel: connection" | sed 's/^/  /'
fail=0; bad() { echo "FAIL: $*"; fail=1; }
grep -q "online css: Z: cancelling" "$O/a-menu.log" || bad "A: no Z cancel (the scenario did not happen)"
grep -q "online search: cancelled (1 of 1 searches ended" "$O/a-menu.log" || bad "A: the cancelled search was not seen to end"
n=$(grep -c "join from AAAA#001" "$O/mm.log"); [ "$n" -eq 2 ] || bad "A: $n joins (want 2: the search, then the search again)"
n=$(grep -c "left the queue: AAAA#001" "$O/mm.log"); [ "$n" -ge 1 ] || bad "A: the first ticket never left the queue"
# the old ticket left before the second join
l=$(grep -n "left the queue: AAAA#001" "$O/mm.log" | head -1 | cut -d: -f1); j=$(grep -n "join from AAAA#001" "$O/mm.log" | sed -n 2p | cut -d: -f1)
[ -n "$l" ] && [ -n "$j" ] && [ "$l" -lt "$j" ] || bad "A: the first ticket was still queued at the second join"
grep -q "pairing" "$O/mm.log" || bad "no pairing"
grep -q "online css: session: paired with" "$O/a-menu.log" || bad "A: the second search did not pair"
grep -q "online css: session: both locked in" "$O/a-menu.log" || bad "A: not both locked in"
grep -qE "port .* busy|os error 10048|bind: " "$O/a-menu.log" && bad "A: a netplay port bind failed"
if [ $fail = 0 ]; then echo "PASS"; exit 0; else echo "FAIL"; exit 1; fi
