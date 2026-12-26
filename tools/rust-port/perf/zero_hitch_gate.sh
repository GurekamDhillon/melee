#!/bin/bash
export MELEE_WINDOW_HIDDEN=${MELEE_WINDOW_HIDDEN:-1}  # agents' game windows are invisible (MELEE_WINDOW_HIDDEN=0 shows them)
# Zero-hitch gate (docs/rust-port/notes/zero-hitch.md): fixed scripted scenarios in REAL TIME (no turbo, windowed,
# vsync on) with the frame profiler on; FAILS if any frame interval or tick is over 16.7 ms, and prints each offender
# with its cause (zero_hitch_check.py).
#
#   EXE=build/cargo/release/melee.exe MODS=build/mods OUT=build/zerohitch bash tools/rust-port/perf/zero_hitch_gate.sh [scenario...]
#
# Scenarios (default: all): vanilla_bf (title -> menus -> VS, 4 CPUs on Battlefield, results -> CSS -> second match),
# vanilla_fod (a CPU match on Fountain of Dreams through --match, results), envoy (camp -> picker -> fights 1-5 with
# tagauto, wave2, a Shifting road, drops, picks, shop; the boss if reached), and the _nointerp / _60 variants:
# INTERP=off, FPS=60 apply to every scenario of the run (e.g. INTERP=off bash ... envoy).
# The gate does NOT take buildlock/runlight itself: wrap it (heavy lock AND the light slot, machine quiet):
#   buildlock.sh run port/zerolag runlight.sh zerolag bash tools/rust-port/perf/zero_hitch_gate.sh
# Each scenario is killed after GATE_TIMEOUT seconds (default 540) so a slow run cannot hold the locks; run the
# scenarios as separate short holds (one scenario per lock hold) on a shared machine.
# vanilla_walk is the real VS path (opening -> title -> main menu -> VS -> the port's character and stage selects ->
# Final Destination with 2 CPUs, play/walk_vs_fd_2cpu.txt): its match setup tick has no loading scene before it.
# Two more scenarios, not in the default set (name them): lab (the Item Lab's whole pad script, lab_pad.py: every item
# fired, equipped, stacked, then "Add all"; ~34400 ticks, its own 900 s timeout) and items (the envoy route with every
# item of envoy_data's table held from fight 1).
# The pipeline warm list (melee_gx render.rs) is kept in $OUT/gpucache across runs, as a player's stays beside the
# exe: a first run on a machine fills it, later runs compile at start-up, off the frame path.
# GW_ISO_VANILLA must be set (never printed). CARD: a memory card folder with a save (default: the exe's card/).
# RELEASE EXE ON PURPOSE (notes/buildspeed.md): frame times are measured on the release profile, not `fast`.
set -u
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
exe=${EXE:-$repo/build/cargo/release/melee.exe}
mods_src=${MODS:-$repo/build/mods}
out=${OUT:-$repo/build/zerohitch}
build=${BUILD_LABEL:-$(git -C "$repo" rev-parse --short HEAD 2>/dev/null)}
[ -n "${GW_ISO_VANILLA:-}" ] || { echo "gate: GW_ISO_VANILLA is not set"; exit 2; }
card=${CARD:-$(dirname "$exe")/card}
[ -d "$card/USA" ] || { echo "gate: no memory card at CARD (a folder with USA/Card A)"; exit 2; }
scen=("$@"); [ ${#scen[@]} -gt 0 ] || scen=(vanilla_bf vanilla_walk vanilla_fod envoy)
mkdir -p "$out"
# nothing else may run: other melee/cargo/rustc/link processes make the numbers meaningless
busy=$(powershell.exe -NoProfile -Command "(Get-Process melee*,cargo,rustc,link -ErrorAction SilentlyContinue | Measure-Object).Count" | tr -d '\r')
[ "${busy:-0}" = 0 ] || { echo "gate: $busy melee/cargo/rustc/link process(es) running: the machine is not quiet"; [ -n "${GATE_ALLOW_BUSY:-}" ] || exit 3; }

fail=0
run() {  # name, frames, env..., -- , args...
  local name=$1 frames=$2; shift 2
  local envs=() ; while [ "$1" != "--" ]; do envs+=("$1"); shift; done; shift
  local d="$out/$name"; rm -rf "$d"; mkdir -p "$d/bin" "$d/save"
  cp "$exe" "$d/bin/melee.exe"; cp -r "$card" "$d/card"
  local m="$d/mods"; mkdir -p "$m"
  [ -n "${NEED_MODS:-}" ] && cp "$mods_src/envoy_sim.wasm" "$mods_src/envoy_ui.wasm" "$m/" && cp -r "$repo/rust/mods/envoy_ui/art" "$m/envoy_ui"
  echo "-- $name (${frames} ticks, real time)"
  # MELEE_WINDOW_OFFSCREEN=0: the frame times include the real swapchain present (a hidden run presents offscreen otherwise)
  ( cd "$d/bin" && env MELEE_VOLUME=0 MELEE_PROFILE=1 MELEE_FULLSCREEN=off MELEE_WINDOW_OFFSCREEN=0 \
      MELEE_WINDOW_TITLE="${GATE_TITLE:-zerolag agent: gate} $name ($build)" MELEE_CARD_PATH="$d/card" MELEE_ENVOY_DIR="$d/save" \
      MELEE_GPUCACHE="$out/gpucache" \
      MELEE_WASM_MODS="$m" ${INTERP:+MELEE_INTERP=$INTERP} ${FPS:+MELEE_FPS_CAP=$FPS} "${envs[@]}" \
      timeout "${TIMEOUT1:-${GATE_TIMEOUT:-540}}" ./melee.exe play --iso "$GW_ISO_VANILLA" --max-frames "$frames" "$@" >"$d/run.log" 2>&1 )
  local p; p=$(ls -t "$d/bin/profiles/"profile-*.csv 2>/dev/null | head -1)
  [ -n "$p" ] || { echo "FAIL $name: no profile written (see $d/run.log)"; fail=1; return; }
  python "$here/zero_hitch_check.py" "$p" --label "$name" ${BUDGET:+--budget $BUDGET} || fail=1
  [ -n "${GATE_KEEP_EXE:-}" ] || rm -f "$d/bin/melee.exe"
}

for s in "${scen[@]}"; do
  case "$s" in
    vanilla_bf)  NEED_MODS= run vanilla_bf 9000 MELEE_PAD_SCRIPT="$repo/tools/rust-port/play/retail_full.txt" -- --skip-intro --time-secs 30;;
    vanilla_walk) NEED_MODS= run vanilla_walk 2600 MELEE_PAD_SCRIPT="$repo/tools/rust-port/play/walk_vs_fd_2cpu.txt" MELEE_PAD_IGNORE_ADAPTER=1 --;;
    vanilla_fod) NEED_MODS= run vanilla_fod 3000 -- --match "fox/cpu9,falco/cpu9,FOUNTAIN OF DREAMS" --time-secs 30 --quit-at-results;;
    vanilla_zerolag)  # vanilla only (Brawl files hidden): real menus to FD, then a fast match start on each legal stage
                 NEED_MODS= run vzl_walk 2600 MELEE_BRAWL_ABSENT=1 MELEE_PAD_SCRIPT="$repo/tools/rust-port/play/walk_vs_fd_2cpu.txt" MELEE_PAD_IGNORE_ADAPTER=1 --
                 for st in fd bf ps ys dl fod; do  # play/fastpick_<stage>.txt: real menus, A the frame after the cursor lands
                   NEED_MODS= run "vzl_$st" 1900 MELEE_BRAWL_ABSENT=1 MELEE_PAD_SCRIPT="$repo/tools/rust-port/play/fastpick_$st.txt" MELEE_PAD_IGNORE_ADAPTER=1 --
                 done;;
    envoy)       NEED_MODS=1 run envoy ${ENVOY_TICKS:-9000} MELEE_ENVOY_CAMP=1 MELEE_PAD_SCRIPT="$repo/tools/rust-port/envoy/camp_pad.txt" MELEE_PAD_CHANNELS=03 \
                   MELEE_ENVOY_TEST_P1CPU=1 MELEE_ENVOY_BOSS=petey "MELEE_ENVOY_TEST_DRIVES=ember,bolt,tagauto,wave2,shift,dropall/ember,bolt" --;;
    items)       all=$(python -c "import re,sys;print(','.join(re.findall(r'Item \{ id: \w+, key: \"([a-z_]+)\"',open(sys.argv[1],encoding='utf-8').read())))" "$repo/rust/mods/envoy_data/src/items.rs")
                 NEED_MODS=1 run items ${ENVOY_TICKS:-9000} MELEE_ENVOY_CAMP=1 MELEE_PAD_SCRIPT="$repo/tools/rust-port/envoy/camp_pad.txt" MELEE_PAD_CHANNELS=03 \
                   MELEE_ENVOY_TEST_P1CPU=1 MELEE_ENVOY_BOSS=petey MELEE_MOD_FUEL_LOG=1 "MELEE_ENVOY_TEST_DRIVES=$all,tagauto,wave2,shift,dropall/ember,bolt" --;;
    lab)         mkdir -p "$out/lab.pad"; python "$repo/tools/rust-port/envoy/lab_pad.py" > "$out/lab.pad/lab_pad.txt"
                 lf=$(head -1 "$out/lab.pad/lab_pad.txt" | grep -oE "[0-9]+ frames" | grep -oE "[0-9]+")
                 TIMEOUT1=900 NEED_MODS=1 run lab $((lf + 200)) MELEE_ENVOY_CAMP=lab MELEE_PAD_SCRIPT="$out/lab.pad/lab_pad.txt" MELEE_PAD_IGNORE_ADAPTER=1 MELEE_PAD_CHANNELS=01 \
                   MELEE_WIDESCREEN=1 MELEE_WINDOW=1280x720 --;;
    *) echo "gate: unknown scenario $s"; fail=1;;
  esac
done
[ $fail = 0 ] && echo "ZERO-HITCH GATE OK" || echo "ZERO-HITCH GATE FAILED"
exit $fail
