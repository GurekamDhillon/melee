#!/bin/bash
export MELEE_WINDOW_HIDDEN=${MELEE_WINDOW_HIDDEN:-1}  # agents' game windows are invisible
# Scripted Slippi-wire matches on loopback play the same game every run and feed the script from the match's first
# input frame (rv30: the first tick ran at online frame 0, the script's first frame was overwritten a tick later).
# Three direct loopback pairs (no matchmaking server, never a real one), MELEE_PAD_SCRIPT both sides, a fixed rng offset
# (MELEE_SLIPPI_TEST_RNG_OFFSET, loopback only), 600 frames each:
#   delay 2 with async GX, delay 2 with GX in the tick (MELEE_GX_SYNC=1), delay 0 with async GX.
# Each pair: host = guest per-frame checksums, the script's first frame on online frame delay + 1 and every frame asked
# once in order; the two delay-2 pairs: the same checksums.
#   bash tools/rust-port/slippi/slippi_script_check.sh EXE OUTDIR      (needs GW_ISO_VANILLA and a GPU; loopback only)
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exe=$1; out=$2; mkdir -p "$out"
export MELEE_VOLUME=3 MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_UNFOCUSED=1 MELEE_INPUT=n MELEE_SLIPPI_TEST_RNG_OFFSET=1234
fail=0
pair() {  # name delay [env...]
  local name=$1 delay=$2; shift 2
  local hp=$((52000 + RANDOM % 400)); local gp=$((hp + 400))
  local c=(play --iso "$GW_ISO_VANILLA" --slippi-lag-ms 30 --slippi-loss-pct 1 --slippi-frames 600 --slippi-delay "$delay")
  env "$@" MELEE_WINDOW_TITLE="slippi script: $name host" MELEE_PAD_SCRIPT="$here/../netplay/np_fight.txt" timeout 300 "$exe" "${c[@]}" \
    --slippi-host --slippi-peer "127.0.0.1:$gp" --slippi-port $hp --slippi-char 14 --slippi-stage 2 --np-hash-out "$out/$name-host.csv" >"$out/$name-host.log" 2>&1 &
  local h=$!
  env "$@" MELEE_WINDOW_TITLE="slippi script: $name guest" MELEE_PAD_SCRIPT="$here/../netplay/np_fight2.txt" timeout 300 "$exe" "${c[@]}" \
    --slippi-peer "127.0.0.1:$hp" --slippi-port $gp --slippi-char 18 --np-hash-out "$out/$name-guest.csv" >"$out/$name-guest.log" 2>&1
  local rg=$?
  wait $h; local rh=$?
  local cm=$(join -t, <(tail -n +2 "$out/$name-host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/$name-guest.csv" | sort -t, -k1,1) | wc -l)
  local d=$(join -t, <(tail -n +2 "$out/$name-host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/$name-guest.csv" | sort -t, -k1,1) | awk -F, '$2!=$3' | wc -l)
  local first=$(grep -ho "pad script's first frame goes to online frame [0-9-]*" "$out/$name-host.log" "$out/$name-guest.log" | awk '{print $NF}' | sort -u | tr '\n' ' ')
  local errs=$(grep -c "ERROR the pad script was asked" "$out/$name-host.log" "$out/$name-guest.log" | awk -F: '{s+=$2} END{print s+0}')
  echo "$name: exit $rh/$rg, $cm frames in both, $d different, script's first frame at online frame(s) ${first:-none}, $errs out-of-order asks"
  [ $rh -eq 0 ] && [ $rg -eq 0 ] && [ "$d" -eq 0 ] && [ "$cm" -gt 500 ] && [ "$first" = "$((delay + 1)) " ] && [ "$errs" -eq 0 ] || { echo "FAIL $name"; fail=1; }
}
pair d2-async 2
pair d2-sync 2 MELEE_GX_SYNC=1
c=$(join -t, <(tail -n +2 "$out/d2-async-host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/d2-sync-host.csv" | sort -t, -k1,1) | wc -l)
d=$(join -t, <(tail -n +2 "$out/d2-async-host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/d2-sync-host.csv" | sort -t, -k1,1) | awk -F, '$2!=$3' | wc -l)
echo "d2 async vs d2 in the tick: $c frames in both, $d different"
[ "$d" -eq 0 ] && [ "$c" -gt 500 ] || { echo "FAIL d2 async vs sync"; fail=1; }
[ "${SLIPPI_SCRIPT_D0:-1}" != 0 ] && pair d0-async 0
exit $fail
