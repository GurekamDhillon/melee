#!/bin/bash
# codes1114_pair.sh OUTDIR STAGE [GAMES] [FRAMES]: the O6 loopback of notes/slippi-codes.md (section 7.6). Two headless
# `melee mu-netplay` peers (P2P Direct: Slippi online rules and Slippi's online codes, one engine per process) play
# GAMES games (default 2) on external stage STAGE (4 = Peach's Castle, 5 = Kongo Jungle, any other id too) over
# 127.0.0.1, every game in the same process (Engine::next_vs, as the console's mode loop: statics outlive a game).
# Side A runs the live DOL referee (MELEE_REFEREE_NATIVE) with Slippi's netplay list (ssbm-asm d0ce23a,
# Output/Netplay/GALE01r2.ini) on the guest image, so the stage / player init codes 11-14 run inside compared calls:
# report OUTDIR/ref_a.txt (S / N / M / X lines, see notes/referee.md 10). Side B is a plain peer.
# Env: EXE (default this worktree's build/cargo/fast/melee.exe, built with --features referee,real-net: mu-netplay needs real-net), PORT (default 47310),
# REF_FNS (default the four hooked functions), REF_BOTH=1 (the referee on side B too), GW_ISO_VANILLA (from .env).
# Loopback only, scripted pads (--padgen), hidden windows, volume 3; no OS input. Never prints the disc path.
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; repo="$(cd "$here/../../.." && pwd)"
ws="${GW_WORKSPACE:-E:/Projects/Melee Workspace}"; set -a; . "$ws/.env" >/dev/null 2>&1; set +a
O=${1:?outdir}; STAGE=${2:?external stage id}; GAMES=${3:-2}; FRAMES=${4:-900}
mkdir -p "$O"; rm -f "$O"/*.log "$O"/*.csv "$O"/ref_*.txt
B="${EXE:-$repo/build/cargo/fast/melee.exe}"
P=${PORT:-47310}
INI="${REF_INI:-$ws/_build/slippi-src/ssbm-asm/Output/Netplay/GALE01r2.ini}"
FNS="${REF_FNS:-Ground_GetStageGObj,Fighter_Create,grCastle_801CD37C,grKongo_801D69B0}"
export MELEE_INPUT=n MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_HIDDEN=1 MELEE_VOLUME=3 MELEE_KEYBOARD=0 MELEE_WINDOW_UNFOCUSED=1
export MELEE_P2P_TEST_SAME_STAGE=1
SEED=$(printf '%08X' $(( (P * 7919 + STAGE * 104729) & 0x7FFFFFFF )))
common=(--p2p-chars 2/0:9/1 --p2p-stage "$STAGE" --p2p-seed "$SEED" --p2p-delay 2 --p2p-names A:B --p2p-connect-seconds 60
  --p2p-games "$GAMES" --frames "$FRAMES" --padgen 7)
IA="$O/id_a.json"; IB="$O/id_b.json"
"$B" mu-netplay --p2p-port $((P + 10)) --p2p-peer 127.0.0.1:$((P + 11)) --p2p-identity "$IA" --p2p-connect-seconds 1 >/dev/null 2>"$O/ida.log"
"$B" mu-netplay --p2p-port $((P + 12)) --p2p-peer 127.0.0.1:$((P + 13)) --p2p-identity "$IB" --p2p-connect-seconds 1 >/dev/null 2>"$O/idb.log"
KA=$(grep -o 'identity [0-9a-f]\{64\}' "$O/ida.log" | head -1 | cut -d' ' -f2)
KB=$(grep -o 'identity [0-9a-f]\{64\}' "$O/idb.log" | head -1 | cut -d' ' -f2)
ref() { # ref SIDE: the referee env for one side (into the array REF)
  REF=(MELEE_REFEREE_NATIVE="$O/ref_$1.txt" MELEE_REFEREE_GECKO="ini:$INI" MELEE_REFEREE_FNS="$FNS" MELEE_REFEREE_INSERTS=1)
}
envb=(); if [ -n "${REF_BOTH:-}" ]; then ref b; envb=("${REF[@]}"); fi
ref a; enva=("${REF[@]}")
env "${enva[@]}" MELEE_WINDOW_TITLE="codes1114 stage$STAGE A" "$B" mu-netplay --p2p-port $P --p2p-peer 127.0.0.1:$((P + 1)) --p2p-slot 0 \
  --p2p-identity "$IA" --p2p-expect "$KB" "${common[@]}" --out "$O/a.csv" > "$O/a.out" 2> "$O/a.log" &
A=$!
env "${envb[@]}" MELEE_WINDOW_TITLE="codes1114 stage$STAGE B" "$B" mu-netplay --p2p-port $((P + 1)) --p2p-peer 127.0.0.1:$P --p2p-slot 1 \
  --p2p-identity "$IB" --p2p-expect "$KA" "${common[@]}" --out "$O/b.csv" > "$O/b.out" 2> "$O/b.log" &
Bp=$!
wait $A; RA=$?
wait $Bp; RB=$?
grep -hE "^p2p: slot[01]: (game [0-9]|session over|no further|final checksums|.*DESYNC|.*failed)" "$O/a.log" "$O/b.log"
grep -h "livereferee:" "$O/a.log" | grep -v "insert C2" | head -5
echo "codes1114_pair: stage $STAGE games $GAMES exit A=$RA B=$RB"
[ -f "$O/ref_a.txt" ] && grep -E "^(S|X|M|N)" "$O/ref_a.txt"
[ $RA -eq 0 ] && [ $RB -eq 0 ]
