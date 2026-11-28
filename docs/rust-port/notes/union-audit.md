# Union audit: one GameCube word, several native offsets (2026-11-28, rust-port 7a9885d87)

Tool: `tools/rust-port/unionaudit/unionaudit.py` (read only, static; no game run). Re-run:

    python3 tools/rust-port/unionaudit/unionaudit.py --json build/unionaudit/summary.json --tsv build/unionaudit/words.tsv

It builds a small probe crate under `build/unionaudit/` (cargo, `-j 8` by default) and takes about 20 s.

## The bug class

A union view that holds a pointer is 8 bytes natively and 4 on the GameCube, so every later leaf of that view moves.
Two leaves of different views that are one GameCube word can then be different native words. The C writes through one
view and reads through the other, so the port does too, and the value is lost. Known cases:

- Kongo barrel anim rate, Ground+0xE8: written as `u.kongo.xE8`, stepped as `u.kongo2.xE8`, read as `u.kongo3.xE8`.
  Natively these are union +0x34 / +0x28 / +0x2C. Fixed by fcda141a3 (port/recfix, now in rust-port): every
  access is `u.kongo3.xE8`, and the audit no longer reports it.
- Kongo spline platforms' max y, Ground+0xD8: seeded as `u.kongo2.xD8` (+0x18) by grKongo_801D651C, tracked as
  `u.kongo.xD8` (+0x1C, the native word of `kongo2.xDC`) by grKongo_801D6668. Fixed on port/kongospline: the update
  uses `u.kongo2.xD8` too (details under "Live candidates").
- itPeachTurnip `xDE8_scl` vs itBombhei `xDE8` (rust-port c28807b1c, a `PATCHES` entry in
  `rust/melee_types/gen/native_unions.py`). The audit confirms the patch: both are now at native +0x14.

The audit also reports the converse: a "clobber" word is one native word that two views use for different GameCube
words, so a write through one view lands on another view's neighbour.

## Method

1. **GC model:** the generator's own tables, the `GcLayout::GC_FIELDS` (name, GC offset, GC size) in
   `rust/melee_types/src/gen.rs`.
2. **Native model:** the generated records as rustc lays them out, `gen/native_unions.py` patches and `UNK_U32`
   included. A probe crate prints `offset_of!` / `size_of` for every generated record field. The script's own repr(C)
   model (8-byte pointers) agrees with the probe on all 2039 generated records (0 size and 0 field mismatches). That
   model lays out the hand-written unions in the TU crates (melee_world, melee_items, melee_fighter, melee_modes,
   melee_chara), which have no GcLayout. For their GC side it uses the same model with 4-byte pointers.
3. **Leaves:** every view of every union is flattened to leaves (path, GC offset, GC size, native offset). Nested
   records, nested unions and arrays are expanded; arrays of plain scalars stay one leaf. Native-only fields (the
   `_owner_slot` / `pad_*` slots the patches add) have no GC bytes and are skipped. So are `pad*` / `_*` fields.
4. **Split words:** a 4-byte GC word that two different views put at different native offsets. **Clobber words:** a
   native word that two views use for different GC words. A pointer leaf counts as its whole 8-byte native slot.
5. **Accesses:** every `.rs` file in the five TU crates (1340 files) is scanned for:
   - `.<ufield>.<view>.<path>`, where `<ufield>` is any field holding the union (`)` is allowed between, for pointer
     fields);
   - access through handles of a *distinctive* view or union type, meaning one that no non-union record uses as a
     field (so `Vec` never counts). Handles come from params, typed lets, `as *mut T` casts, lets bound to
     `&mut <expr>.<ufield>.<view>`, and helper fns returning `&mut T` / `*mut T` (36 helpers, e.g. `tk()` in
     ftCo_ThrownKirby.rs).

   A plain `=` / `op=` after the path is a write, `&mut` / `addr_of_mut!` counts as both, anything else is a read.
   Each access records its function and its base expression (`(*gp)`, `(*GET_GROUND(plat))`, a handle). In total:
   16,946 direct accesses and 4,862 handle accesses.
6. **Live:** a split or clobber word is live when one side is written and the other side is read. A flow is dropped
   when every writer of one side also writes the other (the port's existing dual writes, such as izumi2/izumi3.xDC):
   18 flows were dropped this way.
7. **Confidence**, per flow:
   - **high:** the writing function reaches both views through one base expression (one object: grKongo_801D55D8
     stores `(*gp).u.kongo3.*` and `(*gp).u.kongo.xE8`), and the reader is in the same TU. A flow is demoted to
     medium when one leaf is a pointer and the other a number, because those are two kinds of stage piece
     (pura.xC8 timer / pura2.xC8 jobj).
   - **medium:** one TU writes one view and reads the other (a tagged union's TU, often different objects), or the
     views are successive states of one object (every per-state union; `mv.co` against a character's `mv`), or the
     writer's TU names the reader's kind (`It_Kind_BombHei`).
   - **low:** per-kind views (Item_ItemVars, GroundVars, Fighter_FighterVars, Fighter_MotionVars) in TUs that never
     meet. These matter only for an object reached through another kind's view, which is the turnip / Bob-omb shape.
   - **A:** within high, both leaves carry the same offset-style name (`kongo.xE8` / `kongo3.xE8`). Here the decomp
     itself treats them as one field. This is the strongest signal.

## Counts

| | |
|---|---|
| generated records / hand-written records in the TU crates | 2051 / 285 |
| unions (3 hand-written: `C2RustUnnamed_1`, `StaffRollPtclNode_x4`, `mn_802307F8_value_view`) | 216 |
| unions with any drift | 20 |
| split words / clobber words | 554 / 633 |
| split words with both sides touched by the port | 344 |
| live split words: high / medium / low | 21 / 215 / 80 |
| live clobber words: high / medium / low | 20 / 249 / 104 |
| tier A (high + same name), split | 8 words (Kongo 6, ftCommon 1, Pikachu 1); 9 before fcda141a3 |

Split words per union: ft_80459B88_t_anon_2323 127, Item_ItemVars 77, GroundVars 70, grBigBlue_GroundVars_x0 70,
Fighter_FighterVars 60, ItemSpecialAttributes 44, Fighter_MotionVars 31, PolymorphicDesc 29, ftMasterHand_MotionVars
18, ftCommon_MotionVars 12, ECBSource_x4 4, CardCmd_x8 3, HSD_TExp 3, ftKoopa_MotionVars 3, HSD_RObj_u 1,
WaitStruct_u 1, ftPikachu_MotionVars 1. The full list is in the TSV.

## Live candidates (high confidence, split words)

The GC offset is relative to the union. For GroundVars, add 0xC4 to get the Ground offset. Each row shows the writer
leaf with its native offset, then the reader leaf with its native offset. The tier column is A (same name) or B.

| union | GC | tier | writer view @native → reader view @native | writers | readers |
|---|---|---|---|---|---|
| `GroundVars` | 0x4 | A | `kongo2.xC8` @0x8 → `kongo.xC8` @0x4 | grKongo_801D651C | grKongo_801D77E0 |
| `GroundVars` | 0x8 | A | `kongo.xCC` @0x8 ↔ `kongo2.xCC` @0xc | grKongo_801D6074, _801D637C, _801D651C, _801D6668 / grKongo_801D55D8, _801D577C | grKongo_801D577C / grKongo_801D6074, _801D637C, _801D651C, _801D6668 |
| `GroundVars` | 0x10 | A | `kongo2.xD4` @0x14 → `kongo.xD4` @0x18, `kongo3.xD4` @0x18 | grKongo_801D6074 | grKongo_801D77E0, grKongo_801D577C |
| `GroundVars` | 0x14 | A | `kongo2.xD8` @0x18 → `kongo.xD8` @0x1c | grKongo_801D651C | grKongo_801D55D8, _801D577C, _801D6668, _801D77E0 |
| `GroundVars` | 0x18 | A | `kongo3.xDC` @0x20 → `kongo2.xDC` @0x1c | grKongo_801D55D8, grKongo_801D577C | grKongo_801D6668 |
| `GroundVars` | 0x20 | A | `kongo3.xE4` @0x28 → `kongo.xE4` @0x30 | grKongo_801D55D8 | grKongo_801D7BBC |
| `ftCommon_MotionVars` | 0x14 | A | `common.x14` @0x14 → `yoshiegg.x14` @0x18 | fn_800d2b30, ftKb_SpecialNYs_8010AC78, ftSk_SpecialHi_80113EAC_inline… | fn_8010AA64, ftCo_800BBCC0 |
| `ftPikachu_MotionVars` | 0x4 | A | `specialhi.x4` @0x4 → `speciallw.x4` @0x8 | ftPk_SpecialHi_80126C0C, _80126E1C, start1_anim, thunder_flag_set | ftPk_SpecialLw_8012765C, ftPk_SpecialLwLoop0_Anim, ftPk_SpecialAirLwLoop0_Anim |
| `ftCommon_MotionVars` | 0xc / 0x10 | B | `common.x4.z` @0xc ↔ `yoshiegg.xC` @0x10; `walk.fast_anim_frame` @0x10 ↔ `yoshiegg.x10` @0x14 | efLib_Cb_ftLg/ftMr_SpecialLw, fn_800d2b30, ftCo_CargoTurn_Anim… / ftCo_800BBED4, ftKb_SpecialNYs_8010AC78 | the other side's |
| `Fighter_MotionVars` | 0x8 | B | `ca.specialhi.vel.y` @0x8 → `co.yoshiegg.x8` @0xc | ftCa_SpecialHi_Phys, ftCa_SpecialHiThrow0_Phys, doCatchAnim, enter | ftCo_800BBCC0 |
| `GroundVars` | 0x10 | B | `unk.text_gobj` @0x10 → `homerun.xD4` @0x20 | grHomeRun_8021CB20 | grHomeRun_8021D680 |
| `GroundVars` | 0x14..0x44 | B | `bigblue.x0_u.{platform,road,car}.*` → `car.*` (11 words, e.g. `platform.xD8` @0x14 → `car.xD8.x` @0x28) | grBigBlueRoute_8020CD20, grBigBlue_801E8D64 / _801EB004… | grBigBlueRoute_8020C238, grBigBlueRoute_8020C85C |

How sure each row is. These were checked by reading the code against the C (`src/melee/gr/grkongo.c`, the
ft*.c files), on rust-port 7a9885d87. Nothing was run.

- **Kongo spline platforms, GC 0x14/0x18 (Ground+0xD8/+0xDC): REAL.** This is the piece grKongo_801D651C (init) /
  grKongo_801D6668 (update). The C inits `u.kongo2.xD8 = -99999` and `u.kongo2.xDC = F32_MAX`, then tracks a
  maximum y in `u.kongo.xD8` and a minimum z in `u.kongo2.xDC` (grkongo.c:725-808). On the GameCube `kongo.xD8` and
  `kongo2.xD8` are one word. Natively `kongo.xD8` is +0x1C (after `kongo.u`, which holds the 8-byte `taru.keep`
  pointer), which is the word of `kongo2.xDC`, while `kongo2.xD8` is +0x18. So the max-y starts at F32_MAX and
  never moves, and the min-z store overwrites it. The `xD8 - y < 5 && xD8 - y > 5` test before Ground_801C5630
  then reads a z value. Expected effect: the platform's Ground_801C5630 call fires at the wrong frames.
  **Fixed on port/kongospline:** grKongo_801D6668 reads and writes the max y as `u.kongo2.xD8`, the view the init
  seeds. Ground_801C5440 / Ground_801C5630 only start a sound and set its volume (`lbAudioAx_*`, `Ground.x20`), so the
  fix changes what is heard, not the sim hash. The rest of the piece was checked against grkongo.c:705-808 with no other
  cross-view access: 801D6660 and 801D69AC are empty, and the helpers (Ground_801C247C, splArcLengthPoint,
  Ground_801C4B50, Ground_801C5440, Ground_801C5630) do not touch `Ground.u`. After the fix, the audit's GC 0x14 row
  still lists `kongo2.xD8` ↔ `kongo.xD8`. Those flows are between pieces, which are different Ground objects: the rope
  (grKongo_801D5490 / _801D7134 / _801D77E0) and the barrel (grKongo_801D55D8 / _801D577C, where `kongo.xD8` and
  `kongo3.xD8` coincide natively).
- **The other Kongo rows:** not bugs. Each piece's init and update use the same views:
  - The barrel's s16 timers are `kongo2.xCC/xCE` in both grKongo_801D55D8 and _801D577C. The `kongo.xCC` readers
    are other pieces' float.
  - `kongo3.xE4` (barrel, f32 1.0) is never read. `kongo.xE4` is the rope piece's s16 timer
    (grKongo_801D5490 / 801D5340 / 801D7BBC).
  - grKongo_801D6074's `kongo2.xD0/xD4` are written and never read.
  - In the 801D651C piece, `kongo2.xC8 = 0` and `kongo.xCC = 0` land on the same native word, both 0. Only
    `kongo.xCC` is read.
  - grKongo_801D77E0 uses `kongo.xC4..xD8` only on the rope piece, which inits them as `kongo.*`.
- **Pikachu specialhi.x4 → speciallw.x4:** handled. ftPk_SpecialLw_Enter and ftPk_SpecialAirLw_Enter write
  `speciallw.x4 = 1` before any reader runs, and the Thunder's hit flag goes through `thunder_flag_set`, which picks
  the view by motion state.
- **ftCommon common.x14 / walk.fast_anim_frame / common.x4.z → yoshiegg.x14 / x10 / xC:** handled.
  - ftCo_800BBED4 (the Yoshi egg entry) writes `yoshiegg.x10`, `x14` and `xC` before installing the
    ftCo_800BBCC0 accessory callback that reads them.
  - ftKb_SpecialNYs_8010AC78 (Kirby's egg) writes both views explicitly and then re-sets `yoshiegg.x8/xC/x10/x14`
    and `scale` (its comment cites human_yoshi_jungle f978).
- **Captain ca.specialhi.vel.y → co.yoshiegg.x8:** not a flow. ftCo_800BBCC0 copies the whole view
  (`let ye = f.mv.co.yoshiegg`) but never uses `x8`. Since port/kongospline the audit counts only the leaves used
  through such a copy, and this word dropped from high to medium. The entry's `vel.y = 0` store lands in `yoshiegg.x0`'s high half and is overwritten by
  `yoshiegg.x0 = arg1` on the next line.
- **BigBlue, homerun/unk:** low in practice. These are tagged views whose writer mixes views on one base
  (grBigBlueRoute_8020CD20). homerun's pointer slots go through `ptr_slot_put` / `ptr_slot_get`, a deliberate
  pointer-slot shim.

## Rerun on rust-port 7a9885d87 (after fcda141a3 and refbreadth)

Nothing in `rust/melee_types` changed between 7bee5148f and 7a9885d87. refbreadth's build.rs change is in
`tools/mex-import` (the m-ex guest layout table), not the Rust types. So the native layouts are identical, the
probe still agrees with the model on 2039 records, and every count is unchanged except the Kongo barrel rate: its 3
high flows at GC 0x24 (`kongo` / `kongo2` → `kongo3.xE8`) are gone. Tier A went from 9 words to 8. There are no
new candidates.

## Rerun on port/kongospline (copy bindings, write ordering)

Code: rust-port 7a9885d87 plus the grKongo_801D6668 fix. Same probe, the same 2039 records, 0 size and 0 field
mismatches. The Kongo fix alone leaves every count as it was (the GC 0x14 word still has the other pieces' flows,
see above). The two scan changes:

| | before → after |
|---|---|
| direct accesses / handle accesses | 16,946 / 4,862 → 16,304 / 5,358 |
| copy bindings / uses through them / stores into copies dropped | - → 524 / 2,023 / 133 |
| reads dropped as read-after-write in the same function | - → 1,132 |
| flows dropped as dual writes | 18 → 17 |
| live split words: high / medium / low | 21 / 215 / 80 → 20 / 216 / 80 |
| live clobber words: high / medium / low | 20 / 249 / 104 → 19 / 250 / 104 |
| tier A (high + same name), split | 8 → 8 |

The only words that moved are Fighter_MotionVars GC 0x8 (split) and native 0x8 (clobber). Both go from high to medium:
ftCo_800BBCC0's `let ye = f.mv.co.yoshiegg` no longer reads `x0` / `x4` / `x8`, so Captain's `ca.specialhi.vel.y` no
longer reaches a reader. No high or tier-A row was added. Write ordering dropped 1,132 reads, but none of them was the
only reader on the far side of a live word, so the live counts did not move. The remaining high rows are the per-state
ones (entry in one function, reader in another), and only an inter-procedural ordering would remove them.

## The rest, summarised

- **Medium split words (215):** grBigBlue_GroundVars_x0 70, GroundVars 50, Item_ItemVars 30, Fighter_MotionVars 22,
  ftMasterHand_MotionVars 15, ItemSpecialAttributes 10, ftCommon_MotionVars 9, ECBSource_x4 4,
  Fighter_FighterVars 4, WaitStruct_u 1.
  - ftMasterHand `unk0.x34..x40` ↔ `fingerbeam.x34..x40` comes from the `native_unions.py` design (the item
    pointers moved past 0x88; the TUs NULL them where the C's int stores did).
  - ECBSource_x4 is a tagged union (fixed vs jobj ECB source, mpColl_SetECBSource_*).
  - Castle (castle11/castle3), Corneria (corneria2/corneria), Stadium (stadium/display), Inishie, Fourside
    (ufo/crane) and Pura sit here after the pointer/number demotion or because the two views are reached through
    different objects (grIzumi_801CBE64: `(*gp).u.izumi` against `(*GET_GROUND(plat)).u.izumi3`).
- **Low split words (80):** Item_ItemVars 46, Fighter_FighterVars 24, Fighter_MotionVars 6, GroundVars 4. These
  are per-kind pairs in unrelated TUs. They would only matter for a cross-kind write like the turnip's.
- **Clobber words:** 633 in total, 373 of them live (20 high). They mirror the splits: the same shifted views
  viewed from the native side.
- **Dead drift (210 split words):** at most one side is touched by the port: ft_80459B88_t_anon_2323 (127),
  PolymorphicDesc, HSD_TExp, CardCmd_x8, HSD_RObj_u and most of ItemSpecialAttributes.
- **Hand-written unions:** the three in melee_modes have no drift (`PackedS16x4`, also in gm_1798.rs, is generated
  and audited with the rest).

## Blind spots

- **Raw-offset pointer arithmetic:** `(gp as *mut u8).add(0xE8)`, `ptr_slot_put(gp, 0xCC, …)`, the `pairs` table in
  grKongo_801D77E0, memcpy/memset of a whole view, and `GcDecode` reads are not accesses to the audit.
  `addr_of_mut!` of a leaf is counted, but what is done through the pointer is not.
- **Casts to an unrelated record:** `&mut *(addr_of_mut!((*ip).xDD4_itemVar) as *mut SomeOtherVars)` counts only
  when the target is a distinctive view type. A TU-private overlay struct is not seen.
- **Which object:** no alias analysis. Two `(*gp)` in one function are taken to be one object. Different bases are
  not proven different (they can alias), so a same-object flow through two names reads as cross-object (medium).
- **Copies (since port/kongospline):** a by-value copy or shared borrow bound to a path (`let ye = f.mv.co.yoshiegg`)
  reads only the leaves used through the binding (`ye.x14`). A bare use (`f(ye)`) reads all of it, and a store through
  the copy is dropped. Still not followed: a copy passed to a function (it counts as a whole read), a copy of a copy,
  struct-update syntax, and `match` / `if let` bindings.
- **Write ordering (since port/kongospline):** inside one function, a read of a leaf is dropped when a plain `=` or
  `op=` store on the same base and leaf (or an enclosing path) came on an earlier line, in a block that is still
  open. Brace depth stands in for dominance. Not handled: a store before a `loop` / `while` whose body is read again
  after a later store (still counted, conservatively), early `return` / `break` paths, and stores to an array element
  (indices are normalised away, so those never cover a read). `op=` now counts as a read of the old value as well as
  a write; before, it was only a write. Across functions, a flow is still "some function writes A, some function
  reads B", so a state whose entry writes the word before its other callbacks read it is still reported (the
  per-state rows above).
- **Dual writes:** only exact writer-set inclusion is recognised. A dual write in a different function than the
  original write is not.
- **Handles:** a non-distinctive type (a view record that some non-union struct also embeds) is not tracked through
  handles. Helper fns are matched by name across all files, and closures and macros are not followed.
- **Unions with no holder (86, mostly `Anon_anon_*` TU-private ones):** these have no `.ufield.view` pattern and are
  seen only through handles.
- **GC model for the hand-written unions:** the 4-byte-pointer model disagrees with the GcLayout tables on 86
  generated records (bitfields, `#pragma pack`). It is used only for the three hand-written unions, which have no
  bitfields.
- **Hand-written records are keyed by name:** the two `C2RustUnnamed_1` (mnmainrule.rs, mnname.rs) collapse to
  one, and TU-local `pub type` aliases are not read. One union whose record uses mnitemsw.rs's `u8_0` is not laid
  out.
- **Long arrays:** arrays of pointer-holding records longer than 64 elements stay one leaf (4 visits).
- **Not scanned:** `melee_runtime`, `melee_engine` and the bin crates. The scope was the TU crates.
