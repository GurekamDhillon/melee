#!/bin/bash
export MELEE_WINDOW_HIDDEN=${MELEE_WINDOW_HIDDEN:-1}  # agents' game windows are invisible (MELEE_WINDOW_HIDDEN=0 shows them)
# Own online replays play back exactly (gate): six loopback online matches (two engine peers over the Slippi protocol,
# headless, 40 ms each way so the session rolls back, scripted pads) on Battlefield, Final Destination, Fountain of
# Dreams, Yoshi's Story, Dream Land and Pokemon Stadium. Each peer records its .slp live (fake test identities), then
# own_slp_check.py checks both files against what Slippi Dolphin records and the engine's playback of them against the
# live match's checksums. usage: own_slp_check.sh OUTDIR [BASEPORT [bf fd fod ys dl ps]]   (EXE: the melee.exe to test)
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; repo="$(cd "$here/../../.." && pwd)"
ws="${GW_WORKSPACE:-E:/Projects/Melee Workspace}"; [ -f "$ws/.env" ] && { set -a; . "$ws/.env"; set +a; }
B="${EXE:-$repo/build/cargo/${PROFILE:-$([ -n "${RELEASE:-}" ] && echo release || echo fast)}/melee.exe}"
O=$1; P=${2:-$((20000 + RANDOM % 10000 * 2))}; shift; shift; cases=" ${*:-bf fd fod ys dl ps} "; mkdir -p "$O"   # a random base (20000-39999, below Windows' dynamic range): a fixed one met other runs' ports
[ -n "${GW_ISO_VANILLA:-}" ] || { echo "own-slp: no disc (GW_ISO_VANILLA)"; exit 2; }
export MELEE_VOLUME=0 MELEE_WINDOW_UNFOCUSED=1 MELEE_PAD_IGNORE_ADAPTER=1 MELEE_INPUT=n
ids="Tester One|TST#123,Tester Two|FAK#456"   # fake identities only
rc=0
frames=${OWN_SLP_FRAMES:-900}
# one match: both peers on fresh ports; 0 when both ran the whole match (their logs' final checksums reach the scripted
# length), else the reason on stdout. A match cut short is a setup problem (a port another process holds, a peer that
# timed out under load), not a replay fault: it is said so and run once more on other ports, never compared.
pair() { # pair DIR STAGE HOSTCHAR GUESTCHAR SEED
  local d=$1 n; n=$(basename "$1"); rm -f "$d"/h.* "$d"/g.*
  local common=(slippi-netplay --stage $2 --lag-ms 40 --padgen $5 --frames $frames --slp-ids "$ids")
  MELEE_WINDOW_TITLE="own-slp:$n:host" "$B" "${common[@]}" --host --port $P --peer 127.0.0.1:$((P+1)) --char $3 --out "$d/h.csv" --slp "$d/h.slp" > "$d/h.log" 2>&1 < /dev/null &
  local hp=$!
  MELEE_WINDOW_TITLE="own-slp:$n:guest" "$B" "${common[@]}" --join --port $((P+1)) --peer 127.0.0.1:$P --char $4 --out "$d/g.csv" --slp "$d/g.slp" > "$d/g.log" 2>&1 < /dev/null; wait $hp
  local w last
  for w in h g; do
    last=$(grep -aoE "final checksums \(online frames [0-9]+\.\.[0-9]+\)" "$d/$w.log" | grep -oE "[0-9]+\)$" | tr -d ')')
    if [ -z "$last" ] || [ "$last" -lt "$frames" ] || [ ! -s "$d/$w.slp" ]; then
      echo "$w: the match stopped at online frame ${last:-none} of $frames: $(grep -avE '^engine:|^AllA|^OSReport|^ \[' "$d/$w.log" | tail -n 2 | tr '
' ' ' | cut -c1-300)"
      return 1
    fi
  done
}
# name stage host-char guest-char padgen-seed (BF FD FoD YS DL PS; Ice Climbers, Luigi, Peach, Game & Watch, Falco, Fox, Marth, Pikachu)
while read -r n st ch cg seed; do
  [[ $cases == *" $n "* ]] || continue
  d="$O/$n"; mkdir -p "$d"
  why=$(pair "$d" $st $ch $cg $seed); ok=$?; P=$((P+2))
  if [ $ok != 0 ]; then
    echo "own-slp $n: SETUP: $why; running it again on other ports"
    why=$(pair "$d" $st $ch $cg $seed); ok=$?; P=$((P+2))
    if [ $ok != 0 ]; then echo "own-slp $n: FAIL (setup, twice): $why"; rc=1; continue; fi
  fi
  for w in h g; do
    extra=(); [ $w = h ] && extra=(--slippi-checksum-out "$d/h.slc")
    MELEE_WINDOW_TITLE="own-slp:$n:play-$w" "$B" slpcheck --slp "$d/$w.slp" --iso "$GW_ISO_VANILLA" "${extra[@]}" > "$d/$w.slpcheck" 2>&1 &
  done
  wait
  python -I "$here/slp_agree.py" "$d/h.slp" "$d/g.slp" > "$d/agree.txt" 2>&1 || { echo "own-slp $n: FAIL: the peers' files disagree"; tail -n 1 "$d/agree.txt"; rc=1; }
  OWN_SLP_FRAMES=$frames python -I "$here/own_slp_check.py" "$d" || rc=1
done <<'CASES'
bf 31 14 7 11
fd 32 12 3 12
fod 2 14 20 13
ys 8 7 12 14
dl 28 2 14 15
ps 3 3 9 16
CASES
echo "own-slp: $([ $rc = 0 ] && echo PASS || echo FAIL)"
exit $rc
