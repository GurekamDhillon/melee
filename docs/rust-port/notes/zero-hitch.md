# Zero hitch (branch port/zerolag, worktree C:\melee-wt\zerolag)

Owner's rule: no presented frame interval over 16.7 ms and no tick over its 16.7 ms slot from the game's own work, in any
scene. The OS scheduler, GPU driver, compositor, antivirus and other programs can still delay a frame; the profiler
(`melee_core::frameprof`, `MELEE_PROFILE=1`) says which it was. A late tick is a failure even if the presenter re-shows
an old frame.

## Gate
- `tools/rust-port/perf/zero_hitch_check.py PROFILE.csv` reads one profile (csv + the jsonl beside it) and exits 1 if
  any frame interval or tick_max is over 16.7 ms; offenders are grouped by their largest measured component (file
  read+parse, GPU pipelines, texture upload, big allocation, fighter create, pacing sleep, wasm mods, ui, draw,
  unaccounted, else "engine step (unsplit)") with the events inside the frame (scene/stage/envoy/file names). Also
  counts presents over 1.5x the display interval (the 144 Hz goal; reported, not failed). Only the very first frame
  (window creation) is exempt, and it is still listed as "startup".
- `tools/rust-port/perf/zero_hitch_gate.sh [vanilla_bf vanilla_fod envoy]` runs the scenarios real time, windowed,
  with audio, a copy of the card, `MELEE_PROFILE=1`, and checks each profile. It refuses to run if any
  melee/cargo/rustc/link process is up. It takes no lock: wrap it in buildlock + runlight. `INTERP=off`, `FPS=60`
  env give the variants.
  - vanilla_bf: `play/retail_full.txt` (title -> menus -> 4 CPUs on Battlefield -> results -> CSS -> 2nd match), 9000 ticks.
  - vanilla_fod: `--match fox/cpu9,falco/cpu9,FOUNTAIN OF DREAMS --quit-at-results` (no menus), 3000 ticks.
  - envoy: `envoy/camp_pad.txt`, P1CPU, Petey boss, drives `ember,bolt,tagauto,wave2,shift,dropall/ember,bolt`, 30000 ticks.
  - Not covered yet: borderless (owner to check), m-ex disc boot, 1-P modes.

## Baseline and work queue
See the commit log of this branch and the section below (filled by each run).

## Run 1 (2026-11-11 21:27, commit fd1b40750 + spans, gate with MELEE_RECLAIM_LEAK=1) — build/zerohitch/base
- vanilla_bf: 727 over budget. 722 of them: from tick 1815 of the first match EVERY tick costs 30-40 ms (catch-up,
  300+ ms frames) to the end (tick 9000; the match never reached results). Ticks before were 1-2 ms; arena allocs per
  tick unchanged (~1400-1800), no files/parses at the onset. Not the retired-list walk (LEAK keeps the lists short).
  Under investigation (A/B LEAK on/off with MELEE_SAMPLE). Other offenders: match load 50 ms (file+parse 16, fighter
  create 16, unsplit 17), fighter files load at scene change 51 ms (parse 40), menu 21 ms, CSS 22 ms + two 40 ms
  draw-only frames, first frame 84 ms.
- vanilla_fod: 11 over budget: 4 from a window resize/focus loss (88 ms unaccounted: someone else's window event,
  ~tick 559/673), 5 short engine-step frames right after them, 2 pacing; first frame 72 ms (parse 34, fighter 18).
- envoy: stopped early by the coordinator (only ~18 s, boot/title/menu): menu GPU pipelines 75 ms (163 ms frame),
  title parse 26 ms (50 ms frame). The gate's mods dir lacks the envoy_ui PNGs (warnings only).
- Lock rules from the coordinator: at most 10 minutes per hold; one scenario per hold; 4-min gaps (20 after an
  overrun); quiet passes at most hourly and announced. Gate now has GATE_TIMEOUT (540 s) and envoy 9000 ticks.

## In-match slowdown (found 2026-11-11 22:30): GX data cache thrash, NOT MELEE_RECLAIM_LEAK
- A/B (build/ab/noleak, build/ab/leak; vanilla 4-CPU BF, retail_full, MELEE_SAMPLE): both runs: ticks avg 1.2 ms to
  tick ~1815, then 20 ms (1800-2000) and 37-38 ms (2000-2700). LEAK makes no difference.
- Sampler (PDB beside the exe): 78% inclusive in display: HSD_JObjDispAll -> PObjDispSimplePrimitive ->
  `gxbridge::GXSetArray` -> `data_at_ex` (74%), plus 11% NtFreeVirtualMemory.
- Mechanism (melee_engine/src/gxbridge.rs): `GXSetArray` calls `data_at(base, usize::MAX)`, so `extent` returns the
  REST OF THE CONTAINING BLOCK (to the end of the archive raw image / host range) and each distinct array pointer gets
  its own copy of up to several MB, cached by (ptr, len). The cache is capped at 48 MB (`DATA_CAP`) and on overflow it
  is CLEARED ENTIRELY. Once the scene's arrays need more than 48 MB of such copies (here at tick ~1815, a new
  model's arrays come on screen), every frame clears and re-copies: MBs of memcpy + big Arc alloc/free per
  GXSetArray, inside the tick (display runs in the logic step), ~35 ms per tick.
- Grows with: the number of distinct vertex arrays on screen x their offset from the end of their file (fighters,
  stage, items, effects); not with match length as such. A 4-player match crosses it; Envoy (tag pair + up to 3 foes
  + stage shifts) very likely does too.
- Fix proposal (render-only, the sim does not read these copies; NHV1 unaffected): cache ONE copy per containing block
  (key = block base/len, invalidated by forget_range as now) and hand the renderer (block Arc, offset) instead of a
  per-pointer copy; plus LRU eviction instead of clear-all. Needs `melee_gx` set_array to take an offset. Check: are
  the copies allocated in the game arena (alloc_fresh shows in the profile)? if so they also sit inside snapshots;
  the fix should mark them system-heap.

## GX cache fix (2026-11-11/12): branch port/zerolag-gxfix2 (on port/v3x), also merged into port/zerolag
- Fix: one copy per archive image / host range for vertex arrays, renderer gets (block, offset) (LOAD_ARRAYBASE gains
  an offset word; GX state, ArraySnap, pack, interp, core v1 honour it); LRU eviction in both caches; forget_range
  drops overlapping block copies. Copies stay in the game arena (shim handles are arena state; see report).
- Proof: NHV1 + offscreen PNGs identical on pad_falcon_fox_fd / cpu_fox_falco_dl (frames 300/900/1500); hero replay
  Game_20251031T213013 frame-exact; melee_gx tests incl. fx_disarmed_is_the_plain_frame; snapguard save/load
  unchanged (0.25/0.40 ms). Vanilla 4-CPU BF match ticks p50 1.21 / p99 1.66 (before avg 37 ms after tick 1815).
  Envoy armed fight (tag pair + 2 CPUs, wave respawn, stage switch 10 -> 28), 7000 ticks: 0 frames over budget after
  the first; cache 9.6 MB, 0 evictions.
- Scripts (build/): ab_inner.sh (one run), envoy_fight.sh (armed Envoy fight via --match), vs4_run.sh (4 CPUs to
  results), verify_inner.sh (render-only proof), ticks.py (p50/p99/max per scene).
- camp_pad.txt no longer reaches Envoy on v3x (new native menu row): the gate's envoy scenario needs a new pad
  script or the armed --match form; dd5825a68 + camp_pad hangs at tick 1173 in HSD_PadRumbleInterpret1 (not in v3x).

## Named baseline (2026-11-12 ~01:40, port/zerolag 9ffcb603a = a07f7a03b + GX fix + spans; light-slot runs, not a quiet pass)
Scripts: build/vs_run.sh (retail_full, 5000 ticks), ab_inner --match fod, build/envoy_fight.sh (armed Envoy fight, tag
pair + 2 CPUs, wave respawn, stage switch 10 -> 28). Every offender is a load or a scene transition; nothing in fights.
- vanilla_bf: 3 + first frame.
  - first frame / title on_enter 76 ms (parse 45 of 72 files: PlKb*/EfKb*, GmTtAll; scene on_enter kind 0 = 57 ms).
  - CSS enter 20 ms (MnSlChr.usd 3.7 MB parse 14).
  - VS scene change (fighter files PlFc/PlFcNr/PlFcAJ 1.5 MB, EfFxData) 49 ms: parse 41, "scene on_enter kind 32" 40.
  - match setup 37 ms: stage load 11, fighter create 15 (kind 0), parse 13.
  - match ticks p50 1.18 / p99 1.68 (GX fix in).
- vanilla_fod (--match, first frame is the match setup): 67 ms (parse 33, items init 18, fighter create 16,
  scene preload 10); one 21 ms pacing frame at tick 6 (draw 6 + texture upload 2: first draws).
- envoy_fight: 0 over budget after the first frame; first frame 86 ms (parse 43, items init 21, fighter create 29
  incl. Falcon 19, scene preload 10). In-fight: stage switch 7.7 ms, wave-respawn fighter create 1.4 ms. p99 1.90.
- Treatments: title/CSS/menu archives and the fighter sets chosen at CSS -> parse ahead on the worker (decode plan)
  with the apply at the scene's first tick; commons (EfCoData, ItCo, LbRb, PlKb*/EfKb*) -> already-loaded reuse
  across scenes; "items init" 18-21 ms -> split (next step: spans inside it) then parse-ahead of ItCo; fighter create
  15-20 ms for the first fighter (common fighter data) -> parse-ahead + reuse; GPU first-draw costs -> prewarm.
  Envoy lead times: next fight's setup is known at the shop/pick stop (seconds ahead); stage shift and wave spawn
  are already under 8 ms but get N = 60 ticks of prefetch so they stay flat with heavier stages/characters.
- Not covered: camp_pad Envoy route (hangs at tick 1173 with Envoy mods loaded, any exe; rumblehang agent has it),
  borderless (owner), m-ex boot, 1P modes.

## Asset service slice 1 (2026-11-12, branch port/zerolag-assets1)
- Step 1 (measured, FoD --match, da49ada82): "items init" 19.1 ms is all `match setup: items: ItCo load` (ItCo.usd 2.9 MB
  read+parse); `items: pools init` and `items: spawner setup` are ~0 ms. Nothing else to remove; ItCo goes through the
  asset service.
- Step 2 design as built (cd7c09828, 5f1bbfd6b): recording heap (`recheap.rs`, a reserved range at 0x5C7A_0000_0000,
  1 GB slots, bump, never reused, frees mark dead) + `asset.rs`: `prepare` runs `archive::decode` on a copy of the file
  inside a slot (any thread), keeps the blocks reachable from the `Decoded` result in allocation order plus fixups
  (block->block, block->raw image, stale in-slot words -> null); `apply` allocates the same blocks in the same order
  from the game arena, copies, patches. EVERY load >= 64 KB goes prepare(ahead or now)+apply, so service on/off is the
  same arena sequence by construction; < 64 KB keeps the in-place decode in both modes. Plans are cached by content
  (length + memcmp + FTDATA_LOADING_KIND compatibility): a reloaded file is an apply only. dat_custom's side lists are
  thread-local and its static writes (KINOKO_JOINTS, FOODS_JOINTS, MEX_MOTION_ROWS) are effects replayed at apply.
  Hints: every preload-cache registration (`lbDvd_80017740`) -> worker reads the disc entry with its own handle
  (no hints while a mods overlay is mounted). Refusal at hint time: target lbHeap's largest free block < file, or the
  service budget (42 plans / 1.5 GB) spent. Note: the service never allocates game heap; the game still reads the file
  into its heap at the load as before, so the refusal only stops wasted prefetch.
- Byte-identity selftest (`MELEE_ASSET_SELFTEST=1`: each load is also prepared on a fresh foreign thread and the
  plans compared by digest): first run 5/10 FoD files SAME, 5 DIFFERENT by 2-176 bytes, all the upper 4 bytes of
  8-byte slots after a u32 = uninitialised `Root::Raw(u32)` payloads. Fixed in 5f1bbfd6b (repr(u64), usize payload);
  NOT yet rebuilt/re-run (owner started playing; build stopped).
- Measured with the selftest on (times inflated by it): FoD apply ms: ItCo 2.9 MB 15.2 (57,708 blocks, 152k fixups),
  stage 1.1 MB 3.4, EfCoData 1.3 MB 0.8, fighters 0.2-0.7. ItCo's apply is itself near the budget: apply now
  allocates straight from the arena (uncommitted-at-measurement change, in cd7c09828+); needs re-measuring.
- Open: lead time. In --match the preload registrations happen in the match-setup frame itself (no lead); the
  retail_full route (CSS/SSS before the match) still has to be measured. Rematches/second matches hit the cache.

### Slice 1 results (2026-11-12 ~09:00, port/zerolag-assets1; light-slot runs, not a quiet pass)
Byte identity:
- Plan selftest (`MELEE_ASSET_SELFTEST=1`; every load is prepared again on another thread at the load and the digests are compared):
  FoD 10/10 SAME; menu flow 34/35 until the stage fix below. The causes of the differences were all
  uninitialised bytes (Root::Raw(u32) payload, DatSymbol padding, Effect variant tails) and one game-state read in the
  decode: dat_custom's yakumono params read `stage_info.grkind`. That value is now a plan input: a plan fits only the
  stage it was decoded for.
- Whole-run NHV1 (MELEE_HASH_LOG), service on vs off: menu flow (retail_full, 3847 match ticks) EQUAL; Envoy armed
  fight (7000 ticks) EQUAL. Before the grkind fix, the menu flow diverged at tick 746 and crashed in Corneria's
  material anim (rc 139): the selftest found it (stage plan block 144 vs 152 bytes).
- Gate goldens (4 scenarios), synctest depth 4 (0 mismatches), snapguard (depth-7 synctest, 0 mismatches): see the
  commit message of the run below.
Numbers (frame ms; vanilla, service off = every load prepared on the spot -> same arena as on):
| scene | pre-service (baseline) | service off | service on |
| VS scene change (fighter files) | 78.9 (s5 off) / 49 named baseline | 96.2 | 33.0 |
| match setup (menu flow) | 45.8-49 | 49.2 | 46.1 (stage plan not ready: grkind unknown at hint, prepared on the spot 18 ms) |
| CSS enter | 20-23.8 | 23.8 | 23.0 |
| FoD --match first frame (worst case, no lead) | 67-70 | 107.3 | 81.2 |
Apply cost (measured): ItCo 2.9 MB -> 42.9 MB of blocks, 57.7k blocks: 15 ms first, 7.5-8.6 ms after batching
(one arena lock), sparse copy into known-zero bump memory and fixups (0.5 ms). Fighter files 0.2-1 ms, stage 1.6 MB 3.5-4.4 ms.
Open:
- On the spot (no lead) is SLOWER than the old decode: ItCo prepare 33 ms + apply 8 ms vs the old 19 ms parse. The
  owner's rule says the worst case must not be slower than today. Falling back to the old decode when a plan is not
  ready would make the arena layout depend on worker timing (the plan apply and the old decode allocate differently),
  so the old decode is not an option for a single load. Ways out: make the old decode go away, i.e. make prepare
  on the spot as cheap as the old decode (the recording heap's first touch of fresh pages and the reachability scan
  over 43 MB are the measured extras), or shrink ItCo's decoded image (40 MB of it is the decoder's whole-data shared
  tables).
- Stage hints: worker plans need the coming stage's grkind (stkind -> grkind at the SSS hint).
- Title (first frame 68-77) and CSS (MnSlChr 3.7 MB) have no lead: the title loads at boot; CSS plans could be
  hinted at the main menu.

## Asset service slice 2 (2026-11-12, port/zerolag-assets1; light-slot runs, single runs, not a quiet pass)
Design as built: the recording heap logs every alloc/free/realloc in order; a plan is applied by REPLAYING those calls
in the game arena (temporaries included). No plan ready -> the file decodes in place on the asset path (recycled
blocks and in-place realloc tails zeroed there only) and is queued so a later load replays. A plan whose live blocks
the result does not reach is dropped; its file length is then never prepared again (6d16e9315).

### Proof (measured)
- Arena digest as proof (`MELEE_ASSET_DIGEST=1` + `MELEE_ASSET_DIGEST_DUMP=<dir>`, compare with
  `tools/rust-port/perf/asset_digest_diff.py A B`; build/dg_fod.sh, build/dg_menu.sh). Each live block of a load is
  dumped as classified 8-byte words: own block (number, offset), file image offset, exe offset, arena offset, file
  image or arena minus block start, host pointer (Rust heap/stack: value not compared). Equal bytes always compare equal.
  The per-run values were host pointers and a byte-sliding classifier, plus reclaim freeing in HashMap random order
  (now always address order).
  - FoD --match: off vs off2 293/293 loads identical; on vs off 293/293 (7 replays).
  - Menu flow (retail_full): off vs off2 218/219, on vs off 218/219 (13 replays). The one word left is in a 42 KB file
    (under the 64 KB threshold, so it is always decoded directly, never replayed): a dat_custom particle bank slot whose
    (target - block) lands outside the image, the arena and committed memory. It is a per-run value, also off vs off2.
- Replay bugs found by the digest and fixed (626b1879e): (1) dat_custom particle texture banks store (file image
  address - block start); a replay copied the worker's value, so the game's bank pointed into nothing (texture data
  read from a wrong address; NHV1 cannot see it). These words are now registered while recording and rewritten at
  apply (`Tgt::RawRel`). (2) `sparse_on()`'s first env read allocated in the arena inside the first apply. (3) reclaim
  flags read at boot.
- Gate (goldens vs C references: pad_falcon_fox_fd, pad_marth_sheik_bf, cpu_fox_falco_dl, cpu_peach_samus_ys_items all
  frames; synctest depth 4 0 MISMATCHES; audio hash = C; snapguard depth-7 synctest clean, save 0.235 / load 0.385 /
  total 5.113 ms vs baseline 0.271 / 0.432 / 5.302): all ok on 8572ecac0. Hero replay Game_20251031T213013:
  SLPCHECK match (12844 fighter-frames). NHV1 service on = off: menu flow 3847 ticks, armed Envoy fight 7000 ticks
  (both on 8572ecac0 and again on 6d16e9315).

### Hints
Boot hints take effect for the title (GmTtAll hit), the menus (MnMaAll 2.1 MB apply 4.2 ms), CSS (MnSlChr 3.7 MB apply
3.9 ms), EfCoData (1.2 ms), and the fighter files hinted at CSS (0.3-1.5 ms). They do NOT take effect for ItCo (2.9 MB)
or the stage (1.6 MB): their plans are dropped because 1-3 live blocks are reachable only from dat_custom's
thread-local side lists, not from the decode result (see "Remaining"). The stage-kind hint reads the right grkind, but
the stage plan is dropped for the same reason. With --match (FoD, Envoy) there is no lead: the boot hints are still
queued at the match-setup frame.

### Table (frame ms, worst frame of that scene; one run each)
| scene | pre-service (slice 1) | service on, with lead | service off (= no lead) |
| title / first frame | 68-77 | 52.1 | 50.9 |
| CSS enter | 23.8 | 18.7 | <= 19.8 (below the listed offenders) |
| VS scene change | 78.9 (named baseline 49) | 43.0 | 46.2 |
| match setup (menu flow) | 45.8 | 34.1 | 34.3 |
| FoD --match first frame | ~70 | (no lead) 72.6 | 67.8-71.5 (slice-2 agent) |
| Envoy armed fight first frame | 86 | (no lead) 90.3 | 80.0 |
Before 6d16e9315 the VS scene change with the service on was 80.7 ms. The worker was re-preparing the dropped ItCo
plan (a ~30 ms decode) at the same time. That cause is inferred from the fix, not profiled.
Verdict: with no lead, every scene's worst frame is at or below pre-service, except possibly the Envoy first frame with
the service on (90.3 vs 86, one run; the off run is 80.0). That needs repeated quiet runs. No scene is under 16.7 ms
yet; CSS enter (18.7) is closest.

### Remaining offenders (named causes)
- ItCo 2.9 MB in-place decode 20-22 ms + stage 1.6 MB 11 ms: plans dropped (blocks held by dat_custom's thread-local
  side lists, e.g. 16/24-byte list headers). Fix: make those lists decode results (or effects) so the plan reaches them.
- Fighter create 14-35 ms for the first fighter (common fighter data, PlCo): task 4 of slice 2. Not started.
- Title on_enter "engine step (unsplit)" ~25 ms (not a file cost): needs spans.
- --match has no lead by construction (Envoy/FoD first frame 80-90 ms): needs the next fight's files hinted at the
  shop/pick stop.
- Not merge-ready: the zero-lag requirement is not met in any scene; the byte-identity proofs above all pass.

## Asset service slice 3 (2026-11-12, port/zerolag-assets1; light-slot runs, not a quiet pass)
Changes (3bffb7b8d .. 39dd4e9bf):
- ItCo and stage plans replay. The "live blocks the result does not reach" were leaks of the decode itself (an
  article's dynamics / hurt-bone list or special attributes written twice: the first block loses its only pointer).
  When dat_custom's side lists are all empty again after the decode nothing outside holds them, and the replay
  reproduces them (every call is replayed, every live block written), so the plan is kept.
- `prepare` says why it gave no plan (NoSlot / NotRouted / Unsafe); only Unsafe/NotRouted mark a length unplannable.
  A no-slot failure is retried at the next hint or load (seen on the menu flow: 9 such retries).
- Envoy: `gd_envoy_plan` calls `asset::hint_envoy_plan` (stage file for the plan's grkind, data / costume / animation
  bank of main, partner, co-op pair, CPUs and next-wave characters; pure name-table reads, once per distinct plan).
  With `--match` the plan is published in the fight-start frame: no lead (FoD and Envoy `--match` stay no-lead).
- Arena: a recycled block of a trimmed class (trim mode, >= 64 KB) is not re-zeroed (its pages were decommitted at the
  free and read back zero); the replay skips writing a dropped temporary's decommitted pages; plans with >= 8 MB of
  live blocks write them on 4 threads (allocation order unchanged, same bytes).
- ARAM (seams.rs `ar_addr`) grows to what a transfer touches instead of zero-filling 32 MB at the first ARAM read:
  that read was the first fighter create's first figatree (`ft create: inline2` 13-14 ms -> < 1 ms).
- Spans: `title enter: *`, `title demo: *`, `ft create: *`, `figatree: disc read / parse`.
- Debug: `MELEE_ASSET_POISON=1` (freed recorded blocks poisoned, 16-byte gaps checked: writes after free / past a
  block's end in a recorded decode). Found one: an 8-byte write one past a 136-byte block in ItCo (in the arena it
  lands in the 144-byte class slack, harmless; not yet traced).

Named causes found:
- Title first frame ~52 ms: `title demo: preload scene (lbDvd_80018254)` 32 ms. The port completes DVD reads at once,
  so the preload queue's completion callback (lbDvd_80017E64 -> 80017CC4 -> next file) reads the whole demo match's
  file set in that one frame. Fix options (not done): prefetch those bytes on the worker at boot (the demo pick is game
  state), or make preload reads complete over frames (sim-visible: needs its own proof).
- VS scene change ~25 ms: ItCo apply 9.8 ms (58k blocks, 351k fixups; replaying temporaries 3.7 ms) + fighter files.
  ItCo is decoded again for every match; reusing the decoded commons across matches is the next lever.
- CSS enter: frame 14.5-18.5 with tick 12-14 ms: the long intervals are pacing sleep after a 13 ms tick.
- FoD / Envoy `--match` first frame: no lead by construction (ItCo in place 21 ms, fighter files, scene preload 11 ms).

### Table (frame interval / tick ms, worst of the first 4 frames of the scene, WORST of 3 runs; build 39dd4e9bf, no digest)
| scene | pre-service (slice 1) | slice 2 (on) | slice 3 service on | slice 3 service off |
| title / first frame | 68-77 | 52.1 | 55.1 / 43.1 | 50.9 / 37.2 |
| CSS enter | 23.8 | 18.7 | 17.3 / 13.8 | 18.5 / 12.6 |
| VS scene change | 78.9 | 43.0 | 25.6 / 24.4 | 38.6 / 37.1 |
| match setup (menu flow) | 45.8 | 34.1 | 14.9 / 12.8 | 16.6 / 15.3 |
| FoD `--match` first frame (no lead) | ~70 | 72.6 | 56.0 / 54.8 | 54.8 / 52.5 |
| Envoy armed `--match` first frame (no lead) | 86 | 90.3 | 110.5 / 106.6 (93-110) | 94.1 / 90.7 (87-94) |
Under 16.7 now: match setup (menu flow, service on: all 3 runs; off: tick 15.3 but one interval 16.6); CSS enter by
tick (12-14 ms) but not by presented interval (pacing sleep after the tick, 14.5-18.5). Not under: title (title-demo
preload chain, 32 ms), VS scene change (ItCo apply ~10 ms + fighter files), and the `--match` entries (no lead; in
Envoy the service is WORSE than off: the worker prepares the same files at the same time as the in-place decode,
contention; a no-lead load should not queue a worker prepare while the game decodes the same file).

### Proof (39dd4e9bf)
- Digest FoD `--match`: on vs off 293/293 identical, off vs off2 293/293 (ItCo and the stage now replay here).
- Digest menu flow: off vs off2 218/219 (the known 42 KB word); on vs off 217/219: the same 42 KB word plus ONE word in
  ItCo (load 65, live block 97, 130 bytes = a decoder issue string "non-zero word ..."): in the in-place decode of the
  off runs its first 4 bytes are 0x00000113 (deterministic, off = off2), in the replay they are the text. A probe
  showed the bytes are already written when `archive::decode` returns; MELEE_ASSET_POISON shows no write after free
  and no write past a block end in the recorded decode except the 136-byte one above. So something in the in-place
  decode on the game thread writes a u32 into memory the arena has handed to that string; not found yet. It was
  invisible before (ItCo never replayed in the menu flow). The text is never read by the game; the stray write is the
  concern.
- NHV1 on = off: menu flow 3847 ticks EQUAL, armed Envoy fight 7000 ticks EQUAL.
- Gate: 4 goldens vs C all frames, synctest d4 0 mismatches, audio hash = C, snapguard (d7) save 0.206 / load 0.348 /
  total 4.72 ms vs baseline 0.271 / 0.432 / 5.302: GATE OK. Hero replay Game_20251031T213013: SLPCHECK match (12844).

### Verdict
Not merge-ready: title (~52), VS scene change (~25) and the `--match` fight starts (55-110) still miss 16.7 ms, and
the menu-flow digest has the one unexplained ItCo word. The branch does clearly help the retail path (VS scene change
38.6 -> 25.6, match setup 16.6 -> 14.9 vs service off; vs slice 1: 78.9 -> 25.6 and 45.8 -> 14.9).
Next: trace the 0x113 write (hardware watch on that string); reuse decoded commons (ItCo, EfCoData) across matches;
prefetch the title-demo files at boot; no worker prepare of a file the game is decoding in place right now.

## Asset service slice 4 (2026-11-12, port/zerolag-assets1; light-slot runs, not a quiet pass)
Changes (04f4a5529 .. e915a717f):
- ROOT CAUSE of the ItCo 0x113 word and the 8-byte write past a 136-byte block, one bug: dat_custom `rtable_articles`,
  the Warp Star attribute rebuild (since 8d104891c, Nov 2) allocated the header + `count - 1` entries. The last 16-byte
  `itWstarAttrEntry` was written past the block, and its `x4_sfx` (0x113) landed in the first word of the next block in
  the arena's size class (in the menu flow, a decoder issue string). Found with `MELEE_HWWATCH_ISSUE=1` (new: hardware
  write watch on issue strings, `MELEE_HWWATCH_NTH` arms one). Fixed: 84e682052. Also on its own branch for the owner's
  build: `port/itco-overrun` (e126a38a8 + fix + regression test `wstar_block_holds_every_entry`, gate OK).
  It is very likely the "u32 0x113 stored at match 1's load" of 9cdb42af8 (the MELEE_RECLAIM_LEAK mitigation): same value,
  same load. Not proven: 10 + 3 armed-Envoy fight-start runs with MELEE_RECLAIM_LEAK unset gave 0 crashes / 0 poison
  reports BEFORE the fix as well. Keep the mitigation.
- A queued (not started) hint of a file the game decodes in place is dropped; kept-copy (`Src::Bytes`) prepares wait
  until the game's decodes were quiet for 150 ms; disc hints go first.
- Plans with >= 100k fixups (ItCo) write live blocks on 4 threads (ItCo apply 11.2 -> 8.8 ms).
- Boot hints: MnExtAll (CSS: 1.3 MB decoded in place, 2.9 ms) and Kirby's copy-hat files (title demo with Kirby: ~22 ms of
  in-place decodes in the first frame).
- Pacing (main_loop.rs, presentation only): a tick due in the last half of a present slot is preceded by the present, and
  a tick due within 1.5 ms runs at once instead of sleeping to it (the clock counts it at its due time). A long tick no
  longer adds the slot phase to the presented interval (CSS 18.0/11.8 -> 12.6/11.8).
Not done: reusing applied commons across matches (would change allocation order); title disc reads / random demo files
(the remaining title cost is reading the randomly picked demo match's ~77 files in the first frame).

### Table (interval / tick ms, worst of first 4 frames, WORST of 3 runs; build e915a717f)
| scene | slice 3 on | slice 3 off | slice 4 on | slice 4 off |
| title / first frame | 55.1 / 43.1 | 50.9 / 37.2 | 62.0 / 46.9 | 53.9 / 39.4 |
| CSS enter | 17.3 / 13.8 | 18.5 / 12.6 | 15.6 / 14.7 | 13.2 / 12.4 |
| VS scene change | 25.6 / 24.4 | 38.6 / 37.1 | 29.0 / 27.9 (2 of 3: 23.7-24.3) | 39.1 / 37.7 |
| match setup | 14.9 / 12.8 | 16.6 / 15.3 | 17.0 / 15.6 (2 of 3: 11.6-12.5) | 17.3 / 15.4 |
| FoD `--match` (no lead) | 56.0 | 54.8 | 56.6 / 55.5 | 56.7 / 50.4 |
| Envoy `--match` (no lead) | 110.5 | 94.1 | 105.5 / 101.8 | 96.7 / 93.1 |
Under 16.7: CSS enter (on and off). Match setup is under in 2 of 3 runs only. Not under: title, VS scene change and the
no-lead fight starts. Envoy no-lead is still slower with the service on (100-105 vs 88-97). The queued-hint drop did not
fix that.

### Proof (e915a717f)
Digest FoD on = off 293/293, off = off2 293/293. Menu flow on vs off: only the known per-run 42 KB word (load 35)
differs, the same as off vs off2 (the ItCo word is gone). NHV1 on = off: menu flow 3847 EQUAL, Envoy fight 7000 EQUAL.
Gate: 4 goldens, synctest d4 0 mismatches, audio = C, snapguard 0.208 / 0.35 / 4.73 under baseline: GATE OK.
Synctest d7: 1638 hash checks, 0 mismatches. Hero replay Game_20251031T213013: SLPCHECK match (12844).
Verdict: correctness proofs all pass; zero-lag NOT met (title, VS scene change, no-lead fight starts).

## Asset service slice 5 (2026-11-12, port/zerolag-assets1): the COST of decode and apply
Profiled with new env-gated diagnostics (`MELEE_DECODE_PROF=1`, archive.rs; game-thread decodes only for the loop /
alloc timers; it drains the fill queue per root, so never use it for digests): per decode the phases (parse: data copy,
relocs, symbols, reloc set; bounds; decoder setup; roots; finish/drop; article fixes), the time and count of zeroed
allocations, the element loops of big arrays per type, top types by bytes, and the process page-fault delta. The apply
log line (`MELEE_ASSET_LOG`) now also prints page faults.

### Breakdown (menu flow, service off = decode in place, before the fixes)
| file | total | where |
| ItCo 2903 KB | 20.6-22.6 ms | parse 1.6 (copy 1.0, reloc set 0.4), bounds 0.9, roots (itPublicData) 17.4; 58k blocks / 36 MB (VtxDescList 22 MB, TlutDesc 6 MB); allocations 2.2 ms; TlutDesc shared loop 9.1 ms (276k elems), VtxDescList shared 3.7 ms (178k); 6.6k page faults |
| stage (Corneria) 1610 KB | 6.9-8.2 | map_head 5.9; TlutDesc 2.7, VtxDescList 1.4, AnimJoint 0.7; 2.9k faults |
| Kirby copy hat 103 KB | 6.1-6.7 | 15 MB of blocks from a 103 KB file: `Vec` arrays 1.0M elements 6.0 ms; 3.1k faults |
| ftDataMario 190 KB | 5.6-6.0 | `Vec` arrays 824k elements 4.7 ms; 2.8k faults |
| MnSlChr 3722 KB | 2.4 | data copy 1.2, roots 0.7 |
| menu panels 2104 / 1284 KB | 2.8 / 1.8 | VtxDescList shared, copy |
Apply (service on): ItCo 8.5 ms with 9.0k page faults (events 5.1 of which temporaries 3.4, live writes 3.4).
Not the cost: allocation calls (2.2 ms of ItCo), hash maps / memo, endian conversion, reachability, article fixes
(0.06), parse (<= 1.6). The cost is (1) the element loops of the overlapping shared-array windows: each window rescanned
every "done" flag of elements other windows had decoded, and (2) first-touch page faults: in `melee play` the arena trims
(decommits) big freed blocks, so every reuse refaults (ItCo with MELEE_ARENA_NO_TRIM: 16.8 vs 20.8 ms).

### Changes (13596b880)
- gcdecode `shared_array_slack`: a run of already-decoded elements is skipped 8 flags at a time. Same elements, same
  order, same writes. TlutDesc loop 9.1 -> 3.9 ms, VtxDescList 3.7 -> 2.3; ItCo in place 22.6 -> 17.3 ms; Kirby hat 6.3 -> 3.7.
- arena pre-faulter (`arena::start_prefault`, started by asset init; `MELEE_ARENA_PREFAULT=off`): a below-normal thread
  keeps 96 MB past the bump pointer committed (under the arena lock, as alloc would) and resident by READING one byte per
  page. No writes, so bytes / blocks / write-watch state are unchanged. Gain is small (ItCo apply 8.5 -> 6.4 in one
  run, decode ~2 ms): most faults are on trimmed (decommitted) recycled blocks, which it cannot pre-touch.
- 44242f989: asset init reads `MELEE_DECODE_PROF` once, outside the asset path (the first read allocated inside the
  first decode: 2 extra recorded calls in load 0 of an off run; found by the digest proof).

### Table (interval / tick ms, worst of first 4 frames, WORST of 3 runs; build 44242f989; light-slot runs, heavy lock
FREE before and after the batch, not otherwise verified quiet)
| scene | slice 4 on | slice 4 off | slice 5 on | slice 5 off |
| title / first frame | 62.0 / 46.9 | 53.9 / 39.4 | 59.2 / 44.6 | 41.1 / 29.4 |
| CSS enter | 15.6 / 14.7 | 13.2 / 12.4 | 12.1 / 11.4 | 12.2 / 11.5 |
| VS scene change | 29.0 / 27.9 | 39.1 / 37.7 | 25.5 / 24.2 | 33.5 / 32.1 |
| match setup | 17.0 / 15.6 | 17.3 / 15.4 | 13.3 / 11.9 | 15.7 / 14.3 |
| FoD `--match` (no lead) | 56.6 / 55.5 | 56.7 / 50.4 | 51.5 / 44.8 | 43.8 / 37.7 |
| Envoy `--match` (no lead) | 105.5 / 101.8 | 96.7 / 93.1 | 69.7 / 65.1 | 65.0 / 63.8 |
Under 16.7: CSS enter and match setup (on and off, all 3 runs). Not under:
- title: on 57-59, off 40-41. The service makes the title WORSE by ~17 ms: the boot hints are prepared on the worker
  during the title's first frame (contention with the game thread's demo preload). Remaining off cost: ~10 ms of in-place
  decodes of the demo files + ~17 ms of the demo preload outside the decodes (reads + preload bookkeeping, not split).
- VS scene change: ItCo apply 6-8 ms (most of it page faults on trimmed, recycled arena blocks) + the fighter files.
- no-lead fight starts: FoD 44-52, Envoy 62-70: ItCo decode in place (~17 ms) + stage + fighters in one frame. The
  service is still slower on than off (FoD +8, Envoy +5): not profiled further (the worker's boot/kept-copy prepares).

### Proof (44242f989; gate / d7 / hero replay / NHV1 Envoy on 13596b880, which differs only in when an env flag is read)
Digest FoD on = off 293/293, off = off2 293/293. Menu flow on vs off: only the known per-run word (load 35), the same as
off vs off2. Digest off vs the profiling build before the decode change (allocation sequence of 8686ed93b): 293 loads,
the only differing words are exe-image offsets (class 3, the code moved) and the 2-call artifact of that build's load 0.
NHV1 on = off: menu flow 3847 EQUAL, FoD 1500 EQUAL, Envoy fight 7000 EQUAL. Gate: 4 goldens, synctest d4 0 mismatches,
audio = C, snapguard 0.234 / 0.385 / 5.1 under baseline: GATE OK. Synctest d7: 1638 checks, 0 mismatches. Hero replay
Game_20251031T213013: SLPCHECK match (12844).

### Verdict and next approach
Correctness proofs pass; the changes help every path (off mode too). Zero-lag NOT met: title, VS scene change, no-lead
fight starts. Merge: the decode change and the pre-faulter are safe and help the owner's build (they also speed up the
service-off path); the asset service itself still makes the title worse and the no-lead starts worse, so merging with
the service ON by default is not justified yet.
Honest view: cheaper decode/apply alone will not close the gap. ItCo alone is ~17 ms in place and 6-8 ms applied, and
a scene change loads several files in one frame. What would close it:
1. Stop the arena trimming big blocks that are reused every match (the decommit/refault per reuse is most of the apply
   time): keep a per-size-class pool of trimmed blocks resident, zeroed off the game thread. Needs care: alloc_zeroed's
   "recycled trimmed block reads zero" rule and the memory ceiling the trim exists for.
2. Keep ItCo's decoded result across matches (identical bytes every match) instead of re-decoding/replaying it: an
   allocation-order change, so it needs the goldens/synctests/digest-off-before proof route.
3. Title: do not prepare boot hints while the game thread is inside the title's first frame (gate the worker on
   GAME_DECODE_AT quiet time, as kept-copy prepares already are), and split the ~17 ms of demo preload outside decodes.
4. Remove the garbage decoding at its source (decoding 1M `Vec` records from a 103 KB Kirby hat file, 711k vertex-list
   records per VS load): output-visible today, so this is a behaviour change to prove unobservable.

## Asset service slice 6 (2026-11-12, port/zerolag-assets1 83086f7f7; merge candidate port/zerolag-merge1)
Changes:
- The asset worker waits for game I/O quiet: `host_dev_com_request` stamps `asset::game_io()`. A disc hint starts only
  after 40 ms without a game read or decode, and a kept-copy prepare only after 150 ms. The clock is stamped at service
  start, so boot hints never run inside the title's first frame or a no-lead fight start.
- Trim mode keeps big freed blocks resident (`arena::keep`, `MELEE_ARENA_KEEP=off|<MB>`, default cap 256 MB, table of
  512). Before, these blocks were decommitted. Now exactly the bytes a decommit would drop (whole pages inside
  `[p+16, p+size)`) are zeroed: by the pre-faulter thread in 64 KB steps under the arena lock, or by the allocating
  thread for what that thread has not reached yet. A kept block needs no recommit.
  - ItCo apply: 6-8 -> 4.4 ms (page faults 9.0k -> 2.1k).
  - ItCo in place: ~17 -> 9-13 ms.
- Title: the ~17 ms outside the decodes is about 10 ms of reads of the demo match's ~70 files plus about 7 ms of
  in-place decodes, all in one frame. Not split into named spans further. Not fixed (the demo pick is random; it would
  need read-ahead of the candidates).
- Task 4, keeping ItCo's decode result across matches: NOT done. It changes the allocation order, so the digest proof
  does not apply. It needs a golden/synctest/NHV1 proof route, and the cross-match `dat_custom` side effects and reclaim
  order must be shown unobservable first.
- Task 5, the garbage Vec records: NOT done. Source: `HSD_Spline.cv` (arrays.tsv `numcv.max(1)*3+4`). Kirby hat and
  fighter files hold joints flagged `JOBJ_SPLINE`, and the spline record's `numcv` reads ~27-31k. Each such spline
  decodes 80-95k Vec records past the data (zeros). Found with a temporary backtrace in `GcDecoder::array`, since
  removed. Trimming it changes block sizes, so it needs NHV1/golden proof that the game never reads those cv entries.

### Table (presented interval / tick ms, worst of first 4 frames; 3 runs, worst listed; light-slot runs)
| scene | s5 on | s5 off | s6 on | s6 off |
| title | 59.2/44.6 | 41.1/29.4 | 58.0/46.0 (others 41.4, 38.3) | 40.1/27.7 |
| CSS enter | 12.1 | 12.2 | 11.6/10.5 | 9.3/8.3 |
| VS scene change | 25.5/24.2 | 33.5/32.1 | 22.6/21.3 (others 17.5, 17.8) | 24.1/23.0 |
| match setup | 13.3 | 15.7 | 12.1/11.2 | 11.0/9.8 |
| FoD no lead | 51.5 | 43.8 | 47.7/41.6 | 42.7/38.4 |
| Envoy no lead | 69.7 | 65.0 | 60.0/59.1 | 57.7/53.9 (run 3 produced no profile) |
Merge (port/zerolag-merge1, worker off) vs base 677359edb, worst of 3:
| scene | base | merge |
| title | 56.0/44.0 | 40.9/26.9 |
| CSS enter | 19.1/13.5 | 9.5/8.6 |
| VS scene change | 44.3/42.5 | 24.9/23.5 |
| match setup | 35.8/33.9 | 11.5/10.7 |
| FoD no lead | 67.8/66.5 | 43.5/38.9 |
| Envoy no lead | 88.9/87.8 | 57.0/55.8 |
Under 16.7: CSS enter and match setup (both branches, all modes). Not under: title (~36-41; one 58 outlier with the
service on), VS scene change (on: 17.5-22.6; off: ~24), and the no-lead fight starts (FoD 38-48, Envoy 54-60).

### Proof
Asset branch:
- Digests: FoD on = off and off = off2 (293/293). Menu flow: only the known per-run word at load 35.
- `MELEE_ARENA_KEEP=off` vs on: FoD 293/293 equal; menu flow only that same known word; menu NHV1 equal.
- NHV1 on = off: menu flow 3847 EQUAL, Envoy 7000 EQUAL.
- Gate OK (snapguard 0.23 / 0.373 / 4.996). Synctest d7 1638 checks, 0 mismatches. Hero replay SLPCHECK match (12844).
Merge branch:
- Gate OK (goldens, synctest d4 0 mismatches, audio = C, snapguard 0.255 / 0.413 / 5.639).
- Synctest d7 0 mismatches. Hero replay SLPCHECK match.
- The integrator still has to run the three replay sets on port/zerolag-merge1 before packaging.

## Slice 6 fix: synctest stall (2026-11-12, port/zerolag-assets1 4ca019dc0; merge port/zerolag-merge2)
Symptom: on port/zerolag-merge1 (80db1856b), fight 3 of `envoy/switch_torture.sh` (elite room, depth-0 synctest,
14,400 frames) froze in 2 of 5 integrator runs, burning CPU.
- Repro, exe of 80db1856b, 10 runs: 6 pass, 4 stall. `MELEE_ARENA_KEEP=off`: 5 of 8 pass, 3 stall.
  `MELEE_ARENA_PREFAULT=off`: 8 of 8 pass. So the cause is the pre-faulter THREAD. KEEP is only involved because its
  zeroer (`keep::zero_some`) runs on that thread and takes the arena lock every 2 ms, with KEEP off too (it checks
  `BYTES == 0` under the lock).
- Real stacks of 3 stalled processes, sampled externally twice 5 s apart (all identical): the main thread spins in
  `arena::alloc` -> `Lock::take` (`pause; lock cmpxchg; jne` on the LOCK byte) under `melee_modhost::frame_hook` /
  `Engine::tick` / `run_frame`. The pre-faulter spins on the SAME byte in `keep::zero_some`'s `Lock::take`. The third
  thread sleeps. Nobody holds the lock.
- Cause: LOCK, COMMITTED and the kept table are statics. A rollback snapshot saves the statics and a load writes them
  back. A save taken while the pre-faulter held the lock recorded LOCK = true. Loading that save left the lock "held"
  with no holder, so the next allocation spun forever. (A load while it held the lock also released it under it.)
  Before slice 6 the thread took the lock only to commit ahead (rare), so the window was hit almost never.
- Fix (`arena::BgPause`): snapshot capture / save / load raise `BG_PAUSE` and wait until the background thread is
  outside its critical part (`BG_BUSY` false). Every saved state then holds an idle lock and `BG_PAUSE = true`. The
  pause's drop clears it after a load. The page-touch and zeroing loops stop early when a pause is raised. Runs that
  never snapshot (`melee play`) never enter a pause: their behaviour is unchanged. Both features stay ON by default.
- Tool fixes: `switch_torture.sh` FAILS a run with no synctest result line (depth 0 printed "ok" for a run that never
  finished). The hang watchdog's counter moves on every rollback-engine tick (`hang::pulse`), so `MELEE_HANG_DUMP` no
  longer fires after N s of a healthy synctest (verified: 10 runs of 46-57 s with `MELEE_HANG_DUMP=30`, no dump).
  Not verified: the watchdog firing on a real synctest stall (no stall left to test on).

### Proof (port/zerolag-merge2)
- Fight 3, defaults: 22 of 22 pass (assets1 build: 10 of 10 more). Full torture (fights 1 2 3c 5): PASS.
- Gate OK (4 goldens, synctest d4 0 mismatches, audio = C, snapguard 0.259 / 0.406 / 5.415). Synctest d7 1638
  checks, 0 mismatches.
- NHV1 armed Envoy fight 7000 ticks, `MELEE_ARENA_PREFAULT` on vs off: EQUAL.

### Table (merge2, worker off, worst of 3 runs; others in brackets; light-slot runs during other agents' load)
| scene | merge1 | merge2 |
| title | 40.9/26.9 | 56.4/42.4 (37.3, 35.9) |
| CSS enter | 9.5/8.6 | 12.3/11.3 (9.2, 9.4) |
| VS scene change | 24.9/23.5 | 32.2/30.7 (23.7, 27.9) |
| match setup | 11.5/10.7 | 14.0/12.4 (10.3, 11.6) |
| FoD no lead | 43.5/38.9 | 41.7/37.0 (38.1, 40.5) |
| Envoy no lead | 57.0/55.8 | 65.5/64.6 (59.4, 56.8) |
The fix runs no code on these paths (no snapshot, so no pause; the pre-faulter only gains two atomic stores per 2 ms
loop). The worst-of-3 spread is run-to-run noise (first run of the batch each time, machine shared); the other runs
match merge1.

## Pipeline warm list and the Envoy wave hitch (2026-11-13, port/diverge1)
Hidden real-time profiled Envoy runs (gate `envoy` scenario, 12000 ticks, `MELEE_WINDOW_HIDDEN=1`, machine not quiet:
other agents' processes up, `GATE_ALLOW_BUSY=1`). Game-work offenders only (the hidden window's present interval sits
at 16.8-17.5 ms from timer granularity: "pacing sleep" frames, ~5400 per run, not game work).
| offender | before (9c2b519bb) | warm list primed | warm list + `MELEE_ASSETS=on` |
| GPU pipelines in fight (wave brings a new fighter, tick 8188) | 43.1 ms (and 23.4) | none | none |
| first fight setup (tick 722/723) | 43.6 frame / 34.7 tick | 35.0 / 34.0 | 32.0 / 29.1 |
| later fight setups (tick 5793) | 19.6 / 11.7 | 16.8 / 12.5 | under budget |
| menu -> scene (tick 716, unaccounted) | 60.2 | - | - |
- Pipelines: the warm list (3ae1b71f9) was keyed by exe size+mtime, so a new build or a copied exe (the gate copies)
  started empty. Now keyed by the repr(C) layout of the config types; `MELEE_GPUCACHE=<dir>`;
  `tools/rust-port/perf/pipe_seed.sh` fills it for a fresh machine: all envoy_sim CPU_POOL fighters, all 29 VS stages
  (Envoy stage shifts, fights2's gauntlet rooms) and an Envoy effects run. General: anything a run can draw that a seed
  or earlier run drew compiles at start-up (289 configs in ~0.5 s), so destination stages and queued foes need no
  per-plan hook. Not covered: a config never drawn on this machine (an unseeded costume / animation-only material).
- Loads: NOT fixed. The first fight's setup is ItCo (2.9 MB; 10 ms in place, 4 ms as an asset-service apply),
  fighter create ~9 ms, the envoy_sim match-setup hook ~8 ms (includes host work it calls), all in one tick. The asset
  service (`MELEE_ASSETS=on`, still off by default) takes it to ~29 ms. Getting under 16.7 needs the setup split over
  ticks or the envoy hook's work moved earlier; both change the sim's frame layout and need NHV1/golden proof.

### Warm workers, driver pipeline cache, boot-menu hang (2026-11-22, port/warmhang)
- The owner's Slippi build "hung after the pipeline warm". The warm was not the cause: a "Return to main menu"
  relaunch (MELEE_BOOT_MENU=1) leaves the opening from inside a tick (`Engine::goto_mode`), and the opening's exit
  (`lbMthp_8001F800`) spins until the movie's read in flight completes. That completion is deferred to
  `dvd::run_deferred_completions` (once per frame), so the spin never ended and the window stopped pumping (Windows
  "Application Hang"). `goto_mode` now runs the owed completions first. Reproduced with MELEE_HANG_DUMP; also hangs
  with MELEE_PIPE_WARM=0 on the old exe.
- The warm itself: one thread compiled 1568 configs in 25-40 s every launch (`cache: None`: the list keeps configs,
  not compiled pipelines). Now `PipeFactory::start_warm` shares the list over available_parallelism/4 (1-4)
  below-normal workers, and a Vulkan `PipelineCache` (Features::PIPELINE_CACHE) is kept in
  `gpucache/wgpu_pipeline_cache_vulkan_<vendor>_<device>.bin`: keyed by the GPU, not the exe, so a new build keeps
  it; the driver rejects a blob from another driver version (fallback: empty cache). Written after the warm and
  every 10 s while new pipelines appear (temp + rename). MELEE_PIPE_CACHE=0 turns off only that cache.
- Owner's list (1568 configs), hidden agent runs, 2400 ticks: old exe 39.7 / 40.1 s warm, 9 and 7 clean frames over
  16 ms; new exe 1.41 s (no driver cache file) / 0.95 s (with it), 0 frames over 16 ms, boot-menu relaunch reaches the
  main menu at tick 5. The list is not needed before the menus: nothing waits on it (misses go to the async compile
  workers), so it simply runs in the background.
- Our own UI (2026-12-27): its shader and pipelines are made on a worker as soon as there is a window
  (`Renderer::prepare_ui`; 10 ms, or about 100 ms if the driver does not have them in its cache), its glyphs (40 MB) go
  to the GPU at the end of the boot (`upload_ui`). The first frame that drew any of it did both, which took 12-127 ms of
  work in the middle of a match. Now that frame takes 3-6 ms, as the frames around it. The price: the glyph page (85 MB
  with its mips) is in GPU memory from the start of every run with a window.

### First-run warm pass (2026-11-16, port/vanilla-zerolag)
A fresh install's warm list is empty, so its first matches compile pipelines on the frame path. `melee/src/warm_pass.rs`:
when `play` starts and the list holds fewer than 150 records, a background thread runs a hidden helper (`melee play
--match a/cpu9,b/cpu9,STAGE --max-frames 900`, MELEE_WARM_CHILD=1, MELEE_WINDOW_HIDDEN=1, MELEE_TURBO=1, no audio,
BELOW_NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW, 120 s hard limit each) per match over the legal stages and the cast,
from the player's own disc. The helpers append to the same `gpucache/` list (one `write_all` per record, append mode);
the game thread only spawns the thread. The list is disc-derived local GPU state: never committed, never packaged
(`launcher/package.sh`'s allow-list has no `gpucache/`). Off with MELEE_WARM_PASS=0 and for every agent/test run
(MELEE_WINDOW_HIDDEN, MELEE_TURBO, MELEE_PROFILE, MELEE_PAD_SCRIPT, --headless, --max-frames, --replay, --record);
MELEE_WARM_PASS=1 forces it on (to test it from a hidden run).

### Round 2 (2026-11-13, port/diverge1 98f8567e2)
- First Envoy fight setup tick (no lead: camp door -> fight in 3 ticks): 34.7 -> 21.6 ms (shared machine), 19.4 ms quiet.
  - Petey's boss parameters (Brawl files) were read and decoded inside the first fight's tick (envoy_sim
    `fight_setup` -> `gd_envoy_boss_dmg` -> `petey_file::get`, 5.7 ms; found with the new `wasm hook` phase and the
    `gd_prof_mark` host call). Now `petey_file::prefetch` reads them on a thread when the plan is first published.
  - Asset service worker on by default (`MELEE_ASSETS=off` opts out). Plan hints no longer wait for the arm, and the
    Fox / Marth defaults are hinted: every first-fight file is an apply hit (ItCo 4.1 ms apply, was 10-12 in place).
  - wasmi translates mods eagerly at load (no measurable change on this tick; removes first-call translation).
- Left in that tick (quiet run, 19.4 ms): ItCo apply incl. a 6 MB arena allocation 4.7, players create 8.8 (Marth
  tag partner 5.0, of which `ft create: data 80085B10` 2.7 with PlMsAJ 1.9 MB and a 28 MB arena allocation), HUD 1.0,
  the rest of scene on_enter ~2.6, after on_enter ~2.5. Under 16.7 needs ~3 ms more: creating the Envoy tag partner
  a tick later (an Envoy-only sim change) or pre-faulting/keeping the 28 MB and 6 MB arena blocks.
- Hidden pacer: `sleep_until` uses a high-resolution waitable timer plus a 0.6 ms spin. `zero_hitch_check.py` judges a
  frame by its game work (interval minus pacing sleep and display wait): ~5400 "over budget" pacing frames per hidden
  run -> 0.
- Quiet confirmation (no other melee/cargo/rustc/link process, 12000 ticks hidden real time, warm list primed):
  game work over budget: the first-fight tick 722 (19.4 ms) and 3 "unaccounted (OS/loop)" frames at ticks
  9113-9159 (tick 1.1 ms each: OS stalls, not engine work). No GPU-pipeline frame, no wave-arrival hitch.
- Proof: gate OK (goldens, synctest d4 3000 frames 0 mismatches, audio = C, snapguard); run_modes_check 9000 ticks
  equal (tick + NHV1); MELEE_ASSETS on vs off: tick.log and hash.log equal, headless and window.

### Round 3 (2026-11-13, port/diverge1 c587e0c78): quiet 12000-tick hidden run, 0 over budget
- The "28 MB allocation" in the first fight's tick was the host ARAM `Vec` growing (MELEE_BIG_ALLOC backtrace:
  `host_dev_com_request` -> realloc): PlMsAJ (1.9 MB) lands at ~26 MB in ARAM, so the Vec reallocated, copied and
  zero-filled up to 28 MB. ARAM is now its full 32 MB (ARGetSize), zeroed and touched at boot (startup frame 26 -> 38 ms,
  the exempt first frame). Marth's create 5.0 -> 3.5 ms. The 6 MB block is ItCo's apply (pre-faulted already; its
  4-5 ms is the allocation replay, not page faults).
- Envoy only: the tag partner's `Fighter_Create` runs 30 logic frames into the match (during the entry, before GO;
  `player.rs` TAG_DEFER, `envoy.rs` TAG_DEFER_WAIT; two frames was not enough: the setup tick runs several logic
  frames). Vanilla and retail transforms never defer.
- The 3 "unaccounted (OS/loop)" frames (ticks 9113-9159): each followed a "pacing sleep overshoot" hitch record
  (slept 12.8-14.1 ms, then 13-15 ms unaccounted with a 1 ms tick): the high-resolution waits woke a whole timer tick
  late. Ours, not the OS's by chance: Windows 11 power-throttles a process with no visible window and ignores its
  timer resolution. `sleep_until` now opts out (`SetProcessInformation(ProcessPowerThrottling)`, IGNORE_TIMER_RESOLUTION
  and EXECUTION_SPEED). After: 0 such frames in 12000 ticks. No checker exception was added.
- Quiet confirmation (no other melee/cargo/rustc/link process; hidden, real time, 12000 ticks, warm list primed):
  `ZERO-HITCH GATE OK`, 0 over budget (+ the exempt startup frame). Worst game-work frame: the first fight's setup,
  tick 15.5 ms / 16.03 ms work (was 34.7 at the start of this work); next worst 8.7 ms.
- Proof: gate OK (goldens, synctest d4 3000 frames 0 mismatches, audio = C, snapguard 0.251/0.399/5.287);
  run_modes_check 9000 ticks equal (tick log and NHV1; 8144 match frames: the Envoy sim changed by the deferral, the
  same in both modes); switch_torture at depth 4, 3000 frames per fight (1, 2, 3c, 5): PASS, 0 mismatches;
  loop_run (camp loop, items) OK.

## Setup and scene-change ticks under 16 ms (2026-11-14, port/zerolag2, from candidate10 ce876c7d6)

The budget is now 16.0 ms (`zero_hitch_check.py` default; it was the 16.7 ms slot). New gate scenarios:
`vanilla_walk` (the real VS path: the port's character and stage selects, `play/walk_vs_fd_2cpu.txt`; in the
default set), `items` (the envoy route with every item of the table held) and `lab` (the Item Lab's whole script).
The gate keeps the pipeline warm list in `$OUT/gpucache` across runs (it used to start empty every run, because the
exe is copied to a fresh folder).

### Causes found
- **The tick-8 frame (20-25 ms, envoy and lab)**: the Envoy effects layer's start-up pre-warm (`envoy_fx.rs`, new in
  candidate10) decoded the drive models and compiled the effect pipelines inside the third present of the process
  (14 ms of `fx_arm` plus the model decode, all "unaccounted"). Now built on a thread (`Renderer::fx_prewarm_start` /
  `fx_prewarm_poll`), installed disarmed; an arm that comes first waits for it.
- **The first-fight setup tick, 15.5 -> 17.8-19.3 ms**: measured side by side on a shared machine, the same exes
  give 16.2 (candidate8), 16.7 (candidate9), 17.6 (candidate10). candidate9: sfxfix loads the tag partner's and
  the waves' sound banks in `match setup: audio banks` (0.01 -> 0.7 ms). candidate10: the applies after ItCo are
  slower (IfAll 0.3 -> 1.1, the foe's costume 0.7 -> 1.0, its data 0.3 -> 0.6 ms): the arena's big-block path, below.
  No single commit: the tick was already at the edge and each merge added a little.
- **Tail decommits on the game thread** (every setup, all modes of `melee play`): a big request with no free block of
  its class takes a larger kept block and gives the tail back with `VirtualFree`: 60-140 us per call, 10-17 calls in
  one ItCo apply, 12 in a fighter data file's (1.7 ms of a 3.1 ms apply). Now queued and done by the arena's
  background thread (`tail_decommit` / `tails_drain`); the tail is dead for good once cut, so when its pages go back
  changes no readable byte. A kept block is also zeroed only up to the cut.
- **Replaying temporaries**: a realloc's old block was written whole, copied into the new block, and the new block
  written whole again; a freed big temporary's fixups were walked byte by byte even inside the pages its free drops.
  Now a realloc is replayed as allocate + free (no copy: the new block is always written whole with its own last
  contents), a same-class growing realloc writes nothing, and fixups inside the dropped middle are skipped by a
  binary search. ItCo: temporaries 1.1-1.3 -> 0.2 ms.
- **Envoy and Lab: everything decoded in the setup tick**: Envoy goes camp -> its own select scene -> VS with no
  loading scene, so ItCo and IfAll were parsed at their first use in the setup tick. `lbDvd_ParseAhead` parses the
  preloaded match commons in the select's frames (only `load_state` 1 -> 2 changes; queue state and score are left
  for the first use). The same call runs on the stage select for the real VS path.
- **The real VS path's setup tick (50.7 ms on Final Destination here; 74.5 ms in the sse-stage2 notes)**: the stage
  file is registered with the preload cache in the tick that loads it, the hint started the worker, and the load
  then waited for the worker's whole prepare (35 ms) with no bound. Two fixes: the wait is bounded
  (`WAIT_MAX` 1.5 ms, then the file decodes in place: the same arena sequence), and the stage under the stage
  select's cursor is hinted once it has rested there 12 ticks (`asset::sss_hover`, read through
  `mnStageSel_HoverStKind`; a GD stage hints its Final Destination carrier).
- **Disc reads at the drive's speed**: the VS scene change read ~4 MB in its tick at 1.2-1.4 ms per 1.5 MB (5.7 ms);
  the same read from the file cache is 0.3 ms. A below-normal thread now reads every `.dat/.usd/.ssm/.sem` of the
  image once at boot (`disc_warm`, 329 MB, `melee play` only, waits while the game reads; `MELEE_DISC_WARM=off`).
- **Texture bursts** (general; found on the SSE maps): a frame's new textures were converted one after the other
  inside its present. `Renderer::convert_ahead` converts a burst (6+ textures, 256 KB+) on up to 6 threads first;
  `texture_view` then only creates and uploads. Lake 50 textures / 14.8 MB: 11.8 -> 5.7 ms; Jungle 67 / 18.5 MB:
  14.4 -> 7.9 ms.

### Numbers (ms)
Before: candidate10 on a quiet machine (the lane's brief). After: this branch, quiet-machine gate runs (hidden, real
time, both build slots held, no other melee / cargo / rustc process at the start), tick / game work of the frame.
| scenario | frame | before (tick) | after (tick / work) |
|---|---|---|---|
| envoy | first fight setup | 17.8-19.3 | 9.0 / 9.4 (the select's parse-ahead tick: 7.5 / 7.8) |
| envoy, lab | the tick-8 frame | 20-25 (frame) | gone |
| vanilla_bf | VS scene change | 18.9 | 11.9 / 12.2 (match setup 8.1 / 8.4) |
| vanilla_walk (new) | match setup, Final Destination | 50.7 (shared machine) | 11.2 / 11.6 |
| lab | match setup | 18.6 | 7.6 / 7.9 |
| items (every item held) | first fight setup | 19.3 | 9.4 / 9.7 |
Gate at the 16.0 ms budget: envoy OK (8992 frames, worst tick 9.0), items OK (8992, worst 9.4, wasm p99 0.74),
vanilla_walk OK (2593, worst 11.2), vanilla_fod OK (2992). vanilla_bf and lab: see "Runs that were not quiet".

### Runs that were not quiet
The owner played candidate10 (and Dolphin ran) during parts of the gate runs; the gate's process test only looks at
its start.
- vanilla_bf, three runs: (1) 2 frames over, ticks 791-799 on the character select: a 150 ms window in which a 0.4 ms
  idle tick took 4.9-21.7 ms, the audio tick 6.5 ms and the pacer overslept 23 ms (the same ticks are 0.4 ms in every
  other run; it began 6 minutes after the owner's game closed): an outside stall, not a load. (2) GATE OK, 0 over.
  (3) 1 frame: tick 633, tick time 0.4 ms, 15.5 ms "unaccounted (OS/loop)" with Dolphin running. The scene-change
  and setup ticks were 11.9 / 8.1 ms in all three.
- lab (34394 frames): the setup tick is 7.6 ms and no longer listed. 3 frames over: tick 7627 (one 11.4 ms call of
  the envoy_sim hook, wasm p99.9 0.65 ms, at the second the owner's game started), tick 34280 (draw 50.7 ms, Dolphin
  and his game running, flagged "not quiet"), and tick 522 on the main menu: tick 15.2 ms, work 16.03 ms, before
  his play. That menu tick is game work of 7.5-8.1 ms in the other four runs (no file, no allocation burst: the
  main menu's own frame 17 ticks after it opens) and was 14.9 ms on candidate8 on a shared machine: it has little
  margin and is the next thing to split. A clean lab re-run was not possible before hand-back (the machine was in
  use); it is the one pass criterion not shown.

### Proof (final build b31b3cf3a + notes)
- Gate OK: 4 goldens all frames, synctest d4 0 mismatches, audio = C, sfx, lints, semantics lint, snapguard
  0.268 / 0.418 / 5.544.
- NHV1 and tick logs, candidate10's exe against the new one, headless turbo: Envoy camp route 9000 ticks (7877
  match frames) EQUAL; menu flow (retail_full) 6000 ticks (4847) EQUAL; FoD `--match` 3000 EQUAL; the real VS walk
  3600 ticks (2149) EQUAL. So neither parse-ahead changed a sim result.
- Arena digests, asset service on vs off: Envoy 66 loads (14 replays, ItCo among them) identical; real VS walk 77
  (18 replays) identical; FoD 399 identical; menu flow 112: only the known per-run word (load 35, the 42 KB file).
- run_modes_check 9000 ticks: tick.log and hash.log equal. switch_torture live: depth 0 (14400 frames) and depth 4
  (3000 frames), fights 1 2 3c 5: PASS, 0 mismatches. items_check at depth 4: ITEMS OK (all 27 rows, 0 mismatches).
- Not covered by a proof: the bytes of freed arena blocks (the digest lists live blocks). The replay changes are
  argued above, not measured.

### The SSE maps (pub/port/sse-stage2 cfe4e11d8, measured on a local merge, not merged)
| | before | with this branch |
|---|---|---|
| Final Destination walk, setup tick | 50.7 (74.5 in its notes) | 13.0 |
| The Lake, setup tick / texture upload of the first draw | 54.2 / 11.8 | 16.8 / 5.7 |
| The Jungle, setup tick / texture upload | 54.3 / 14.4 | 18.5 / 7.9 |
(shared machine.) What the general mechanisms cover: the stage wait (35 ms), ItCo / IfAll, the carrier stage's plan
(hover hint), half of the texture conversion. What is left is the maps' own: the setup tick there runs two logic
frames and a render pass after `on_enter` (7-8 ms: `explore map draw` 1.2-1.9 ms each time, immediate-mode 14-17 k
triangles), the first draw's upload lands in the same present, and 3 pipelines compile on every run (6 ms; not
staying in the warm list). Next steps for that lane: upload the map's textures before the match (they are known
when the map is loaded at boot; needs a pre-upload entry on the renderer keyed like `tex_key`), draw the map as a
retained mesh, and find why its first tick runs two logic frames.

## Netplay scene-entry ticks (2026-11-16, port/vanilla-zerolag; light-slot runs, `_build/.../npperf.sh`)

### The test was not repeatable
The css test's results presses were START; they outlast the results, and one that reached the stage select picked
the stage under the cursor (Random). Match 2 landed on a different stage each run (stages 5, 7, 14, 29, 30 in the
last five logs), so "match-2 start" measured a different, never-cached stage every time. `MELEE_NP_SCRIPT_NO_START`
(set only by css_pair.sh) now also drops START from the local pad on the SSS, before it is sent and recorded (both
peers and the replay see the same inputs); the scripts pick with A. Four runs since: stage 36 in both matches,
hashes equal, replay equal. (A instead of START on the results does not work: A does not leave the results.)

### Numbers (tick ms, host, light slot held; before = the old test at 78ba17ccf as briefed, after = fixed stage)
| frame | before (random stage 2) | after run 1 | after run 2 |
|---|---|---|---|
| match-2 start (VS setup tick) | 21-24 | 7.8 | 12.4 (frame work 19: + draw 4.9, texture upload 2.2) |
| CSS re-entry | 12-17 | 11.7 | 12.1 |
| results (both) | ~12 | 9.6 / 9.7 | 10.0 / 11.3 |
| frames over 16 ms | 4 | 0 | 1 (the match-2 start frame, by draw + upload, not by tick) |
With the stage repeatable the earlier 21-24 ms is gone: it was the cost of a stage first seen in that run.

### Where the time goes (new spans: `scene change: ...` in `Engine::tick_modes`, `slow proc` in `HSD_GObj_RunProcs`)
- **Results (10 ms)**: previous scene end 0.75, OnEnter 3.0 (archive 0.8, fighters 1.2), then the results' FIRST
  FRAME 5.8 ms. No single GObj proc in that frame reaches 0.3 ms (`slow proc` events, named by
  `tools/rust-port/perf/procsym.py PROFILE.jsonl <target>/melee.exe`), and the render pass is 0.5: the 5.8 ms is
  spread over many procs (first-frame setup of the results' fighters and HUD). Next: a lower `slow_proc` threshold
  for that one tick, or the sampler (`MELEE_SAMPLE`) on a results-loop run.
- **CSS re-entry (12 ms)**: OnEnter 6.5 (MnSlChr 3.7 MB and MnExtAll 1.3 MB are already plan HITS, 1.2 + 1.8 ms
  apply; the rest is the CSS building its GObjs: the 15k allocations), first frame 5.2 (the picks' 8 fighter files
  re-read for the preload, 1.3 ms of reads, PlMrAJ/PlFxAJ 0.9 of it; the rest spread over procs). Prefetching the
  CSS files would gain nothing: the two big ones already hit.
- **Match-2 start**: OnEnter 7.2 (players create 4.1: fighter create 2.5 + 1.4), first frame 3.9, then the frame's
  draw 4.9 and texture upload 2.2 make the only over-16 frame.

### Page faults of the plan applies: the snapshots' write watch
Same replay (s1, Battlefield both matches), game-thread faults counted by `MELEE_FAULT_WATCH=1` over the 29 applies:
| run | game-thread faults | in the arena |
|---|---|---|
| netplay host (snapshots every frame) | 5923 | 3722 (up to 431 in one apply) |
| `melee play --replay` offline, no snapshots | 2277 | **0** |
The arena faults exist only with snapshots: the arena is MEM_WRITE_WATCH and the per-frame `GetWriteWatch` reset
makes the first write to each page after it fault again (soft). Not standby trimming, not copy-on-write. A fix
must touch the pages after the frame's reset and before the apply, off the game thread: e.g. the worker does a
`lock xadd 0` on one byte per page of the blocks the plan will land in (same value, coherent on x86) in the tick
it is applied. Not done in this round; ~0.5 ms at most per apply.

## Cold-stage match starts (2026-11-16, port/vanilla-zerolag)

### The test
- Solo: `zero_hitch_gate.sh vanilla_zerolag` already plays each legal stage in its own process (a stage never seen
  in that session; real menus, `play/fastpick_<stage>.txt`). Baseline 2459b09a0: **0 frames over 16 ms on all six**;
  heaviest start ticks fd 10.6, bf 8.3, ps 11.0, ys 9.4, dl 9.8, fod 13.4 (+ next frame 10.7 with 76 textures).
  The 21-24 ms cold start is a **netplay** cost.
- Netplay: `NP_CSS_STAGES=fd,bf bash tools/rust-port/netplay/css_pair.sh` plays one match per listed stage, picked
  with the fastpick SSS moves. Reliable for two stages (fd,bf and ps,ys pass, hashes equal, replay equal); a third
  pick drifts (mode 15) and **dl,fod hung both peers on the CSS after match 1 (tick 7560, heartbeats stop on both,
  base exe too)**: not investigated, a script or netplay CSS hand-off problem to look at.
- `NP_HOST_ENV="MELEE_SAMPLE=<path without spaces> MELEE_SAMPLE_SLOW_MS=14"`: the sampler on the host, keeping only
  ticks of 14 ms or more. Symbols: the exe's image base is not printed; find it by symbolizing the stack frame just
  under BaseThreadInitThunk at 64 KB steps until it reads `__scrt_common_main_seh` (procsym.py on fake events).

### Found and fixed: VirtualQuery in the texture path
Sampled Pokemon Stadium start (netplay): 9 of 16 slow-tick samples in `grpstadium fn_801D2ED0 -> SisLib ->
GXInitTexObj -> gxbridge::data_at_ex -> readable() -> VirtualQuery`. Inside the snapshots' write-watched arena a
query costs ~1 ms. `readable` now probes with `ReadProcessMemory` on this process (fails instead of faulting), and a
texture already copied whole is returned without a probe. Presentation only (hashes, replays unchanged).

### Numbers (netplay host tick ms at the match start, light slot held; other agents' short runs were on the machine)
| stage (order in run) | base 2459b09a0 | fix |
|---|---|---|
| fd (match 1) | 13.4 | 11.3 |
| bf (match 2, worst of its first frames) | 20.4 | 16.2 |
| ps (match 1) | 18.4 (frame 25.7) | 14.9 (frame 22.3: prepare 6.5, 113 textures 3.7 ms) |
| ps (match 3 of fd,bf,ps) | 41.7 / 30.1 | 30.5 (cache-only build; ReadProcessMemory build not rerun in that order) |
| ys (match 2) | 16.3 (frame 17.8) | 17.2 (frame 18.8) |
| dl, fod | netplay pair hangs (above) | solo only |

### Still over 16 ms, where it goes
- **Fighter data apply**: `ft create: data` -> `asset apply hit 190 KB` 2.4-4.2 ms: a 190 KB file whose plan holds
  3535 blocks / 16 MB (fresh big 14 MB); game-thread faults only 80-160 (the 1100+ in the log line are the
  pre-faulter's), so it is the alloc events (0.5-1.5) and the block writes, not faults. Fighter create slot 0 5.6 ms
  in netplay vs ~1.1 solo.
- **First frame of the match** (netplay PS 19 ms before the fix): render pass (display lists) 7.4 + the VirtualQuery.
- **BF match 2, third tick (6241)**: `tick: step` 16-20 ms with no inner span: sample it next (`MELEE_SAMPLE_SLOW_MS`).
- **First match's first frame**: prepare 6.5 + 113 texture uploads 3.7 ms (PS): stream or worker-stage uploads.

## Gate at pub/rust-port 839886736, release, 16.0 ms budget (2026-11-22, branch port/nightbench-1122): FAILED, not yet a clean pass
Command: `BUDGET=16.0 zero_hitch_gate.sh vanilla_bf vanilla_walk vanilla_fod envoy` (the default scenarios; vanilla_walk is in the
default set) with the plain release exe of that tip (`cargo build --release -p melee --bin melee`, -j 2, private target), mods built
with `build_mods.sh`, memory card copied from a scratch save, under buildlock + runlight, after a quiet check (no other game /
cargo / rustc, machine CPU under 30 %). Other agents' sessions were running on the machine all night, so the CPU was not
guaranteed quiet DURING a run: the gate's own contention detector fired in run 2.

| scenario | run 1 | run 2 |
|---|---|---|
| vanilla_bf (9000 ticks) | 1 clean over: tick 4 (title load), 36.4 ms, pacing sleep after a 20 ms tick (file read+parse 8.8, engine step 11.3) | 1 clean over: tick 4 (title load), 24.3 ms (engine step 10.4, file read+parse 9.0) |
| vanilla_walk (2600) | 1 clean over: tick 2338 (VS), 25.5 ms, draw 12.5 | PASS, 0 over |
| vanilla_fod (3000) | 8 clean + 7 contended: all inside ticks 2535-2907 (one burst, machine over 85 % CPU in 1 sample), draw 8-16 ms, worst 39.4 | 113 clean + 229 contended, worst 196.6 ms: machine over 85 % CPU in 23 samples (another agent's game); the run is void |
| envoy (9000) | 3 clean + 2 contended: ticks 1650 (28 ms), 7332 (29.1 ms engine step), worst clean 29.2 | 7 clean + 45 contended, worst clean 59.5 ms (tick 1863, engine step 44.1): machine over 85 % CPU in 20 samples |

Reading:
- Presents over 1.5x the display interval: 0 in every scenario of both runs.
- Run 2's fod and envoy were not quiet and are void; run 1's vanilla_fod burst (ticks 2535-2907) is partly contended (7 of 15 frames) and not
  judged either. So the failures that stand are the "clean" ones that appear in BOTH runs or in a run the detector did not flag:
  the **title scene change at tick 4 of vanilla_bf (24 to 36 ms, both runs)** is repeatable and is the real offender; the single
  walk frame (run 1 only, 25.5 ms draw in VS) and the envoy engine-step frames (run 1: 29.1 ms at tick 7332 with only 3 ms of game-thread CPU, system 16 %,
  which reads as an OS stall) are one-offs not seen in the other run.
- Not a pass at 16.0 ms, so **no release candidate was packaged** from this tip. Next: re-run all four scenarios on a machine nobody else
  is using (the fod/envoy failures need that), and look at the tick-4 title load in vanilla_bf (the preload of EfCoData / ItCo /
  IfAll plus a scene change in one tick).
- Raw: `scratch/nightbench/zerohitch-run1/`, `scratch/nightbench/zerohitch/` (profile csv + jsonl per scenario), `gate-run1.log`, `gate.log`.

## Live Slippi Unranked, rust-port 9f552c0d5 (Nov 22): one 19.7 ms tick
- `tick work max 19695 us, 1 of 1115 ticks over 16 ms` (guest, 1-1115 the whole match). The log has no span for it; the
  one unusual tick in that match is the stray Start at scene frame 968 (online 1093): `gm_DoPauseChecksAndRoutine`
  built the pause HUD/camera and ducked audio inside the rollback tick, and the same tick ended in the HARD desync.
- Fixed at the cause (port/livedesync): Unranked/Ranked matches now set `disable_pausing` as Slippi's match block
  does, so that tick no longer exists online. Not re-measured live; if a 16 ms+ tick shows again in an online match,
  sample it with `MELEE_SAMPLE_SLOW_MS`.

## Fight scenes only (2026-11-22)

The owner: over-16 ms frames before or outside fight scenes are fine. `zero_hitch_check.py` now fails only on frames in
a fight scene (`vs`, `suddendeath`; rollback resimulations run inside them), not their match-start (load) frame. Title,
menus, loads and the select <-> match transitions are listed as "outside fights (not failed)". `--all-scenes` restores
the old rule. So vanilla_bf's title-load tick (24-36 ms) is reported, not a failure.

## The title-load tick of vanilla_bf: what it is, and the host-side fixes (2026-11-22, port/titlehitch2)
Laptop measurements (i7-1370P; shared game slots with other lanes' games and builds). The first lane (port/titlehitch,
af8866a7e, not for merging) also carried the plan cache cap and matchload2; this branch is the same work alone on
rust-port. Since gatescope the title tick is reported, not failed, so the gate below is read for fight frames only.

### What the tick does (spans `preload: register`, `preload: read chain (80017CC4)`, `preload: Kirby hats`)
The title's `on_enter` calls `gm_PreloadTitleDemo`: the demo's fighters and stage are registered with the preload cache
and read at once (disc reads complete synchronously). The demo on this card is Fox, Kirby, Luigi and Link on Brinstar;
with Kirby, `Player_80031D2C` loads every Kirby copy hat (~40 archives, `ftLib_LoadKirbyHats`) in the same tick. A 48 ms
tick (plugged in): hats ~33, read chain 6-12, audio banks ~2, rest ~5. Mewtwo's hat (103 KB, 15-30 ms) and Link's /
Young Link's (42 KB, 3-4 ms) decode ~1M `Vec` records past the end of their data block (`HSD_Spline.cv` garbage counts).
On Linux without port/matchload2 there is no asset service, so every hat decodes in place.

### Changes
- `GcDecoder::array_zero_tail` (melee_core gcdecode.rs, from `GcDecoder::array` for arrays of 4096+ records): records
  past the data block decode the first two as before; when they are byte-identical, allocate / memo / queue nothing and
  add the same dropped-issue count (the issue list being full), the rest are copies of the first. Same single
  allocation, same bytes. `MELEE_DECODE_ZERO_TAIL=off` keeps the old loop. Mewtwo's hat in place 25-32 -> ~10 ms, its
  worker prepare 41 -> 30 ms. Platform-independent; helps the in-place path, the worker and the plan builder alike.
- `asset::hint_entry_small`: boot hints of 40-64 KB files get plans too (`load` looks for a small file's plan only
  while a hint of that length is held). Link's / Young Link's hats 3-4 -> ~0.5 ms where the service runs.
- `BOOT_FILES` order: GmTtAll and the hats first, then EfCoData / ItCo and the menus, the other language's `.dat`
  twins last. A slow worker spent the whole 600 ms boot hold on ItCo.usd + ItCo.dat and the title decoded every hat in
  place (0 hits in 3 of 4 runs); with this order 20-26 hits every run.
- Spans in `lbDvd_80018254` and `Player_80031D2C`; `MELEE_BOOT_TIMES`' slow-tick line adds `archive::page_faults`.

### Title tick (port/titlehitch runs, power-saver on battery, so only the interleaved A/B compares)
rust-port 119.6 / 96.7 / 121.5 ms; + matchload2 40.3 / 48.8 / 126.4; + matchload2 + these changes 40.5 / 34.0 / 56.4.
Not under 16 ms on the laptop. Left in a good 34 ms run: ~40 hat applies / small in-place decodes (15 ms), the read
chain (9 ms, two copies of every file), audio banks.

### Fight-scene gate, vanilla_bf (Linux, AC + performance; gate script adapted: exe without .exe, `ps` busy check with
GATE_ALLOW_BUSY=1, python3; other lanes' games on the machine), frames over 16 ms in fights:
| base | rust-port 36b93c1d0 | this branch on it | rust-port d456c9380 | this branch on it |
|---|---|---|---|---|
| runs | 240, 247 | 620, 0 | 0, 0 | 1, 0 |
The 36b93c1d0 runs came in bursts (ticks 1500-7500, at different times in each run; tick p50 2.75 ms in both builds,
the game thread itself slow inside them: CPU frequency / core placement while other games ran), and the second pair
overlapped each other. On d456c9380 the machine was quieter: the one over-16 frame (16.4 ms, tick 3676) was a slow gobj
proc with 6.5 ms of game-thread CPU in the frame (the thread was off the CPU), no load in it. These changes run no
code inside a fight unless a file is decoded there.

### Proof (all on Linux)
- NHV1 + tick log over retail_full, 6000 ticks (4292 match frames): rust-port vs this branch EQUAL, on 36b93c1d0 and
  again on d456c9380; zero-tail on vs off EQUAL.
- Arena digests (this branch + port/matchload2 merged locally for the Linux asset service, ASLR off, retail_full 4000
  ticks): zero-tail on vs off 769/769 loads identical; service on vs `MELEE_ASSETS=off` 769/769 identical.
- gate.sh: 4 goldens all frames, synctest depth 4 0 mismatches, audio = C (semantics lint and snapguard fail on the
  laptop as always).
- Two-peer rematch (`menu_slp_check.sh rematch`, this branch on 36b93c1d0): PASS, 0 soft / 0 HARD desyncs in every
  game, both peers' .slp agree.

## Rollback resimulation ticks over 16 ms (port/resimcost, 2026-11-22)
Rust-vs-Rust Slippi pair at 45 ms lag (mock_mm relay, MELEE_PROFILE=1): the peer that rolls back had 26 fight ticks over
16 ms around online frames 85-140 (one netplay step = snapshot load + ~6 resimulated frames + the shown frame; a step
over the 16.7 ms slot made the loop run two ticks in the next interval, so whole frames reached 30-48 ms). Two causes,
both render-only (no game state touched; synctest 4/7 with MELEE_SNAP_CHECK=1 clean, 0 desyncs in every pair):
1. `gxbridge::on_state_load` dropped every copy of game memory made in the last 32 frames, including whole archive-image
   blocks; the first resimulated frame after each load re-copied them (2.5-4.3 ms instead of ~1 ms), and the re-copy was
   recent again, so it repeated at every rollback. Now those copies are only put in doubt: the next lookup compares the
   copy with the live bytes and keeps it when equal (`check_suspect`), re-making it only when the load changed them.
2. `GxState::take_draws` sized the next frame's list by the last frame, and a resimulated frame draws ~30 (display lists
   suppressed): the shown frame grew its ~1200-draw list from there, `grow_one<DrawCmd>` ~17% of a shown netplay frame.
   It now keeps a slowly decaying high-water mark plus an eighth of headroom.
Matrix (2 runs each, both peers): 45 ms base 2/1 and 35/16 ticks over 16 ms (worst 37.7 / 86.6 ms), fixed 1/4 and 7/10
where every remaining offender is match start (tick 1) or the pre-GO ticks under machine contention, none in the
rollback window; 30 and 60 ms clean in the rollback window both ways. Left: the shown netplay frame still decodes GX on
the game thread (~60% of it; `prepare_rollback_run` keeps MELEE_GX_SYNC since 2026-11-03, before the GX state moved to the
system heap on 2026-11-16, so the decode thread may now be safe for rollback runs: unverified).

### Recording-heap gap page and warm-pass helpers (2026-11-27, port/crashfix)
- Owner crash 18:50 (attract demo loop, offline, tick 41381, asset-worker thread): access violation writing slot 21
  +0x80000 of the recording heap. Symbolised against a1cfbaf89 rebuilt `--release --features real-net` (same size as the
  crashed exe, 46 860 288 bytes; every frame resolves coherently): `asset::worker_main` -> `asset::prepare` ->
  `recheap::take_slot` -> `sys::zero_slot_range` (memset; the report's "memmove" was the nearest vcruntime export).
- Cause: `prepare` committed the raw image only to the 256 KB step after it (`commit(raw, len)`), while the blocks began
  one page past the image (`Rec::new(slot, raw + len + 0x1000)`). An image ending within 4 KB below a step (len
  0x7E001..=0x7F000 for the step at +0x80000) left the page at the step uncommitted, but the recording's dirty mark
  (`committed - lo`) covered it; the slot's next taker zeroed `[0, dirty)` and faulted on that page. Windows only (Linux
  zeroes by dropping pages).
- Fix: `recheap::place_image` commits everything below the first block byte; `take_slot` commits `[0, dirty)` before
  zeroing (a no-op on committed pages), so no dirty-mark error can fault again. Tests: `recheap::tests` (the old layout
  faults with exit 139 without the take_slot guard). Crash reports now name the faulting thread and, for an address in
  the recording heap, its slot and offset.
- Warm pass: helpers inherited MELEE_LOG_FILE (their whole sessions landed in the player's log) and opened the GC adapter
  whenever the game window was in the background (the adapter is released there); the game's reclaim on focus then
  failed "CreateFile failed (error 5)" until the helper's match ended (twice on Nov 27). Helpers now get
  MELEE_PAD_IGNORE_ADAPTER=1, MELEE_INPUT=n, MELEE_WINDOW_UNFOCUSED=1 and their own log (`<log stem>-warm.log`, emptied
  per pass, or none without a parent log); the parent logs each helper's start (pid) and exit.
