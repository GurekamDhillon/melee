#!/bin/bash
# Own offline replays play back exactly (gate): a hidden CPU vs CPU match on Dream Land (Whispy's wind; his first wait
# is drawn on frame -123) is recorded by `melee play --headless --slp`, then played back two ways and checked against
# the file's own Post-Frame rows on every frame (positions, action, percent, stocks, ...):
#   - slpcheck (the oracle's seeds: nothing forced on an offline replay);
#   - slpcheck --play-seeds (the seeds `play --replay`, `golden --slp` and `clip` force each frame, slp_play::replay_frame).
# Both must match, and the two runs' per-frame neutral hashes (--nhv1-out) must be identical.
# The second path desynced on Dream Land before the fix (forcing the Game Start seed on frame -123 rewound the stage
# load's draws; our syn04 / syn09 CPU games at frames 605 / 758).
# usage: own_offline_slp_check.sh OUTDIR [mario-fox ics-zelda]   (EXE: the melee.exe to test)
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; repo="$(cd "$here/../../.." && pwd)"
ws="${GW_WORKSPACE:-E:/Projects/Melee Workspace}"; [ -f "$ws/.env" ] && { set -a; . "$ws/.env"; set +a; }
B="${EXE:-$repo/build/cargo/${PROFILE:-$([ -n "${RELEASE:-}" ] && echo release || echo fast)}/melee.exe}"
O=$1; shift; cases=" ${*:-mario-fox ics-zelda} "; mkdir -p "$O"
[ -n "${GW_ISO_VANILLA:-}" ] || { echo "own-offline-slp: no disc (GW_ISO_VANILLA)"; exit 2; }
export MELEE_WINDOW_HIDDEN=${MELEE_WINDOW_HIDDEN:-1} MELEE_VOLUME=0 MELEE_WINDOW_UNFOCUSED=1 MELEE_PAD_IGNORE_ADAPTER=1 MELEE_INPUT=n
rc=0
# name match time-secs (Dream Land N64 is stage 28; a 60 s match passes the first wind, from stage frame ~800)
while read -r n m secs; do
  [[ $cases == *" $n "* ]] || continue
  d="$O/$n"; mkdir -p "$d"; rm -f "$d"/*
  MELEE_WINDOW_TITLE="own-offline-slp:$n:rec" "$B" play --headless --iso "$GW_ISO_VANILLA" --match "$m" --time-secs "$secs" \
    --quit-at-results --slp "$d/rec.slp" > "$d/rec.log" 2>&1 < /dev/null
  if [ ! -s "$d/rec.slp" ]; then echo "FAIL $n: no recording ($(tail -n 2 "$d/rec.log" | tr '\n' ' ' | cut -c1-200))"; rc=1; continue; fi
  for mode in oracle play; do
    extra=(); [ $mode = play ] && extra=(--play-seeds)
    MELEE_WINDOW_TITLE="own-offline-slp:$n:$mode" "$B" slpcheck --iso "$GW_ISO_VANILLA" --slp "$d/rec.slp" "${extra[@]}" \
      --nhv1-out "$d/$mode.nh.csv" > "$d/$mode.log" 2>&1 < /dev/null
    line=$(grep -a '^SLPCHECK ' "$d/$mode.log" | tail -n 1)
    case "$line" in
      *" match "*) echo "ok   $n $mode: ${line#SLPCHECK }";;
      *) echo "FAIL $n $mode: ${line:-no SLPCHECK line} (see $d/$mode.log)"; rc=1;;
    esac
  done
  if [ -s "$d/oracle.nh.csv" ] && cmp -s "$d/oracle.nh.csv" "$d/play.nh.csv"; then
    echo "ok   $n: identical hashes ($(wc -l < "$d/play.nh.csv") frames)"
  else
    echo "FAIL $n: the two playbacks' hashes differ"; rc=1
  fi
done <<'EOF'
mario-fox mario/cpu9,fox/cpu9,28 60
ics-zelda ics/cpu9,zelda/cpu9,28 60
EOF
exit $rc
