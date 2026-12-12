#!/bin/bash
# Efficiency guard (docs/rust-port/notes/efficiency.md): one noise-free cost number per commit, user-space INSTRUCTIONS
# RETIRED per fight tick on the game thread (not wall time, so other load on the machine does not move it). Needs an exe
# built with `--features effprof` (melee_core/src/effprof.rs): the counters open on the game thread and count only
# inside `Engine::tick`, so boot, scene loads and the helper threads (whose polling makes a process-wide `perf stat`
# vary by ~10% run to run) are not in it. The first SKIP ticks (default 60: the match intro's first frames) are left out.
# Fails when a scenario's mean is more than THRESH percent (default 1) over eff_baseline.tsv.
#   bash tools/rust-port/perf/effguard.sh [--exe EXE] [--cpu N] [--runs R] [--update] [--scenarios "a b"] [--keep DIR]
# Headless (no window, no render, no OS input); every run under `timeout`. Needs perf_event_paranoid <= 2.
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; repo="$(cd "$here/../../.." && pwd)"; cd "$repo"
ws="${GW_WORKSPACE:-E:/Projects/Melee Workspace}"
[ -z "${GW_ISO_VANILLA:-}" ] && [ -f "$ws/.env" ] && { set -a; . "$ws/.env"; set +a; }
[ -n "${GW_ISO_VANILLA:-}" ] || { echo "effguard: GW_ISO_VANILLA not set" >&2; exit 2; }
exe="build/cargo/${PROFILE:-release}/melee"; [ -e "$exe" ] || exe="$exe.exe"
cpu=""; runs=1; update=0; scenarios="pad_falcon_fox_fd cpu_fox_falco_dl"; keep=""
thresh="${THRESH:-1}"; skip="${SKIP:-60}"
while [ $# -gt 0 ]; do case "$1" in
  --exe) exe="$2"; shift ;; --cpu) cpu="$2"; shift ;; --runs) runs="$2"; shift ;; --update) update=1 ;;
  --scenarios) scenarios="$2"; shift ;; --keep) keep="$2"; shift ;; *) echo "effguard: unknown option $1" >&2; exit 2 ;; esac; shift; done
base="$here/eff_baseline.tsv"
tmp="${TEMP:-${TMPDIR:-/tmp}}/effguard.$$"; mkdir -p "$tmp"; trap 'rm -rf "$tmp"' EXIT
pin=(); [ -n "$cpu" ] && pin=(taskset -c "$cpu")
export MELEE_INPUT=n MELEE_PAD_IGNORE_ADAPTER=1 MELEE_WINDOW_HIDDEN=1 MELEE_WINDOW_UNFOCUSED=1 MELEE_VOLUME=0 MELEE_VSYNC=off

# count <scenario> <frames> <report>: one effprof run; prints the mean instructions per measured tick
count() {
  local s=$1 f=$2 rep=$3 pre
  pre=$(awk -F'\t' -v s="$s" '$1==s{print $2}' tools/rust-port/engine/pre_draws.tsv 2>/dev/null)
  MELEE_EFFPROF="$rep" MELEE_EFFPROF_SKIP="$skip" MELEE_WINDOW_TITLE="effguard: $s" MELEE_ENGINE_PRE_DRAWS="${pre:-0}" timeout 600 \
    "${pin[@]}" "$exe" golden --engine tu --iso "$GW_ISO_VANILLA" --scenario "$s" --frames "$f" --out "$tmp/g.csv" >"$tmp/log" 2>&1 \
    || { echo "FAIL effguard: $s exited non-zero" >&2; grep -v archive "$tmp/log" | tail -3 >&2; return 1; }
  [ -s "$rep" ] || { echo "FAIL effguard: no effprof report (exe not built with --features effprof, or perf_event_open refused)" >&2; grep effprof "$tmp/log" >&2; return 1; }
  awk '/^\[tick_instructions\]/{for(i=1;i<=NF;i++) if($i=="mean") print int($(i+1)+0.5)}' "$rep"
}
frames_of() { case $1 in pad_*) echo 1801 ;; *) echo 3601 ;; esac; }
declare -A res
for s in $scenarios; do
  N=$(frames_of "$s"); best=""
  for r in $(seq "$runs"); do
    rep="$tmp/$s.$r.txt"
    ipt=$(count "$s" "$N" "$rep") || exit 1
    [ -n "$keep" ] && { mkdir -p "$keep"; cp "$rep" "$keep/"; }
    echo "effguard: $s run $r: $ipt instructions/tick ($(awk '/^\[tick_instructions\]/{$1="";print}' "$rep" | sed 's/^ //'))"
    { [ -z "$best" ] || [ "$ipt" -lt "$best" ]; } && best=$ipt
  done
  res[$s]=$best
done
if [ $update = 1 ]; then
  { printf '# scenario\tgame-thread instructions:u per fight tick (effprof mean, golden --frames N, first %s ticks skipped; %s; %s)\n' "$skip" "$(date +%F)" "$(git rev-parse --short HEAD)"
    for s in $scenarios; do printf '%s\t%s\n' "$s" "${res[$s]}"; done; } > "$base"
  echo "effguard: baseline written to $base"; exit 0
fi
[ -f "$base" ] || { echo "FAIL effguard: no baseline ($base); run with --update"; exit 1; }
fail=0
for s in $scenarios; do
  b=$(awk -F'\t' -v s="$s" '$1==s{print $2}' "$base"); v=${res[$s]}
  [ -n "$b" ] || { echo "skip effguard $s: no baseline row"; continue; }
  pct=$(python3 -c "print(f'{($v-$b)/$b*100:+.2f}')")
  if python3 -c "import sys; sys.exit(0 if $v <= $b*(1+$thresh/100) else 1)"; then echo "ok   effguard $s $v instr/tick (baseline $b, $pct%)"
  else echo "FAIL effguard $s $v instr/tick > baseline $b + $thresh% ($pct%)"; fail=1; fi
done
exit $fail
