# Efficiency baseline: what one fight tick costs (2026-11-28, branch port/effprof)

Queue item 15, step 0 ("run like Doom"): measure only. Nothing here changes the sim. Base: rust-port 7a9885d87.
Machine: the laptop lane (i7-1370P, 6 P-cores + 8 E-cores, Linux 7.2, perf 7.2), headless, no render, no
frame interpolation. Measured at a load average of 28-55 on 20 threads (three other lanes were building and running
games), with the power profile on `power-saver`: every core ran at 900 MHz (scaling_cur_freq, EPP `power`; max 5 GHz).
That is why the headline is a count, not a time.

## 1. The headline: instructions per fight tick

`bash tools/rust-port/perf/effguard.sh --exe <effprof exe> --cpu 10` (needs `--features effprof`, see section 6).
It reports the mean number of user-space instructions the game thread retires inside `Engine::tick`, over ticks
61..N of `melee golden --engine tu` (pad 1801 frames, cpu 3601), and fails when a scenario is more than 1% over
`tools/rust-port/perf/eff_baseline.tsv`. Ticks 1-60 (match setup and the intro's first frames) are skipped.

| scenario | instructions / tick (mean) | min | p50 | p99 | max | run-to-run spread (3 runs) |
|---|---|---|---|---|---|---|
| pad_falcon_fox_fd | **2,928,521** | 1.83 M | 3.01 M | 4.00 M | 5.97 M | 0.01% |
| cpu_fox_falco_dl | **4,339,102** | 2.93 M | 4.39 M | 5.46 M | 6.57 M | 0.03% |

Why not `perf stat` on the whole process: the difference `golden --frames N` minus `--frames 120` varied by about
10% run to run (7.0-7.9 G instructions for the same 1801 frames). Helper threads poll in proportion to wall time,
and boot does too, so on a loaded machine the count follows the load. The in-process counter opens on the ticking
thread and counts only inside the tick. What is left is at most about 1,300 instructions/tick of jitter (0.03%), well
under the 1% gate. The table is from the final instrumented build (bcab0f27a). The first build (e779dbcec) read
2,925,909 / 4,334,655: the thread_local owner check adds about 0.1%.

On a hybrid CPU, pin the run to a P-core (`--cpu`, as effguard does). The counters are opened on the P-core PMU
(`cpu_core`) and stop while the thread runs on an E-core. The report counts those reads as `multiplexed/failed
reads`, and the pinned golden runs had 0 of them; an unpinned synctest had millions.

## 2. The tick by part and by retail step slot (cpu_fox_falco_dl)

From the effprof report (`MELEE_EFFPROF=<file>`, then `python3 tools/rust-port/perf/effprof_report.py <file> <exe>`).
Per-tick means, from the e779dbcec report (within 0.1% of the final build). "Slot" is the GObj proc priority `HSD_GObj_RunProcs` walks, which is the retail step order; the
fighter names are the procs `Fighter_Create` registers (`proc_8006A1BC` = slot 0 ... `proc_8006DA4C` = slot 0x16).

| tick part | instructions | share | cycles | IPC | branch misses | LLC misses | L1D read misses |
|---|---|---|---|---|---|---|---|
| HSD_GObj_RunProcs (logic procs) | 1,510,282 | 34.8% | 1,886,415 | 0.80 | 8,755 | 27,050 | 17,669 |
| HSD_GObj_80390FC0 (render-pass callbacks, run headless) | 2,805,981 | **64.7%** | 2,145,950 | 1.31 | 4,924 | 15,412 | 20,835 |
| Script_FramePost (NHV1 row: harness) | 8,301 | 0.2% | 15,611 | 0.53 | 116 | 228 | 209 |
| rest (pads, camera refresh, gm scene loop, audio) | 10,914 | 0.3% | 80,460 | 0.14 | 426 | 1,766 | 536 |
| whole tick | 4,335,478 | 100% | 4,128,437 | 1.05 | 14,221 | 44,457 | 39,250 |

pad_falcon_fox_fd: procs 841 K (28.8%), render pass 2.07 M (70.6%), whole 2.93 M.

The render pass is the headless draw-callback walk. Its draws are suppressed, but it still runs (the sim reads the
joint matrices it sets up; notes/consolidation.md round 1, notes/perf.md "Remaining hot spots").

Logic procs by slot (cpu_fox_falco_dl, both fighters together; slots under 0.3% are left out):

| slot | class | step | calls / tick | instructions | share of tick | IPC | branch misses | LLC misses |
|---|---|---|---|---|---|---|---|---|
| 1 | fighter | procAnim | 2 | 147,498 | 3.4% | 0.71 | 1,097 | 3,951 |
| 1 | stage | (Ground_801C1CD0, 22 gobjs) | 22.5 | 103,474 | 2.4% | 0.94 | 434 | 2,266 |
| 2 | fighter | procCpu (CPU AI) | 2 | 147,432 | 3.4% | 0.77 | 1,127 | 3,001 |
| 3 | fighter | procInput | 2 | 34,825 | 0.8% | 0.51 | 403 | 1,191 |
| 4 | stage | (grGreens_8021479C, _80213C10, ...) | 44 | 84,497 | 1.9% | 0.70 | 881 | 1,755 |
| 6 | fighter | procMap (ground collision) | 2 | 279,866 | **6.5%** | 1.18 | 1,361 | 1,716 |
| 7 | fighter | procIK | 2 | 20,965 | 0.5% | 0.96 | 68 | 185 |
| 9 | item | Item_80269A9C | 17 | 38,096 | 0.9% | 1.08 | 46 | 379 |
| 9 | fighter | procCollPos | 2 | 22,536 | 0.5% | 0.86 | 91 | 259 |
| 13 | fighter | procAttackColl (hitboxes) | 2 | 20,318 | 0.5% | 0.68 | 116 | 670 |
| 13 | item | | 17 | 18,428 | 0.4% | 0.84 | 96 | 166 |
| 14 | fighter | procCollResolve | 2 | 99,560 | 2.3% | 1.13 | 259 | 574 |
| 15 | effect | efLib_particles_proc_main + others | 2.7 | 32,667 | 0.8% | 0.56 | 400 | 997 |
| 16 | fighter | procDynamics | 2 | 60,097 | 1.4% | 1.01 | 266 | 601 |
| 17 | ui | fn_802F9410 (ifstock), ifStatus_802F4EDC, ... | 19 | 89,772 | 2.1% | 0.59 | 635 | 3,088 |
| 18 | camera (class 16) | fn_8002F360 | 1 | 26,512 | 0.6% | 0.60 | 266 | 710 |

procUpdate (slot 4) costs only 2.7 K for the fighters. The action-state work runs in procAnim and procMap.

## 3. Top 10 hotspots

Sources: the effprof shares above, plus `perf record -e cpu_core/instructions/u -c 200003 --call-graph lbr`
on the default release exe (cpu_fox_falco_dl, 3601 frames, game thread only, 77.6 K samples). "incl" means the
share of game-thread samples with the function anywhere on the LBR stack. LBR stacks are about 32 frames deep, so
roots above that depth are cut off; the tick-part split comes from effprof, not from these stacks.

| # | hotspot | cost | where |
|---|---|---|---|
| 1 | Headless render pass: the display walk HSD_JObjDispAll -> HSD_DObjDisp -> HSD_PObjDisp | 64.7% of tick (effprof); DObjDisp 52.9% incl, PObjDisp 33.5% incl | melee_runtime tu/displayfunc_native, dobj, pobj |
| 2 | Envelope (skinning) matrices for suppressed draws: PObjSetupMtx -> SetupEnvelopeModelMtx | 30.4% incl | pobj::native |
| 3 | `mtx::concat` (4x3 multiply) | 14.6% self (the largest single function); PSMTXConcat 13.5% incl | melee_runtime mtx, mtx_pc |
| 4 | Fighter and stage draw callbacks: ftDrawCommon_80080E18 25.2% incl, grDisplay_801C5DB0 21.4% incl, granime fn_801C82E8 14.5% incl | (inside 1) | ftdrawcommon, grdisplay, granime |
| 5 | Material and texture setup with nothing drawn: HSD_MObjSetup 11.8% incl, HSD_TObjSetup 8.9%, HSD_TObjAssignResources 6.7% | (inside 1) | mobj/tobj native |
| 6 | Arena alloc/free on the tick path: arena::free 3.7% + arena::alloc 2.4% + DebugAlloc 1.7% self; callers fast_matrix 2.8%, TObjAssignResources 2.9%, pobj env_cache_mode 0.7% | about 8% | melee_engine arena, jobj::fast_matrix |
| 7 | Inverse-transpose and cofactors (HSD_MtxInverseTranspose) | 5.8% incl (3.9% + 1.6% self) | hsd_mtx |
| 8 | `sinf` / `cosf` (gekko_fp), 2.7% each, plus `sqrtf` 1.3% | 6.7% self | runtime gekko_fp |
| 9 | Logic: Fighter_procMap ground collision (mpCheckFloor, mpLib_8004ED5C, mpColl_80043754) | 6.5% of tick | melee_fighter, melee_world mplib/mpcoll |
| 10 | `getenv` on the tick path: debug flags read with std::env per call | 1.85% incl | ftCo_800B24B8's `MELEE_DBG_CPU` macro (0.78%), golden_engine (0.30%, harness), RB_NeutralHash `MELEE_NH_DUMP` (0.13%), ftCo_800ADE48_r31, ftCo_800B3900, ftCo_800A1F3C, DVDConvertPathToEntrynum, Slippi_Codes |

Smaller but structural: `ScriptGame_StageSlotProcBegin` runs before every proc (1.6% self), and
`seams::ext_real` via `ext_fallback` takes 1.96% incl (seam dispatch).

## 4. Allocations per tick (target: zero)

Counted by effprof: global-allocator calls (alloc, alloc_zeroed, realloc) on the ticking thread inside a tick.

| scenario | arena allocs / tick | system-heap allocs / tick | ticks with at least one | max in one tick |
|---|---|---|---|---|
| pad_falcon_fox_fd | **926** (1,611,708 over 1741 ticks, the same in every run) | 0 | 1741 of 1741 | 1,511 |
| cpu_fox_falco_dl | **1,333** (4,720,995 over 3541 ticks) | 0 | 3541 of 3541 | 1,758 |

Every tick allocates, so the zero-allocation target is not met. The perf record attributes the arena traffic to
`jobj::fast_matrix` (the two-node tree it builds per joint setup), `HSD_TObjAssignResources` and
`pobj::env_cache_mode`, all in the render pass.

## 5. Low-end run: one core at 900 MHz

The laptop's power-saver clock (900 MHz on every core) is the low-end proxy. Runs used the default release exe,
`taskset -c 10` (a P-core) or `-c 16` (an E-core), cpu_fox_falco_dl. The load average was 28-32 throughout, so
every core was shared with other lanes' work (`perf stat` task-clock: the game got about 61% of its core).

| measurement (cpu_fox_falco_dl) | P-core 10 | E-core 16 |
|---|---|---|
| game-thread cycles / tick (effprof, counted only while it runs) | 4.13 M -> **4.6 ms at 0.9 GHz**; p99 about 5.8 ms; worst about 7 ms | |
| wall per tick, shared core ((wall 3601 - wall 120) / 3481) | 8.95 ms (load 29.7) | 7.71 ms (load 31.8) |
| ticks over 16.6 ms (MELEE_TICK_SPIKE=16.6), shared core | 477 of 3601 (13%) | 175 of 3601 (5%) |
| synctest depth 7, per tick: save / load / 9 state hashes / 8 ticks | 1.83 / 2.50 / 6.90 / 50.2 ms (load 29.7) | 2.65 / 3.56 / 9.95 / 70.4 ms (load 27.2) |

Does 60 Hz hold? On the game thread's own CPU time, yes, with about 3.6x margin at the mean and 2.4x on the worst
tick, even at 0.9 GHz. On a shared core it does not: 13% of ticks went over budget because the thread waited for the
CPU. That says more about this busy machine than about the game.

Rollback headroom (re-sim frames that fit in 16.67 ms next to one live tick, one load, one save and one hash):
- shared core as measured: (16.67 - 6.28 tick - 2.50 load - 1.83 save - 0.77 hash) / 6.28 = **0.8 frames**, so
  not even one rollback frame fits under this contention at 0.9 GHz;
- the game thread's own CPU time (scaled by the 61% share): (16.67 - 4.6 - 1.5 - 1.1 - 0.5) / 4.6 = **about 1.9
  frames** at 0.9 GHz;
- the same counts at a nominal 3 GHz (4.13 M cycles = 1.4 ms per tick): about 9 frames.

A quiet machine on the `performance` profile would give the real wall numbers. That needs the user (see section 7).

## 6. Tools

- `--features effprof` (melee_core/src/effprof.rs). `MELEE_EFFPROF=<report>` turns it on; `MELEE_EFFPROF_SKIP=N`
  skips the first N ticks. The counters open on the first thread that ticks (golden ticks on the main thread,
  synctest on a worker), and ticks on other threads are skipped. The state is allocated on the system heap at
  `main()`, before the game arena exists. The game thread allocates nothing in it, and the counters only read, so
  no hash changes. Checked: the 4 goldens match from frame 0 with the counters running (1801/1801/3601/3601), and
  synctest depth 7 shows 0 mismatches. With the feature off, every hook is an empty `#[inline(always)]` fn.
- What the counters add inside a tick: 2 `read()` syscalls per proc call (a few hundred proc calls per tick), plus a thread_local check per allocation. That is a few hundred user instructions per tick,
  constant from run to run. The kernel side is not counted (`:u`).
- `tools/rust-port/perf/effguard.sh` is the gate (threshold 1%, baseline `eff_baseline.tsv`, `--update` rewrites it).
- `tools/rust-port/perf/effprof_report.py <report> <exe>` writes the markdown tables in section 2. It names
  callbacks with `nm -C`.
- perf record on the laptop: `perf record -e cpu_core/instructions/u -c 200003 --call-graph lbr`, then
  `perf script -F tid,ip,sym --no-inline`. `perf report` with srclines took more than 10 minutes on the 287 MB
  exe; `perf script` without inline resolution takes 4 s.

## 7. What was not available

- `kernel.perf_event_paranoid` is 2: only user-space counters (`:u`), so page faults, syscalls and kernel time
  inside a tick are not counted. To count them, the user runs `pkexec sysctl -w kernel.perf_event_paranoid=1`
  (resets at reboot); effprof would then also need its exclude_kernel bit cleared.
- Quiet cores: none during these runs (every core 100% busy). Wall-clock rows are shared-core numbers, with the
  load average given for each.
- Nominal clock: the machine was on power-saver (900 MHz); `powerprofilesctl set performance` is the user's call.

## 8. First cuts (port/tickcost1, 2026-11-28)

Two changes, both off the simulation: the display walk drops work whose output nobody sees, and the debug env
switches are read once. The 4 goldens match from frame 0. Synctest depth 7 shows 0 mismatches (4158 hash checks,
golden 600/600) for pad_falcon_fox_fd and cpu_fox_falco_dl.

| scenario (effguard, release + effprof, P-core 10) | before (435b7ae25) | env switches only (`MELEE_DISPLAY_FULL=1`) | after | change |
|---|---|---|---|---|
| pad_falcon_fox_fd | 2,928,003 | 2,919,019 | **1,534,454** | -47.6% |
| cpu_fox_falco_dl | 4,339,842 | 4,283,466 | **2,385,147** (2,384,954 after merging rust-port 9d031031e) | -45.0% |

`eff_baseline.tsv` holds the new numbers. A fast-profile build reads 3.16 M / 4.78 M on the old code: the baseline is
for release builds.

Re-sim cost (synctest depth 7, 600 frames, `run_frame` ms per synctest tick = 1 live + 7 re-simulated frames). The old
and new exes ran side by side on P-cores 8 and 10, then swapped cores, at a load average of 34-38:

| scenario | before (two runs) | after (two runs) | per frame, before -> after |
|---|---|---|---|
| pad_falcon_fox_fd | 18.31 / 15.29 | 11.50 / 10.12 | 2.10 -> 1.35 ms |
| cpu_fox_falco_dl | 22.92 / 22.63 | 14.76 / 15.30 | 2.85 -> 1.88 ms |

Save, load and the state hash are unchanged (0.7-0.9 / 1.0-1.1 / 3.1-3.8 ms).

### What the display walk may skip (the write audit)

The skip applies under two conditions, set in `melee_runtime::tu::pobj` and `Engine::boot`, and never while
`pose_capture` runs:
- headless (`DISCARD_HEADLESS`): no GX bridge is installed (golden, synctest, slpcheck, the sweeps), so no frame is
  ever presented;
- quiet (`gx_suppress_draws`): a re-simulated frame that is not shown (play_net's `quiet`, the Lab lookahead). The
  frame `RbGame::show_next_frame` presents (9b6f1709c) is not quiet, so it keeps the full path.

`MELEE_DISPLAY_FULL=1` turns both off, for A/B checks.

The JObj level is not touched: `HSD_JObjDispAll`, `HSD_JObjDispDObj`'s `HSD_JObjSetupMatrix`, `make_pmtx`, the z-sort
list, the particle (`sptcl`) callback, the draw callbacks themselves (sound, the off-screen arrow, `fn_800301D0`'s
camera copy) and logic's `ftLib_UpdateLogicOffCamera` (`x221F_b0`).

PObj matrix setup (`SetupRigidModelMtx`, `SetupSharedVtxModelMtx`, `SetupEnvelopeModelMtx` and ftparts'
`ftPartsSetup*Mtx`), skipped when headless or quiet:
- Kept: the only simulation-visible write, `HSD_JObjSetupMatrix` on the shared-vertex joint and on each envelope joint.
  It rebuilds `jobj->mtx` and clears `JOBJ_MTX_DIRTY`, and the next logic frame reads both (the frame-142 trap in
  notes/consolidation.md). It runs in the same order and under the same conditions as before: the `mtx_mark` test of
  the shared path, `env_cache_mode`, the first joint only for a weight-1 envelope. The mark calls stay too.
- Dropped: the envelope blend, the concats and inverse-transposes, the GX matrix loads, `HSD_PerfCurrentStat` counts
  (per frame, never hashed), the PC envelope cache (off) and the geno_pal self-test (diagnostics).
- Why a quiet frame is safe: every shown draw loads its own position matrices. `HSD_JObjDispSub` resets `mtx_mark`,
  and its mark never reaches the rigid early-out value, so a shown frame inherits none of the skipped loads.

Material, texture and vertex setup, skipped when headless only:
- `HSD_DObjDisp`: the MObj `setup` / `unset` of all four classes (`HSD_MObjSetup`, `ftMaterial_800BF2B8`,
  `fn_80277D8C`, `fn_801C8EF8`), which covers `HSD_TObjSetup` and `HSD_TObjAssignResources`. Also the Lab tint
  (`ScriptParts_Tint`) and the body-group tint.
- `HSD_PObjDisp`: `PObjDispSimplePrimitive` (the vertex descriptors and the display list).
- What these write: GX and HSD render-state caches (TEV, render mode, `prev_vtxdesc`); TObj `id` / `coord` / `mtxid`
  (recomputed from the flags on every setup); `tobj->mtx` with `TEX_MTX_DIRTY` (a cache); `tlut_name`, `tobj_head` and
  `tobj_toon->next`; the fighter light's `LOBJ_ALPHA` and the current light list (`ftCo_8009F75C`, which logic also
  sets every frame); `lbRefract_80022998`'s GX. The simulation reads none of them, and none is in NHV1.
- Not skipped when quiet, because HSD's render-state caches could carry state into a shown frame.
- Still run: `ScriptParts_Draw`, whose 2 (the Lab hides the part) also skips that part's joint setups, and shape-animated
  PObjs (`drawShapeAnim`, which allocates its vertex buffer once).

Headless runs no longer make `HSD_TObjAssignResources`' two Vecs, so the arena's free-list order differs from a
rendering run. The sim does not depend on addresses: the goldens match the C build, whose addresses are all different.

### getenv

Counted with an `LD_PRELOAD` getenv counter over the 3,481 fight ticks of cpu_fox_falco_dl:

| variable | calls per tick | where |
|---|---|---|
| `MELEE_DBG_CPU` | 19.4 | `ftCo_800B24B8` (`st!`), `ftCo_800ADE48_r31`, `ftCo_800A1F3C`, `ftCo_800B3900`, `ftCo_800B2AFC` |
| `MELEE_ENGINE_LOG` | 2.0 | `DVDConvertPathToEntrynum`, `host_dev_com_request` |
| `MELEE_SLIPPI_CODES` | 2.0 | `Slippi_Codes` |
| `MELEE_NH_DUMP` | 2.0 | `RB_NeutralHash` |
| `MELEE_PAD_DBG`, `MELEE_ENGINE_ITEMS`, `_HURT`, `_FT`, `_DUMP` | 1 each | golden loop (harness, outside the tick) |
| `MELEE_DAT_LIST`, `_DAT_ISSUES`, `_ARCHIVE_LOG`, `_RECLAIM_LOG` | per file load | archive loader |

All of these now go through `melee_core::dbgenv` (`env_flag!` / `env_i32!` / `env_once!`): a static `i64` per call
site, with no heap. A rollback rewind only sends it back to "not read yet", and nothing sets these names in-process
after start-up. Together they save 9 K instructions per tick on pad and 56 K on cpu (the "env switches only" column).

### Allocation callers (report only; not fixed)

`MELEE_EFFPROF_ALLOCSITES=1` counts arena allocations by call stack (glibc `backtrace`, fixed table), and
`python3 tools/rust-port/perf/allocsites.py <report> <exe>` ranks the first frame outside the allocator and std.
Allocations per fight tick:

| # | caller | pad before | cpu before | after (pad / cpu) | what |
|---|---|---|---|---|---|
| 1 | `HSD_TObjAssignResources` (from `HSD_TObjSetup` <- `HSD_MObjSetup` / `ftMaterial_800BF2B8`) | 249.4 | 579.1 | 0 / 0 headless | two Vecs (`pointers`, `objects`) per material setup |
| 2 | `jobj::fast_matrix` (the `NativeTree` nodes Vec) | 220.6 | 267.0 | same | the two-node tree per `HSD_JObjSetupMatrixSub` |
| 3 | `jobj::fast_matrix` (`p[..n].to_vec()`, the `NativeHost`) | 220.5 | 267.0 | same | the same call's host Vec |
| 4 | `env_cache_mode`'s fallback: `unported!` formats `"TODO: env_cache_mode is not ported"` | 157.3 | 156.4 | same | the render-stub seam builds a String per call; one call per envelope PObj |
| 5 | `TObjUpdateFunc` (<- `FObjUpdateAnim` <- `HSD_FObjInterpretAnim`) | 29.5 | 26.2 | same | texture animation |
| 6 | `lobj::current_lights` (<- `HSD_LObjAddCurrent` <- `HSD_LObj_803668EC`) | 25.9 | 18.9 | same | the current-light list |
| 7 | `jobj::snapshot` (general `HSD_JObjSetupMatrixSub` path) | 16.8 | 11.4 | same | the whole-component snapshot |
| | everything else (DVD path lookups, archive decode during loads) | about 5 | about 7 | same | |
| | total | 925.7 | 1333.2 | 677.0 / 754.5 | |

The after column comes from the same exe without `MELEE_DISPLAY_FULL`. Only row 1 changed. Rows 2-4 are 64% of what
is left: a stack array in `fast_matrix`, and a hook (or a non-allocating stub message) for `env_cache_mode`, would
remove them.

## 9. The drawn path (port/renderperf, 2026-11-29)

Job Q: the rendered game thread, measured the way Hero's bench reads ours. Laptop lane (i7-1370P, `performance`
profile), rendered windowed replays (`melee play --replay X.slp`, `MELEE_RENDER_SCALE=2`, `MELEE_VSYNC=off`,
`--max-frames 5700`, ticks 301..5700 counted), v320 replays: FD `6b09281d3a5f306a7a12d59f`, Pokemon Stadium
`6b09281d3a5f306a7a12d5a3`, Battlefield `6b09281d3a5f306a7a12d5a8` (all `match` in the sweep baseline).
Scripts: `~/melee_out/renderperf/{run.sh,ana.py,check.sh}` on the laptop.

### Measuring

- `MELEE_FRAME_TIMES`: T and P rows have a 5th column, the game thread's CPU ms inside the tick / present
  (`melee_core::threadcpu`). Linux: `clock_gettime(CLOCK_THREAD_CPUTIME_ID)`. Windows x86_64:
  `QueryThreadCycleTime` (TSC cycles the thread ran), converted as `cycles * 1e9 / hz` with
  `hz = (rdtsc() - tsc0) / wall seconds since the trace started` (empty for the first 50 ms). `GetThreadTimes` is
  not used: it moves only at the 15.6 ms clock interrupt, so a 3 ms tick reads 0 or 15.6.
- `--max-frames N` now stops a `.slp` replay after N engine ticks (slp_play.rs had no limit).
- effprof also counts the presents of the ticking thread (`[present_instructions]`): in a rendered run the game
  thread is tick + present.
- slp_play logs a present check at exit (engine ticks, fresh frames, repeat presents, ticks never shown, frames
  under 40 draws).
- Instruction counts are load-independent and run-to-run within about 2% in a rendered run (a few runs drift by a
  rendering-timing-dependent amount); CPU ms need a quiet machine.

### MELEE_INTERP=1 is not free

Frame interpolation is off by default (one present per tick), but `MELEE_INTERP=1` still turns on render decoupling
and pose capture (bench-live.md used it for its interpolation comparison). On FD, base exe:

| | default | MELEE_INTERP=1 |
|---|---|---|
| tick, instructions | 5.53 M | 6.72 M (+21.6%: pose capture in the display walk) |
| presents per tick | 1.0 | 2.1 |
| present instructions per tick | 8.44 M | 11.82 M (+40%) |
| arena allocations per tick | 976 | 1092 |

So a run of ours with it on pays about a third more game-thread work than the default. The switch is kept.

### Steps (each one commit, measured; goldens from frame 0, synctest depth 7, rendered --hash-out equal to base,
present check 0 BLACK)

Instructions:u on the game thread per tick (release + effprof):

| step | FD tick | PS tick | BF tick | FD present per present |
|---|---|---|---|---|
| base (36edd6488 + tickcost1) | 5.53 M | 7.33 M | 6.00 M | 8.44 M |
| 3.1 fast_matrix without the 2-node tree Vecs | 5.28 | 6.99 | 5.87 | 8.42 |
| 3.2 no String per unset-hook render-stub answer | 5.15 | 6.82 | 5.61 | 8.44 |
| 3.3 TObjAssignResources on the stack | 5.12 | 6.67 | 5.49 | 8.41 |
| 3.4 PSMTXConcat branch-free, fmadds loop on NaN | 4.87 | 6.62 | ~5.4 | 8.41 |
| 3.5 config compare of the used TEV stages; recent configs reuse their Arc | 4.93 | 6.66 | 5.34 | 7.26 |
| 3.6 .slp replay decodes GX on its thread | 4.95 | 6.74 | 5.49 | 3.37 |
| 3.7 texture runs worked out on the decode thread | 4.92 | 6.73 | 5.45 | 2.87 |
| 3.8 GXLoadPos/NrmMtxImm in one FIFO write | 4.67 | 6.31 | 5.07 | ~3.0 |
| 3.9 Fx hashing in the GX bridge tables | 4.40 | 5.60 | 4.67 | ~3.1 |
| 3.10 FST path lookup memoised | 4.25 | 5.59 | 4.68 | ~3.1 |
| one frame in flight for the .slp async decode | 4.23 | ~5.6 | 4.57 | ~3.1 |

Arena allocations per fight tick on FD: 976 -> 96. Tried and dropped: an unchecked fast path for
HSD_MtxInverseTranspose (under 1%, inside the spread).

Game-thread CPU ms per tick, T column (Hero's method: ticks 301..5700, no MELEE_INTERP), P-core pinned, base and
head interleaved, machine NOT quiet (load 15-17: another lane's 12-process count pass and our sweep):

| | FD p50 / p99 | Stadium p50 / p99 | BF p50 / p99 |
|---|---|---|---|
| base | 9.11 / 10.54 | 11.15 / 13.60 | 8.83 / 10.37 |
| head, MELEE_GX_SYNC=1 | 8.35 / 9.51 | 9.73 / 11.96 | 7.71 / 8.63 |
| head (async decode) | 2.58 / 3.39 | 2.76 / 6.55 | 2.52 / 3.24 |
| head / base | 0.28 / 0.32 | 0.25 / 0.48 | 0.29 / 0.31 |

In a sync `.slp` run the decode is inside the T column (the tick's frame is decoded when the window loop's tick
takes it), not inside `Engine::tick`: effprof's tick count does not see it, the thread clock does. Present CPU ms
per present, FD: base 5.31 mean, head 2.99. Absolute ms here are inflated by the load (SMT siblings busy, lower
clocks); compare the ratios.

### Decode thread for .slp playback (3.6)

`play --replay X.slp` now takes the retail flow's offline path (`gxbridge::enable_async`; `MELEE_GX_SYNC=1` keeps
the old in-thread decode). Rollback / netplay stay forced to sync (play_net.rs). With `GxShim::max_in_flight =
Some(1)` (slp_play only) the frame shown at tick N is always tick N-1's, waited for when the decode thread is
behind, so a frame is never repeated or skipped for a late decode (a one-tick display delay, harmless in a replay).
Present check, same load as above (5700 ticks): async 0 repeats, 41-53 ticks never shown (the window loop ran two
ticks for one present); sync 41-912 never shown. The retail flow (offline VS, async since port/memfix) is
unchanged by this branch: 0 unshown and 0 BLACK before and after, but more repeat presents under load after it
(365-387 vs 168-254 per 3600 ticks): the cheaper main thread presents sooner after the tick than the decode thread
finishes. Giving the retail flow the same one-frame-in-flight rule would trade those repeats for a fixed one-tick
display delay in live play, so it is left as a decision.

### Hero's design, what was used

Ideas only (Melee Unlocked, read with permission; no code). His game thread hands the GX stream to other threads and
caches per-draw state: the idea behind 3.6 / 3.7 (decode and packing off the game thread) and 3.5 (reuse the last
few draw configs instead of rebuilding and comparing). Not taken: his texture snapshot cache, vertex-format
generation counter and primitive merging (ours already batches in pack_with).
