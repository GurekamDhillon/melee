#!/bin/bash
export MELEE_WINDOW_HIDDEN=${MELEE_WINDOW_HIDDEN:-1}  # agents' game windows are invisible
# Scripted loopback `--netplay` matches play the same game whatever the timing and the GX decode path (rv25): a pad
# script feeds the match by game frame (RbSession::frame_input), so ticks that run no new frame (time-sync waits) or
# two (catch-up) no longer move the inputs. Two pairs on the same scripts and seed, one headless (GX decoded in the
# tick) and one windowed in a hidden window (rollback run: GX decoded on its thread, presented by ticket), must give the
# same per-frame final hashes, host and guest alike.
#   bash tools/rust-port/netplay/np_det_check.sh EXE OUTDIR [CASE...]   (needs GW_ISO_VANILLA; loopback only)
# CASE: play (the two pairs, side by side) or an hl-* pair of the end; default all. PORT: the first of the case's two UDP ports.
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exe=$1; out=$2; shift 2; mkdir -p "$out"
cases=" ${*:-play hl-netplay-d2 hl-netplay-d0 hl-slippi-d2 hl-slippi-d0 hl-slippi-d0v2 hl-slippi-d2v4} "
P=${PORT:-$((51300 + RANDOM % 600))}
export MELEE_VOLUME=0 MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_UNFOCUSED=1 MELEE_INPUT=n
run() {
  local name=$1 port=$2; shift 2
  local common=(play --iso "$GW_ISO_VANILLA" --time-secs 20 --np-lag-ms 30 --np-loss-pct 1 --max-frames 2400 "$@")
  MELEE_WINDOW_TITLE="np det: $name host" MELEE_PAD_SCRIPT="$here/np_fight.txt" "$exe" "${common[@]}" \
    --netplay host --np-bind 127.0.0.1 --np-port $port --match fox,2 --np-seed 4242 --np-hash-out "$out/$name-host.csv" >"$out/$name-host.log" 2>&1 &
  local h=$!
  sleep 1
  MELEE_WINDOW_TITLE="np det: $name guest" MELEE_PAD_SCRIPT="$here/np_fight2.txt" "$exe" "${common[@]}" \
    --netplay join "127.0.0.1:$port" --np-bind 127.0.0.1 --match falco --np-hash-out "$out/$name-guest.csv" >"$out/$name-guest.log" 2>&1
  local rg=$?
  wait $h; local rh=$?
  # Each side stops at its own --max-frames, mid-match, and its Net sends QUIT as it closes. The pair runs within a
  # tick of each other, so the side that is one tick short can take that QUIT first and end with "peer quit", exit 1
  # (Dec 7, Windows desktop: about half the windowed runs, swapchain or offscreen alike). That is the run's end, not a
  # failure: accept it when it is that side's only failure and the peer did stop at its own cap. The hash comparison
  # below still needs > 1000 shared frames with equal hashes.
  capped() { # RC THIS_LOG PEER_LOG
    [ "$1" -eq 0 ] && return 0
    [ "$1" -eq 1 ] && [ "$(grep -c '^play: failed: ' "$2")" -eq 1 ] && grep -q '^play: failed: connection lost: peer quit' "$2" \
      && grep -q '^play: max frames reached' "$3" && echo "note $name: $(basename "$2" .log) ended on the peer's QUIT at the peer's --max-frames cap (accepted)"
  }
  capped $rh "$out/$name-host.log" "$out/$name-guest.log" && capped $rg "$out/$name-guest.log" "$out/$name-host.log" \
    || { echo "FAIL $name: exit host $rh guest $rg"; return 1; }
}
fail=0
if [[ $cases == *" play "* ]]; then
run headless $P --headless --no-audio & h=$!
run windowed $((P + 1)) || fail=1
wait $h || fail=1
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
fi
# the headless pairs (rv32, rv36): `melee netplay` (native) and `melee slippi-netplay` with a script pressing from its
# first frame (MELEE_PAD_SCRIPT through the scenario script, both ports): exit 0, host = guest final hashes, no session /
# transport / Slippi desync, and on each side the pads it actually submitted: the first non-neutral one on online frame
# delay + 1, held for exactly the script's first segment (index 0 starts on delay + 1: no frame repeated or skipped).
# Native: delay 2 and 0 (the guest takes the host's). Slippi: 2/2, 0/0 and asymmetric 0 vs 2 and 2 vs 4 with lag and
# loss.
if [[ $cases == *" hl-"* ]]; then
  scr="$here/np_press_early.txt"
  export MELEE_PAD_SCRIPT="$scr" MELEE_PAD_CHANNELS=01
  # the script's first segment: its length and buttons (hex, as the log prints them)
  seg0=$(grep -v '^[[:space:]]*#' "$scr" | awk 'NF { printf "%s %04X", $1, strtonum("0x" $2); exit }')
  # side LOG: the first pad's online frame, how long it is held and its buttons, from the log
  side() {
    local f b r
    f=$(grep -o "script's first frame goes to online frame [0-9-]* (buttons [0-9A-F]*)" "$1" | head -1)
    b=$(printf '%s' "$f" | grep -o 'buttons [0-9A-F]*' | awk '{print $2}')
    f=$(printf '%s' "$f" | awk '{print $8}')
    r=$(grep -o "script's first pad is held on online frames [0-9-]*\.\.[0-9-]* ([0-9]* frames)" "$1" | head -1 | grep -o '([0-9]*' | tr -d '(')
    echo "${f:-none} ${r:-none} ${b:-none}"
  }
  hpair() { # NAME KIND HOST_DELAY GUEST_DELAY [extra args...]
    [[ $cases == *" $1 "* ]] || return 0
    local n=$1 kind=$2 hd=$3 gd=$4; shift 4
    local p=$P q=$((P + 1))
    if [ "$kind" = netplay ]; then
      timeout 300 "$exe" netplay --host --port $p --delay $hd --frames 600 --max-seconds 200 "$@" --out "$out/$n-host.csv" >"$out/$n-host.log" 2>&1 &
      local h=$!; sleep 1
      timeout 300 "$exe" netplay --join "127.0.0.1:$p" --frames 600 --max-seconds 200 "$@" --out "$out/$n-guest.csv" >"$out/$n-guest.log" 2>&1
    else
      timeout 300 "$exe" slippi-netplay --host --port $p --peer "127.0.0.1:$q" --delay $hd --frames 600 --max-seconds 200 "$@" --out "$out/$n-host.csv" >"$out/$n-host.log" 2>&1 &
      local h=$!; sleep 1
      timeout 300 "$exe" slippi-netplay --join --port $q --peer "127.0.0.1:$p" --delay $gd --frames 600 --max-seconds 200 "$@" --out "$out/$n-guest.csv" >"$out/$n-guest.log" 2>&1
    fi
    local rg=$? rh
    wait $h; rh=$?
    local j c dd bad sh sg
    j=$(join -t, <(tail -n +2 "$out/$n-host.csv" | sort -t, -k1,1) <(tail -n +2 "$out/$n-guest.csv" | sort -t, -k1,1))
    c=$(printf '%s\n' "$j" | grep -c ,)
    dd=$(printf '%s\n' "$j" | awk -F, 'NF==3 && $2!=$3' | wc -l)
    bad=$(grep -hE "session desyncs [1-9]|transport desyncs [1-9]|[1-9][0-9]* HARD desyncs|[1-9][0-9]* soft," "$out/$n-host.log" "$out/$n-guest.log" | wc -l)
    sh=$(side "$out/$n-host.log"); sg=$(side "$out/$n-guest.log")
    # Slippi wire: each side logs the other's hello (0xDE: our builds know each other)
    local hello=ok
    [ "$kind" = netplay ] || { grep -q "slippi: the peer runs our build (protocol v" "$out/$n-host.log" && grep -q "slippi: the peer runs our build (protocol v" "$out/$n-guest.log"; } || hello=MISSING
    echo "$n: exit $rh/$rg, $c frames in both, $dd different, $bad desync lines, peer hello $hello; first pad (online frame, frames held, buttons) host $sh (want $((hd + 1)) $seg0), guest $sg (want $((gd + 1)) $seg0)"
    [ $rh -eq 0 ] && [ $rg -eq 0 ] && [ "$dd" -eq 0 ] && [ "$c" -gt 500 ] && [ "$bad" -eq 0 ] \
      && [ "$sh" = "$((hd + 1)) $seg0" ] && [ "$sg" = "$((gd + 1)) $seg0" ] && [ $hello = ok ] || { echo "FAIL $n"; fail=1; }
  }
  hpair hl-netplay-d2 netplay 2 2
  hpair hl-netplay-d0 netplay 0 0
  hpair hl-slippi-d2 slippi-netplay 2 2
  hpair hl-slippi-d0 slippi-netplay 0 0
  hpair hl-slippi-d0v2 slippi-netplay 0 2 --lag-ms 30 --loss-pct 1
  hpair hl-slippi-d2v4 slippi-netplay 2 4 --lag-ms 30 --loss-pct 1
fi
exit $fail
