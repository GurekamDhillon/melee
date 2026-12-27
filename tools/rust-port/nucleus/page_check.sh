#!/bin/bash
export MELEE_WINDOW_HIDDEN=${MELEE_WINDOW_HIDDEN:-1}  # agents' game windows are invisible (MELEE_WINDOW_HIDDEN=0 shows them)
# The Nucleus menu page's checks (docs/rust-port/notes/nucleus-page.md), against a made-up site on 127.0.0.1
# (fixture.py; started here, stopped by its PID). Prints NUCLEUS PAGE OK and exits 0 only when every check passes.
#
#   EXE=<melee.exe> CARD=<folder with USA/Card A> GW_ISO_VANILLA=... OUT=<dir> bash tools/rust-port/nucleus/page_check.sh [check...]
#
# Checks (default: all):
#   rounds   50 rounds of rounds_pad.txt (enter, scroll, change category, Y, Z, leave), headless: every one opens and closes
#            with no object or text left, and the live game arena after round 50 is within 64 KB of round 10's
#   frames   real time, the first sync of 3000 mods: the game thread's pump p99 under 1 ms; no frame with over 16 ms of
#            work; frame interval p99 on the page within 16.7 ms plus the same run's plain main menu's own jitter
#            (+ SLACK_MS, default 0.5: how far two runs of the plain menu differ). Players get release: use a release
#            exe, on a quiet machine
#   match    a visit, then the real menus to a VS match on Final Destination: 600 frames of it run
#   norand   the page's sources never call the game's random numbers
#   visit NAME   (not by default) plays NAME_pad.txt (pad_keys.py) on port 1 and NAME_pad2.txt, if there is one, on port 2, with settings
#            files of its own and no real restart: each "# want: TEXT" line of NAME_pad.txt is in the log, and every page
#            closes with nothing left. LAB_WASM (default build/mods/lab.wasm) is the LAB's mod, for the LAB row;
#            for "replays" three short matches are recorded first
# WINDOWED=1 plays rounds and match in a hidden window that draws, in real time (rounds: 10 minutes).
# GW_ISO_VANILLA is never printed. Each check empties its own folder in OUT (default build/nucleus-page).
set -u
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
. "$here/../envoy/exe_check.sh"; exe_pick page_check
exe=$(cd "$(dirname "$exe")" && pwd)/$(basename "$exe")
command -v python >/dev/null 2>&1 || python() { python3 "$@"; }
[ -n "${GW_ISO_VANILLA:-}" ] || { echo "page_check: GW_ISO_VANILLA is not set"; exit 2; }
card=${CARD:-$(dirname "$exe")/card}
[ -d "$card/USA" ] || { echo "page_check: no memory card at CARD (a folder with USA/Card A)"; exit 2; }
out=${OUT:-$repo/build/nucleus-page}
mkdir -p "$out"; out=$(cd "$out" && pwd)
[ $# -gt 0 ] || set -- rounds frames match norand
rounds=${ROUNDS:-50}
fast=--headless; [ "${WINDOWED:-0}" = 1 ] && fast=
exe_banner page_check
fail=0
ok() { echo "ok   $*"; }
bad() { echo "FAIL $*"; fail=1; }

site=
stop_site() { [ -n "$site" ] && kill "$site" 2>/dev/null && wait "$site" 2>/dev/null; site=; }
trap stop_site EXIT
start_site() { # DIR MODS SLOW_MS: sets $port
  port=$(python -c "import socket; s=socket.socket(); s.bind(('127.0.0.1',0)); print(s.getsockname()[1])" | tr -d '\r')
  python "$here/fixture.py" --port "$port" --mods "$2" --slow-ms "$3" >"$1/site.log" 2>&1 & site=$!
  local n; for n in $(seq 50); do grep -q "^fixture:" "$1/site.log" && return; sleep 0.1; done
  echo "page_check: the fixture did not start (see $1/site.log)"; exit 2
}
play() { # NAME MODS SLOW_MS FRAMES --headless|"" ENV...: with $out/NAME/pad.txt
  local d="$out/$1" mods=$2 slow=$3 frames=$4 head=$5; shift 5
  mkdir -p "$d/nucleus"; cp -r "$card" "$d/card"
  start_site "$d" "$mods" "$slow"
  (cd "$d" && env -u MELEE_WASM_MODS -u MELEE_ENVOY_CAMP MELEE_NUCLEUS_PAGE=1 MELEE_VOLUME=0 MELEE_FULLSCREEN=off MELEE_WINDOW_UNFOCUSED=1 \
    MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_TITLE="nucleus-page agent: page_check $(basename "$d")" MELEE_NUCLEUS_API="http://127.0.0.1:$port" \
    MELEE_NUCLEUS_DIR="$d/nucleus" MELEE_NUCLEUS_PERF=1 MELEE_NETPLAY_BIND=127.0.0.1 MELEE_LADDER_API_LOOPBACK=9 MELEE_LADDER_ACCOUNT="$d/ladder-account.json" MELEE_LADDER_ISSUER=http://127.0.0.1:9 MELEE_LADDER_NO_BROWSER=1 MELEE_CARD_PATH="$d/card" MELEE_PAD_SCRIPT="$d/pad.txt" MELEE_PAD_CHANNELS=01 "$@" \
    timeout "${RUN_TIMEOUT:-900}" "$exe" play --iso "$GW_ISO_VANILLA" --skip-intro --no-audio $head --max-frames "$frames" >"$d/run.log" 2>&1)
  local rc=$?
  stop_site
  [ $rc = 0 ] && ! grep -aqE "panicked|crash report" "$d/run.log" || bad "$(basename "$d"): exit $rc or a panic (see $d/run.log)"
}
# the title, the main menu, and up from 1-P Mode to NUCLEUS
to_row() { printf 'until 1 1000 3 40\n200 0000 0 0\n%s3 0008 0 0\n60 0000 0 0\n' "${1:-}"; }
round() { grep -v '^#' "$here/rounds_pad.txt" | tr -d '\r'; }
round_len=$(round | awk '{n+=$1} END{print n}')
closed_clean() { # LOG WHAT WANT
  local all left
  all=$(grep -ac "^$2: closed" "$1"); left=$(grep -a "^$2: closed" "$1" | grep -vc "closed, gobjs 0, texts 0")
  if [ "$all" = "$3" ] && [ "$left" = 0 ]; then ok "$2: closed $all times, nothing left"; else bad "$2: closed $all times (want $3), $left with something left"; fi
}

while [ $# -gt 0 ]; do
  c=$1; shift
  case "$c" in rounds|frames|match) rm -rf "${out:?}/$c" ;; esac
  case "$c" in
  rounds)
    d="$out/rounds"; mkdir -p "$d"; l="$d/run.log"
    { to_row; for _ in $(seq "$rounds"); do round; done; } >"$d/pad.txt"
    play rounds 120 0 $((rounds * round_len + 1200)) "$fast" MELEE_TURBO=1 MELEE_MEM_EVERY=30
    n=$(grep -ac "^nucleus page: open" "$l")
    [ "$n" = "$rounds" ] && ok "the page opened $n times" || bad "the page opened $n times, want $rounds"
    # the list also closes when one of its two pages takes the screen
    closed_clean "$l" "nucleus page" $((rounds * 3)); closed_clean "$l" "nucleus options" "$rounds"; closed_clean "$l" keyboard "$rounds"
    n=$(grep -ac "the page had its answer" "$l")
    [ "$n" -ge "$rounds" ] && ok "the page had $n answers" || bad "the page had only $n answers: the rounds did not see the mods"
    # the last sample on the main menu after a round: the one before the next visit
    live() { awk -v r="$1" '/^nucleus page: open/ {n++; if (n == r + 1) exit} /mem after/ {match($0, /live [0-9]+ KB/); v = substr($0, RSTART + 5, RLENGTH - 8)} END {print v + 0}' "$l"; }
    a=$(live 10); b=$(live "$rounds"); g=$((b - a))
    [ "$rounds" -gt 10 ] && [ "$a" -gt 0 ] && [ "${g#-}" -le 64 ] && ok "live arena: $a KB after round 10, $b KB after round $rounds" || bad "live arena: $a KB after round 10, $b KB after round $rounds (want 64 KB apart at most, and ROUNDS over 10)"
    ;;
  frames)
    d="$out/frames"; mkdir -p "$d"; l="$d/run.log"
    # 960 frames of moving on the plain main menu, then the page: down the list, categories, right, for as long as the sync takes
    menu=$(for _ in $(seq 8); do printf '3 0004 0 0\n57 0000 0 0\n3 0008 0 0\n57 0000 0 0\n'; done)
    { to_row "$menu"$'\n'; printf '3 0100 0 0\n150 0000 0 0\n'
      for _ in $(seq 8); do for _ in $(seq 8); do printf '3 0004 0 0\n12 0000 0 0\n'; done; printf '30 0000 0 0\n3 0020 0 0\n60 0000 0 0\n3 0002 0 0\n40 0000 0 0\n3 0040 0 0\n60 0000 0 0\n'; done; } >"$d/pad.txt"
    play frames 3000 300 3900 "" MELEE_PROFILE=1 MELEE_PROFILE_DIR="$d/prof" MELEE_WINDOW_OFFSCREEN=0 ${GPUCACHE:+MELEE_GPUCACHE="$GPUCACHE"}
    grep -aq "nucleus: sync done: 3000 mods" "$l" && ok "the first sync (3000 mods) ran under the page" || bad "the first sync did not finish"
    python "$here/page_frames.py" "$l" "$d/prof" "${SLACK_MS:-0.5}" || fail=1
    ;;
  match)
    d="$out/match"; mkdir -p "$d"; l="$d/run.log"
    # after a round: down over 1-P Mode to VS. Mode, then as walk_vs_fd_2cpu.txt goes on from there
    { to_row; round; printf '3 0004 0 0\n30 0000 0 0\n3 0004 0 0\n60 0000 0 0\n'
      tr -d '\r' <"$repo/tools/rust-port/play/walk_vs_fd_2cpu.txt" | awk '/^#/ {next} /^3 0100/ {on = 1} on'; } >"$d/pad.txt"
    play match 120 0 3600 "$fast" MELEE_TURBO=1
    grep -aq "^nucleus page: closed, gobjs 0, texts 0" "$l" && ok "a visit before the match" || bad "no clean visit before the match"
    n=$(grep -aoE "scene vs age [0-9]+" "$l" | awk '{if ($4 > m) m = $4} END {print m + 0}')
    [ "$n" -ge 600 ] && ok "the match ran $n frames" || bad "the match ran $n frames, want 600"
    ;;
  norand)
    src="$repo/rust/melee_modes/src/tu"; files=("$src"/mnnucleus*.rs "$src"/{nucleus_page,menu_parts,menu_rows,menu_list,mnrows,mnreplays,mndirect}.rs)
    grep -n "HSD_Rand" "${files[@]}"
    case $? in
    1) ok "no HSD_Rand in ${#files[@]} files" ;;
    0) bad "the page calls HSD_Rand" ;;
    *) bad "norand: the page's files could not be read" ;;
    esac
    ;;
  visit)
    [ -f "$here/${1:-}_pad.txt" ] || { bad "visit: no ${1:-}_pad.txt"; break; }
    v=$1; shift; d="$out/visit-$v"; rm -rf "$d"; mkdir -p "$d/mods"; l="$d/run.log"
    python "$here/pad_keys.py" "$here/${v}_pad.txt" | tr -d '\r' >"$d/pad.txt"
    cp "${LAB_WASM:-$repo/build/mods/lab.wasm}" "$d/mods/lab.wasm" || echo "visit: without that file the 1-P menu has no LAB row"
    [ "$v" != replays ] || for n in 1 2 3; do
      play "visit-$v" 1 0 600 --headless MELEE_SCENE="mode=vs;at=match;p1=fox/cpu9;p2=falco/cpu9;stage=fd" MELEE_SLP_RECORD="$d/replays/Game_2026120${n}T210305.slp"
    done
    n=$(awk '/^[0-9]/ {n += $1} END {print n + 1200}' "$d/pad.txt")
    play "visit-$v" 120 0 "$n" "$fast" MELEE_TURBO=1 MELEE_PAD_CHANNELS=0 MELEE_PAD_SCRIPT2="$(ls "$here/${v}_pad2.txt" 2>/dev/null)" \
      MELEE_BROWSER_DRY_RUN=1 MELEE_WASM_MODS="$d/mods" MELEE_SLP_DIR="$d/replays" MELEE_SETTINGS_CFG="$d/settings.cfg" MELEE_AUDIO_CFG="$d/audio.cfg"
    while read -r want; do grep -aqF -- "$want" "$l" && ok "$v: $want" || bad "$v: not in the log: $want"; done < <(sed -n 's/^# want: //p' "$d/pad.txt")
    n=$(grep -a ": closed, gobjs" "$l" | grep -vc "gobjs 0, texts 0")
    [ "$n" = 0 ] && ok "$v: every page closed with nothing left" || bad "$v: $n pages left something"
    ;;
  *) bad "unknown check $c" ;;
  esac
done
[ $fail = 0 ] && echo "NUCLEUS PAGE OK" || echo "NUCLEUS PAGE FAILED (logs: $out)"
exit $fail
