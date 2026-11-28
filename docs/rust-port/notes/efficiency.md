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
