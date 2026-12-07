#!/bin/bash
export MELEE_WINDOW_HIDDEN=${MELEE_WINDOW_HIDDEN:-1}  # agents' game windows are invisible
# Scripted loopback `--netplay` matches play the same game whatever the timing and the GX decode path (rv25): a pad
# script feeds the match by game frame (RbSession::frame_input), so ticks that run no new frame (time-sync waits) or
# two (catch-up) no longer move the inputs. Two pairs on the same scripts and seed, one headless (GX decoded in the
# tick) and one windowed in a hidden window (rollback run: GX decoded on its thread, presented by ticket), must give the
# same per-frame final hashes, host and guest alike.
#   bash tools/rust-port/netplay/np_det_check.sh EXE OUTDIR      (needs GW_ISO_VANILLA; loopback only)
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exe=$1; out=$2; mkdir -p "$out"
export MELEE_VOLUME=3 MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_UNFOCUSED=1 MELEE_INPUT=n
run() {
  local name=$1; shift
  local port=$((51600 + RANDOM % 300))
  local common=(play --iso "$GW_ISO_VANILLA" --time-secs 20 --np-lag-ms 30 --np-loss-pct 1 --max-frames 2400 "$@")
  MELEE_WINDOW_TITLE="np det: $name host" MELEE_PAD_SCRIPT="$here/np_fight.txt" "$exe" "${common[@]}" \
    --netplay host --np-bind 127.0.0.1 --np-port $port --match fox,2 --np-seed 4242 --np-hash-out "$out/$name-host.csv" >"$out/$name-host.log" 2>&1 &
  local h=$!
  sleep 1
  MELEE_WINDOW_TITLE="np det: $name guest" MELEE_PAD_SCRIPT="$here/np_fight2.txt" "$exe" "${common[@]}" \
    --netplay join "127.0.0.1:$port" --np-bind 127.0.0.1 --match falco --np-hash-out "$out/$name-guest.csv" >"$out/$name-guest.log" 2>&1
  local rg=$?
  wait $h; local rh=$?
  [ $rh -eq 0 ] && [ $rg -eq 0 ] || { echo "FAIL $name: exit host $rh guest $rg"; return 1; }
}
fail=0
run headless --headless --no-audio || fail=1
run windowed || fail=1
grep -q "GX decode on its thread" "$out/windowed-host.log" || { echo "FAIL windowed: the GX decode did not run on its thread"; fail=1; }
# the feed starts with the match (rv29 H2: installed a tick late, the script's first frame was lost)
for f in headless-host headless-guest windowed-host windowed-guest; do
  grep -q "pad script feeds the match by game frame from the match start" "$out/$f.log" || { echo "FAIL $f: the script feed did not start with the match"; fail=1; }
  ! grep -q "ERROR the pad script was asked" "$out/$f.log" || { echo "FAIL $f: the script was asked for a frame twice or out of order"; fail=1; }
done
# the runs stop at --max-frames (render ticks), so each finalises as many frames as its timing allowed: compare the
# frames both finalised
for f in headless-guest windowed-host windowed-guest; do
  c=$(join -t, <(tail -n +2 "$out/headless-host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/$f.csv" | sort -t, -k1,1) | wc -l)
  d=$(join -t, <(tail -n +2 "$out/headless-host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/$f.csv" | sort -t, -k1,1) | awk -F, '$2!=$3' | wc -l)
  echo "headless-host vs $f: $c frames in both, $d with different hashes"
  [ "$d" -eq 0 ] && [ "$c" -gt 1000 ] || { echo "FAIL $f"; fail=1; }
done
exit $fail
