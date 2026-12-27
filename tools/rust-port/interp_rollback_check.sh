#!/bin/bash
export MELEE_WINDOW_HIDDEN=${MELEE_WINDOW_HIDDEN:-1}  # agents' game windows are invisible
# Render interpolation (a shipped display setting) in rollback runs (rv25/rv26 H1/H2): the pose record pose_capture
# builds every rendered frame must stay off the snapshots' memory and must not leak. A hidden-window synctest
# (Fountain of Dreams, CPUs) and a loopback --netplay pair with MELEE_INTERP=1: no crash, 0 neutral mismatches / desyncs,
# and (GX in the tick) the system heap flat after warm-up. 06fa3580f aborts here (double free) in both GX modes.
# Interpolation keeps a rollback run's GX decode in the tick (play_net::rollback_gx_mode): every run must log "GX decode in
# the tick (render interpolation on)" and never "GX decode on its thread" (the thread's FIFO loss with pose capture).
#   bash tools/rust-port/interp_rollback_check.sh EXE OUTDIR [async sync pair]   (needs GW_ISO_VANILLA and a GPU; loopback only)
# The cases to run, default all; PORT is the pair's UDP port (gate.py runs the cases side by side).
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exe=$1; out=$2; shift 2; cases=" ${*:-async sync pair} "; mkdir -p "$out"
export MELEE_VOLUME=0 MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_UNFOCUSED=1 MELEE_INPUT=n MELEE_INTERP=1 MELEE_MEM_EVERY=300
max_kb=${INTERP_SYS_GROWTH_KB:-16384}
fail=0
# growth LOG: system heap KB at the last mem line minus at the first one from tick $warm on, picked by the line's tick
# (MELEE_MEM_EVERY also logs tick 0, so the second line is tick 300, still inside warm-up: the GX data cache fills
# 231 -> 265 entries between ticks 300 and 600, its 2048-byte blocks about +10 MB, +20 MB under machine load). "none" when
# the log has no such window of at least $span ticks (a run that stopped early fails the check, it does not pass it).
warm=600 span=900
growth() { grep -o "mem after .*(tick [0-9]*):.*system heap [0-9]* KB" "$1" | awk -v w=$warm -v s=$span '
  { t=-1; for(i=1;i<=NF;i++) { if($i=="(tick") { t=$(i+1); sub(/\)?:$/, "", t); t += 0 } if($i=="heap") v=$(i+1) }
    if(t>=w) { if(t0=="") { t0=t; v0=v } t1=t; v1=v } }
  END{ if(t0=="" || t1-t0<s) { print "none"; exit } printf "%+d KB over ticks %d..%d\n", v1-v0, t0, t1 }'; }
# in_tick LOG: the run decided the tick for interpolation and never started the decode thread
in_tick() { grep -q "GX decode in the tick (render interpolation on)" "$1" && ! grep -q "GX decode on its thread" "$1"; }
# the default (MELEE_GX_SYNC unset, which would be the thread without interpolation) and MELEE_GX_SYNC=1: no crash, 0
# neutral mismatches, GX in the tick, and in the second a flat system heap. The sync run goes 300 frames further so its
# last mem line is tick 1500: growth's window is ticks 600..1500 (900 ticks, as long as the old 300..1200 one).
# The first goes back 5 frames after each frame, for 15 s of the match; the long one 2, as its heap counts rendered frames.
for mode in async sync; do
  [[ $cases == *" $mode "* ]] || continue
  frames=900 depth=5 tmo=600; [ $mode = sync ] && frames=1800 depth=2 tmo=900
  env $([ $mode = sync ] && echo MELEE_GX_SYNC=1) MELEE_WINDOW_TITLE="interp check: synctest $mode" MELEE_PLAY_SYNCTEST=$depth \
    timeout $tmo "$exe" play --iso "$GW_ISO_VANILLA" --match fox/cpu9,falco/cpu9,2 --max-frames $frames >"$out/synctest-$mode.log" 2>&1
  rc=$?
  bad=$(grep -o "[0-9]* neutral mismatches" "$out/synctest-$mode.log" | tail -1 | cut -d' ' -f1)
  g=$(growth "$out/synctest-$mode.log")
  t=thread; in_tick "$out/synctest-$mode.log" && t=tick
  echo "synctest $([ $mode = async ] && echo default || echo MELEE_GX_SYNC=1) (interp on): exit $rc, ${bad:-?} neutral mismatches, GX decode in the $t, system heap ${g}"
  ok=1; [ $rc -eq 0 ] && [ "${bad:-1}" = 0 ] && [ $t = tick ] || ok=0
  # a heap that shrinks a little over the window is not a leak; only growth past max_kb (or no window) fails
  [ $mode = sync ] && { [ "$g" != none ] && [ "${g%% *}" -le "$max_kb" ] || ok=0; }
  [ $ok = 1 ] || { echo "FAIL synctest $mode with interpolation"; grep -m3 "panicked\|double free\|ERROR" "$out/synctest-$mode.log"; fail=1; }
done
[[ $cases == *" pair "* ]] || exit $fail
port=${PORT:-$((51600 + RANDOM % 300))}
common=(play --iso "$GW_ISO_VANILLA" --time-secs 20 --np-lag-ms 30 --np-loss-pct 1 --max-frames 2400)
MELEE_WINDOW_TITLE="interp check: host" MELEE_PAD_SCRIPT="$here/netplay/np_fight.txt" timeout 300 "$exe" "${common[@]}" --netplay host --np-bind 127.0.0.1 --np-port $port --match fox,2 --np-seed 4242 --np-hash-out "$out/host.csv" >"$out/host.log" 2>&1 &
h=$!
sleep 1
MELEE_WINDOW_TITLE="interp check: guest" MELEE_PAD_SCRIPT="$here/netplay/np_fight2.txt" timeout 300 "$exe" "${common[@]}" --netplay join "127.0.0.1:$port" --np-bind 127.0.0.1 --match falco --np-hash-out "$out/guest.csv" >"$out/guest.log" 2>&1
rg=$?
wait $h; rh=$?
# Each side stops at its own --max-frames, mid-match, and its Net sends QUIT as it closes; the pair runs within a tick
# of each other, so the side one tick short can take that QUIT first and end with "peer quit", exit 1 (np_det_check.sh
# 0ec21d9fe; here Dec 10, base 1616f9b04 and the early lane alike). That is the run's end, not a failure: accept it when
# it is that side's only failure and the peer stopped at its own cap. The hash comparison below still needs > 1000
# shared frames with equal hashes.
capped() { # RC THIS_LOG PEER_LOG
  [ "$1" -eq 1 ] && [ "$(grep -c '^play: failed: ' "$2")" -eq 1 ] && grep -q '^play: failed: connection lost: peer quit' "$2" \
    && grep -q '^play: max frames reached' "$3" && echo "note: $(basename "$2" .log) ended on the peer's QUIT at the peer's --max-frames cap (accepted)"
}
capped $rh "$out/host.log" "$out/guest.log" && rh=0
capped $rg "$out/guest.log" "$out/host.log" && rg=0
d=$(join -t, <(tail -n +2 "$out/host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/guest.csv" | sort -t, -k1,1) | awk -F, '$2!=$3' | wc -l)
c=$(join -t, <(tail -n +2 "$out/host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/guest.csv" | sort -t, -k1,1) | wc -l)
t=thread; in_tick "$out/host.log" && in_tick "$out/guest.log" && t=tick
echo "netplay pair (interp on): exit $rh/$rg, $c frames in both, $d with different hashes, GX decode in the $t"
[ $rh -eq 0 ] && [ $rg -eq 0 ] && [ "$d" -eq 0 ] && [ "$c" -gt 1000 ] && [ $t = tick ] || { echo "FAIL netplay with interpolation"; fail=1; }
exit $fail
