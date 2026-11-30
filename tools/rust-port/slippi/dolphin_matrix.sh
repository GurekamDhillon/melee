#!/bin/bash
# SPDX-License-Identifier: MIT
# The expanded Dolphin-peer matrix: dolphin_peer.sh sets from a cell list, at most 2 at a time, loopback only.
#   dolphin_matrix.sh OUTROOT --cells FILE [--parallel 2] [--only NAME,NAME]
#   dolphin_matrix.sh --gen chars|swaps|net|seed > FILE      the cell lists of the matrix's stages (below)
# A cell line (tab or space separated; # comments): NAME OURS THEIRS STAGE RTT JITTER LOSS DECIDER GAMES FRAMES MODE
# (DECIDER engine|dolphin: the decider is the first queued player, who gets port 1 from the mock, so it is also the port
# swap; MODE unranked|direct). OURS_ENV (env) passes MELEE_* settings to our side of every set (MELEE_SNAP_CHECK=1).
# EXE / DOLPHIN_DIR (env) as dolphin_peer.sh. Before each set it waits while the owner plays (any melee-slippi*.exe or
# "Slippi Dolphin.exe", or an owner-play hold on the build lock) and stops under 20 GB free.
# Output: OUTROOT/<NAME>/ per set (summary.txt) and OUTROOT/results.tsv (one ROW per set).
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ws="${GW_WORKSPACE:-E:/Projects/Melee Workspace}"
# the 26 characters (dolphin_drive.py CSS names; sheik through Slippi's Zelda/Sheik selector, Dolphin side only: our
# online select has no Sheik selector yet) and the 6 legal stages
CHARS=(drmario mario luigi bowser peach yoshi dk falcon ganon falco fox ness ics kirby samus zelda link ylink pichu pikachu jigglypuff mewtwo gnw marth roy)
STAGES=(0x20 0x1F 0x08 0x1C 0x02 0x03)   # FD, Battlefield, Yoshi's Story, Dream Land, Fountain of Dreams, Pokemon Stadium
if [ "${1:-}" = --gen ]; then
  case "${2:-}" in
    chars)  # every character on Dolphin's side once (26) and on ours at least once (25), stages and lag rotated
      theirs=("${CHARS[@]}" sheik); lags=("0 4" "60 10" "120 20")
      for i in "${!theirs[@]}"; do
        o=${CHARS[$(( (i + 7) % ${#CHARS[@]} ))]}; t=${theirs[$i]}; read -r r j <<< "${lags[$((i % 3))]}"
        printf "c%02d-%s-vs-%s\t%s\t%s\t%s\t%s\t%s\t0\t%s\t1\t1500\tunranked\n" $((i + 1)) "$o" "$t" "$o" "$t" "${STAGES[$((i % 6))]}" "$r" "$j" \
          "$([ $((i % 2)) = 0 ] && echo dolphin || echo engine)"
      done ;;
    swaps)  # each port both ways, Unranked and Direct
      for m in unranked direct; do for d in dolphin engine; do
        printf "s-%s-%s\tmarth\tsheik\t0x1F\t60\t10\t0\t%s\t2\t1500\t%s\n" "$m" "$d" "$d" "$m"
      done; done ;;
    net)  # packet loss 1-5 % with jitter, both deciders
      n=0; for l in 1 2 3 5; do for d in dolphin engine; do n=$((n + 1))
        c=(fox falco ics ylink peach luigi gnw pikachu); o=${c[$((n % 8))]}; t=${c[$(( (n + 3) % 8 ))]}
        printf "n%02d-loss%s-%s\t%s\t%s\t%s\t60\t20\t%s\t%s\t2\t1500\tunranked\n" $n "$l" "$d" "$o" "$t" "${STAGES[$((n % 6))]}" "$l" "$d"
      done; done ;;
    seed)  # Peach / Luigi / G&W on our side at 120 ms (their rolls mix the peer's byte: a forced deep resim when it
           # comes), and on Dolphin's side (its rolls mix our byte)
      n=0; for o in peach luigi gnw; do for t in peach luigi gnw; do n=$((n + 1))
        printf "r%02d-%s-vs-%s\t%s\t%s\t%s\t120\t20\t0\t%s\t1\t2400\tunranked\n" $n "$o" "$t" "$o" "$t" "${STAGES[$((n % 6))]}" \
          "$([ $((n % 2)) = 0 ] && echo engine || echo dolphin)"
      done; done ;;
    *) echo "dolphin_matrix: --gen chars|swaps|net|seed" >&2; exit 2 ;;
  esac
  exit 0
fi
R=$1; shift; mkdir -p "$R"; R="$(cd "$R" && pwd)"
cells=""; par=2; only=""
while [ $# -gt 0 ]; do
  case "$1" in
    --cells) cells=$2; shift ;; --parallel) par=$2; shift ;; --only) only=",$2,"; shift ;;
    *) echo "dolphin_matrix: unknown option $1" >&2; exit 2 ;;
  esac; shift
done
[ -f "$cells" ] || { echo "dolphin_matrix: --cells FILE" >&2; exit 2; }
[ "$par" -le 2 ] || par=2
owner_busy() {
  local p
  p=$(powershell -NoProfile -Command "Get-Process -ErrorAction SilentlyContinue | Where-Object { \$_.Name -like 'melee-slippi*' -or \$_.Name -eq 'Slippi Dolphin' } | ForEach-Object { \$_.Name + ':' + \$_.Id }" 2>/dev/null | tr -d '\r' | tr '\n' ' ')
  [ -n "${p// /}" ] && { echo "owner process: $p"; return 0; }
  bash "$ws/scratch/buildlock.sh" status 2>/dev/null | grep -q "owner-play" && { echo "owner-play lock held"; return 0; }
  return 1
}
free_gb() { df -BG /e 2>/dev/null | awk 'NR==2 {gsub("G","",$4); print $4}'; }
n=0; running=()
while read -r name ours theirs st rtt jit loss dec games gframes mode; do
  case "$name" in ""|\#*) continue ;; esac
  n=$((n + 1))
  [ -n "$only" ] && [[ "$only" != *",$name,"* ]] && continue
  [ "$(free_gb)" -ge 20 ] || { echo "dolphin_matrix: under 20 GB free on E:, stopping" | tee -a "$R/matrix.log"; break; }
  while [ ${#running[@]} -ge "$par" ]; do
    alive=(); for p in "${running[@]}"; do kill -0 "$p" 2>/dev/null && alive+=("$p"); done; running=("${alive[@]}")
    [ ${#running[@]} -ge "$par" ] && sleep 5
  done
  while why=$(owner_busy); do echo "$(date +%T) paused: $why" | tee -a "$R/matrix.log"; sleep 60; done
  echo "$(date +%T) start $name: $ours vs $theirs $st rtt $rtt jit $jit loss $loss decider $dec games $games $mode" | tee -a "$R/matrix.log"
  TITLE_PREFIX="${TITLE_PREFIX:-dolphinmatrix agent}" bash "$here/dolphin_peer.sh" "$R/$name" --ours "$ours" --theirs "$theirs" --stage "$st" \
    --rtt-ms "$rtt" --jitter-ms "$jit" --loss-pct "$loss" --games "$games" --game-frames "$gframes" --decider "$dec" \
    --mode "$mode" --mm-port $((45000 + (n % 200) * 4)) --seed $n --name "dm$n" > "$R/$name.out" 2>&1 < /dev/null &
  running+=($!)
  sleep 20   # stagger the two pairs' boots
done < "$cells"
wait
: > "$R/results.tsv.tmp"
for d in "$R"/*/; do
  [ -f "$d/summary.txt" ] || continue
  printf "%s\t%s\n" "$(basename "$d")" "$(grep '^ROW' "$d/summary.txt" | cut -f2-)" >> "$R/results.tsv.tmp"
done
sort "$R/results.tsv.tmp" > "$R/results.tsv"; rm -f "$R/results.tsv.tmp"
cat "$R/results.tsv"
