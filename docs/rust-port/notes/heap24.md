# heap24: would this allocation have failed on a real 24 MB GameCube? (2026-11-28, port/heap24)

`MELEE_HEAP24=<log file>` (or `=<existing dir>`, which writes `<dir>/heap24-<pid>.log` per process) checks every
game-heap allocation against the heap sizes of retail NTSC 1.02 on a 24 MB (0x01800000) console. It logs each
allocation that would have failed there, plus a per-heap summary. It is off by default. When it is off, each
allocator event costs one relaxed atomic load. When it is on, it only observes, so no hash moves (the 4 goldens are
frame-identical with it on). Its state is host-only and never snapshotted, so use it with goldens and replays, not
rollback: a rolled-back frame would count its allocations twice.

Code: `melee_core::heap24` (the event seam), `melee_engine::heap24` (the model). Events come from:
- the OSAlloc seams in `melee_engine/src/install.rs`;
- lbMemory (`lbMemory_80014E24` / `80014EEC` / `800155A4` / `80014FC8` / `lbMemFreeToHeap` / `8001529C`);
- the file-load sites (`lbFile_80016760_inline`, `lbArchive_LoadArchive`, `lbDvd_CachePreloadedFile`);
- the audio bank sum and m-ex detection.

## 1. The retail heap map (24 MB console)

Every value comes from retail main.dol (read from the disc at boot where it is data) or from the cited function.

| what | retail | port | source |
|---|---|---|---|
| MEM1 | 0x01800000 | 64 MiB block (`Os::new(64 << 20)`) | `OSGetPhysicalMemSize` |
| ArenaLo | 0x804EEC00 = round32(`_db_stack_end`) | MEM1 base | `OSInit` (BootInfo->arenaLo = 0 and bi2 debug flag < 2 on a retail boot; 0x804F0C00 = `__ArenaLo` otherwise) |
| ArenaHi | FST load address = 0x81800000 - round32(FST size): 0x817F8AC0 vanilla, 0x817F6760 Akaneia | MEM1 end | `OSInit` reads BootInfo->arenaHi, which the apploader sets; 0x81700000 (`__ArenaHi`) when 0 |
| XFB | 2 x 0x96000 (640 x 480 x 2) | host frame buffers, not in the arena | `HSD_AllocateXFB(2, &GXNtsc480IntDf)` in `main` |
| GX FIFO | 0x40000 | host, not in the arena | `HSD_AllocateFifo(0x40000)` |
| heap table | 4 heaps x 12 bytes -> 0x40 | same | `HSD_OSInit` -> `OSInitAlloc(.., iparam_heap_max_num = 4)` |
| audio (synth) heap | 0x80000 | 0x80000 (unused by the port's audio) | `HSD_OSInit`, `iparam_audio_heap_size` = `HSD_DEFAULT_AUDIO_SIZE` |
| HSD arena (`HSD_GetNextArena`) | [0x806DAC40, ArenaHi) = 0x111DE80 vanilla, 0x111BB20 Akaneia | 0x3F7FFC0 | `HSD_OSInit` |
| Seq (lbHeap 2) | 0x800, bottom | 0x800 | `lbHeap_803BA380` row 0 |
| Stay (3) | 0x4F8800 after Seq (m-ex: 0x4FA690) | 0xD1A690 | row 1; m-ex value read from the Akaneia disc's codes.gct |
| AllM (4) | 0x64B400 from the top | 0x164B400 | row 2 |
| AllA (5) | 0x96C800, ARAM bottom | 0x196C800 | row 3 |
| Scene (6) | none; m-ex: 0x20 after Stay | 0x20 | m-ex "Relocate Heap Def" (codes.gct) |
| Hsd main heap (lbHeap 0) | what the non-transient heaps leave: 0x5D9A80 vanilla, 0x5D5870 m-ex, in a match | 0x1C19D10 | `lbHeap_80015900` -> `HSD_CreateMainHeap` |
| ARAM | [after audio, min(ARGetSize, 16 MB)) | [0x4000, 32 MB) | `lbMemory_8001564C` |
| ARAM heap (lbHeap 1) | 16 MB - (0x4000 `ARInit` + 0x500 + bank_size + 0x30000 `HSD_SynthInit`) - AllA = 0x69960 (bank_size 0x5F59A0) | 0x1FFC000 | `lbAudioAx_8002838C` sums the three banks (`lbl_804D3870`) |

The DOL table and the Akaneia codes.gct table (`2/1/6/0x800 3/1/2/0x4FA690 4/2/6/0x64B400 5/4/6/0x96C800
6/1/3/0x20`, terminator 7) were both checked on the discs. The DOL's `lbl_804D3870` default is 0x700000; the game
overwrites it with the bank sum before `HSD_AudioInitMultiPStream`. Headless runs boot no audio, so the model
computes the sum with `melee_audio::lbaudio::boot_bank_sizes` over the vanilla bank table. On m-ex discs it does not
count m-ex's extra SSMs, so there the ARAM heap capacity is an upper bound.

ArenaHi is derived, not measured. Dolphin's GC boot (Boot_BS2Emu.cpp) writes only 0x80000028 and leaves
0x80000034 to the apploader. The uncertainty is a few tens of KB, and it moves only the HSD main heap's capacity.

## 2. What the check does

- Each heap instance gets a shadow allocator at its retail capacity. OS heaps use the port's own OSAlloc model
  (`os::OsHeap`: first fit, 0x20 cell header, 32-byte rounding, splits under 0x40 kept). lbMemory heaps use
  `lbMemory_80014FC8`'s best fit (least leftover, the later gap on a tie). `lbMemory_8001529C` compaction slides the
  shadow down as well.
- Capacities are recomputed at every `OSCreateHeap`. The HSD main heap follows the transient flags `lbHeap_80015900`
  sees, so it changes with the scene.
- `FAIL`: the shadow allocation found no gap, so the console would have returned NULL (OSAlloc) or asserted
  `memp_kouho` (lbMemory). `OVER`: the heap's live bytes passed its retail capacity (logged once per instance).
  After a FAIL the block is still counted in `used`, so later lines show how far over the heap is.
- Each line has the heap, the port's request (`size`), the retail bytes counted (`cost`), the frame
  (`ct::DBG_FRAME`; -1 = during scene load), the scene (major.minor), used/cap, the largest gap, and the caller. The
  caller is the stack, with allocator plumbing dropped; the ported TUs keep the retail function names.
- **Sizes.** lbMemory heaps hold files, so their sizes are the GameCube's exactly. In OS heaps a cell costs
  round32(n + 0x20), where n is the port's request:
  - file data (inside a `heap24::FileScope`) is exact and tallied as `peak_file`;
  - an `HSD_Archive` record is counted at its GcLayout size, 0x44 (`heap24::GcSize`);
  - everything else is native (HSD objects and pools of native structs with 8-byte pointers), so it is larger than
    on the GameCube. **The Hsd heap's peak is therefore an upper bound.** `cost=..(gc)` marks a GC-exact size,
    `(port)` a native one.
- `SUMMARY` lines, one per heap: the retail capacity range, the port capacity, the peak used and its file part, the
  capacity at the peak, the worst headroom (negative = over), allocations, FAIL count and bytes, OVER count, and
  where the peak was.

## 3. Results

### Local (laptop, 2026-11-28): 4 goldens + 16 replays

Runs: the 4 goldens (`melee golden`); Stadium (ext 20689), a long game (ext 20476_0a7c...), 4 players with teams
(lunar2), Pokemon Stadium items and pokemon, Fourside, FoD items, 3 Kirby copy games, vanilla hero; and 5
Akaneia-disc hero games with m-ex fighters. With heap24 on, the goldens are frame-identical. The replays' slpcheck
status matches regress.tsv (rec_mario9-pikachu9_ps_pokemon's known divergence included), except
rec_marth9-jigglypuff9_ps_items: regress.tsv lists it as diverged, and it matches on this base. That comes from
upstream fixes since the TSV was frozen, not from the check.

| heap | retail cap | worst peak seen (vanilla) | headroom | notes |
|---|---|---|---|---|
| Seq | 0x800 | 0x4A0 | 864 B | |
| Stay | 0x4F8800 | 0x4F84C0 | **832 B** | the same in every match: the common preload (EfMnData, EfCoData, ItCo, IfAll) fills it almost exactly |
| AllM | 0x64B400 | 0x3C50C0 (Stadium) | 2.5 MB | |
| AllA | 0x96C800 | 0x53CB20 (Marth/Sheik) | 4.2 MB | |
| Hsd | 0x5D9A80 | 0x54CE40 (Kirby copying Ice Climbers; 0x2D3280 of it files) | 563 KB | an upper bound (native sizes) |
| ARAM heap | 0x69960 | 0 | | nothing is allocated there in vanilla play |

**Vanilla: no FAIL and no OVER in any run.**

**Akaneia disc (m-ex fighters): every game FAILs.**
- In Stay, during match setup: `lbDvd_CachePreloadedFile` of IfAll.usd (0xE9B20) needs 0x505DA0 against Stay's
  0x4FA690, 46,992 bytes short. That is the shortfall the TARGET_PC comment in lbheap.c measured (0xB6B0) and why
  the port gives Stay 8 MiB more. Akaneia's IfAll.usd is 0x55B8 larger than vanilla's.
- In one game (Game_20260502T230601: m-ex characters 31 and 26), also in the ARAM heap:
  `ftData_80085A14` -> `lbFile_800168A0` loads 0x1E29E0 into a heap of 0x69960. This one depends on the bank
  estimate (section 1).

Whether a real m-ex console hits the Stay failure also depends on m-ex's runtime preload routing. The port's lbDvd
preload puts IfAll in Stay as vanilla does; m-ex may route it elsewhere. The check reports what the port's sequence
would need on the retail heaps.

### Full regression set (desktop)

Requested from projects-ff with the commands in section 4. Results go here when they come back.

## 4. Running it

```
# one run
MELEE_HEAP24=out.h24 melee golden --iso $GW_ISO_VANILLA --out g.csv --scenario cpu_fox_falco_dl --idle-pads
MELEE_HEAP24=out.h24 melee slpcheck --slp game.slp --csv r.csv
# a sweep: an existing directory gives one log per process
mkdir -p OUT/h24 && MELEE_HEAP24=OUT/h24 LIST=scratch/replayset/regress.tsv MELEE_EXE=... bash tools/rust-port/slippi/hard_desync_sweep.sh OUT
grep -h '^FAIL\|^OVER' OUT/h24/*.log        # each log's "# args" line names its replay
grep -h '^SUMMARY' OUT/h24/*.log
```

A log line looks like:
`FAIL heap=Stay size=0xe9b20 cost=0xe9b20(gc) frame=-1 scene=2.2 used=0x505da0 cap=0x4fa690 largest=0xde410 file=1 caller=lbdvd::lbDvd_CachePreloadedFile < ...`
(tab separated).

Not covered:
- the synth heap: the port's audio does not use the OS audio heap;
- lbMemory's 131-entry handle limit;
- menus and 1P modes beyond what replays and goldens enter. `melee play` with a pad script works the same way,
  because the check sits in the engine.
