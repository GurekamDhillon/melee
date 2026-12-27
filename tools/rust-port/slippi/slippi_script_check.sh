#!/bin/bash
export MELEE_WINDOW_HIDDEN=${MELEE_WINDOW_HIDDEN:-1}  # agents' game windows are invisible
# Scripted Slippi-wire matches on loopback play the same game every run, feed the script from the match's first input
# frame (rv30) and keep a lower-delay peer's first pads (rv31). Direct loopback pairs (no matchmaking server, never a
# real one), MELEE_PAD_SCRIPT both sides, a fixed rng offset (MELEE_SLIPPI_TEST_RNG_OFFSET, loopback only), 600 frames:
#   d2: delay 2 both, async GX and GX in the tick; d0: delay 0 both;
#   asym: delay 0 vs 2 and 2 vs 4, a script pressing from its first frame on the lower-delay side.
# Each pair: host = guest per-frame checksums, 0 desyncs, on each peer the script's first frame on online frame
# delay + 1 and every frame asked once in order (and the GX decode on its thread when MELEE_GX_SYNC is unset); the two
# delay-2 pairs the same checksums; the asymmetric pairs: the higher-delay peer saw the other's pressed pads arrive
# before its session opened, at least once over the two pairs (the case rv31 fixed).
# Each peer also logs the other's hello ("slippi: the peer runs our build", melee_net::slippi::OurHello).
# chat: a peer's quick chat on the first and the rematch online select (menu_quick_chat.sh).
#   bash tools/rust-port/slippi/slippi_script_check.sh EXE OUTDIR [d2 d0 asym chat]   (needs GW_ISO_VANILLA and a GPU; loopback only)
# The cases to run, default all (a case's two pairs run side by side); PORT: the first of the case's four UDP ports.
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exe=$1; out=$2; shift 2; cases=" ${*:-d2 d0 asym chat} "; P=${PORT:-$((52000 + RANDOM % 800))}; mkdir -p "$out"
export MELEE_VOLUME=0 MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_UNFOCUSED=1 MELEE_INPUT=n MELEE_SLIPPI_TEST_RNG_OFFSET=1234 MELEE_RB_OPEN_LOG=1
fail=0
count() { grep -c "$1" "$2" 2>/dev/null || true; }
pair() {  # name host_port host_delay guest_delay host_script [env...]
  local name=$1 hp=$2 gp=$(($2 + 1)) dh=$3 dg=$4 hs=$5; shift 5
  local c=(play --iso "$GW_ISO_VANILLA" --slippi-lag-ms 30 --slippi-loss-pct 1 --slippi-frames 600)
  env "$@" MELEE_WINDOW_TITLE="slippi script: $name host" MELEE_PAD_SCRIPT="$here/../netplay/$hs" timeout 300 "$exe" "${c[@]}" --slippi-delay "$dh" \
    --slippi-host --slippi-peer "127.0.0.1:$gp" --slippi-port $hp --slippi-char 14 --slippi-stage 2 --np-hash-out "$out/$name-host.csv" >"$out/$name-host.log" 2>&1 &
  local h=$!
  env "$@" ${GENV:-} MELEE_WINDOW_TITLE="slippi script: $name guest" MELEE_PAD_SCRIPT="$here/../netplay/np_fight2.txt" timeout 300 "$exe" "${c[@]}" --slippi-delay "$dg" \
    --slippi-peer "127.0.0.1:$hp" --slippi-port $gp --slippi-char 18 --np-hash-out "$out/$name-guest.csv" >"$out/$name-guest.log" 2>&1
  local rg=$?
  wait $h; local rh=$?
  local cm=$(join -t, <(tail -n +2 "$out/$name-host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/$name-guest.csv" | sort -t, -k1,1) | wc -l)
  local d=$(join -t, <(tail -n +2 "$out/$name-host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/$name-guest.csv" | sort -t, -k1,1) | awk -F, '$2!=$3' | wc -l)
  local ok=1 note=""
  [ $rh -eq 0 ] && [ $rg -eq 0 ] && [ "$d" -eq 0 ] && [ "$cm" -gt 500 ] || ok=0
  for side in host guest; do
    local L="$out/$name-$side.log" want=$([ $side = host ] && echo $((dh + 1)) || echo $((dg + 1)))
    local first=$(grep -o "pad script's first frame goes to online frame [0-9-]*" "$L" | head -1 | awk '{print $NF}')
    local errs=$(count "ERROR the pad script was asked" "$L")
    local hard=$(grep -o "[0-9]* soft, [0-9]* HARD desyncs" "$L" | tail -1)
    local pre=$(grep -o "([0-9]* not neutral)" "$L" | head -1 | tr -dc 0-9)
    note="$note $side: first ${first:-none} (want $want), $errs repeated asks, ${hard:-no desync line}, pressed pads before the open ${pre:-0};"
    [ "$first" = "$want" ] && [ "$errs" -eq 0 ] && [ "${hard%%,*}" = "0 soft" ] && echo "$hard" | grep -q "0 HARD" || ok=0
    if [ -z "${MELEE_GX_SYNC:-}" ] && ! echo "$*" | grep -q MELEE_GX_SYNC=1; then grep -q "GX decode on its thread" "$L" || { ok=0; note="$note $side: GX decode NOT on its thread;"; }; fi
    # each side saw the other's hello (0xDE, MSG_OUR_HELLO): our builds know each other
    grep -q "slippi: the peer runs our build (protocol v" "$L" || { ok=0; note="$note $side: NO peer hello line;"; }
  done
  echo "$name (delay $dh vs $dg): exit $rh/$rg, $cm frames in both, $d different;$note"
  [ $ok = 1 ] || { echo "FAIL $name"; return 1; }
}
if [[ $cases == *" d2 "* ]]; then
pair d2-async $P 2 2 np_fight.txt & a=$!
pair d2-sync $((P + 2)) 2 2 np_fight.txt MELEE_GX_SYNC=1 || fail=1
wait $a || fail=1
c=$(join -t, <(tail -n +2 "$out/d2-async-host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/d2-sync-host.csv" | sort -t, -k1,1) | wc -l)
d=$(join -t, <(tail -n +2 "$out/d2-async-host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/d2-sync-host.csv" | sort -t, -k1,1) | awk -F, '$2!=$3' | wc -l)
echo "d2 async vs d2 in the tick: $c frames in both, $d different"
[ "$d" -eq 0 ] && [ "$c" -gt 500 ] || { echo "FAIL d2 async vs sync"; fail=1; }
fi
if [[ $cases == *" d0 "* ]]; then pair d0-async $P 0 0 np_fight.txt || fail=1; fi
if [[ $cases == *" asym "* ]]; then
  # the higher-delay guest's first match tick waits, so the host's first pads are in before its open
  GENV=MELEE_SLIPPI_TEST_OPEN_HOLD_MS=800 pair d0v2 $P 0 2 np_press_early.txt & a=$!
  GENV=MELEE_SLIPPI_TEST_OPEN_HOLD_MS=800 pair d2v4 $((P + 2)) 2 4 np_press_early.txt || fail=1
  wait $a || fail=1
  early=$(grep -l "([1-9][0-9]* not neutral)" "$out"/d0v2-*.log "$out"/d2v4-*.log | wc -l)
  echo "asymmetric pairs: $early peer(s) had the lower-delay side's pressed pads arrive before the open"
  [ $early -gt 0 ] || { echo "FAIL asymmetric: the early-press case did not happen"; fail=1; }
fi
# a peer's quick chat on the online select (menu_quick_chat.sh; owner crash Dec 12, the first bubble faulted in its
# draw): an opponent's 0x88 on game 1's select and on the rematch select after the in-memory link handoff, both shown
# on both sides, both games played, no crash (needs the loopback test hooks, so not a real-net exe)
if [[ $cases == *" chat "* ]]; then
  if grep -aq MELEE_SLIPPI_TEST_LOCK_HOLD_MS "$exe"; then
    EXE="$exe" bash "$here/menu_quick_chat.sh" "$out/chat" --mm-port $P > "$out/chat.log" 2>&1; rc=$?
    grep -E "0x88 bubbles|^FAIL|^PASS" "$out/chat.log" | sed 's/^/quick chat: /'
    [ $rc = 0 ] || { echo "FAIL quick chat on the online select (see $out/chat.log)"; fail=1; }
  else
    echo "quick chat: skipped (a real-net exe: no loopback test hooks)"
  fi
fi
exit $fail
