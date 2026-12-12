#!/bin/bash
# melee:// single-instance check (docs/rust-port/notes/melee-links.md): a headless running copy (A) with a pad script,
# then each LINK forwarded to it by a second copy (2 s apart: the rate limit is one a second), then A's link log.
#   MELEE_EXE=<melee> GW_ISO_VANILLA=<disc> bash ipc_check.sh OUT_DIR PAD_SCRIPT LINK...
# The relaunch into a replay is a dry run (MELEE_BROWSER_DRY_RUN=1); replays are searched in $MELEE_SLP_DIR.
# A pad script that pulses A answers a confirmation yes, one that pulses B answers no, e.g.
#   { echo "200 0000"; for i in $(seq 600); do echo "6 0100"; echo "6 0000"; done; } > pulse_a.txt
set -u
out=$1; pad=$2; shift 2
exe=${MELEE_EXE:?MELEE_EXE}
[ -n "${GW_ISO_VANILLA:-}" ] || { echo "ipc_check: GW_ISO_VANILLA not set" >&2; exit 2; }
mkdir -p "$out"; out=$(cd "$out" && pwd)
export MELEE_WINDOW_HIDDEN=1 MELEE_WINDOW_UNFOCUSED=1 MELEE_VOLUME=0 MELEE_PAD_IGNORE_ADAPTER=1 MELEE_NO_DIALOG=1 MELEE_BROWSER_DRY_RUN=1
export MELEE_LINK_IPC="$out/links.sock"
rm -f "$MELEE_LINK_IPC"
MELEE_PAD_SCRIPT="$pad" MELEE_WINDOW_TITLE=links:A timeout 60 "$exe" play --headless --no-audio --max-frames 1000000 > "$out/A.log" 2>&1 &
apid=$!
for _ in $(seq 40); do [ -S "$MELEE_LINK_IPC" ] && break; sleep 0.5; done
[ -S "$MELEE_LINK_IPC" ] || { echo "ipc_check: A never listened" >&2; kill $apid; exit 1; }
n=0
for l in "$@"; do
  n=$((n+1))
  timeout 15 "$exe" --link "$l" > "$out/B$n.log" 2>&1
  echo "B$n rc=$? $(grep -E '^links: forwarded' "$out/B$n.log" | head -1)"
  sleep 2
done
sleep 4
kill $apid 2>/dev/null; wait $apid 2>/dev/null
grep -E '^links:|relaunch' "$out/A.log"
