#!/bin/bash
# Shared setup for the cross-client match scripts (sourced). Agent run rules: hidden, unfocused windows named per role,
# volume 3, no adapter, scripted pads only (--padgen: the engine generates each port's pads; no OS input), loopback
# unless lan.sh says otherwise.
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; repo="$(cd "$here/../../../.." && pwd)"
ws="${GW_WORKSPACE:-E:/Projects/Melee Workspace}"; [ -f "$ws/.env" ] && { set -a; . "$ws/.env"; set +a; }
B="${EXE:-$repo/build/cargo/${PROFILE:-fast}/melee.exe}"
export MELEE_WINDOW_HIDDEN=${MELEE_WINDOW_HIDDEN:-1} MELEE_WINDOW_UNFOCUSED=1 MELEE_VOLUME=3 MELEE_PAD_IGNORE_ADAPTER=1 MELEE_INPUT=n
ids="Tester One|TST#123,Tester Two|FAK#456"   # fake identities only
frames=${XCLIENT_FRAMES:-900}                  # 15 s games
# the HARD / soft desync counts of a slippi-netplay log ("... N soft, M HARD desyncs")
desyncs() { grep -aoE '[0-9]+ soft, [0-9]+ HARD desyncs' "$1" | tail -n 1 | awk '{s=$1+$3} END{print s+0}'; }
# the overall verdict line of an slpconform run
verdict() { grep -aoE 'failing rule\(s\): (PASS|FAIL)' "$1" | tail -n 1 | awk '{print $3}'; }
