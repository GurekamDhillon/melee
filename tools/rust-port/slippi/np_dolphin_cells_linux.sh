#!/bin/bash
# SPDX-License-Identifier: MIT
# Character x loss cells of engine-vs-Slippi-Dolphin sets on Linux (np_dolphin_pair_linux.sh: private loopback-only
# netns, the mock relay's in-process --loss-pct; no tc / root), with MELEE_SNAP_CHECK on the engine side. One pair at a
# time under the laptop's game slots (~/melee_out/locks/game.sh 2).
#   np_dolphin_cells_linux.sh OUTDIR [CELL...]     CELL = ENGCHAR:DOLCHAR:LOSS:DECIDER[:LAG]
#   ENGCHAR/DOLCHAR: dolphin_drive.py CSS names (peach luigi gnw fox ics marth ...); LOSS percent; DECIDER engine|dolphin;
#   LAG: the relay's one-way delay in ms (default 30, 60 ms RTT, so loss turns into rollbacks).
# Env: MELEE (exe; MELEE_SNAP_CHECK masks it with its .symtab or its .snapmask), FRAMES (default 3600), SNAP (default 1),
# SYMS_EXE (the unstripped exe, to name a snap-check RVA when MELEE is stripped).
# OUTDIR/summary.tsv: one row per cell (np_dolphin_cells_summary.py).
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
O=${1:?outdir}; shift; mkdir -p "$O"; O="$(cd "$O" && pwd)"; FR=${FRAMES:-3600}
lock=(); [ -x "$HOME/melee_out/locks/game.sh" ] && lock=("$HOME/melee_out/locks/game.sh" 2)
declare -A EXT=([falcon]=0 [dk]=1 [fox]=2 [gnw]=3 [kirby]=4 [bowser]=5 [link]=6 [luigi]=7 [mario]=8 [marth]=9 [mewtwo]=10
  [ness]=11 [peach]=12 [pikachu]=13 [ics]=14 [jigglypuff]=15 [samus]=16 [yoshi]=17 [zelda]=18 [falco]=20 [ylink]=21
  [drmario]=22 [roy]=23 [pichu]=24 [ganon]=25)
n=0
for cell in "$@"; do
  IFS=: read -r ec dc loss dec lag <<< "$cell"; lag=${lag:-30}; n=$((n + 1))
  [ -n "${EXT[$ec]}" ] || { echo "np_dolphin_cells_linux: unknown character $ec" >&2; exit 2; }
  R=$O/$ec-v-$dc-l$loss-$dec
  [ -f "$R/result.txt" ] && continue
  ulimit -c 0
  MELEE_SNAP_CHECK=${SNAP:-1} MELEE_SNAP_STATS=1 NP_TITLE="dolphinpeer agent: $ec-v-$dc-l$loss" GAME_TIMEOUT=$((FR / 60 + 300)) MAXS=$((FR / 60 + 200)) \
    "${lock[@]}" bash "$here/np_dolphin_pair_linux.sh" "$R" --decider "$dec" --lag-ms "$lag" --loss-pct "$loss" --frames "$FR" \
    --pads $((n * 13 + loss)) --css "$dc" -- --slippi-char "${EXT[$ec]}" --slippi-padgen $((n * 13 + loss + 1000)) > "$R.out" 2>&1
  echo "$cell rc=$?" >> "$O/cells.log"
done
python3 -I "$here/np_dolphin_cells_summary.py" "$O" "${SYMS_EXE:-}" > "$O/summary.tsv"; column -t -s $'\t' "$O/summary.tsv"
