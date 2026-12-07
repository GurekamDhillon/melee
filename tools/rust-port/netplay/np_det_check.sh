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
# the headless pairs (rv32): `melee netplay` (native) and `melee slippi-netplay` with a script pressing from its first
# frame (MELEE_PAD_SCRIPT through the scenario script, both ports), delay 2 and delay 0: exit 0, host = guest final
# hashes, the script's first frame on online frame delay + 1 on both sides, no session / transport desync
# (NP_DET_HEADLESS=0 skips them)
if [ "${NP_DET_HEADLESS:-1}" != 0 ]; then
  export MELEE_PAD_SCRIPT="$here/np_press_early.txt" MELEE_PAD_CHANNELS=01
  for kind in netplay slippi-netplay; do
    for d in 2 0; do
      n="hl-$kind-d$d"; p=$((51300 + RANDOM % 150)); q=$((p + 150))
      if [ $kind = netplay ]; then
        timeout 300 "$exe" netplay --host --port $p --delay $d --frames 600 --max-seconds 200 --out "$out/$n-host.csv" >"$out/$n-host.log" 2>&1 &
        h=$!; sleep 1
        timeout 300 "$exe" netplay --join "127.0.0.1:$p" --frames 600 --max-seconds 200 --out "$out/$n-guest.csv" >"$out/$n-guest.log" 2>&1
      else
        timeout 300 "$exe" slippi-netplay --host --port $p --peer "127.0.0.1:$q" --delay $d --frames 600 --max-seconds 200 --out "$out/$n-host.csv" >"$out/$n-host.log" 2>&1 &
        h=$!; sleep 1
        timeout 300 "$exe" slippi-netplay --join --port $q --peer "127.0.0.1:$p" --delay $d --frames 600 --max-seconds 200 --out "$out/$n-guest.csv" >"$out/$n-guest.log" 2>&1
      fi
      rg=$?; wait $h; rh=$?
      c=$(join -t, <(tail -n +2 "$out/$n-host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/$n-guest.csv" | sort -t, -k1,1) | wc -l)
      dd=$(join -t, <(tail -n +2 "$out/$n-host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/$n-guest.csv" | sort -t, -k1,1) | awk -F, '$2!=$3' | wc -l)
      fh=$(grep -o "script's first frame goes to online frame [0-9-]*" "$out/$n-host.log" | head -1 | awk '{print $NF}')
      fg=$(grep -o "script's first frame goes to online frame [0-9-]*" "$out/$n-guest.log" | head -1 | awk '{print $NF}')
      bad=$(grep -hE "session desyncs [1-9]|transport desyncs [1-9]|[1-9][0-9]* HARD desyncs|[1-9][0-9]* soft," "$out/$n-host.log" "$out/$n-guest.log" | wc -l)
      echo "$n: exit $rh/$rg, $c frames in both, $dd different, script's first frame at online ${fh:-none}/${fg:-none} (want $((d + 1))), $bad desync lines"
      [ $rh -eq 0 ] && [ $rg -eq 0 ] && [ "$dd" -eq 0 ] && [ "$c" -gt 500 ] && [ "$fh" = $((d + 1)) ] && [ "$fg" = $((d + 1)) ] && [ "$bad" -eq 0 ] || { echo "FAIL $n"; fail=1; }
    done
  done
fi
exit $fail
