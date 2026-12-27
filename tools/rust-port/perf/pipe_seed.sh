#!/usr/bin/env bash
# pipe_seed.sh: fill the pipeline warm list (melee_gx render.rs `warmlist`, gpucache/pipelines-<layout>-<size>.bin) with
# every fighter an Envoy run can spawn (envoy_sim CPU_POOL), every VS stage, the Nucleus menu page and the Envoy effects, so a fresh install or a new build
# compiles them all at start-up (off the frame path, before the camp) instead of on the frame a wave brings a new
# fighter in (39-43 ms "GPU pipelines" frames before; notes/zero-hitch.md "Pipeline warm list").
#   EXE=<melee.exe> [MODS=<envoy mods dir>] [CARD_MASTER=<test card>] [MELEE_GPUCACHE=<dir>] pipe_seed.sh [out dir]
# STAGES=0 leaves the matches out. The Nucleus page and the Envoy run need CARD_MASTER (the files of a card with a save).
# Hidden windows, MELEE_VOLUME=0, turbo, a hard timeout per run. The list is local GPU state, never committed.
set -u
: "${EXE:?}" "${GW_ISO_VANILLA:?}"
here=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-$(dirname "$EXE")/pipe_seed}; mkdir -p "$out"
# every VS stage (an Envoy stage shift or a gauntlet room can land on any), one per match
stages=("FINAL DESTINATION" "BATTLEFIELD" "YOSHI'S STORY" "FOUNTAIN OF DREAMS" "POKEMON STADIUM" "DREAM LAND N64"
        "PEACH'S CASTLE" "KONGO JUNGLE" "BRINSTAR" "CORNERIA" "ONETT" "MUTE CITY" "RAINBOW CRUISE" "JUNGLE JAPES"
        "GREAT BAY" "HYRULE TEMPLE" "BRINSTAR DEPTHS" "YOSHI'S ISLAND" "GREEN GREENS" "FOURSIDE" "MUSHROOM KINGDOM"
        "MUSHROOM KINGDOM II" "VENOM" "POKE FLOATS" "BIG BLUE" "ICICLE MOUNTAIN" "FLAT ZONE" "YOSHI'S ISLAND N64"
        "KONGO JUNGLE N64")
# the Brawl SSE maps (GD stages, explore.rs) when the owner's files are there: every section is drawn in the first
# second (the warm-up draw), so a short match seeds all their material pipelines
[ -n "${MELEE_BRAWL_LOCAL:-}" ] && stages+=(lake jungle)
# envoy_sim CPU_POOL (the foes a wave can bring) and the two starters, as --match names, two per match
pairs=("falcon dk" "fox gw" "kirby bowser" "link luigi" "mario marth" "mewtwo ness" "peach pikachu" "jigglypuff samus"
       "yoshi falco" "younglink drmario" "roy pichu" "zelda sheik")
[ "${STAGES:-1}" = 0 ] && stages=()
i=0
while [ $i -lt ${#stages[@]} ]; do
  p=${pairs[$((i % ${#pairs[@]}))]}; st=${stages[$i]}; i=$((i + 1))
  set -- $p
  echo "-- $1 + $2 on $st"
  env MELEE_WINDOW_HIDDEN=1 MELEE_VOLUME=0 MELEE_FULLSCREEN=off MELEE_TURBO=1 MELEE_WINDOW_TITLE="pipe_seed: $1 $2" \
    timeout "${RUN_TIMEOUT:-300}" "$EXE" play --iso "$GW_ISO_VANILLA" --widescreen --windowed --window 1280x720 \
    --match "$1/cpu9,$2/cpu9,$st" --max-frames "${FRAMES:-1500}" >"$out/$i-$1-$2.log" 2>&1
done
if [ -n "${CARD_MASTER:-}" ]; then
  # the Nucleus menu page, its Sort and filter page and its keyboard, against the made-up site (fixture.py)
  o="$out/nucleus"; rm -rf "$o"; mkdir -p "$o/nuc" "$o/mods" "$o/card/USA/Card A"; cp "$CARD_MASTER/"* "$o/card/USA/Card A/"
  echo "-- nucleus page"
  port=$(python -c "import socket; s=socket.socket(); s.bind(('127.0.0.1',0)); print(s.getsockname()[1])" | tr -d '\r')
  python "$here/nucleus/fixture.py" --port "$port" >"$o/site.log" 2>&1 & site=$!
  trap 'kill "$site" 2>/dev/null' EXIT
  for n in $(seq 50); do grep -q "^fixture:" "$o/site.log" && break; sleep 0.1; done
  env MELEE_WINDOW_HIDDEN=1 MELEE_VOLUME=0 MELEE_FULLSCREEN=off MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_TITLE="pipe_seed: nucleus page" \
    MELEE_NUCLEUS_PAGE=1 MELEE_NUCLEUS_API="http://127.0.0.1:$port" MELEE_NUCLEUS_DIR="$o/nuc" MELEE_MODS_DIR="$o/mods" \
    MELEE_CARD_PATH="$o/card" MELEE_PAD_SCRIPT="$here/nucleus/find_pad.txt" MELEE_PAD_CHANNELS=01 \
    timeout "${RUN_TIMEOUT:-300}" "$EXE" play --iso "$GW_ISO_VANILLA" --skip-intro --no-audio --widescreen --windowed --window 1280x720 \
    --max-frames 1900 >"$o/run.log" 2>&1
  n=$(grep -acE "^nucleus (options|search): closed" "$o/run.log")
  [ "$n" -ge 2 ] || echo "pipe_seed: the Nucleus page's walk did not reach both of its pages (see $o/run.log)"
fi
if [ -n "${MODS:-}" ] && [ -n "${CARD_MASTER:-}" ]; then
  # one Envoy run through the effects (drives, every item, tags, waves, stage shift, combo breaks). The shader effect
  # quads (melee_gx::vfx, envoy-vfx.md) are not in the warm list: their pipelines (one shader, three pipelines) are
  # built at start-up whenever a UI mod is loaded (envoy_fx.rs, `pre-warmed at start-up` in the log); this run
  # makes the driver cache them and checks the log line is there.
  o="$out/envoy"; rm -rf "$o"; mkdir -p "$o/save" "$o/card/USA/Card A"; cp "$CARD_MASTER/"* "$o/card/USA/Card A/"
  echo "-- envoy"
  (cd "$o" && env MELEE_WINDOW_HIDDEN=1 MELEE_VOLUME=0 MELEE_FULLSCREEN=off MELEE_TURBO=1 MELEE_WINDOW_TITLE="pipe_seed: envoy" \
    MELEE_WASM_MODS="$MODS" MELEE_ENVOY_DIR="$o/save" MELEE_CARD_PATH="$o/card" MELEE_ENVOY_CAMP=1 MELEE_PAD_SCRIPT="$here/envoy/camp_pad.txt" \
    MELEE_PAD_CHANNELS=03 MELEE_ENVOY_TEST_P1CPU=1 MELEE_ENVOY_BOSS=petey MELEE_PAD_NO_PAUSE=1 \
    "MELEE_ENVOY_TEST_DRIVES=ember,bolt,spark_ring,glide_wake,shine_bell,hop_shot,ledge_spikes,whiff_echo,roll_mines,smash_quake,moon_drops,coin_magnet,homing_ink,fire_lace,tagauto,wave2,shift,dropall/ember,bolt" \
    timeout "${RUN_TIMEOUT:-600}" "$EXE" play --iso "$GW_ISO_VANILLA" --widescreen --windowed --window 1280x720 \
    --max-frames "${ENVOY_FRAMES:-20000}" >"$o/run.log" 2>&1)
  grep -a -m1 "envoy fx: armed" "$o/run.log" || echo "pipe_seed: the effect pipelines were not built (no 'envoy fx: armed' line)"
fi
d=${MELEE_GPUCACHE:-$(dirname "$EXE")/gpucache}
ls -la "$d" 2>/dev/null | grep pipelines- || echo "no warm list written in $d"
