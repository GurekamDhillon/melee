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
#   norand   the sources of the page and the list never call the game's random numbers
#   hidden   a hidden run that was given no folder of its own, beside a copy of the exe with a mods and a Cosmetics folder
#            and a settings.cfg: they stay as they were, byte for byte, also when it changes a setting (needs COSTUMES, see below)
#   visit NAME   (not by default) plays NAME_pad.txt (pad_keys.py) on port 1 and NAME_pad2.txt, if there is one, on port 2, with settings
#            files of its own and no real restart: each "# want: TEXT" line of NAME_pad.txt is in the log, and every page
#            closes with nothing left. LAB_WASM (default build/mods/lab.wasm) is the LAB's mod, for the LAB row;
#            for "replays" three short matches are recorded first
# The looks list of the character select. These need COSTUMES=<folder with PlFxNr.dat, PlMsBk.dat,
# PlCaBu.dat and PlMrNr.dat from your own disc>:
#   looks    50 rounds of looks_rounds_pad.txt: both players' lists opened, skins installed and put on, a match and back;
#            every list closes with nothing left, and the live game arena grows as it does without the list (64 KB)
#   looks-frames  as frames, for the lists: the plain select, then both lists open under the first sync of 3000 mods, down and
#            down, and five skins installed and put on; the pump, in which they join, stays under 1 ms every time
#   start    Start is refused while a list is open, and starts a match once it is closed
#   convert  three old skins become three slots, once; their folder stays as it is; `cosmetics unconvert` takes them out
#   pair     two linked games (../netplay/play_pair.sh, css_pair.sh) whose skins differ: no refusal, no desync, and on the
#            shared select only the disc's colours
# Stage looks, the fighters' parts, songs and effects files in running games. These need LOOKS=<a mods folder with the looks
# that looks_check.py names>, which does the work:
#   stages rotation effects live looks-online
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
[ $# -gt 0 ] || set -- rounds frames match norand hidden looks looks-frames start convert pair stages rotation effects live looks-online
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
  python "$here/fixture.py" --port "$port" --mods "$2" --slow-ms "$3" ${COSTUMES:+--costumes "$COSTUMES"} >"$1/site.log" 2>&1 & site=$!
  local n; for n in $(seq 50); do grep -q "^fixture:" "$1/site.log" && return; sleep 0.1; done
  echo "page_check: the fixture did not start (see $1/site.log)"; exit 2
}
play() { # NAME MODS SLOW_MS FRAMES --headless|"" ENV...: with $out/NAME/pad.txt
  local d="$out/$1" mods=$2 slow=$3 frames=$4 head=$5; shift 5
  mkdir -p "$d/nucleus" "$d/mods"; cp -r "$card" "$d/card"
  start_site "$d" "$mods" "$slow"
  (cd "$d" && env -u MELEE_WASM_MODS -u MELEE_ENVOY_CAMP MELEE_NUCLEUS_PAGE=1 MELEE_VOLUME=0 MELEE_FULLSCREEN=off MELEE_WINDOW_UNFOCUSED=1 \
    MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_TITLE="nucleus-page agent: page_check $(basename "$d")" MELEE_NUCLEUS_API="http://127.0.0.1:$port" \
    MELEE_NUCLEUS_DIR="$d/nucleus" MELEE_NUCLEUS_PERF=1 MELEE_NETPLAY_BIND=127.0.0.1 MELEE_LADDER_API_LOOPBACK=9 MELEE_LADDER_ACCOUNT="$d/ladder-account.json" MELEE_LADDER_NO_BROWSER=1 \
    MELEE_LADDER_ISSUER=http://127.0.0.1:9 MELEE_SKIN_SEEDS=0 MELEE_MODS_DIR="$d/mods" MELEE_CARD_PATH="$d/card" MELEE_PAD_SCRIPT="$d/pad.txt" MELEE_PAD_CHANNELS=01 "$@" \
    timeout "${RUN_TIMEOUT:-900}" "$exe" play --iso "$GW_ISO_VANILLA" --skip-intro --no-audio $head --max-frames "$frames" >"$d/run.log" 2>&1)
  local rc=$?
  stop_site
  [ $rc = 0 ] && ! grep -aqE "panicked|crash report" "$d/run.log" || bad "$(basename "$d"): exit $rc or a panic (see $d/run.log)"
}
# the title, the main menu, and up from 1-P Mode to NUCLEUS
to_row() { printf 'until 1 1000 3 40\n200 0000 0 0\n%s3 0008 0 0\n60 0000 0 0\n' "${1:-}"; }
round() { grep -v '^#' "$here/rounds_pad.txt" | tr -d '\r'; }
round_len=$(round | awk '{n+=$1} END{print n}')
closed_clean() { # LOG WHAT WANT, WHAT as in "WHAT: closed"
  local all left
  all=$(grep -ac "^$2: closed" "$1"); left=$(grep -a "^$2: closed" "$1" | grep -vc ", gobjs 0, texts 0")
  if [ "$all" = "$3" ] && [ "$left" = 0 ]; then ok "$2: closed $all times, nothing left"; else bad "$2: closed $all times (want $3), $left with something left"; fi
}
# the VS select: both players take HMN and pick (Fox, Ice Climbers), and their hands go down to their portraits
to_portrait() { printf '90 0000 0 0\n18 0000 0 100\n20 0000 0 0\n3 0100 0 0\n30 0000 0 0\n6 0000 100 0\n10 0000 0 100\n20 0000 0 0\n3 0100 0 0\n60 0000 0 0\n19 0000 0 -100\n20 0000 0 0\n'; }
play_looks() { # NAME FRAMES --headless|"" ENV...
  local n=$1 frames=$2 head=$3; shift 3
  play "$n" "${SITE_MODS:-40}" "${SITE_SLOW:-0}" "$frames" "$head" MELEE_NUCLEUS_PAGE=0 MELEE_RETAIL_FIRST=2 "$@"
}
costumes() { local f; for f in PlFxNr PlMsBk PlCaBu PlMrNr; do [ -f "${COSTUMES:-}/$f.dat" ] || { bad "$1: no $f.dat in COSTUMES"; return 1; }; done; }
stamp() { python -I -c "import sys; d = bytearray(open(sys.argv[1], 'rb').read()); d[0x14:0x18] = int(sys.argv[2]).to_bytes(4, 'big'); open(sys.argv[3], 'wb').write(d)" "$@"; } # a copy of its own

while [ $# -gt 0 ]; do
  c=$1; shift
  case "$c" in rounds|frames|match|hidden|looks|looks-frames|start|convert|pair) rm -rf "${out:?}/$c" ;; esac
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
  hidden)
    costumes hidden || continue
    d="$out/hidden"; h="$d/player"; mkdir -p "$h/mods/.removed" "$h/mods/gone/files" "$h/mods/.staging-new-x" "$h/Cosmetics/skins/plfxnr"
    cp "$exe" "$h/"; printf 'x' >"$h/mods/gone/files/x.dat"; printf 'gone\n' >"$h/mods/.removed/pending.txt"; printf 'other\n' >"$h/mods/enabled.txt"
    printf 'music=100\n' >"$h/settings.cfg"; for f in port-controls.ini controllers.ini fighter_controls.cfg; do printf '# mine\n' >"$h/$f"; done
    for n in 1 2; do stamp "$COSTUMES/PlFxNr.dat" $n "$h/Cosmetics/skins/plfxnr/Old$n.dat"; done
    # the list, then the small list of settings: music down
    { to_portrait; printf '3 0100 0 0\n300 0000 0 0\n3 0200 0 0\n60 0000 0 0\n3 1004 0 0\n60 0000 0 0\n3 0004 0 0\n20 0000 0 0\n3 0001 0 0\n60 0000 0 0\n'; } >"$d/pad.txt"
    tree() { (cd "$h" && find mods Cosmetics ./*.cfg ./*.ini -printf '%p %y %T@\n' && find mods Cosmetics ./*.cfg ./*.ini -type f -exec sha256sum {} +) | sort; }
    before=$(tree)
    exe="$h/$(basename "$exe")" play_looks hidden 1200 --headless MELEE_MODS_DIR= MELEE_NUCLEUS_DIR= MELEE_SKIN_SEEDS=1 MELEE_SKIN_PLFXNR=Old1
    grep -aq "^looks: open" "$d/run.log" && ok "the list was used" || bad "no list opened"
    grep -aq "settings overlay: music = " "$d/run.log" && ok "a setting was changed" || bad "no setting was changed"
    # Game Settings, its Controls page too (the pad goes by the LAB's row)
    cp "${LAB_WASM:-$repo/build/mods/lab.wasm}" "$d/lab.wasm"
    python "$here/pad_keys.py" "$here/settings_pad.txt" | tr -d '\r' >"$d/pad.txt"
    exe="$h/$(basename "$exe")" play hidden 40 0 4000 --headless MELEE_TURBO=1 MELEE_PAD_CHANNELS=0 MELEE_PAD_SCRIPT2="$here/settings_pad2.txt" MELEE_BROWSER_DRY_RUN=1 MELEE_WASM_MODS="$d" MELEE_MODS_DIR= MELEE_NUCLEUS_DIR=
    grep -aq "ctl_bind_0 waits for a press" "$d/run.log" && ok "the controls were changed" || bad "the controls were not changed"
    [ "$(tree)" = "$before" ] && ok "the player's folders and settings are as they were" || bad "the player's folders or settings changed: $(diff <(echo "$before") <(tree) | grep '^[<>]' | cut -d' ' -f2,3 | sort -u | head -5 | tr '\n' ' ')"
    ;;
  norand)
    src="$repo/rust/melee_modes/src/tu"; files=("$src"/mnnucleus*.rs "$src"/*looks.rs "$src"/{nucleus_page,menu_parts,menu_list,menu_rows,mnrows,mnsettings,mnreplays}.rs)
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
    n=$(grep -aE ": closed( \(.*\))?, gobjs" "$l" | grep -vc "gobjs 0, texts 0")
    [ "$n" = 0 ] && ok "$v: every page closed with nothing left" || bad "$v: $n pages left something"
    ;;
  looks)
    costumes looks || continue
    d="$out/looks"; mkdir -p "$d/mods"; l="$d/run.log"
    walk() { to_portrait; for _ in $(seq "$rounds"); do grep -v '^#' "$here/looks_rounds_pad.txt" | tr -d '\r' | sed "$1"; done; printf '3 0100 0 0\n60 0000 0 0\n3 0200 0 0\n60 0000 0 0\n'; }
    # every match leaves something in the arena, so the same rounds without the list are the measure: no button before Start
    walk '1,/^3 1000/{/^3 1000/!s/ 0... 0 0$/ 0000 0 0/}' >"$d/pad.txt"
    play_looks looks $((rounds * 2200 + 2000)) "$fast" MELEE_TURBO=1 MELEE_MEM_EVERY=30; mv "$l" "$d/without.log"; rm -rf "$d/card" "$d/nucleus"
    walk '' >"$d/pad.txt"
    play_looks looks $((rounds * 2200 + 2000)) "$fast" MELEE_TURBO=1 MELEE_MEM_EVERY=30
    closed_clean "$l" "looks" $((rounds * 2 + 2))
    n=$(grep -ac ": scene vs " "$l"); [ "$n" = "$rounds" ] && ok "$n matches" || bad "$n matches, want $rounds"
    n=$(ls "$d/mods" | grep -c "^skins-nucleus-"); [ "$n" -ge 2 ] && ok "$n skins installed from the list" || bad "$n skins installed from the list, want 2 or more"
    n=$(grep -ac "loads skin costume" "$l"); [ "$n" -ge $((rounds * 9 / 10)) ] && ok "$n matches with a skin worn" || bad "$n matches with a skin worn, want $((rounds * 9 / 10))"
    ! grep -aq "Memory Empty" "$l" && ok "the select's text memory held" || bad "Memory Empty"
    grown() { awk -v from=12 -v to=$((rounds - 1)) '/mem after/ {match($0, /after [0-9]+/); n = substr($0, RSTART + 6, RLENGTH - 6); match($0, /live [0-9]+/); v[n] = substr($0, RSTART + 5, RLENGTH - 5)} END {print v[to] - v[from]}' "$1"; }
    # a skin's textures stay from the first match it is worn in: 384 KB each
    late=$(awk '/mem after/ {match($0, /after [0-9]+/); n = substr($0, RSTART + 6, RLENGTH - 6)} /loads skin costume/ && !seen[$NF]++ && n + 0 > 12 {k++} END {print k + 0}' "$l")
    a=$(grown "$d/without.log"); b=$(($(grown "$l") - late * 384)); g=$((b - a))
    [ "$rounds" -gt 20 ] && [ "$b" -gt 0 ] && [ "${g#-}" -le 64 ] && ok "live arena: $b KB more after round $((rounds - 1)) than after round 12 (and $late skins first worn after it), $a KB without the list" || bad "live arena: $b KB more after round $((rounds - 1)) than after round 12, $a KB without the list (want 64 KB apart at most, and ROUNDS over 20)"
    ;;
  looks-frames)
    costumes looks-frames || continue
    d="$out/looks-frames"; mkdir -p "$d/mods"; l="$d/run.log"
    # five times: down to one of the site's Fox skins, A, and on while it installs
    { to_portrait; printf '1020 0000 0 0\n3 0100 0 0\n200 0000 0 0\n'
      for _ in $(seq 5); do for n in $(seq 40); do printf '3 0004 0 0\n9 0000 0 0\n'; [ "$n" = 10 ] && printf '3 0100 0 0\n150 0000 0 0\n'; done; done; } >"$d/pad.txt"
    SITE_MODS=3000 SITE_SLOW=300 play_looks looks-frames 5600 "" MELEE_PROFILE=1 MELEE_PROFILE_DIR="$d/prof" MELEE_WINDOW_OFFSCREEN=0 ${GPUCACHE:+MELEE_GPUCACHE="$GPUCACHE"}
    n=$(ls "$d/mods" | grep -c "^skins-nucleus-"); [ "$n" -ge 5 ] && ok "$n skins joined" || bad "$n skins joined, want 5"
    grep -aq "nucleus: sync done: 3000 mods" "$l" && ok "the first sync (3000 mods) ran under the lists" || bad "the first sync did not finish"
    python "$here/page_frames.py" "$l" "$d/prof" "${SLACK_MS:-0.5}" css || fail=1
    ;;
  start)
    costumes start || continue
    d="$out/start"; mkdir -p "$d/mods"; l="$d/run.log"
    # both hands against the left edge, then onto door 1: player 1's list, which player 2 cannot open; Start with it open, B, Start
    { to_portrait; printf '60 0000 -100 0\n8 0000 100 0\n10 0000 0 0\n3 0100 0 0\n60 0000 0 0\n3 1000 0 0\n120 0000 0 0\n3 0200 0 0\n60 0000 0 0\nuntil 2 1000 3 60\n700 0000 0 0\n'; } >"$d/pad.txt"
    play_looks start 2600 "$fast" MELEE_TURBO=1
    closed_clean "$l" "looks" 1
    awk '/^looks: closed \(B\)/ {c = 1} /: scene sss / {exit c ? 0 : 1}' "$l" && ok "Start waited for the list" || bad "the stage select came with a list open"
    n=$(grep -aoE "scene vs age [0-9]+" "$l" | awk '{if ($4 > m) m = $4} END {print m + 0}')
    [ "$n" -ge 600 ] && ok "the match ran $n frames" || bad "the match ran $n frames, want 600"
    ;;
  convert)
    costumes convert || continue
    d="$out/convert"; mkdir -p "$d/mods" "$d/Cosmetics/skins/plfxnr" "$d/Cosmetics/skins/plmsbk"
    stamp "$COSTUMES/PlFxNr.dat" 1 "$d/Cosmetics/skins/plfxnr/Chosen.dat"; stamp "$COSTUMES/PlFxNr.dat" 2 "$d/Cosmetics/skins/plfxnr/Second.dat"; stamp "$COSTUMES/PlMsBk.dat" 3 "$d/Cosmetics/skins/plmsbk/Old.dat"
    before=$(cd "$d/Cosmetics" && find . -type f -exec sha256sum {} + | sort)
    printf '900 0000 0 0\n' >"$d/pad.txt"
    slots() { ls "$d/mods" | grep -c "^skins-local-"; }
    for n in 1 2; do
      rm -rf "$d/card" "$d/nucleus"; play_looks convert 900 "" MELEE_COSMETICS_DIR="$d/Cosmetics" MELEE_SKIN_PLFXNR=Chosen; mv "$d/run.log" "$d/run$n.log"
      [ "$(slots)" = 3 ] && ok "launch $n: 3 slots" || bad "launch $n: $(slots) slots, want 3"
    done
    [ "$(cd "$d/Cosmetics" && find . -type f -exec sha256sum {} + | sort)" = "$before" ] && ok "the old folder is as it was" || bad "the old folder changed"
    MELEE_MODS_DIR="$d/mods" MELEE_COSMETICS_DIR="$d/Cosmetics" "$exe" cosmetics unconvert >"$d/unconvert.log" 2>&1
    [ "$(slots)" = 0 ] && ok "unconvert: none left" || bad "unconvert: $(slots) left (see $d/unconvert.log)"
    ;;
  pair)
    costumes pair || continue
    d="$out/pair"; mkdir -p "$d/host/mods" "$d/guest/mods" "$d/host/Cosmetics/skins/plmrnr" "$d/guest/Cosmetics/skins/plmrnr"
    for w in host guest; do stamp "$COSTUMES/PlMrNr.dat" $((${#w} + 10)) "$d/$w/Cosmetics/skins/plmrnr/$w.dat"; done
    for n in 1 2; do stamp "$COSTUMES/PlMrNr.dat" $((n + 20)) "$d/host/Cosmetics/skins/plmrnr/more$n.dat"; done
    side() { echo "MELEE_MODS_DIR=$d/$1/mods MELEE_COSMETICS_DIR=$d/$1/Cosmetics MELEE_SKIN_PLMRNR=$1"; }
    export MELEE_LADDER_API_LOOPBACK=9 MELEE_LADDER_NO_BROWSER=1 MELEE_LADDER_ISSUER=http://127.0.0.1:9 MELEE_LADDER_ACCOUNT="$d/none.json" MELEE_SKIN_SEEDS=0
    # the first launch converts; the pairs are played with both sides' skins there
    for w in host guest; do printf '600 0000 0 0\n' >"$d/$w/pad.txt"; mkdir -p "$out/pair/$w"; (cd "$d/$w" && env $(side "$w") MELEE_CARD=0 MELEE_RETAIL_FIRST=2 MELEE_PAD_SCRIPT="$d/$w/pad.txt" MELEE_VOLUME=0 "$exe" play --iso "$GW_ISO_VANILLA" --skip-intro --no-audio --headless --max-frames 600 >"$d/$w/first.log" 2>&1)
      n=$(ls "$d/$w/mods" | grep -c "^skins-local-"); [ "$n" -ge 1 ] && ok "$w: $n skins of its own" || bad "$w: no skin of its own"; done
    EXE="$exe" NP_SCRATCH="$d" NP_TIME_SECS=30 NP_MATCH_HOST=mario,31 NP_MATCH_GUEST=mario NP_HOST_ENV="$(side host)" NP_GUEST_ENV="$(side guest)" bash "$here/../netplay/play_pair.sh" room 20 0 --headless --no-audio >"$d/room.log" 2>&1 && ok "a room: $(grep "with different hashes" "$d/room.log")" || bad "a room (see $d/room.log)"
    EXE="$exe" NP_SCRATCH="$d" NP_CSS_STAGES=bf,fd NP_CSS_X=21 NP_HOST_ENV="$(side host)" NP_GUEST_ENV="$(side guest)" bash "$here/../netplay/css_pair.sh" select 20 0 --headless --no-audio >"$d/select.log" 2>&1 && ok "the shared select: $(grep "with different hashes" "$d/select.log")" || bad "the shared select (see $d/select.log)"
    # Mario has five colours: 21 times X from the first is the second
    a=$(grep -a "^looks: shared select left" "$d/select-host.log"); b=$(grep -a "^looks: shared select left" "$d/select-guest.log")
    [ "$a" = "$b" ] && [[ "$a" == *"colours [1, "* ]] && ok "both sides: ${a##*left, }" || bad "the host's $a, the guest's $b"
    ;;
  stages|rotation|effects|live|looks-online)
    [ -d "${LOOKS:-}" ] || { bad "$c: no folder LOOKS"; continue; }
    python "$here/looks_check.py" --exe "$exe" --looks "$LOOKS" --out "$out/$c" "$c" || fail=1
    ;;
  *) bad "unknown check $c" ;;
  esac
done
[ $fail = 0 ] && echo "NUCLEUS PAGE OK" || echo "NUCLEUS PAGE FAILED (logs: $out)"
exit $fail
