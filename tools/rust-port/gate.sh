#!/bin/bash
export MELEE_WINDOW_HIDDEN=${MELEE_WINDOW_HIDDEN:-1}  # agents' game windows are invisible (MELEE_WINDOW_HIDDEN=0 shows them)
# The consolidation gate (docs/rust-port/notes/consolidation.md section 4). Run from anywhere; needs GW_ISO_VANILLA
# (the workspace .env, never printed) and, for the diff part, C snapshots (tools/rust-port/snap/dump.sh).
#   [RELEASE=1] bash tools/rust-port/gate.sh [--engine legacy] [--update-progress] [--skip-build] [--scenarios a,b]
#   PROFILE (default fast; RELEASE=1 = release): cargo profile of the exe under test; non-release builds go through cargo_fast.sh
#   (notes/fastbuild.md, notes/buildspeed.md). The snapshot perf guard (4) runs only on release: RELEASE=1 gate.sh for it.
#   Hashes are byte-identical between fast and release (notes/buildspeed.md); candidate/packaging/perf builds stay release.
# Checks (any failure exits non-zero):
#   1. each golden scenario matches its CSV from frame 0 for at least the count recorded for the engine in
#      docs/rust-port/engine_progress.tsv (latest step's row per scenario/engine);
#   2. baseline files tools/rust-port/diff/baseline/*.txt have not grown (baseline_max.tsv), and
#      `melee diff --frames` shows no difference outside the baseline in the subsystems of docs/rust-port/migrated.txt
#      at the sampled frames of tools/rust-port/diff/frames.tsv (capped at the engine's count);
#   3. tools/rust-port/lint_logic.py introduces no new violations (when the script exists),
#      tools/rust-port/semantics_lint.py finds no console-arithmetic violation in the game crates, and
#      tools/rust-port/rbstatics_lint.py finds no unreviewed heap-owning static a rollback load could rewind, and
#      tools/rust-port/viewlogic_lint.py finds no unreviewed read of a window-dependent camera value.
# --update-progress appends the measured counts (only when none went down) and lowers baseline_max.tsv.
set -u
# One cargo target dir per worktree (notes/buildspeed.md): a CARGO_TARGET_DIR shared by worktrees makes lanes overwrite each
# other's rlibs (cargo hashes workspace crates by workspace-relative path, so two trees get the same file names).
# A target dir outside this worktree is ignored (build/cargo here, from .cargo/config.toml) unless ALLOW_SHARED_TARGET=1.
_repo_for_target="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
if [ -n "${CARGO_TARGET_DIR:-}" ] && [ -z "${ALLOW_SHARED_TARGET:-}" ]; then
  case "$(cd "$CARGO_TARGET_DIR" 2>/dev/null && pwd || echo "$CARGO_TARGET_DIR")/" in
    "$_repo_for_target"/*) ;;
    *) echo "$(basename "$0"): ignoring CARGO_TARGET_DIR=$CARGO_TARGET_DIR (outside this worktree; ALLOW_SHARED_TARGET=1 keeps it)" >&2; unset CARGO_TARGET_DIR ;;
  esac
fi
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
cd "$repo"
# Linux (notes/linux.md): no `python` on PATH means python3; the exe has no .exe suffix
command -v python >/dev/null 2>&1 || python() { python3 "$@"; }
engine=tu; update=0; build=1; only=""
while [ $# -gt 0 ]; do
  case "$1" in
    --engine) engine="$2"; shift ;;
    --update-progress) update=1 ;;
    --skip-build) build=0 ;;
    --scenarios) only="$2"; shift ;;
    *) echo "gate: unknown option $1" >&2; exit 2 ;;
  esac; shift
done
ws="${GW_WORKSPACE:-E:/Projects/Melee Workspace}"
if [ -z "${GW_ISO_VANILLA:-}" ] && [ -f "$ws/.env" ]; then set -a; . "$ws/.env"; set +a; fi
[ -n "${GW_ISO_VANILLA:-}" ] || { echo "gate: GW_ISO_VANILLA not set" >&2; exit 2; }
export MELEE_WINDOW_UNFOCUSED=1
case "$engine" in tu) ;; legacy) echo "gate: the legacy model was removed (consolidation step 19)" >&2; exit 2 ;; *) echo "gate: unknown engine '$engine' (tu)" >&2; exit 2 ;; esac
profile="${PROFILE:-$([ -n "${RELEASE:-}" ] && echo release || echo fast)}"
case "$profile" in release|fast|perf) ;; *) echo "gate: unknown PROFILE '$profile' (release|fast|perf)" >&2; exit 2 ;; esac
exe="${CARGO_TARGET_DIR:-$repo/build/cargo}/$profile/melee.exe"
[ -e "$exe" ] || [ ! -e "${exe%.exe}" ] || exe="${exe%.exe}"
# the system temp may not be writable (a sandboxed agent shell: the checks below would compare empty files): probe it
tmp="${TEMP:-${TMPDIR:-/tmp}}/gate.$$"
mkdir -p "$tmp" 2>/dev/null && : > "$tmp/.probe" 2>/dev/null || { tmp="$repo/build/tmp/gate.$$"; mkdir -p "$tmp"; }
fail=0
# A commit whose subject says it is not ready (WIP / "NOT merge-ready") must not reach rust-port: 05170ab54 did
# (2026-11-23) and made online fights flicker. Checked against the upstream rust-port when it is known.
base=$(git rev-parse -q --verify pub/rust-port 2>/dev/null || git rev-parse -q --verify origin/rust-port 2>/dev/null)
if [ -n "$base" ]; then
  wip=$(git log --format='%h %s' "$base"..HEAD 2>/dev/null | grep -E '\(NOT merge-ready\)|NOT MERGE-READY|^[0-9a-f]+ (WIP|DO NOT MERGE)( |:|$)' || true)
  if [ -n "$wip" ]; then echo "FAIL wip: commits marked not merge-ready are on this branch:"; echo "$wip"; fail=1; fi
fi
if [ $build = 1 ]; then
  if [ "$profile" = release ]; then
    (cd rust && set -o pipefail && CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo build -p melee --release 2>&1 | tail -2) || { echo "FAIL build: cargo build failed, the checks below would run a stale exe"; exit 1; }
  else
    (set -o pipefail && bash tools/rust-port/cargo_fast.sh build -p melee --profile "$profile" 2>&1 | tail -2) || { echo "FAIL build: cargo build failed, the checks below would run a stale exe"; exit 1; }
  fi
  # Owner and release builds use `--features real-net` (Slippi's wss matchmaking, P2P); code behind it compiles only
  # with it, so a signature change can break it unseen (2026-11-27, mu_play.rs). Type-check it on every gate.
  (cd rust && set -o pipefail && cargo check -p melee --features real-net 2>&1 | tail -2) || { echo "FAIL build: cargo check -p melee --features real-net failed"; fail=1; }
fi
# again after the build: on a fresh Linux tree neither name existed above, so `melee.exe` was kept
[ -e "$exe" ] || [ ! -e "${exe%.exe}" ] || exe="${exe%.exe}"
progress=docs/rust-port/engine_progress.tsv
declare -A counts
scenarios="pad_falcon_fox_fd pad_marth_sheik_bf cpu_fox_falco_dl cpu_peach_samus_ys_items"
[ -n "$only" ] && scenarios="${only//,/ }"
for s in $scenarios; do
  idle=""; case $s in cpu_*) idle="--idle-pads" ;; esac
  if [ "$engine" = tu ]; then
    # the consolidated engine (melee_engine): frames written as they are produced, so a later crash keeps the count.
    # Pre-match draws of subsystems the engine has not taken over yet (memory-card trophy pick, stage init, BGM pick):
    # tools/rust-port/engine/pre_draws.tsv, shrinking to empty. A scenario with a row is compared with the seed column
    # (and so the hash): the particle system's draws must agree with the C build's. One without a row is not.
    pre=$(awk -F'	' -v s="$s" '$1==s{print $2}' tools/rust-port/engine/pre_draws.tsv 2>/dev/null)
    seedflag=""  # the seed column is compared for every scenario (the CPU ones need no pre-draws: round 8 matched all 3601 rows with it)
    MELEE_ENGINE_PRE_DRAWS="${pre:-0}" "$exe" golden --engine tu --iso "$GW_ISO_VANILLA" --scenario "$s" --frames "${ENGINE_FRAMES:-3601}" --out "$tmp/$s.csv" >"$tmp/$s.log" 2>&1 || true
    [ -f "$tmp/$s.csv" ] || : > "$tmp/$s.csv"
    n=$(python tools/rust-port/compare_golden.py "docs/rust-port/golden/$s.csv" "$tmp/$s.csv" --allow-short $seedflag --print-count 2>/dev/null | awk '/^COUNT/{print $2}'); n=${n:-0}
  else
  "$exe" golden --engine legacy --iso "$GW_ISO_VANILLA" --scenario "$s" $idle --out "$tmp/$s.csv" >"$tmp/$s.log" 2>&1
  n=$(python tools/rust-port/compare_golden.py "docs/rust-port/golden/$s.csv" "$tmp/$s.csv" --allow-short --print-count | awk '/^COUNT/{print $2}')
  fi
  want=$(awk -F'\t' -v s="$s" -v e="$engine" 'NR>1 && $2==s && $3==e {w=$4} END{print w+0}' "$progress")
  counts[$s]=$n
  if [ "${n:-0}" -lt "$want" ]; then echo "FAIL golden $s: $n frames match, recorded $want"; fail=1; else echo "ok   golden $s: $n frames match (recorded $want)"; fi
done
# rollback on the engine: a short synctest (consolidation.md step 17)
if [ "$engine" = tu ] && [ -z "$only" ]; then
  if "$exe" synctest --engine tu --depth 4 --frames "${SYNCTEST_FRAMES:-240}" --golden docs/rust-port/golden/pad_falcon_fox_fd.csv >"$tmp/synctest.log" 2>&1; then echo "ok   synctest: $(grep 'melee: engine synctest' "$tmp/synctest.log" | cut -c8-)"; else echo "FAIL synctest (see $tmp/synctest.log)"; fail=1; fi
fi
# boundary checks (melee hardening-check, src/hardening.rs): peers' and files' match settings refused or clamped, the
# JPEG codec's failure path, and a fixed-seed pass of mutated retail archives through the parser and the decoder
if [ "$engine" = tu ] && [ -z "$only" ]; then
  if "$exe" hardening-check --iso "$GW_ISO_VANILLA" --fuzz-iters "${HARDENING_FUZZ:-400}" >"$tmp/hardening.log" 2>&1; then echo "ok   hardening: $(grep -c '^ok ' "$tmp/hardening.log") groups; $(grep '^ok   archive fuzz' "$tmp/hardening.log" | cut -c19-)"; else echo "FAIL hardening (see $tmp/hardening.log)"; grep -E '^FAIL|^fuzz case' "$tmp/hardening.log" | tail -3; fail=1; fi
fi
# async GX decode in rollback runs (melee gx-ticket-check, melee_gx/src/asynccheck.rs): the present gets exactly its tick's
# shown frame by ticket, quiet resimulated frames close none and their state reaches the decoder
if [ "$engine" = tu ] && [ -z "$only" ]; then
  if "$exe" gx-ticket-check >"$tmp/gxticket.log" 2>&1; then echo "ok   gx tickets: $(grep -c '^ok ' "$tmp/gxticket.log") checks"; else echo "FAIL gx ticket check (see $tmp/gxticket.log)"; grep FAIL "$tmp/gxticket.log" | head -3; fail=1; fi
fi
# render interpolation's refusal (melee interp-switch-check, rv45): only in a rollback run whose GX decode is on its
# thread (not a run without arena trim), the overlay's row then saves for the next launch, the loop keeps it off
if [ "$engine" = tu ] && [ -z "$only" ]; then
  if "$exe" interp-switch-check >"$tmp/interpsw.log" 2>&1; then echo "ok   interp switch: $(grep -c '^ok ' "$tmp/interpsw.log") checks"; else echo "FAIL interp switch check (see $tmp/interpsw.log)"; grep FAIL "$tmp/interpsw.log" | head -3; fail=1; fi
fi
# the rollback GX mode (melee gx-mode, play_net::rollback_gx_mode): this exe (its host mask known) decodes on the thread; a
# copy without its mask (Linux: stripped, no .snapmask; Windows: no .pdb / .snapmask beside it) keeps the decode in the tick
if [ "$engine" = tu ] && [ -z "$only" ]; then
  gm1=$(env -u MELEE_GX_SYNC "$exe" gx-mode 2>&1 | grep '^gx-mode:'); nm="$tmp/nomask/$(basename "$exe")"; mkdir -p "$tmp/nomask"; cp "$exe" "$nm"
  case "$(uname -s)" in Linux) strip --strip-all "$nm" 2>/dev/null ;; esac
  gm2=$(env -u MELEE_GX_SYNC "$nm" gx-mode 2>&1 | grep '^gx-mode:'); rm -rf "$tmp/nomask"
  # render interpolation keeps the decode in the tick, even with the mask and MELEE_GX_SYNC=0
  gm3=$(MELEE_INTERP=1 MELEE_GX_SYNC=0 "$exe" gx-mode 2>&1 | grep '^gx-mode:')
  case "$gm1|$gm2|$gm3" in "gx-mode: thread"*"|gx-mode: tick (host mask: none)|gx-mode: tick"*) echo "ok   rollback GX mode: $gm1; without its mask: $gm2; with interpolation: $gm3";; *) echo "FAIL rollback GX mode: '$gm1' / without its mask '$gm2' / with interpolation '$gm3'"; fail=1;; esac
fi
# render interpolation in rollback runs (tools/rust-port/interp_rollback_check.sh, rv26 H1/H2): a synctest (async GX and
# GX in the tick) and a loopback netplay pair with MELEE_INTERP=1: no crash, no mismatch, a flat system heap
if [ "$engine" = tu ] && [ -z "$only" ] && [ "${INTERP_CHECK:-1}" != 0 ]; then
  if bash tools/rust-port/interp_rollback_check.sh "$exe" "$tmp/interp" >"$tmp/interp.log" 2>&1; then echo "ok   interpolation in rollback runs: $(grep -c '^synctest\|^netplay' "$tmp/interp.log") runs ($(grep -o 'system heap +[-0-9]* KB' "$tmp/interp.log" | tail -1))"; else echo "FAIL interpolation in rollback runs (see $tmp/interp.log)"; grep 'FAIL\|panicked\|double free' "$tmp/interp.log" | head -4; fail=1; fi
fi
# scripted netplay plays the same game whatever the timing and the GX decode path (tools/rust-port/netplay/np_det_check.sh,
# rv25): a headless pair and a hidden-window pair (async GX, presented by ticket) on the same scripts and seed
if [ "$engine" = tu ] && [ -z "$only" ] && [ "${NP_DET:-1}" != 0 ]; then
  if bash tools/rust-port/netplay/np_det_check.sh "$exe" "$tmp/npdet" >"$tmp/npdet.log" 2>&1; then echo "ok   np script determinism: $(grep -c 'with different hashes' "$tmp/npdet.log") comparisons, headless = windowed (async GX)"; else echo "FAIL np script determinism (see $tmp/npdet.log)"; grep FAIL "$tmp/npdet.log" | head -3; fail=1; fi
fi
# scripted Slippi-wire loopback pairs (tools/rust-port/slippi/slippi_script_check.sh, rv30): host = guest, two runs equal,
# the script fed from online frame delay + 1, once per frame in order; delay 0 too (SLIPPI_SCRIPT_D0=0 skips it)
if [ "$engine" = tu ] && [ -z "$only" ] && [ "${SLIPPI_SCRIPT:-1}" != 0 ]; then
  if bash tools/rust-port/slippi/slippi_script_check.sh "$exe" "$tmp/slpscript" >"$tmp/slpscript.log" 2>&1; then echo "ok   scripted Slippi wire: $(grep -c ' frames in both' "$tmp/slpscript.log") comparisons, script from online frame delay + 1"; else echo "FAIL scripted Slippi wire (see $tmp/slpscript.log)"; grep FAIL "$tmp/slpscript.log" | head -4; fail=1; fi
fi
# own online replays play back exactly (tools/rust-port/slippi/own_slp_check.sh, notes/net.md "Slippi export"): six
# loopback online matches with rollbacks record their .slp live; each must be what Slippi Dolphin records (first frame
# -123, Game Start after InitOnlinePlay, names and codes) and play back to the live match's checksums
if [ "$engine" = tu ] && [ -z "$only" ] && [ "${OWN_SLP:-1}" != 0 ]; then
  if EXE="$exe" bash tools/rust-port/slippi/own_slp_check.sh "$tmp/own-slp" >"$tmp/own-slp.log" 2>&1; then echo "ok   own-slp: 6 loopback matches record and play back exactly"; else echo "FAIL own-slp (see $tmp/own-slp.log)"; grep -E 'FAIL|^  ' "$tmp/own-slp.log" | head -20; fail=1; fi
fi
# own offline replays play back exactly (tools/rust-port/slippi/own_offline_slp_check.sh): hidden CPU matches on Dream
# Land (Whispy) recorded by `play --headless --slp`, checked by slpcheck and by the play / golden / clip seed path
if [ "$engine" = tu ] && [ -z "$only" ] && [ "${OWN_SLP:-1}" != 0 ]; then
  if EXE="$exe" bash tools/rust-port/slippi/own_offline_slp_check.sh "$tmp/own-offline-slp" >"$tmp/own-offline-slp.log" 2>&1; then echo "ok   own-offline-slp: Dream Land CPU recordings play back exactly ($(grep -c '^ok ' "$tmp/own-offline-slp.log") checks)"; else echo "FAIL own-offline-slp (see $tmp/own-offline-slp.log)"; grep -E 'FAIL' "$tmp/own-offline-slp.log" | head -10; fail=1; fi
fi
# engine audio: the game's own sound calls mix to exactly the C build's capture (melee/tests/audio_match.rs pins the same hash)
if [ "$engine" = tu ] && [ -z "$only" ]; then
  "$exe" golden --iso "$GW_ISO_VANILLA" --scenario pad_falcon_fox_fd --frames 1800 --audio --audio-preroll 29 --audio-wav "$tmp/a.wav" --out "$tmp/a.csv" >"$tmp/audio.log" 2>&1
  ah=$(python tools/rust-port/wavhash.py "$tmp/a.wav" 2>/dev/null)
  if [ "$ah" = "6106 0xf4956676e79a4037" ]; then echo "ok   audio: 6106 sub-frames, mix hash equal to the C capture"; else echo "FAIL audio: got '$ah', want '6106 0xf4956676e79a4037'"; fail=1; fi
fi
# sfx parity on the live play path (tools/rust-port/sfx/sfx_check.sh): no sound requested without a voice or its bank
if [ "$engine" = tu ] && [ -z "$only" ]; then
  if EXE="$exe" OUT="$tmp/sfx" bash tools/rust-port/sfx/sfx_check.sh >"$tmp/sfx.log" 2>&1; then echo "ok   sfx: $(grep '^ok' "$tmp/sfx.log" | wc -l) checks (see sfx_check.sh)"; else echo "FAIL sfx (see $tmp/sfx.log)"; grep '^FAIL' "$tmp/sfx.log"; fail=1; fi
fi
# baselines may only shrink
bmax=tools/rust-port/diff/baseline_max.tsv
# CRLF checkouts: strip CRs so the counts compare; a row that still does not parse FAILs instead of being skipped
while IFS=$'\t' read -r sub max; do
  sub=${sub//$'\r'/}; max=${max//$'\r'/}
  [ "$sub" = subsystem ] && continue
  [ -z "$sub$max" ] && continue
  cur=$(tr -d '\r' <"tools/rust-port/diff/baseline/$sub.txt" 2>/dev/null | grep -vc '^#\|^$' || true)
  if ! [[ "$max" =~ ^[0-9]+$ && "$cur" =~ ^[0-9]+$ ]]; then echo "FAIL baseline $sub: check not run (max '$max', count '$cur')"; fail=1; continue; fi
  if [ "$cur" -gt "$max" ]; then echo "FAIL baseline $sub grew: $cur lines, max $max"; fail=1; fi
done < "$bmax"
echo "ok   baselines: $(cat tools/rust-port/diff/baseline/*.txt | grep -vc '^#\|^$') entries in total"
# migrated subsystems: zero fields outside the baseline at the sampled frames
if [ "$engine" = tu ]; then migrated=''; echo 'ok   diff: not run for the engine (melee diff --engine tu comes with the first migrated subsystem)'; else
migrated=$(grep -v '^#' docs/rust-port/migrated.txt | tr -s ' \n' ',' | sed 's/^,//;s/,$//')
if [ -n "$migrated" ]; then
  while IFS=$'\t' read -r s frames; do
    case "$s" in '#'*|'') continue ;; esac
    case " $scenarios " in *" $s "*) ;; *) continue ;; esac
    cap=${counts[$s]:-0}
    fl=""; for f in ${frames//,/ }; do [ "$f" -lt "$cap" ] && fl="$fl,$f"; done
    [ "$s" = cpu_fox_falco_dl ] && [ "$cap" -gt 0 ] && fl="$fl,$((cap-1))"
    fl=${fl#,}; [ -n "$fl" ] || continue
    idle=""; case $s in cpu_*) idle="--idle-pads" ;; esac
    "$exe" diff --engine legacy --iso "$GW_ISO_VANILLA" --scenario "$s" --frames "$fl" --subsystems "$migrated" --baseline-check tools/rust-port/diff/baseline --max 0 --print-hits >"$tmp/diff.$s" 2>&1 || { echo "FAIL diff $s"; tail -20 "$tmp/diff.$s"; fail=1; }
  done < tools/rust-port/diff/frames.tsv
  # a baseline line of a migrated subsystem that no sampled frame hit is STALE: remove it (baselines only shrink)
  for sub in ${migrated//,/ }; do
    while IFS= read -r key; do
      cat "$tmp"/diff.* 2>/dev/null | grep -qxF "HIT $key" || { echo "FAIL STALE $sub: $key"; fail=1; }
    done < <(grep -v '^#' "tools/rust-port/diff/baseline/$sub.txt" | grep -v '^$')
  done
else
  echo "ok   diff: no subsystem is marked migrated yet (docs/rust-port/migrated.txt)"
fi
fi
if [ -f tools/rust-port/lint_logic.py ]; then
  python tools/rust-port/lint_logic.py || { echo "FAIL lint"; fail=1; }
fi
# console arithmetic (notes/semantics.md): no host libm / mul_add / raw int div, rem, variable shift or float->int cast in
# the game crates (clippy disallowed_methods + MIR scan, nightly toolchain, skipped when the sources are unchanged).
# SEMLINT=0 skips it.
if [ "${SEMLINT:-1}" = 1 ] && [ -z "$only" ]; then
  python tools/rust-port/semantics_lint.py || { echo "FAIL semantics lint"; fail=1; }
fi
# rollback statics (arena::SysStatic): every heap-owning static of the host crates outside SysStatic / thread_local is
# reviewed in rbstatics_allow.tsv (a rewound one was a double free, retail_flow::transition_time). Source scan, instant.
if [ -f tools/rust-port/rbstatics_lint.py ]; then
  python tools/rust-port/rbstatics_lint.py || { echo "FAIL rbstatics lint"; fail=1; }
fi
# window shape (port/aspectaudit): every game-crate read of a window-dependent camera value (the Hor+ auto view's
# aspect, the frustum, lbVector_WorldToScreen through a live CObj) is reviewed in viewlogic_allow.tsv. Source scan, instant.
if [ -f tools/rust-port/viewlogic_lint.py ]; then
  python tools/rust-port/viewlogic_lint.py || { echo "FAIL viewlogic lint"; fail=1; }
fi
# unit tests: the crates' own tests that need no C oracle (melee, melee_core, melee_net, melee_gx, melee_platform,
# melee_ladder, the melee_modes lib, melee_engine incl. its disc tests), `--profile fast`, in their own target dir (build/cargo-unit,
# relative so MSYS passes it to cargo unchanged): `cargo test` links the bins with the dev-dependency features, which
# must not replace the exe under test. melee_engine one test at a time (its harnesses share statics: vs_boot's two
# boots segfault in parallel). The C-oracle suites (melee_modes tests/, the TU harnesses) stay in
# tools/rust-port/oracle_tests.sh. UNIT=0 skips; UNIT_TARGET_DIR overrides the target dir.
if [ "${UNIT:-1}" = 1 ] && [ -z "$only" ]; then
  ut="${UNIT_TARGET_DIR:-../build/cargo-unit}"; ul="$tmp/unit.log"; : > "$ul"; uf=0; t0=$SECONDS
  for ua in "-p melee -p melee_core -p melee_net -p melee_gx -p melee_platform -p melee_ladder" "-p melee_modes --lib" "-p melee_engine"; do
    uenv=""; case "$ua" in *melee_engine*) uenv="RUST_TEST_THREADS=1" ;; esac
    (cd rust && env $uenv CARGO_TARGET_DIR="$ut" cargo test --profile fast --no-fail-fast $ua) >>"$ul" 2>&1 || uf=1
  done
  un=$(grep -E '^test result: ok\.' "$ul" | awk '{s+=$4} END{print s+0}')
  if [ $uf = 0 ]; then echo "ok   unit: $un tests pass (non-oracle crate tests, profile fast, $((SECONDS-t0)) s)"
  else mkdir -p build && cp "$ul" build/gate-unit.log; echo "FAIL unit (see build/gate-unit.log)"; grep -E '^test .* FAILED$|^error(:| \[)|^ +`-p ' "$ul" | head -20; fail=1; fi
fi
# 4. rollback snapshot perf (tools/rust-port/perf/snapguard.sh, notes/perf.md "Snapshot perf guard"): depth-7 synctest
#    save / load / total, min of 3 runs, within 25% of the committed baseline. Release only (the baseline's profile);
#    SNAPGUARD=0 skips it.
if [ "$profile" = release ] && [ "${SNAPGUARD:-1}" = 1 ] && [ -z "$only" ]; then
  bash tools/rust-port/perf/snapguard.sh --exe "$exe" || fail=1
fi
# 5. vanilla zero lag (optional, VANILLA_ZEROLAG=1; notes/zero-hitch.md): menu walk to a Final Destination match and
#    fast-pick starts (play/fastpick_*.txt: A the frame after the cursor lands) on FD, BF, PS, YS, DL N64 and FoD with the Brawl
#    files hidden; FAILS on any frame over 16 ms. Needs a quiet machine (zero_hitch_gate.sh refuses otherwise).
if [ "${VANILLA_ZEROLAG:-0}" = 1 ] && [ -z "$only" ]; then
  vc="${CARD:-$tmp/vzl-card}"
  if [ -z "${CARD:-}" ]; then mkdir -p "$vc/USA/Card A"; [ -d "$ws/scratch/test-card-master" ] && cp -r "$ws/scratch/test-card-master/." "$vc/USA/Card A/"; fi
  EXE="$exe" CARD="$vc" OUT="$tmp/zerolag" bash tools/rust-port/perf/zero_hitch_gate.sh vanilla_zerolag || { echo "FAIL vanilla zero lag"; fail=1; }
fi
if [ $update = 1 ] && [ $fail = 0 ]; then
  step=$(awk -F'\t' 'NR>1{s=$1} END{print s+0}' "$progress")
  for s in $scenarios; do printf '%s\t%s\t%s\t%s\n' "$step" "$s" "$engine" "${counts[$s]}" >> "$progress"; done
  echo "gate: progress rows appended for step $step (edit the step column if this is a new step)"
fi
rm -rf "$tmp"
[ $fail = 0 ] && echo "GATE OK" || echo "GATE FAILED"
exit $fail
