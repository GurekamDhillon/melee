# Slippi gameplay codes on the Rust engine (2026-11-27, branch port/slipcodes)

Vanilla Melee NTSC 1.02 + Slippi's own codes only (no m-ex, no mods). Source of truth: `project-slippi/slippi-ssbm-asm`
at `d0ce23a`, read-only in `_build/slippi-src/ssbm-asm` (GPL; nothing pasted here, behaviour described in our words):
`Output/InjectionLists/*.json` (address, tags), `Output/Netplay/GALE01r2.ini` (what Slippi Dolphin loads online), the
`.asm` sources. Hooked addresses mapped to retail functions with `config/GALE01/symbols.txt`; the retail code around
each hook was read from the user's own `main.dol` at run time (never committed). No disc bytes, code words or replays here.

## 1. Inventory

### 1.1 The netplay list (`list_netplay.json`: 310 entries; 204 asm, 72 raw 04, 34 raw C2; 29 tagged [affects-gameplay])

Groups: *Gen* = "Required: General Codes", *Rec* = "Required: Slippi Recording" (also in every console core list),
*Onl* = "Required: Slippi Online". "Gate" is what turns the engine's version on.

| # | code (asm) | grp | hook -> retail function | what it does | engine | how | gate |
|---|---|---|---|---|---|---|---|
| 1 | NeutralSpawn | Gen | 8016E510 fn_8016E2BC+0x254 | singles/teams spawn from a per-stage point table | `melee_modes/src/tu/gmvs.rs` (`neutral_spawn_table`) | hand port | codes `NEUTRAL_SPAWN` |
| 2 | UCF 0.84 DBOOC SquatRv Fix | Gen | 800D65EC ftCo_SquatRv_CheckInput+0x14 | squat-reverse on a 0.84 axis | `melee_fighter/src/tu/ftCo_SquatRv.rs` (`ucf_axis`) | hand port | UCF version 84 (codes `UCF` online; replay: C2 800D65EC listed) |
| 3 | UCF 0.84 Dashback | Gen | 800C9A44 ftCo_Turn_IASA+0x4C | dashback out of Turn on a fast flick | `ftCo_Turn.rs` (`ftCo_Turn_Ucf084Dashback`, 0.73 variant `ftCo_Turn_Ucf073Dashback`) | hand port | UCF |
| 4 | UCF 0.84 Pad Buffer + 1.0 Cardinals | Gen | 8006B460 Fighter_procInput+0x750 | per-port raw stick history; 1.0 on a cardinal | `melee_fighter/src/fighter.rs` (`ftucf_pad_*`), `melee_data/src/player.rs` (`ucf_cardinals`) | hand port | UCF; replays without this C2 run as 0.73 (`Replay::ucf_073_list`) |
| 5 | UCF 0.84 SDI | Gen | 8008E54C ftCo_Damage_OnEveryHitlag+0x5C | SDI uses the pad history | `ftCo_Damage.rs` (`ftCo_Ucf084Sdi`) | hand port | UCF |
| 6 | UCF 0.84 Shield Drop Extended | Gen | 8009A0B8 ftCo_8009A080+0x38 | extended shield-drop window | `ftCo_Pass` / shield-drop sites via `Replay_UcfVersion` | hand port | UCF |
| 7 | UCF 0.84 Shield Drop | Gen | 800998A4 ftCo_80099894+0x10 | shield drop on a down notch | same | hand port | UCF |
| 8 | UCF 0.84 Shield SDI | Gen | 80093294 ftCo_80093240+0x54 | shield SDI uses the pad history | `ftCo_Guard.rs` (`ftCo_Ucf084ShieldSdi`) | hand port | UCF |
| 9 | UCF 0.84 Tumble | Gen | 800908F4 ftCo_DamageFall_IASA+0xCC | tumble wiggle-out on a fast flick | `ftCo_DamageFall.rs` (`ftCo_Ucf084Tumble`) | hand port | UCF |
| 10 | FreezeGlitchFix | Gen | 801239A8 ftNn_Init_80123954+0x54 | IC freeze glitch (one nop) | `melee_chara/src/tu/ftnanaspecials.rs` | hand port | codes `FREEZE_FIX`, or Slippi codeset 2 / codeset 1 + version >= 2.0 |
| 11 | Init Stage Data | Rec | 801C154C Ground_GetStageGObj+0x7C | zero 516 bytes (the Ground) after alloc | `melee_world/src/tu/ground.rs` (`alloc_user_data_ground`) | hand port | unconditional (fresh `HSD_MemAlloc` block; equal to the vanilla result when the heap is fresh) |
| 12 | Reset Castle Wind | Rec | 801CD37C grCastle_801CD37C+0 | wind step 0x3C8EFA35, wind mode 1 (boot values) | `melee_world/src/tu/grcastle.rs` (`grCastle_801CD37C`) | **ported here** | `codes::STAGE_CASTLE_WIND` |
| 13 | Reset Kongo Log Bridge | Rec | 801D69B0 grKongo_801D69B0+0 | zero the 15 log velocities | `melee_world/src/tu/grkongo.rs` (`grKongo_801D69B0`) | **ported here** | `codes::STAGE_KONGO_LOG` |
| 14 | Init Player Data | Rec | 80068EEC Fighter_Create+0x54 | zero the Fighter after alloc | `melee_fighter/src/tu/fighter.rs` (Fighter_Create, `write_bytes`) | hand port | unconditional |
| 15 | BrawlOffscreenDamage | Onl | 8006A880 Fighter_procAnim+0x520 | offscreen = outside the stage camera bounds; never dead / state 4, 6 / home-run | `fighter.rs` (`ftSlippi_IsOffscreen`) | hand port | `Slippi_Codes() == 2` |
| 16 | FreezeDeadUpFallPhysics InitHitVelocity | Onl | 800D4C1C ftCo_DeadUpFall_Anim+0x214 | star-KO fall velocity in mv, self_vel zero | `ft_0d31.rs` | hand port | `slippi_codes() == 2` |
| 17 | FreezeDeadUpFallPhysics UpdateFallVelocity | Onl | 800D4D68 ftCo_DeadUpFall_Phys+0x80 | gravity / terminal velocity on mv | `ft_0d31.rs` | hand port | same |
| 18 | FreezeDeadUpFallPhysics UpdateModelPos | Onl | 80080E80 ftDrawCommon_80080E18+0x68 | camera-space point to the jobj only | `ftdrawcommon.rs` | hand port | same |
| 19 | DesyncProofBGTransformations | Onl | 8021AAE4 grLast_8021AAB0+0x34 | FD backdrop think between a seed save and restore | `melee_world/src/tu/grlast.rs` (`grLast_8021AAB0`) | hand port (already present; re-read against the asm, matches) | `Slippi_Codes() == 2` (grlast hook) |
| 20 | Stadium CustomZeroBuffer | Onl | 801C65C8 grAnime_801C65B0+0x18 | archive-slot release without lbArchive_80016EFC; skip an all-zero slot | `melee_world/src/tu/granime.rs` | **ported here** | `codes::STAGE_PS_FILES` |
| 21 | Stadium GrPsxIsValid | Onl | 801D4760 grStadium_801D4548+0x218 | case 1: "archive present" instead of "read finished" | `grpstadium.rs` (`grStadium_SlippiPsxIsValid`) | **ported here** | `STAGE_PS_FILES` |
| 22 | Stadium IngameCheckIfFrozen | Onl | 801D457C grStadium_801D4548+0x34 | frozen toggle (MSRB alt_stage_mode) in place of the training test | `grpstadium.rs` (`ps_freeze_at_entry`, `Slippi_FrozenStadium`) | hand port | online: `alt_stage_mode != 0`; replay: C2 801D457C |
| 23 | Stadium StadiumFileLoad | Onl | 800165AC lbFile_80016580+0x2C (only retail caller: 801D4754) | read the transformation file and set up its archive inside the call | `grpstadium.rs` case 0, `grdatfiles.rs` (`grDatFiles_SlippiStadiumArchive`) | **ported here** | `STAGE_PS_FILES` |
| 24 | WhispyBlowDirFix | Onl | 8008653C ftLib_GetOpponentsDir+0x94 | dead fighters (state <= 0xB) ignored by Whispy | `melee_fighter/src/ftlib.rs` | hand port | `Slippi_Codes() == 2` |
| 25 | NanaDeterminism | Onl | 800AC5B8 ftCo_800AC5A0+0x18 | r5 = r30 = 0 at entry: the near-zero-knockback shield-DI push is (0, 0) | `ftCo_0A01.rs` (`ftCo_800AC5A0`) | hand port, implicit and unconditional (the stick locals start at 0; retail's uninitialised r5/r30 values, mex.md Round 6, are not reproduced offline) | none |
| 26 | PSCameraIndependentMonitor | Onl | 801D24FC grStadium_801D2344+0x1B8 | monitor test on x [-120,120], y [-20,80] | `grpstadium.rs` | hand port | `ps_camera_independent_monitor` (online, replay C2) |
| 27 | PreventWobbling Init Air | Onl | 800DB880 fn_800DB790+0xF0 | wobble counter reset | `ftCo_Capture*.rs`, `ftCo_Damage.rs` | hand port | codes `NO_WOBBLE` |
| 28 | PreventWobbling Init Ground | Onl | 800DBBD4 fn_800DBAE4+0xF0 | same | same | hand port | same |
| 29 | PreventWobbling Wobble Check | Onl | 8008F090 ftCo_8008EC90+0x400 | 4th distinct partner hit breaks the grab | `ftCo_Damage.rs` (`inlineB2_wobble`) | hand port | same |

**Totals (netplay [affects-gameplay], 29):** hand port before this branch 24 (one of them, NanaDeterminism, implicit);
missing 5 (Castle wind, Kongo log, and three of the four Stadium hooks; FD DesyncProofBGTransformations was already
there); ported on this branch 5. Now 29 / 29 have an engine version.

Untagged codes of the list that still touch simulation state, and how the engine stands on them:
InitOnlinePlay / SyncRNG / the desync checksum (slippi-online-patches.md, `melee_core::slippi_online`, verified on 11,293
oracle frames); the pause / LRAS codes (InitPause, PauseCounter, PreventPauseStranding: the online sim never pauses,
`pause_allowed`); LGLExceededGameEnd (codes `LGL`, limit 45); FastForward DynamicsFix (no effect on a port that always
builds its matrices); the rollback driver (StartEngineLoop, LoopEngineForRollback, ... replaced by `melee_net`). The raw 04
/ C2 entries of "Required: General/Slippi Online" are menus, the scene loop and EXI/DVD plumbing; the two
"Recommended" sets (Normal Lag Reduction: pad polling; Lagless FoD: particles / reflections) and the "Optional" ones
(widescreen, screen shake, HUD, indicators, freeze FD background: render only, the FD one is the 04 that skips
grLast_8021B2E8, i.e. the `FROZEN_STAGES` FD site) carry no tag.

### 1.2 Gameplay codes of the other lists that replays carry

| code | list | hooks | engine | how / gate |
|---|---|---|---|---|
| UCF 0.84 (8 inserts, as above) | `list_console_UCF_084.json`, console tournament / stealth sets | as above | as above | replay: dashback/shield-drop words = 1 and C2 8006B460 present |
| UCF 0.8 (DB, SD, Tumble) | `list_console_UCF.json` | 800C9A44, 800998A4, 800908F4 | `ftCo_Turn_Ucf073Dashback`, 0.73 shield drop, tumble | replay lists without 8006B460 run as 0.73 (`ucf_073_list`); with C2 800908F4 the 0.84 pad-queue tumble rule |
| UCF 0.73 / 0.74 | pre-3.0 files (no list) | same three | 0.73 rules | `Replay_UcfVersion` 73 for pre-3.0 files |
| Frozen Pokemon Stadium | `list_console_stages_stadium.json` | 04 801D45FC (FreezePokemon), C2 801D457C (toggle) | `grpstadium.rs` (`Slippi_FrozenStadium`, `ps_freeze_at_entry`) | Game Start frozen byte; C2 801D457C |
| Frozen Stages (all) | `list_console_stages_all.json` | 803E67E0, 8021AAE4, 801D1548, 801E3348 | codes `FROZEN_STAGES` (grLast, grStory, grOldPupupu, grStadium) | opt-in codes word (gameplay-codes.md); a replay does not arm it from its list yet |
| Preload Stadium Transformations | console core (Rec) | 801D14C8, 801D45EC, 801D460C, 801D4610, 801D4724, 801D4F14 | `grpstadium.rs` (`PS_PRELOAD_*`) | replay list (`ps_preload_transformations`) |
| Ledge Grab Limit | `list_console_gameplay_lgl.json` | C2 801A5E90, 80165C48, 04 8016EBD8, 801B04xx | codes `LGL` (ranking in fn_80165AC0) | the sudden-death 04 edits are not ported (gameplay-codes.md) |
| Disable Wobbling | `list_console_gameplay_wobbling.json` | 800DB880, 800DBBD4, 8008F090 | codes `NO_WOBBLE` | replay: C2 800DB880 listed (slpcheck) |
| PSCameraIndependentMonitor, NanaDeterminism | console core (Rec) | as above | as above | as above |

## 2. The codes ported on this branch

The online mode turns them on in `slippi_np::online_codes` (all three bits of the new `melee_core::codes::SLIPPI_STAGE`
word), and a replay arms each one from its own Gecko list (`melee_data::slp::slippi_stage_word`: the C2 at the code's
address; the Stadium bit needs all three of its C2s), in `slpcheck` and `golden --slp` (`slp_open`). `restore_offline_codes`
clears the word. Offline (no Slippi) every site runs the game's own code, which is right: vanilla keeps these statics.
`SLPCHECK_SLIPPI_STAGE=off` runs a replay without them.

- **FD DesyncProofBGTransformations** (8021AAE4). Already in `grLast_8021AAB0`: the seed word is read before the
  backdrop think and written back after it when `Slippi_Codes() == 2`. The asm does exactly that (r31 holds the seed
  across `FinalDestination_BGTransformThink`, then r31 is reloaded from the gobj). No change.
- **Reset Castle Wind** (801CD37C, Peach's Castle: `grCastle_801CD37C` is its stage init). At the start of the init:
  `grCs_804D45E0` = f32 bits 0x3C8EFA35 and `grCs_804D45E4` = 1. The engine's statics start with those values, so a
  replay in a fresh process cannot move; it matters for the second game on the stage in one process (an online set).
- **Reset Kongo Log Bridge** (801D69B0, `grKongo_801D69B0`, Kongo Jungle's log bridge init): before the init's loop,
  `grKg_803E188C[i]` + 0x10 (the velocity, `unk10`) = 0.0 for i in 0..15. Same fresh-process remark.
- **Stadium file hooks** (StadiumFileLoad 800165AC, GrPsxIsValid 801D4760, CustomZeroBuffer 801C65C8). Retail loads a
  transformation with an async DVD read (`lbFile_80016580`, callback `fn_801D4220` clears the gp's `xC4_b1`), and
  case 1 of the transformation machine waits for that (`grStadium_801D42B8`: bit clear -> set up the archive, xD0).
  Online, the read and the archive set-up happen inside the load call, the callback never runs (`xC4_b1` stays set),
  and case 1 asks whether the map id's archive slot has an archive with a non-zero size. In the engine the DVD layer is
  synchronous (`HSD_DevComRequest`, consolidation.md), so both paths reach xDC = 2 on the same frame: the port changes
  how, not when. The archive set-up (`grDatFiles_SlippiStadiumArchive`) is grDatFiles_801C6478 without its
  RENDER_SHADOW pass, because Slippi's code hands `grDatFiles_801C6228` the address of the slot's head pointer instead
  of the pointer (on the console that pass reads past the 4-slot table and so does not flag the transformation's
  materials; render only). CustomZeroBuffer in `grAnime_801C65B0`: an all-zero slot is left alone, `unk8 == 1` frees
  unk0 to heap 0, any other slot is only zeroed (retail calls `lbArchive_80016EFC` when `unk8 == 0`). Retail's case 6
  passes the file buffer xCC there (the engine's TARGET_PC passes xD0; unchanged here, memory only).

Gameplay effect expected from the port: none on any existing replay (fresh-process statics, synchronous DVD). It is
there so the engine runs Slippi's code, and for a second game on Castle / Kongo in one process.

### 2.1 Checks run (fast build of this branch, `slpcheck --full`, headless, 3 at a time)
41 replays chosen from the sweep2 rows: all 7 online 3.x Pokemon Stadium files that diverge, 16 online PS files that
match, the only online Peach's Castle file (lunar), 6 online FD files (one diverging), 6 console PS files. Every one gave
the same status, first frame, port, field and engine value as the sweep2 row (exe 15faeb741): **41 same, 0 changed**.
No online 3.x Kongo Jungle replay exists in the sets (the three Kongo files are pre-3.0), so the Kongo reset is
checked by reading only. Loopback: not run for these codes (they cannot move a fresh-process match; see above).

## 3. Slippi 3.20.0 Dream Land (2026-11-27): the first frame's seed

**Symptom.** 130 Slippi 3.20.0 online replays (`_build/replays/lunar-2026-11-27/v320`): 19 of 20 Dream Land files
diverged (fighter x, frames 564-1061) and went hard; every other stage matched (Big Blue: section 4).

**Cause.** ssbm-asm `e03af7f` ("improve rng seed generation", 2026-11-01, first released in 3.20.0) changed SyncRNG
(Online/Core/InitOnlinePlay.asm): the per-frame seed is now murmur3 fmix32(rotl(F, 16) + rng_offset), XOR the seed
bits << 24. Before it the seed was rotl(F, 16) + rng_offset, so at global frame 0 (replay frame -123) it equalled
rng_offset, which is the Game Start block's seed. The replay player forced the Game Start seed on the first frame
(`Player::resync_seed`, FIRST_FRAME) and the Frame Start seed on every later one. From 3.20.0 the two differ on the
first frame (example file: Game Start 0x0000FD66, Frame Start -123 0xA07D18B8 = fmix32(0xFD66)). The seed is forced
again from frame -122 on, so fighters never saw it. Dream Land's Whispy does: grOldPupupu_802113E0 draws the first
wait of its wind cycle (state 0, `randrange(yp.xC, yp.x8)`) on that first frame and counts it down. With the wrong
draw, the wind started at a different frame (example: console first wind event at frame 938, recorded by
SendDreamlandInfo; the engine's push showed at 695, 0.2 in x). Fountain, Yoshi's Story, Stadium and the other stages
make no lasting draw on frame -123, so they matched.

**Fix** (`melee_data/src/player.rs`, `resync_seed`): an online replay that has a Frame Start seed for its first frame
uses it there. For 3.0-3.19 online files that value equals the Game Start seed (rotl(0,16) + offset), so nothing changes
for them. This is replay playback only; live online play was already right (`slippi_online` computes the seed for
frame 0 the same way as for every other frame).

**Checks** (fast build, `slpcheck --full`, headless):
- the 130 v320 files: Dream Land 20 / 20 match (19 were diverged), the other 110 stay as before (108 match on 12 other
  stages, Big Blue 2 still diverged). Re-scored with `hard_desync.py` (`--slippi-checksum-out`): 128 no hard desync, the 2 Big Blue
  files hard (frames 2231, 2332).
- gate: 125 replays (60 hero, 40 lunar2, 25 Dream Land 3.17-3.19 from both) give the sweep2 row unchanged (status,
  first frame / port / field / value, frames compared): **125 same, 0 changed**. Goldens and synctest: not run (the
  change is in replay playback of online files; offline scenarios and the synctest never read a replay seed).

### 3.1 The live online path and our own online replays (2026-11-27)

- Live SyncRNG (`slippi_online::seed_for_frame`, the proc `gmvs::slippi_sync_rng` at InitOnlinePlay's hook) already
  is e03af7f's `fmix32(rotl(g, 16) + rng_offset) ^ (seed_bits << 24)` on every frame, global frame 0 included. Proof
  from a loopback Dream Land match (rng_offset 0x6e40, 1390 frames, 0 desyncs): the engine's RNG state at the start of
  frames -122.. is exactly fmix32(rotl(g,16)+0x6e40) for g = 0, 1, 2 ... plus that frame's draws, i.e. frame -123 ran
  on the hashed g = 0 seed, as a 3.20.0 console does (console 0xFD66 file: -123 = 0xA07D18B8 = fmix32(0xFD66)).
- Bug found in the exporter, not the sim: `slp_export` wrote each frame's Frame Start seed as the tick-start RNG
  state (the previous frame's last draw) and the Game Start major scene as 2 (offline), so an online .slp the engine
  wrote (live `--slp`, `slippi-replay --slp`) did not play back as online and diverged (frame 886 in the loopback
  file). Fixed: in Slippi online mode Frame Start carries the SyncRNG seed of that frame and the major scene is 8.
  After the fix the re-exported loopback file has 1391/1391 seeds equal to the formula and `slpcheck --full` plays
  it back as online: match, 2782 fighter-frames. Checksums of the run are unchanged (export only).
- Whispy, direct: the trace replayed through `slippi-replay` (the live sim path) with the rng_offset and roster of
  console file 6b050266...9a4 (0x4B75, Fox vs Falcon): first wind side 2 at stage frame 1100, the console's (event
  0x40 at frame 976 = stage frame 1100; engine playback of the console file: the same). With 0xFD66 (Falco dittos)
  the live run gave side 2 at 1029 against the console's side 1 at 1062, and zero inputs move 0x4B75 too: the first
  wait is drawn after inputs reach the RNG, so only a run on the console's own inputs is comparable; the online-mode
  playback above is that comparison for our own match. `MELEE_WHISPY_LOG=1` prints each wind start.
- lunar2's 106 3.20.0 files (`_build/replays/lunar-2026-11-20`, incl. the 6 Dream Land hard desyncs of the
  pre-fix sweep: 6afd2e79..bb2/bb6, 6affeb47..bbc/bc8/bcc/bde): `slpcheck --full`, 106/106 match (DL 6, stages
  2/3/8/31/32 the rest); hard_desync.py: 0 hard.

## 4. Big Blue (ext stage 24): the 3 failures classified (2026-11-27)

Engine `cur_pos` (slpcheck `--wide-out`) against the replay's post-frame x/y, per frame, port 1 (the only one off):

| file | Slippi | first frame | class | what the frames show |
|---|---|---|---|---|
| lunar2 6ab6c163...72a57258 | 3.19.1 | 459 y | **drift** | grounded Wait (motion 14) on floor line 216, whose normal turns every frame (a tilting / moving surface). x exact; y off by 138 ULP at 459, then 400, 788, 1440, 2498 ... ULP, smooth and growing, no action change. The surface's own geometry (the animated joint that line 216 follows) drifts, not the fighter. Candidate: float contraction / matrix order in the line's animated joint (the JObj fast-matrix path and the HSD_MtxInverse fusion mismatches in dol-audit.md, owner lead 1 is the same class). |
| v320 6b07dda9...daec8 | 3.20.0 | 2229 x | **jump** | action 191 to Fall (29) on frame 2229 in both, leaving floor line 263. The console's fighter is carried on: x -0.063, then -1.12, -1.46 per frame; the engine's keeps only its own -0.06 / -0.08. A moving surface's velocity handed to the fighter as it leaves (or the line moving under it on the release frame) is missing. Not RNG. |
| v320 6b09281d...12d593 | 3.20.0 | 2332 y | **jump** | the fighter falls (29) at 0.68 / -1.6 per frame in both; on 2332 the engine's lands on floor line 156 (motion 42, y snapped up 5.78) while the console's keeps falling. A surface is where the console has none at that frame: a car (spawn timing / position, the RNG candidate) or a moving line's position. |

So no shared cause: one drift on a tilting surface, two jumps on moving surfaces (velocity carry; a line present
where the console has none). Online files force the RNG seed each frame, so a car-spawn RNG difference would need a
draw-order difference inside a frame, not a seed one. Not fixed in this round.

## 5. Owner leads (recorded; not worked this round except 4)

1. Hurtboxes follow animated bones: check hurtbox bone world matrices on frames 3051-3053 of the lunar2 Peach vs
   Peach Bob-omb case (Mewtwo's tail is the same class). Suspects: the JObj fast_matrix path
   (`melee_runtime/src/tu/jobj.rs`) and the HSD_MtxInverse fusion mismatches in dol-audit.md. Big Blue file 1 above
   may be the same class.
2. UCF is public code: apply its real implementation (the replay's own Gecko bytes, `tools/mex-import/src/gecko.rs`
   applies a list to the guest image), never a hand rule.
3. Variants in the corpora (Hax$'s 1.03, newer UCF): listed per replay by the Gecko list hash in slpcheck's CSV
   (`gecko_codes`, `gecko_hash`); step 6 (each replay's own list in slpcheck) is where they would be run.
4. NeutralSpawn: its hooks are at fn_8016E2BC (match start) only; it writes the player blocks' initial coordinates and
   facing (PlayerBlock_StoreInitialCoords, UpdateFacingDirection). It does not touch the respawn slot table or
   fn_80167638, so it does not explain the respawn-slot case or one-ULP respawn heights.

## 6. Step 5 verdicts: the netplay list on the guest image

`tests/gecko_apply.rs` applies Slippi's `Output/Netplay/GALE01r2.ini` (d0ce23a, 6 enabled groups) to main.dol: 86
writes, 198 inserts, 0 unsupported types, 5 .bss writes skipped (0x80452F54..64), 1 hook overridden by a later code
(0x8016EA30). Per [affects-gameplay] code (section 1.1's 29): **all 29 hooks patched and structurally checked** (hook
branch, return branch). **None executed against the engine**: each hooked function takes Fighter / Ground / GObj
records or engine globals, which needs the native-records mode (step 4), not built. Verdict for every one of the 29:
"applied to the image, not run". The engine-side verdicts stay those of section 1.1 (24 hand ports before this branch,
5 added here) and the replay checks of sections 2.1 and 3.

## 7. The 29 codes run against the engine (2026-11-27, port/livereferee; referee.md section 10)

**How these were run.** Slippi's `Output/Netplay/GALE01r2.ini` (d0ce23a) was applied to the guest image
(`MELEE_REFEREE_GECKO=ini:...`). The referee then checked each hooked function with that patched code, in Slippi online
mode, on the states of six hero online replays: PS (3), FD (32), DL (28), FoD (2), BF (31), and an
IC game on FD. All six play as "match". The counts below are compared calls; "matches" means 0 mismatches.

| # | code | hooked function | verdict |
|---|---|---|---|
| 1 | NeutralSpawn | fn_8016E2BC (match start) | not reachable: match setup (creates players, allocates) |
| 2 | UCF 0.84 DBOOC SquatRv | ftCo_SquatRv_CheckInput | matches (482; 5 not checkable: the code stores into its own block) |
| 3 | UCF 0.84 Dashback | ftCo_Turn_IASA | matches (678 + 175 on lunar2 ...f1243f34; 203 not checkable: ftData_SpecialS .data read in SpecialS_CheckInput) |
| 4 | UCF 0.84 Pad Buffer + 1.0 Cardinals | Fighter_procInput | not run (not hooked: the function is large). Its buffer is handed to codes 2/3/5/6/8/9 from the engine's ftUcf_Pad, so their matches include it |
| 5 | UCF 0.84 SDI | ftCo_Damage_OnEveryHitlag | matches (11,417) |
| 6 | UCF 0.84 Shield Drop Extended | ftCo_8009A080 | matches (255) |
| 7 | UCF 0.84 Shield Drop | ftCo_80099894 | matches (4) |
| 8 | UCF 0.84 Shield SDI | ftCo_80093240 | matches (407) |
| 9 | UCF 0.84 Tumble | ftCo_DamageFall_IASA | matches (2,139; 9 not checkable: Fighter.dat_attrs) |
| 10 | FreezeGlitchFix | ftNn_Init_80123954 | not checkable (7 calls: Fighter.dat_attrs, a void*) |
| 11 | Init Stage Data | Ground_GetStageGObj | not reachable: allocation at stage setup |
| 12 | Reset Castle Wind | grCastle_801CD37C (stage init) | not reachable: stage setup; no 3.x Castle game in the run |
| 13 | Reset Kongo Log Bridge | grKongo_801D69B0 (stage init) | not reachable: stage setup; no 3.x Kongo replay exists |
| 14 | Init Player Data | Fighter_Create | not reachable: allocation |
| 15 | BrawlOffscreenDamage | Fighter_procAnim | matches on 1,333; 20,903 not checkable (camera .bss 0x80452F24) |
| 16 | FreezeDeadUpFallPhysics InitHitVelocity | ftCo_DeadUpFall_Anim | matches (93; 1 not checkable) |
| 17 | FreezeDeadUpFallPhysics UpdateFallVelocity | ftCo_DeadUpFall_Phys | **differed**: fp+0x2348 1 ULP over on 3 frames of hero Game_20260321T214020 (5 of 94 calls before the fix). stfs truncates the double; the port rounded. **Fixed** (f6a7f2166): 94/94 |
| 18 | FreezeDeadUpFallPhysics UpdateModelPos | ftDrawCommon_80080E18 | matches on 1,333; 22,667 not checkable (camera .bss 0x80452C68) |
| 19 | FD DesyncProofBGTransformations | grLast_8021AAB0 | not checkable (`selected_stage` .data read through Stage_80225194) |
| 20 | Stadium CustomZeroBuffer | grAnime_801C65B0 | not run (archive release: file layer) |
| 21 | Stadium GrPsxIsValid | grStadium_801D4548 | not checkable (gm_GetCurrentGameMode .bss 0x80479D30) |
| 22 | Stadium IngameCheckIfFrozen | grStadium_801D4548 | same as 21 |
| 23 | Stadium StadiumFileLoad | lbFile_80016580 | not run (DVD / file layer) |
| 24 | WhispyBlowDirFix | ftLib_GetOpponentsDir | not run (no hook: the Rust function sits under another name in ftlib.rs) |
| 25 | NanaDeterminism | ftCo_800AC5A0 | not checkable (126 calls: a store into Fighter+0x1FDC in ftCo_800B46B8, a field without a native counterpart) |
| 26 | PSCameraIndependentMonitor | grStadium_801D2344 | matches (2,000 on hero PS Game_20251031T214231) |
| 27 | PreventWobbling Init Air | fn_800DB790 | not reached (0 calls in these replays) |
| 28 | PreventWobbling Init Ground | fn_800DBAE4 | matches (19) |
| 29 | PreventWobbling Wobble Check | ftCo_8008EC90 | matches on 6; 358 not checkable (audio driver .bss through HSD_AudioSFXKeyOffTrack) |

**Totals.** Of the 29 codes:
- 13 match, counting partial coverage: 2, 3, 5, 6, 7, 8, 9, 15, 16, 18, 26, 28, 29;
- 1 differed and is now fixed: 17;
- 6 not checkable yet: 10, 19, 21, 22, 25, and most of 15, 18 and 29;
- 9 not run or not reachable: 1, 4, 11, 12, 13, 14, 20, 23, 24 (plus 27, which got no calls).

### 7.1 The UCF versions replays carry

Survey: `geckoscan` (scratch only) over the regress set, hashing each replay's C2 800C9A44 block. Hashes are listed, no
bytes.

| variant | where | count |
|---|---|---|
| 0.84 (block 40c7d5d7c5, with 8006B460) | 3.19 / 3.20 | 974 |
| 0.84-era (c2939c27ba, with 8006B460) | 3.17 | 341 |
| **UCF 0.8 `DB.asm`** (ba5f4a85dc, no 8006B460) | 3.17 lunar / lunar2 | 27 |
| other (513936be9f) | 3.17 | 1 |
| no list | pre-3.0 | 192 |

0.73 / 0.74 (pre-3.0 files, no Gecko list) cannot be run from the replay's own bytes. Hax$'s 1.03 is not in this corpus
as a separate list.

**lunar2 Fox ditto ...f1239a6e (3.17.0, Fountain)**, run with its own list: at slippi 3795, retail plus its UCF 0.8
insert grants the smash turn, and the engine's 0.73 rule did not. The difference is not in the threshold:
- 0.8 tests the animation frame (fp+0x894) == 2.0, where the 0.73 rule used the command-script frame's upper half;
- 0.8 uses |stick x|, where the 0.73 rule used stick x * facing_after;
- 0.8 reads the raw stick of fp+0x618, the controller port.

**Fixed** (de86fec54): `slp::ucf08_dashback_code` recognises the insert's form from its own instructions. After the
fix the replay matches the console to its end, and 276/276 Turn_IASA checks match.

The 0.84 lists (lunar2 Peach ditto, own list): all 175 Turn_IASA calls match, and the other UCF hooks match too
(section 10.1 of referee.md).

### 7.2 Verdict table with versions, evidence and score (2026-11-28, port/codesreview)

Written from sections 1.1, 2, 6, 7 above, `referee.md` section 10, and the git history of `_build/slippi-src/ssbm-asm`
(1,355 commits, HEAD `d0ce23a`). No run was made for this section.

**Versions.** The replay spec number is `CURRENT_VERSION` in ssbm-asm `Recording/Recording.s`. Its bumps:
3.18 = bb01e0e (2025-01-27), 3.19.0 = aac7d76 (2025-08-11), 3.19.1 = 30ca204 (2026-04-29), 3.20.0 = 4497d56
(2026-10-20); 3.17 is the spec from 2024-06-30 (c852afa). The Ishiiruka release that shipped each code variant was
read from each tag's `Data/Sys/GameSettings/GALE01r2.ini` (blocks hashed per hooked address, tags 3.4.1 to 3.7.0):

| spec | Ishiiruka releases | what differs in the tagged gameplay codes |
|---|---|---|
| 3.17 | 3.4.1 (2024-07-09), 3.4.2, 3.4.3 | 22 codes common to all versions + FreezeStadium + 6 Preload Stadium Transformations hooks (legacy set) |
| 3.18 | 3.4.4 (2025-01-27), 3.4.5, 3.4.6 | same set as 3.17 (bytes identical) |
| 3.19.0 | 3.5.0 (2025-08-12), 3.5.1 (08-13), 3.5.2 (2026-01-14) | legacy 7 gone; Stadium GrPsxIsValid, IngameCheckIfFrozen, StadiumFileLoad from 3.5.0; CustomZeroBuffer and the FD DesyncProofBGTransformations C2 from 3.5.1 (3.5.0 still has the FD 04 nop); Nana v2 from 3.5.2 |
| 3.19.1 | 3.6.0 (2026-04-29) to 3.6.4 | same as 3.5.2 |
| 3.20.0 | 3.7.0 (2026-11-17) | + Reset Castle Wind, Reset Kongo Log Bridge (d0ce23a, 2026-11-02) |

"Variants" below: **S** = compiled bytes identical in every Ishiiruka tag from 3.4.1 to 3.7.0 (every version). The
replay block hash for UCF differs between 3.17 (c2939c27ba) and 3.19/3.20 (40c7d5d7c5), see 7.1, yet the compiled
netplay C2 at 800C9A44 is the same in every tag, so that hash difference is not a change of the netplay code. Why the
corpora hash differently is not explained (open item O12).

Verdict words: **checked-match** (referee, calls compared with 0 mismatches, on the 3.20 codeset d0ce23a against the
states of the six hero online replays), **checked-mismatch** (found, fixed, rechecked), **not checkable**, **not run**.

| # | code | what it does | port | referee verdict | evidence | variants |
|---|---|---|---|---|---|---|
| 1 | NeutralSpawn | spawn points from a per-stage table | hand port (`NEUTRAL_SPAWN`) | **checked-match (7.7)**; was not run (match setup) | fn_8016E2BC 23 / 23 compared, 0 mismatches; X C2 8016E510 in all 23 (1v1, 2v2, 3-player; 3.17 console, 3.19, 3.20); stand-ins for the fighter creation | S |
| 2 | UCF 0.84 DBOOC SquatRv | squat-reverse on 0.84 axis | hand port | checked-match | 482 calls, 0 mismatches; 5 not checkable | S |
| 3 | UCF 0.84 Dashback | dashback out of Turn on fast flick | hand port (+ 0.8 `DB.asm` recogniser) | checked-match (a 0.8-form mismatch fixed in de86fec54) | 678 + 175 (lunar2 ...f1243f34) calls, 0 mismatches; 203 not checkable. Fox ...f1239a6e (UCF 0.8): 1 mismatch, 276/276 after the fix | S |
| 4 | UCF 0.84 Pad Buffer + 1.0 Cardinals | raw stick history, 1.0 on cardinals | hand port | **checked-match (7.5)** | Fighter_procInput 36,639 compared, 0 mismatches; the insert (C2 8006B460) ran in 35,473 of them (check20, MAX 2000) | S |
| 5 | UCF 0.84 SDI | SDI from pad history | hand port | checked-match | 11,417 calls, 0 mismatches | S |
| 6 | UCF 0.84 Shield Drop Extended | longer shield-drop window | hand port | checked-match | 255 calls | S |
| 7 | UCF 0.84 Shield Drop | shield drop on down notch | hand port | checked-match (thin) | 4 calls | S |
| 8 | UCF 0.84 Shield SDI | shield SDI from pad history | hand port | checked-match | 407 calls | S |
| 9 | UCF 0.84 Tumble | tumble wiggle-out | hand port | checked-match | 2,139 calls; 9 not checkable (Fighter.dat_attrs) | S |
| 10 | FreezeGlitchFix | IC freeze glitch (one nop) | hand port (`FREEZE_FIX`) | not checkable | 7 calls, all touch Fighter.dat_attrs (void*) | S |
| 11 | Init Stage Data | zero 516 bytes of the Ground after alloc | hand port | **checked-match (7.6)**; was not run | loopback + slpcheck: X C2 801C154C in every compared Ground_GetStageGObj call, 0 mismatches; 511 of 516 GC bytes compared per Ground | S |
| 12 | Reset Castle Wind | reset two stage statics | ported 2026-11-27 | **checked-match, thin (7.6)**; was not run | loopback on Peach's Castle, 3 games in one process: X C2 801CD37C 3 / 3 per side; game 2 changes the wind mode 0 -> 1 | 3.20 only (absent 3.17 to 3.19) |
| 13 | Reset Kongo Log Bridge | zero 15 log velocities | ported 2026-11-27 | **checked-match, thin (7.6)**; was not run | loopback on Kongo Jungle: X C2 801D69B0 3 / 3 per side; game 2 zeroes 15 non-zero velocities | 3.20 only |
| 14 | Init Player Data | zero the Fighter after alloc | hand port | **checked-match (7.6)**; was not run | loopback + slpcheck: X C2 80068EEC in every compared Fighter_Create call, 0 mismatches; 9,084 of 9,196 GC bytes compared per Fighter | S |
| 15 | BrawlOffscreenDamage | offscreen = outside camera bounds | hand port | checked-match (thin) | 1,333 calls, 0 mismatches; 20,903 not checkable (camera .bss) | S |
| 16 | FreezeDeadUpFall InitHitVelocity | star-KO fall velocity | hand port | checked-match | 93 calls; 1 not checkable | S |
| 17 | FreezeDeadUpFall UpdateFallVelocity | gravity on mv | hand port | checked-mismatch, fixed f6a7f2166, rechecked: checked-match | 5 of 94 differed (stfs truncates the double, port rounded); 94/94 after | S |
| 18 | FreezeDeadUpFall UpdateModelPos | camera-space point to the jobj | hand port | checked-match (thin) | 1,333 calls; 22,667 not checkable (camera .bss) | S |
| 19 | DesyncProofBGTransformations | FD backdrop think between seed save / restore | hand port (`Slippi_Codes()==2`) | not checkable on HEAD (lb_804D63B4 .sbss: request T1); **checked-match with T1 + T2 (7.5)** | grLast_8021AAB0 21,948 compared, 0 mismatches; the wrapper (C2 8021AAE4) in 16,209 of them; the transformation frames not checkable yet (T3) | 3 variants: netplay inis 3.4.1 to 3.5.0 (spec 3.17, 3.18, early 3.19.0): plain 04 nop of the call (backdrop frozen, no RNG draw); 3.5.1 and later: the save / restore wrapper. No replay in the sets carries the 04 (7.7) |
| 20 | Stadium CustomZeroBuffer | archive-slot release, skip zero slot | ported 2026-11-27 | **checked-match, thin (7.7)**; was not run (file layer) | grAnime_801C65B0 29 / 29 compared; X C2 801C65C8 13 / 13 (one per transformation released, 9 PS replays); HSD_FreeToHeap stood in | 3.5.1 and later; absent before |
| 21 | Stadium GrPsxIsValid | case 1: archive present | ported 2026-11-27 | **checked-match (thin, 7.5)** | its insert (C2 801D4760) ran in 4 compared calls (one a transformation, 4 unfrozen PS replays), 4 match | 3.5.0 and later |
| 22 | Stadium IngameCheckIfFrozen | frozen toggle | hand port | **checked-match (7.5)** | its insert (C2 801D457C) ran in every grStadium_801D4548 call: 25,266 compared, 25,259 match; the 7 are case 2's monitor gobj (u.display word mapping, referee.md 10.10), not this code | 3.5.0 and later; 3.17/3.18 have FreezeStadium instead (always frozen online) |
| 23 | Stadium StadiumFileLoad | read + set up the archive inside the call | ported 2026-11-27 | **checked-match, thin (7.7)**; was not run (DVD layer) | X C2 800165AC 9 / 9 inside compared grStadium_801D4548 calls (the first transformation of 9 PS replays); file, heap and archive calls stood in and paired | 3.5.0 and later |
| 24 | WhispyBlowDirFix | dead fighters ignored by Whispy | hand port | not run (no hook: Rust fn under another name) | none | S |
| 25 | NanaDeterminism | r5 / r30 = 0 at entry | implicit, unconditional (the v2 behaviour) | not checkable | 126 calls, store into Fighter+0x1FDC | 2 variants: v1 (only r30 = 0) in 3.4.1 to 3.5.1; v2 (r5 and r30 = 0, 95fb888 2025-09-11) from 3.5.2 |
| 26 | PSCameraIndependentMonitor | monitor test on fixed x / y box | hand port | checked-match | 2,000 calls (hero PS Game_20251031T214231) | S |
| 27 | PreventWobbling Init Air | wobble counter reset | hand port (`NO_WOBBLE`) | not run (0 calls reached) | none | S |
| 28 | PreventWobbling Init Ground | wobble counter reset | hand port | checked-match (thin) | 19 calls | S |
| 29 | PreventWobbling Wobble Check | 4th distinct partner hit breaks the grab | hand port | checked-match (thin) | 6 calls; 358 not checkable (audio .bss) | S |

**Legacy gameplay set of Slippi 3.17 / 3.18** (7 more `[affects-gameplay]` hooks in Ishiiruka 3.4.1 to 3.4.6, gone
from 3.5.0; not among the 29 of HEAD, and no referee run used them, since the run used d0ce23a's list):

| code | address | what it does | port | verdict | evidence |
|---|---|---|---|---|---|
| FreezeStadium (`Online/Core/PreventFileAlarms/FreezeStadium.asm`) | 801D4578 | online PS never transforms (skips the decision) | `frozen-ps` from the replay's Game Start byte; nothing keys on this C2 | not run | replay checks only |
| Preload Stadium Transformations (Init isLoaded Bool, Load Transformation, GetPreloadedTransition, SkipNormalDecision1, SkipNormalDecision2, Reset isLoaded) | 801D14C8, 801D45EC, 801D460C, 801D4610, 801D4724, 801D4F14 | preload the transformation files at boot | `grpstadium.rs` `PS_PRELOAD_*`, armed from the replay's list | not run | replay checks only |

**Variant gaps in the port.** The engine runs one variant per code: the 3.20 one. Two cases where an older version's
code is different and the port's equality with it is argued, not checked:
- FD (19): 3.17, 3.18 and 3.5.0 skip the backdrop think (no RNG use); the port runs it and restores the seed. Equal if
  the think changes nothing gameplay-relevant besides the seed (it animates the backdrop). Not run on a 3.17 / 3.18 FD
  replay in this review.
- Nana (25): v1 leaves r5 as the retail code left it. The port's zero is v2. They differ only in an uninitialised
  register, which is the bug the code fixes.

**Not in the 29 but gameplay and untagged:** SyncRNG / InitOnlinePlay (e03af7f: 3.20.0 changes the seed to
fmix32(rotl(F,16) + offset); 3.19.x uses rotl(F,16) + offset). The port has both: the live path 3.20 only, the replay
path both (section 3). Checked by replay (130 v320 files, 128 no hard desync), not by the referee.

**Score (tier 1 = Slippi 3.x: 3.17, 3.18, 3.19.x, 3.20).**
- A code counts only with a checked-match referee verdict and one variant across every version that carries it.
- Counting 2, 3, 5, 6, 7, 8, 9, 15, 16, 17, 18, 26, 28, 29: **14 of 29 = 48%**. All 14 are variant S (same bytes in
  every Ishiiruka tag), so the check on the 3.20 list covers all versions.
- Thin cover, counted but flagged: 7 (4 calls), 15 (1,333 of 22,236 calls), 18 (1,333 of 24,000), 28 (19), 29 (6 of
  364). Without those five: **9 of 29 = 31%**.
- Over the 36 distinct codes any supported version applies (29 + 7 legacy): 14 of 36 = 39%.
- The codes with a version-dependent variant (19, 20 to 23, 25, plus 12 and 13 by absence): 0 of 8 checked on any
  variant.

### 7.3 Open items (every code without a checked-match verdict)

| # | codes | status now | what it would take to check |
|---|---|---|---|
| O1 | 1 NeutralSpawn | **closed 2026-11-29 (7.7)**: checked-match, 23 / 23; was not run | a referee hook on fn_8016E2BC with the player blocks and spawn tables in the sync table; or a Dolphin-oracle run comparing frame -123 positions with `--codes neutral-spawn` on and off (replays agree indirectly already) |
| O2 | 4 Pad Buffer + Cardinals | **closed 2026-11-29 (7.5)**: checked-match; was not checkable (a 2-byte access over the translated pad buffer) | hook Fighter_procInput (large): native-records for the Fighter pad block plus the 0x8046B108 PAD ring; or compare `ftUcf_Pad` with the retail block's output on replay stick streams in a unit harness |
| O3 | 10 FreezeGlitchFix, 25 Nana (and part of 3, 9) | **closed 2026-11-28 (7.4)**: checked-match; was not checkable (`dat_attrs` void*, a field with no native counterpart) | map Fighter.dat_attrs to the kind's attribute record in remap; give Fighter+0x1FDC a shadow word (referee.md 10.3 per-kind unions) |
| O4 | 19 FD DesyncProof (3 variants) | **closed 2026-11-29 (7.8)**: the 3.19 / 3.20 wrapper checked-match (7.5); the 04 nop variant (Ishiiruka 3.4.x online, spec 3.15 to 3.18) was a **real engine gap**: grLast_8021AAB0 672 / 46,489 compared calls matched on 8 private Lunar online FD files (45,817 mismatches: the engine ran the backdrop think); fixed (`STAGE_FD_NO_BACKDROP`, armed from the replay list): 46,538 / 46,538 | (none) |
| O5 | 21, 22 Stadium | **closed 2026-11-29 (7.5)**: 22 checked-match, 21 checked-match but thin (4 calls: GrPsxIsValid runs once per transformation) | the gm scene block is synced now (10.5); the remaining blocker is `selected_stage` (.sdata 0x804D49E8), as O4 |
| O6 | 11, 14 Init Stage / Player Data; 12, 13 Castle / Kongo | **closed 2026-11-29 (7.6)**: checked-match on the loopback harness (codes1114_pair.sh); was not run, not reachable | allocation and stage setup: a loopback run of two games in one process (the codes matter for the second game), comparing the zeroed Ground / Fighter bytes with retail's after the call; needs a Kongo and a Castle 3.20 replay (none in the sets) |
| O7 | 20, 23 Stadium file hooks | **closed 2026-11-29 (7.7)**: both checked-match, thin (20: 13 inserts, 23: 9); was not run | the DVD / lbFile layer is synchronous in the port: compare archive slot state after the call in a harness, or accept replay evidence |
| O8 | 24 WhispyBlowDirFix | **closed 2026-11-28 (7.4)**: hooked, checked-match after an order fix; was not run | register `ftLib_GetOpponentsDir` under its Rust name in `referee_native!` (the hook is missing, not the function) |
| O9 | 27 PreventWobbling Init Air | **closed 2026-11-28 (7.4)**: 58 calls on IC replays; was not reached | pick replays with an air chain-grab; count calls of 800DB880 in the slpcheck report |
| O10 | thin: 7, 15, 18, 28, 29 | 2026-11-28 (7.4): only 15 is still thin (4,463 of 40,000; TObj+0x68) | sync the camera .bss (0x80452C68, 0x80452F24) and the audio driver; then 15 and 18 gain about 20,000 calls each |
| O11 | legacy 7 (FreezeStadium + 6 Preload) | **FreezeStadium closed 2026-11-29 (7.8)**: a real engine gap (the 3.4.x online set freezes PS unconditionally; 7 of 8 private Lunar online PS files diverged); fixed (`STAGE_PS_FREEZE_ALL`): grStadium_801D4548 53,675 / 53,675 (was 0 / 45,210), the 8 files match end to end. **Preload 6: still not checkable** (7.7: PS Ground GC 0xEC / 0xF0 vs the port's `PS_PRELOAD_LOADED` / `PS_PRELOAD_ID` statics, lbFile_80016580) | Preload: map those two Ground bytes onto the statics in remap and stand in lbFile_80016580; the 45 console PS files and the Lunar online PS files then cover it |
| O12 | UCF replay block hash 3.17 vs 3.19 | **closed 2026-11-29 (7.7)**: not a code difference. The two blocks differ only in their last word, the `b hook+4` the recording console's code handler wrote (its target depends on where the list put the block); every other word is the same in 3.17, 3.19 and 3.20 replays and in the 3.4.6, 3.5.0, 3.5.1 and d0ce23a inis. `gecko::apply` writes its own return branch, so the referee is unaffected; no engine change | (none) |
| O13 | Nana v1, FD nop variants | **closed 2026-11-29 (7.8)**: Nana v1 checked in the caller's context (ftCo_800B2790, so the insert sees retail's own r5): 50,317 / 50,317 compared calls match with the v1 insert in 724 of them, 8 private Lunar online files with an Ice Climbers player (spec 3.15 to 3.18). Control: the same calls with the vanilla image (no insert) mismatch twice (Fighter+0x1EDC, the uninitialised stick local). FD nop: O4 | (none; thin: 2 control-sensitive calls) |

### 7.4 Re-run after the referee breadth work (2026-11-28, port/codes2)

**How.** 20 tier-1 replays (`scan/set2`: 3 PS, 2 FD, 4 DL, 9 Ice Climbers games on FD / YS / BF / PS / DL / FoD, two
other DL; hero, lunar2, ext; Slippi 3.17.0 to 3.20.0), each with its **own Gecko list** (every one carries the netplay
codes: C2 800DB880, 8006B460, 8008653C, 21AAE4, 0AC5B8, 1D4760 and the 04 at 801239A8), `slpcheck --full`, fast build
`--features referee`, MAX 2000. All 20 still match the console. Same functions as section 7, plus the two new hooks.

**Engine changes found by the referee.**
- **PreventWobbling counters (27-29).** The console's code keeps the count and the last attack id in the victim's
  motion vars (fp+0x2384 = mv+0x44, a byte; fp+0x2386 = mv+0x46, a halfword). The port kept them in a static table
  per victim slot, so retail's stores had no Rust counterpart: 101 ftCo_8008EC90 mismatches (Fighter+0x2384) with the
  netplay ini. `ftCo_Damage.rs` now stores them in mv (native byte 0x44, little-endian halfword 0x46). 0 after.
- **WhispyBlowDirFix (24).** Slippi's hook (C2 8008653C, ftLib_GetOpponentsDir+0x94) is after `bl
  ftLib_GetCameraBonePos` (+0x90): a Dead-motion fighter still gets its camera bone matrices set up, then counts 0
  (r0 = 0). The port skipped it before the call and left the joint chain dirty (1 of 77 checks: HSD_JObj flags 0x49
  against retail 0x09 and the matrices, on an IC game on DL). Now in the console's order.

**Referee changes.** `ftLib_GetOpponentsDir` and `Fighter_procInput` are hooked (`referee_native!` in ftlib.rs and
fighter.rs). `remap.rs` GuestSpace::store resolves a stored byte pointer that points inside a registered native object
(`interior`), as `handle_for` hands such pointers out: ftCo_800B463C stores `cpu.write_pos` (Fighter+0x1FDC), which
faulted on every ftCo_800AC5A0 check (25).

| # | code | before (7.2) | now: calls / compared / match / mismatch / not checkable | verdict |
|---|---|---|---|---|
| 4 | Pad Buffer + Cardinals | not run | Fighter_procInput 40,000 / 1,166 / 1,166 / 0 / 38,834 (the compared ones are Nana: CPU input, the insert skips CPUs) | not checkable: HSD_PadGameStatus .bss, ftMapping_list .data, read-only pad buffer (requests L5) |
| 7 | Shield Drop | checked-match (4 calls) | ftCo_80099894 88 / 85 / 85 / 0 / 3 (the insert's own block) | checked-match |
| 10 | FreezeGlitchFix | not checkable | ftNn_Init_80123954 71 / 71 / 71 / 0 / 0 | **checked-match** |
| 15 | BrawlOffscreenDamage | thin (1,333) | Fighter_procAnim 40,000 / 4,463 / 4,463 / 0 / 35,537 (TObj+0x68, FighterPartsTable+0x4, FObj+0x8) | checked-match, cover still partial |
| 18 | UpdateModelPos | thin (1,333) | ftDrawCommon_80080E18 40,000 / 17,884 / 17,874 / 10 / 22,116 (HSD_GObj_804085F0 .data, request L2) | checked-match on the code's fields; the 10 are x221F_b0 (10.5 artifact, frame 0 of one replay) |
| 19 | FD DesyncProof | not checkable | grLast_8021AAB0 8,000 / 0 (selected_stage .data) | not checkable (request L1) |
| 21, 22 | Stadium GrPsxIsValid, IngameCheckIfFrozen | not checkable | grStadium_801D4548 8,000 / 0 (selected_stage .data; gm's state_machine is synced now) | not checkable (request L1) |
| 24 | WhispyBlowDirFix | not run | ftLib_GetOpponentsDir 77 / 77 / 77 / 0 / 0 (after the fix above; 76 / 1 before) | **checked-match** |
| 25 | NanaDeterminism | not checkable | ftCo_800AC5A0 1,283 / 1,283 / 1,283 / 0 / 0 | **checked-match** (v2 variant) |
| 26 | PSCameraIndependentMonitor | checked-match (2,000) | grStadium_801D2344 8,000 / 8,000 / 7,992 / 8 / 0 | checked-match; the 8 are Rust-only Ground+0xf0 / 0x100 writes (u.display, 10.7 artifact) |
| 27 | PreventWobbling Init Air | not reached | fn_800DB790 58 / 58 / 58 / 0 / 0 | **checked-match** |
| 28 | PreventWobbling Init Ground | thin (19) | fn_800DBAE4 145 / 145 / 145 / 0 / 0 | checked-match |
| 29 | Wobble Check | thin (6) | ftCo_8008EC90 2,358 / 2,134 / 2,132 / 2 / 224 (lbBgFlash flash_gobj .bss, efLib .bss) | checked-match on the code's fields (0x2384 / 0x2386); the 2 are the _StaticPlayer+0xb2c lead (10.7), not this code |

The others are unchanged from 7.2 on these replays: 2 (2,314 / 0 mismatches), 3 (7,153), 5 (31,700), 6 (11,808),
8 (2,541), 9 (7,749 + 1 mismatch: Fighter_ChangeMotionState special id 0x165 against 0x15C, the 10.5 artifact family),
16 (349), 17 (350).

**Score.** Checked-match: 2, 3, 5, 6, 7, 8, 9, 10, 15, 16, 17, 18, 24, 25, 26, 27, 28, 29 = **18 of 29** (was 14).
Thin now: 15 only (4,463 of 40,000). 10, 24, 25, 27 are new; 7, 28, 29 are no longer thin. 25 is checked on the v2
bytes (3.5.2 and later) only. Left for the referee: 4, 19, 21, 22 (lane M's sync entries L1, L5). Not reachable here:
1, 11, 12, 13, 14, 20, 23 (O1, O6, O7).

### 7.5 Codes 4, 19, 21, 22 (2026-11-29, port/leads2)

**How.** check20 (the 20 replays of 7.4, own Gecko lists, `slpcheck --full`, fast `--features referee`), on port/leads2
cb42f79c2 (MAX 2000, the guard) and on a local test build with requests T1 + T2 + a jmp_buf scratch (MAX 8000, for depth).
All 20 still match the console. New evidence column: the report's **X** lines (live_referee.rs, cb42f79c2) list, per
checked function, each C2 insert whose block retail executed, with calls / compared / match. A code counts as
checked-match only if its insert ran inside compared calls.

| # | code | before (7.4) | now | verdict |
|---|---|---|---|---|
| 4 | Pad Buffer + 1.0 Cardinals | Fighter_procInput 6,442 compared (guard6), not checkable: "store to Text gecko-area+0x724..0x736" | MAX 2000: 40,000 / 36,639 compared / 36,639 match; X C2 8006B460 38,834 / 35,473 / 35,473. MAX 8000: 141,669 compared, 1 mismatch (Fighter_ChangeMotionState 0x165 against 0x15C, the 10.5 boundary family, as code 9's); X 8006B460 134,507 compared / 134,506 match | **checked-match** |
| 19 | FD DesyncProof | 8,000 / 0 (lb_804D63B4 .sbss) | HEAD: unchanged (T1 is U's table). Test build with T1 + T2, MAX 8000: grLast_8021AAB0 31,357 / 21,948 / 21,948 / 0; X C2 8021AAE4 (the 3.19+ wrapper) 23,105 / 16,209 / 16,209 on the 3 replays carrying it; ext ...d6d01919 (3.17, the 04 nop variant): 5,487 / 5,487 | **checked-match (with T1 + T2)**: the wrapper's seed save / restore runs in every compared call; the backdrop transformation frames (from ~1885, where grLast_8021B2E8 draws RNG) are not checkable yet: __setjmp's mffs (T3) |
| 21 | Stadium GrPsxIsValid | not checkable | X C2 801D4760: 4 calls / 4 compared / 4 match (MAX 8000; one per unfrozen PS replay: case 1 runs once per transformation) | **checked-match, thin** |
| 22 | Stadium IngameCheckIfFrozen | 8,000 compared (S1) | X C2 801D457C: 27,084 / 25,266 / 25,259 (MAX 8000; every call runs it); the 7 mismatches are case 2's call to grStadium_801D2528 on the monitor gobj (u.display word mapping, referee.md 10.10) | **checked-match** |

**What unblocked them.** Code 4: Live::ld / st (f24ac14a3). UCF 0.84's pad buffer is mapped one byte per region (L5), and
"Pad Buffer + 1.0 Cardinals" stores and loads its (x, y) pairs with one sth / lhz. A store faulted, and a load read the
image instead (silently). Code 19: T1 (lb_804D63B4, lb_800115F4's shake state, writable native word) and T2 (grNLa_803E8010
in CONST_DATA), filed for U. Codes 21 / 22: R3 (FN_ShouldRecord = 0) and S1 (the grStadium_GroundVars view) were enough;
this round adds the X evidence and the depth.

**Guard.** check20_cmp.py (~/melee_out/codes2, called by check20.sh) compares every function's compared calls with the
guard6 baseline (2a6992d64). Five UCF functions dropped: ftCo_80099894 85 -> 77, ftCo_8009A080 11,690 -> 11,154,
ftCo_DamageFall_IASA 7,702 -> 7,631, ftCo_SquatRv_CheckInput 2,301 -> 2,177, ftCo_Turn_IASA 7,024 -> 6,655. All five are
**nesting**: they are Fighter_procInput callees, and a hooked call inside an open check is not checked on its own. Their
retail code, including their inserts, now runs inside the compared Fighter_procInput calls (X: C2 8009A0B8 in 623,
800C9A44 in 203, 800998A4 in 8, all matching). Each drop is listed in check20_exceptions.tsv, and a listed drop passes only
while the outer function's compared calls rise (projects-ff's rule). An unlisted drop fails.

**m-ex fighters are out of scope** (2026-11-29, port/refbreadth4; referee.md 10.16). An m-ex fighter (kind 33 and up) indexes
main.dol's per-kind tables past their 33 entries, so retail read the next table (ftData_SpecialAirS[35] is
ftData_SpecialAirN[2]: the 0x165 / 0x15C Fighter_ChangeMotionState leads). Such a call is not checkable ("m-ex fighter
kind N: main.dol per-kind table ..."). The guard's second exception kind (projects-ff): a drop in F passes when HEAD's N
lines for F with that reason count at least the drop and F's mismatches did not rise. One check20 replay carries one (hero
Game_20260502T224457, kind 35): Fighter_procInput 36,639 -> 35,754, ftCo_Turn_IASA 6,655 -> 6,589, ftCo_DamageFall_IASA
7,631 -> 7,630, ftDrawCommon_80080E18 31,229 -> 30,839. Code 4 and code 18 stay checked-match on the vanilla fighters.
Code 19 (grLast_8021AAB0): the backdrop transformation frames (from ~1885) are now compared (stage animation tables and the
HSD object pools; referee.md 10.16); on hero Game_20251031T213013 (MAX 8000) 6,421 of 6,423 compared, all match.

**Left for code 4.** 3,361 of the 40,000 calls are "read faulted Fighter+0x219c at Fighter_procInput+0xae4": input_cb holds
a native code pointer with no retail name (MELEE_REFEREE_FNLOG: low-heap addresses 0x81FF.... to 0x8200...., no exe
symbol), on the Ice Climbers games. Not looked at further.

**Score.** Checked-match on port/leads2 HEAD: 2, 3, 4, 5, 6, 7, 8, 9, 10, 15, 16, 17, 18, 21, 22, 24, 25, 26, 27, 28, 29 =
**21 of 29** (was 18). With T1 + T2 in U's tables, 19 joins: **22 of 29**. Thin: 15 and 21. Not reachable: 1, 11, 12, 13,
14, 20, 23. Code 20 (CustomZeroBuffer, C2 801C65C8) did run twice inside grStadium_801D4548, both not checkable.

### 7.6 Codes 11-14: the loopback harness (2026-11-29, port/codes1114; open item O6)

**What the four codes are.** All four are in Slippi's *Recording* set (they run in every console core list and online,
not only with a peer), and all four hook a setup function that runs once per object or stage load:

| # | code | C2 hook | what the insert does |
|---|---|---|---|
| 11 | Init Stage Data | 801C154C Ground_GetStageGObj+0x7C | right after `HSD_MemAlloc(0x204)`, `memzero` the new Ground (516 bytes) |
| 12 | Reset Castle Wind | 801CD37C grCastle_801CD37C+0 | grCs_804D45E0 = 0x3C8EFA35, grCs_804D45E4 = 1 (the boot values) |
| 13 | Reset Kongo Log Bridge | 801D69B0 grKongo_801D69B0+0 | velocity (+0x10) of the 15 log entries of grKg_803E188C = 0.0 |
| 14 | Init Player Data | 80068EEC Fighter_Create+0x54 | right after the Fighter's `HSD_ObjAlloc`, `memzero` it (size read from the pool descriptor, .bss 0x80458FD0 + 0x20) |

Why "two games in one process": 12 and 13 reset statics that outlive a game, and 11 / 14 zero heap blocks that a
fresh heap already holds as zero. In a fresh process (every slpcheck replay) the engine's statics already have their
boot values, so a missing reset cannot show; it shows in the second game on the stage. Castle and Kongo are not legal
online stages, so no 3.x replay of them exists (7.2): the games have to be made.

**Why they were not checkable (before).** On HEAD 4b05497b6 with the harness below (Castle, 2 games): Fighter_Create
4 calls / 0 compared, Ground_GetStageGObj 20 / 0, both "read .bss 804CE380 (HSD_GObjLibInitData) at CreateGObj+0x2c"
(retail's GObj_Create runs the guest's object pools); grCastle_801CD37C and grKongo_801D69B0 had no hook (0 calls).

**The harness** (`tools/rust-port/referee/codes1114_pair.sh OUT STAGE [GAMES] [FRAMES]`). Two headless `melee
mu-netplay` peers (P2P Direct: Slippi online rules, `slippi_np::online_codes` on, rollback session, checksums compared
every frame) on 127.0.0.1, `--p2p-games N`: every game in the same process through `Engine::next_vs` (the console's
mode loop; the engine's statics carry over as the console's do). Side A (`REF_BOTH=1`: both) runs the live referee
with Slippi's netplay ini (d0ce23a, `MELEE_REFEREE_GECKO=ini:`). Scripted pads (`--padgen 7`), hidden windows, no OS
input. Needs a `--features referee,real-net` build (mu-netplay is behind real-net). Pieces:
- `MELEE_P2P_TEST_SAME_STAGE=1` (both peers; melee_net `link::test_same_stage`): any stage id, and every game of the
  session on it (the next-game descriptor keeps the stage instead of drawing from the legal six).
- mu-netplay binds 127.0.0.1 when every peer is a loopback address (no Firewall prompt for a new exe path).
- The live referee survives rollback loads and a second game: its state is a pointer set once to a system-heap block,
  and every entry point allocates under `arena::SysScope` (before, `Option<St>` lived in the statics a load rewinds, and
  its maps were allocated in the game arena `next_vs` reuses). `init` and `report` are called by mu-netplay.

**Referee changes** (live_referee.rs, all inside `--features referee`):
- Hooks: `referee_native!` on grCastle_801CD37C and grKongo_801D69B0 (Ground_GetStageGObj and Fighter_Create had entry
  hooks already). Sync: grCs_804D45E0 (word) and grCs_804D45E4 (byte) native in place; grKg_803E188C as halves (+0..4)
  and words (+8..0x18) per entry (the JObj pointer at +4 is not mapped; retail does not read it before the boundary).
- Per-function boundaries (`FN_BOUNDARY`): each check ends at the first callee after its insert (Castle at
  Ground_GetYakumonoParam, Kongo at Ground_801C3FA4, the two allocators at GObj_InitUserData), with `referee_boundary!`
  there. Only those four checks use them, so the boundary list other checks share is unchanged.
- Allocation pairing (`ALLOC_SITES`: Ground_GetStageGObj, Fighter_Create). In those two checks retail's GObj_Create /
  HSD_MemAlloc / HSD_ObjAlloc are the referee's own callees: each returns a scratch object of raw GC bytes filled 0xA5
  (GObj_SetupGXLink is a no-op). The engine's allocators report their results (`referee_alloc!` in GObj_Create,
  HSD_MemAlloc, HSD_ObjAlloc; melee_core::referee `NativeHooks::alloc`), paired with the scratch objects by allocator and
  key (size; pool descriptor). At the boundary every GC byte of the record retail wrote is compared with the engine's
  object read through the layout tables: bytes and bools as values, pointers as "both null, or the engine's points to the
  object paired with the scratch retail stored" (Fighter.x2D8 dat_attrs_backup). The GObj_InitUserData arguments are
  compared through the same pairing (the remove callback is skipped: a guest code address against a native fn).
  Rust-only writes to a neighbour gobj's link words (HSD_GObj next / prev / next_gx / prev_gx) are not counted in these
  two checks: the engine's own GObj_Create / GObj_SetupGXLink write them, retail's stand-ins link nothing. New report
  line `A`: objects paired, GC bytes compared, bytes skipped (no native field). `MELEE_REFEREE_WROTE=1` prints each
  byte an FN_BOUNDARY check's retail run wrote, with its value before, retail's and Rust's.

**Results** (fast build of port/codes1114, netplay ini, every run 0 soft / 0 hard desyncs, 0 rollbacks).

| # | code | before | after: loopback, 3 games per process, both sides | after: slpcheck, own lists | verdict |
|---|---|---|---|---|---|
| 11 | Init Stage Data | 20 calls, 0 compared (CreateGObj .bss) | Ground_GetStageGObj Castle 18 / 18 / 18 match, Kongo 21 / 21 / 21 per side; X C2 801C154C in every one | hero Game_20251031T213013 9 / 9, T213206 4 / 4, v320 6b050266...98d 4 / 4; A: 511 of 516 GC bytes per Ground compared, 5 skipped | **checked-match** |
| 12 | Reset Castle Wind | no hook | grCastle_801CD37C 3 / 3 / 3 per side (one call per game); X C2 801CD37C 3 / 3 | (no Castle replay) | **checked-match, thin** (one call per stage load) |
| 13 | Reset Kongo Log Bridge | no hook | grKongo_801D69B0 3 / 3 / 3 per side; X C2 801D69B0 3 / 3 | (no Kongo replay) | **checked-match, thin** |
| 14 | Init Player Data | 4 calls, 0 compared | Fighter_Create Castle 6 / 6 / 6, Kongo 6 / 6 / 6 per side; X C2 80068EEC in every one | hero 3 / 3, 2 / 2, v320 2 / 2; A: 9,084 of 9,196 GC bytes per Fighter compared (112 without a native field) | **checked-match** |

The second game is the real test of 12 and 13 (`MELEE_REFEREE_WROTE=1`, game 2 of the 2,400-frame runs): Castle's
wind mode was 0 at entry and the insert set it to 1 (step already at 0x3C8EFA35); Kongo's 15 velocities were all
non-zero and the insert zeroed them (60 changed bytes). Rust wrote the same bytes in both. Frame numbers in the report
are the debug frame counter, which stays at the last game's final frame during the next game's setup (-1 in game 1).

**Negative controls.**
- Engine codes off (`MELEE_SLIPPI_NO_ONLINE_CODES=1`, both peers; the guest image keeps the inserts): Castle game 1
  match, game 2 mismatch `grCs_804D45E4: retail 01 rust 00`; Kongo game 1 match, game 2 mismatch on all 15 velocities
  (`grKg_803E188C+0x10: retail 00.. rust 3B8F9AB5`, ...). So a missing reset is caught, and only from the second game.
- Vanilla guest image (an empty ini): every Ground_GetStageGObj (12) and Fighter_Create (4) call mismatches (retail
  leaves the 0xA5 fill, Rust's object is zero), so the field compare is live. Kongo then matched: a Rust-only write
  into a synced word region (grKg_803E188C) is not seen, only bytes retail wrote are compared there (a referee limit
  of word / byte sync regions; with the netplay list retail writes every byte the Rust code writes before the boundary).

**What the boundary leaves out.** The checks cover the insert and the retail code before the first callee after it,
not the rest of the stage / fighter set-up (which builds gobjs, joints and archives; not in reach of the referee).
That is the code's whole effect: each insert only writes the bytes listed above.

**Score.** Checked-match: 2-10, 11, 12, 13, 14, 15-18, 19 (with T1 + T2), 21, 22, 24-29 = **26 of 29** (was 22). Thin:
12, 13 (one call per stage load), 15, 21. Not reachable: 1 NeutralSpawn, 20 / 23 Stadium file hooks (O1, O7).

**Checks** (cf9457b6c + docs): full regression sweep (`hard_desync_sweep.sh`, regress.tsv, JOBS 3, the branch's
non-referee fast exe) against `_build/agents/baseline-rows-1f6a41680.csv`: 1,593 rows, 1,593 same (status,
first_divergence, first_hard), 0 worse. `RELEASE=1 tools/rust-port/gate.sh`: GATE OK (4 goldens, synctest, audio,
lints incl. rbstatics 54 / 54 reviewed, snapguard). `cargo check -p melee --features real-net` and
`cargo check -p melee_engine --features referee`: clean. The engine changes are referee-only (`referee_alloc!`,
`referee_boundary!`, `referee_native!` expand to nothing without the feature); mu-netplay's loopback bind and the
same-stage test hook are netcode test plumbing.

### 7.7 The last three codes: 1, 20, 23 (2026-11-29, port/codeslast; open items O1, O4, O7, O11-O13)

**Which replays carry which variant.** A survey of the 1,593 replays of `scratch/replayset/regress.tsv` (each replay's own
Gecko list, Game Start version / stage / major scene; hashes only):

| spec | files (PS / FD / other) | scene | what the lists are |
|---|---|---|---|
| 3.17.0 | 45 / 54 / 269 | 2 (offline VS) in every file | **console lists** (88 to 113 codes): no online core (no 8006A880, 8008653C, 800D4C1C, ...), so no FreezeStadium (C2 801D4578) and no FD code at 8021AAE4. Every PS list carries the 6 Preload Stadium Transformations hooks and the Frozen-PS 04 801D45FC |
| 3.18.x | none | | |
| 3.19.x | 97 / 108 / 577 | 8 (online), 43 offline | netplay lists: the 3.5.x Stadium codes, FD C2 8021AAE4 in every online FD file; Nana v1 in 58 3.19.0 files (Ishiiruka 3.5.0 / 3.5.1), v2 in the rest |
| 3.20.0 | 27 / 33 / 176 | 8 | the d0ce23a set |

So the Ishiiruka 3.4.6 netplay ini (project-slippi/Ishiiruka tag v3.4.6, `Data/Sys/GameSettings/GALE01r2.ini`, kept in
`_build/slippi-src/ishiiruka-ini/` and not committed, like the current ini) matches **no** replay of the sets. The only
3.17 files are console recordings, and they ran their own (console) list, which the referee already loads by default
(`MELEE_REFEREE_GECKO` defaults to `replay`: the recording console's own bytes, more exact than any ini). Loading the
3.4.6 ini for them would run netplay code those consoles never ran (FreezeStadium on an offline PS file), so no
per-replay ini switch was added. `MELEE_REFEREE_GECKO=ini:<the 3.4.6 file>` still runs it by hand when an online
3.17 / 3.18 replay turns up.

**Stand-in callees (live_referee.rs `STANDINS`, `referee_standin!`).** The three open codes hook setup code that calls
into layers the referee cannot run (fighter creation, the heap, the DVD and archive layers). In a check of the hooked
function, retail's call of such a callee does not run: it is recorded (r3..r10) and answered (nothing; a scratch
object; the engine's `lbFileGetSize`; the engine's lb_8000B1CC joint position). In the Rust run of the same check, the
engine's call of the same callee is recorded too. It goes through a small wrapper on that code's own path
(`fn_8016E2BC_create`, `slippi_free_to_heap`, `slippi_file_size` / `_read`, `slippi_archive_alloc` / `_init` /
`_symbol` / `_slot`; without the feature the wrappers only call through), and the bytes it changes are taken out of the
compare (the compared value is the one before the call). The two call lists are compared callee by callee with their
arguments: integers; records through their handles; strings by bytes; scratch objects through their pairing with the
engine call's returned pointer. A record stand-in's scratch bytes are compared field by field with the engine's object
(`pair_compare`, report line `A`). Where the callee is a common one, only the insert's own calls are stood in (made from
the Gecko block). Referee fixes on the way:
- an insert's Ground accesses use the GroundVars view of the code it serves (`INSERT_GR_VIEWS`): StadiumFileLoad's
  xC8 / xD0 stores went through the word mapping;
- `datfiles` and `lbl_803E1630` (grpstadium.c's file names and camera table) read as constants;
- a GC u32 the port widened to usize (xC8) maps to the native low word while the high word is zero;
- zero bytes stored one at a time into a pointer field of a fixed-address record (memzero over an archive slot) make it
  null;
- a scratch handle stored into a typed pointer field stays the scratch (`no_materialize`).

**Results** (fast `--features referee,real-net` build of this branch, `slpcheck --full`, each replay's own list, MAX
8000; "before" = the same build of 64b29b074):

| # | code | before | after | negative controls | verdict |
|---|---|---|---|---|---|
| 1 | NeutralSpawn (C2 8016E510) | fn_8016E2BC 23 calls, 0 compared (`alloc_datas` .bss in HSD_ObjAllocInit) | 23 / 23 compared, 23 match; X 8016E510 23 / 23 / 23. 23 replays: 1v1 on 7 stages, six 2v2, three 3-player (the insert's early exit), 3.17 console, 3.19, 3.20 | vanilla guest image (`MELEE_REFEREE_GECKO=none`): 1v1 and 2v2 both mismatch on the spawn coordinates (`_StaticPlayer+0x10..0x20`); NEGCTL: mismatch | **checked-match** (one call per game) |
| 20 | Stadium CustomZeroBuffer (C2 801C65C8) | grAnime_801C65B0 29 calls, 16 compared; X 13 / 0 (HSD_FreeToHeap's heap) | 29 / 29, 29 match; X 801C65C8 13 / 13 / 13 (9 PS replays, every transformation released) | engine codes off (`SLPCHECK_SLIPPI_STAGE=off`): "stand-in calls: retail [lbHeap_80015CA8] rust []"; NEGCTL: mismatch | **checked-match, thin** (one call per transformation) |
| 23 | Stadium StadiumFileLoad (C2 800165AC) | in grStadium_801D4548 at the first transformation: not checkable (`datfiles` .data); X 0 | X 800165AC 9 / 9 / 9 inside compared grStadium_801D4548 calls; A: 3 objects paired, 12 GC bytes (the archive slot) each; grStadium_801D4548 69,163 -> 69,172 compared on the 10 replays, mismatches unchanged (18: case 2's monitor gobj, referee.md 10.10) | engine codes off: the retail call list (lbFileGetSize, lbFile_8001668C, lbHeap_80015BD0, lbArchive_InitializeDAT, HSD_ArchiveGetPublicAddress, grDatFiles_801C62B4) against an empty one, plus the slot and xD0 bytes | **checked-match, thin** (the first transformation of each replay; the later ones stop earlier, at a memzero over the transformation buffer, unchanged) |

What the stand-ins leave out: the fighter creation (Player_80031AD0; Fighter_Create has its own checks, code 14), the
heap free, the file read and the archive parse (the engine's DVD layer is synchronous; consolidation.md), and
StadiumFileLoad's last call, grDatFiles_801C6228 (the RENDER_SHADOW pass the port leaves out, section 2: recorded, not
compared). The size StadiumFileLoad stores comes from the engine's own `lbFileGetSize`, so that word checks the store,
not the disc's file table.

**Legacy and variant items.**
- **O4 / O13, FD nop (04 8021AAE4, netplay inis 3.4.1 to 3.5.0):** in no replay. The 3.17 FD files run the vanilla
  backdrop think: grLast_8021AAB0 39,920 / 39,920 on 5 of them (16 per file not checkable from frame 1885, the
  transformation, T3). 7.5's "ext ...d6d01919 (3.17, the 04 nop variant)" is one of these console files.
- **O11, legacy Stadium 7:** FreezeStadium is in no replay. Preload: 40,464 grStadium_801D4548 calls of 6 console 3.17
  PS files ran the Load Transformation insert (C2 801D45EC), 0 compared before and after. Before: `datfiles` .data
  (fixed here). Now: the insert keeps isLoaded / TransformationID at PS Ground GC 0xF0 / 0xEC, past
  grStadium_GroundVars (padding natively; the port keeps them in `PS_PRELOAD_LOADED` / `PS_PRELOAD_ID`), so retail sees
  "not loaded" on every frame and goes into lbFile_80016580's DVD path lookup (.bss `currentDirectory`). Init isLoaded
  (801D14C8, in grStadium_801D13E0) stops earlier, at lbDvd_GetPreloadedArchive (.bss). What it takes: map those two
  Ground bytes onto the engine's statics (or keep them in the Ground as the console does) and stand in lbFile_80016580
  when the insert calls it.
- **O12, UCF block hash:** the 3.17 and the 3.19 / 3.20 C2 800C9A44 blocks have the same words except the last one,
  the return branch the recording console's code handler wrote (`b` to hook + 4 from wherever the list put the block:
  0x4BF3710C in the 3.17 console lists, 0x4BA6C57C in the 3.19 / 3.20 netplay lists). The body is the same as the
  3.4.6, 3.5.0, 3.5.1 and d0ce23a inis' block. `gecko::apply` writes its own return branch, so neither the referee nor
  the engine was affected. (The pad buffer block, C2 8006B460, differs per replay for another reason: its data words
  are the live stick history at the moment the list was sent.)

**Score (tier 1).** Checked-match: 1-29 = **29 of 29** (was 26; the old online variants of 19 and 25 and FreezeStadium too since 7.8). Thin: 12, 13 (one call per stage load), 15, 20, 21, 23
(one call per transformation; 23 the first one only). Variant cover: the FD nop and FreezeStadium are in no replay;
Nana v1 matches, but the referee cannot tell it from v2 (O13); the Preload 6 are not checkable yet (O11).

### 7.8 The old online variants on private Lunar files (2026-11-29, port/codeslast; O4, O11, O13)

7.7 found no replay in the sets carrying the Ishiiruka 3.4.x online variants. The owner's private copy of the Lunar
replay database (one 1.42 TB zip, local only, never committed) has them. A header index (spec, scene, stage, players,
gecko list hash, flags for the variant hooks; built from each member's slpz header and the message-splitter column
only, `_build/lunar-index/`, local) gave, in the part indexed when the picks were made (about 200,000 of the 3.4 million members): 10,072 online (scene 8, 2 players) FD files with
the 04 nop at 8021AAE4, 10,610 online PS files with FreezeStadium (C2 801D4578), and 3,928 online files with an Ice
Climbers player and the v1 Nana block, all spec 3.15 to 3.18. Eight of each, two per spec, were extracted (file names
hashed; `_build/lunar-picks/codeslast/picks.tsv`, a separate list, not regress.tsv). Every run uses the replay's own
list (`MELEE_REFEREE_GECKO` default).

| variant | before (64b29b074 and this branch before the fix: the same numbers) | after | controls | verdict |
|---|---|---|---|---|
| FD backdrop nop (04 8021AAE4) | grLast_8021AAB0 46,489 compared, 672 match, **45,817 mismatch** from frame 84: the engine ran grLast_8021B2E8 (Ground+0xC8), retail's nop did not | **46,538 / 46,538 match** | `SLPCHECK_SLIPPI_STAGE=off`: the frame 84 mismatch again; NEGCTL: mismatch | **engine bug, fixed** |
| FreezeStadium (C2 801D4578) | grStadium_801D4548 45,210 compared, **0 match** (the engine ran the transformation machine: Ground+0xCC, +0xE8); slpcheck: **7 of 8 files diverged** | **53,675 / 53,675 match**, the insert in every call; slpcheck: 8 of 8 match | stage codes off: mismatch and divergence again | **engine bug, fixed** |
| Nana v1 (C2 800AC5B8, r30 = 0 only) | ftCo_800B2790 (the caller: retail's own r5 reaches the insert) 50,317 / 50,317 match, the insert in 724; ftCo_800AC5A0 itself 47 / 47 | unchanged (no engine change) | vanilla image (no insert): 2 mismatches in the same calls (Fighter+0x1EDC) | **checked-match, thin** |

The fix (engine, not referee-only: it is replay behaviour): two bits of the replay-armed `SLIPPI_STAGE` word,
`melee_data::slp::slippi_stage_word` sets them from the replay's own list, and nothing else does (Slippi online play
keeps the 3.5+ set):
- `STAGE_PS_FREEZE_ALL` (C2 801D4578, Online/Core/PreventFileAlarms/FreezeStadium.asm in the 3.4.x set: `fmr f31, f1`
  then a branch to the epilogue 0x801D4FD8): grStadium_801D4548 returns at its frozen test, whatever the frozen toggle
  says. These online games never transform the stadium.
- `STAGE_FD_NO_BACKDROP` (04 8021AAE4 = nop, "Disable FD Background Transitions"): grLast_8021AAB0 skips
  grLast_8021B2E8, as `FROZEN_STAGES` does.

The regression sweep over regress.tsv is unchanged (no file in it carries either code). Not done: the Preload 6 (O11)
need the Ground 0xEC / 0xF0 mapping and an lbFile_80016580 stand-in (7.7).
