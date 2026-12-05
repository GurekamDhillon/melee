# DOL referee: Rust functions checked against retail main.dol (2026-11-27, branch port/referee-mvp)

Vanilla Melee NTSC 1.02 only (no m-ex, mods, Akaneia, ACE). No disc bytes, instruction words, dumps or replays are in
this note or in git: main.dol is read at run time from the user's own checkout (`REFEREE_DOL`, never printed), and the
captures (engine values from replay runs) stay in the workspace `_build/referee-mvp/`.

The correctness reference of the Rust port is the retail `main.dol` (STATUS.md, "The C build is legacy"). The referee runs
the retail function itself in the Gekko-exact PowerPC interpreter of `tools/mex-import` on the inputs the engine's Rust
port saw on a real game state, and compares the return value and every byte the function wrote, bit for bit. This is
coverage-testing.md's phase C, done in-process with no Dolphin per call.

## 1. Interpreter trust check (`tools/mex-import/tests/gekko_trust.rs`, `dol_census.rs`)

**Scope.** `dol_census` decodes every symbols.txt function of the DOL (19,827 functions, 968,511 words) and counts each
decoded form. Outside the interpreter: 88 paired-single forms (opcode 4, plus psq_l/psq_st 56/60/61: 1,013 words, all in
the SDK PSMTX/PSVEC routines, THP video, `WriteMTXPS*` and one `fn_80166A8C`), OS/TRK SPRs and `mffs`/`mtfsf`
(`__OSSaveFPUContext`, `setjmp`), cache/sync ops. No game FP instruction sets Rc. That fixes the set the check covers.

**Method.** An independent model of Dolphin's interpreter written in the test from Dolphin's semantics
(Interpreter_Integer/FloatingPoint/LoadStore/Branch.cpp, Interpreter_FPUtils.h, Common/FloatUtils.cpp, read in
`_build/dolphin-oracle/src`): its own decoder, the NI_* NaN rules (frA, then frB, then frC; default NaN positive),
Force25Bit with the denormal case, ForceSingle (NI = 0), ConvertToSingle/ConvertToDouble for stfs/lfs, the fres/frsqrte
tables, fctiw/fctiwz with Dolphin's -0 bit, FPCC compares, XER masking, the bc/bclr/bcctr rules. Its fused multiply-add is
an exact software fma on integer mantissas (not the host `mul_add`, which the interpreter uses), so the host fma is checked
too. Each of 162 instruction forms (every form the census lists, every Rc variant) gets fuzzed operands with the corner
classes weighted in: +-0, double and single-range denormals, quiet/signalling NaNs with payloads, infinities, the single
overflow edge, Force25 rounding-bit ties, fctiw range edges (+-2^31, +-0.5, ...), shift amounts 0..129, INT_MIN/-1, x/0,
r0 as an operand, aliasing registers, random CR/CTR/LR. Assumed FPSCR: RN = 0, NI = 0, no exception enables.

**Disagreements found** (20,000 sets per form, before the fixes), all fixed in Gekko mode only (`Machine::new_gekko`,
used by the referee and the m-ex guest; the plain mode stays gw_ppc.c op for op for tests/ppc_oracle.rs):

| form | interpreter did | Dolphin |
|---|---|---|
| addic / addic. | Rc taken from bit 0 of the immediate (gw_ppc.c's bug, mirrored by the decoder): `addic` with an odd immediate wrote CR0, `addic.` with an even one did not | addic. is opcode 13 |
| subfic, addic | rA = r0 read as 0 | the register's value |
| slw, srw | amount masked to 5 bits | bit 5 shifts everything out (as notes/semantics.md already has for melee_core) |
| divw | x/0 -> 0, INT_MIN/-1 -> INT_MIN | -1 for a negative dividend, else 0 |
| fadd/fsub/fmul/fdiv(s), fmadd/fmsub(s) | x86's NaN choice and its negative default NaN; fmsub negated frB's NaN | NaN of frA, frB, frC in that order, quieted; default NaN 7FF8... |
| fnmadd/fnmsub(s) | negated a NaN result | a NaN is not negated |
| fmuls/fmadds... frC | Force25 without the denormal branch (melee_core::fp::force25) | a denormal frC is normalised before rounding |
| fres | result rounded to single (truncating a NaN payload) | stored as computed |
| fsel | NaN frA selected frC | selects frB |
| fabs, fnabs | arithmetic compare (fabs(-0) = -0, NaN sign kept) | sign-bit operations |
| fctiw, fctiwz | a zero result of a negative operand had bit 32 clear | set (Dolphin's hardware-tested rule) |
| fcmpu, fcmpo | NaN gave CR field = XER.SO | FU (1); SO not involved |
| lfs | host float->double (quiets a signalling NaN) | exact bit conversion |
| stfs | host double->float, rounding | truncating ConvertToSingle; doubles in the single denormal range shifted |
| bclr, bcctr | target used as is | target & ~3 |
| mtxer | all 32 bits kept | SO, OV, CA, byte count and compare byte only |
| dcbz | effective address used as is | aligned down to 32 bytes |

Kept on purpose (listed as known in the test): **addme / subfme carry**. Dolphin's interpreter computes it as
`Helper_Carry(a, carry - 1)`, which gives CA = 0 when CA was 1; the architecture and Dolphin's JIT (host adc/sbb, what
played the online replays) give CA = 1. The interpreter keeps the architected carry. Neither form is used by the game's
gameplay code (census: no addme/subfme in the DOL at all).

The model had two bugs of its own on the way (subfc's carry, frsqrte's exponent halving), found by the disagreements and
fixed in the model against Dolphin's source.

**Result after the fixes:** 162 forms x 2,000,000 operand sets = 324,000,000 sets, **0 disagreements** outside the kept
addme/subfme carry (REFEREE_FUZZ=2000000, see the run line in section 6). Default `cargo test` runs 20,000 per form (~11 s).

**m-ex guest.** `mex_guest.rs` runs the same Gekko machine, unchanged. Its results change only in the corner cases of the
table (NaN propagation, a shift by 32..63, x/0, r0 in addic/subfic, addic Rc, stfs of an over-precise double, denormal
frC): every one of them was wrong before (it did not match Dolphin). Not re-run on m-ex mods here (vanilla scope).

`tests/ppc_oracle.rs` (plain mode vs gw_ppc.c) fails 4 of 6,000 cases both before and after this branch (checked by
building the unmodified interp.rs): pre-existing, not touched.

### 1.1 Paired singles (2026-11-27, port/slipcodes)

Gekko mode now runs opcode 4 and psq_l/psq_lu/psq_st/psq_stu (56, 57, 60, 61) and psq_lx/stx/lux/stux, as Dolphin's
Interpreter_Paired.cpp / Interpreter_LoadStorePaired.cpp have them: `Cpu::ps1` (each FPR's second slot, raw double bits)
and `Cpu::gqr` (GQR0..7). Every single-precision scalar op (lfs, the `s` arithmetic forms, fres, frsp) now also writes
ps1 (Dolphin's `Fill`), the double ones only ps0 (`SetPS0`); ps0 results are unchanged. ps_* arithmetic: NI_* NaN rules
and Force25Bit frC as the scalar forms, both results rounded to single; ps_res stored as computed, ps_rsqrte rounded to
single; ps_sel / merges / moves bit-exact. psq: GQR type 0 float (ConvertToDouble on load, **ConvertToSingleFTZ** on
store: a value below the single normal range stores as a signed zero, unlike stfs), 4/5/6/7 u8/u16/s8/s16 with the
dequantize/quantize scale tables, clamp then truncate; W = 1 loads ps1 = 1.0. Rc = 1 paired forms and the invalid GQR
types 1..3 decode / run as faults (no FPSCR is kept; the game has neither). The plain (gw_ppc.c) machine still faults on
all of them, and `Op::executable()` stays false for them (m-ex translation unchanged); the referee counts with
`gekko_executable()`.

Trust test (`tests/gekko_trust.rs`, extended): the Dolphin model got its own ps1 / GQR state and an opcode-4 executor
written from the Dolphin source (not from the interpreter), ps1 Fill/SetPS0 for the scalar forms, and 37 new forms (17
A-form, 12 X-form, 8 psq) with random ps1 values (single-valued half the time, related pairs), random valid GQRs (GQR0 =
0 half the time). Run: default 20,000 sets per form, **199 forms (162 + 37), 3,980,000 sets, 0 disagreements** outside
the kept addme/subfme carry (the scalar forms, now also compared on ps1, included). Not run at 2,000,000 per form in this
round. Census after the change: 1,767 Ps + 1 PsCmp + 1,013 Psq words decode as paired ops (PSMTX*/PSVEC*, THP, WriteMTXPS*, fn_80166A8C); dcbz_l (one word,
`__LCEnable`) stays Bad. The referee starts every run with the game's GQRs (`boot_gqr`: GQR2..5 = 0x00040004..0x00070007,
as `main`'s inlined OSInitFastCast sets them; GQR0 = 0).

## 2. The referee harness

| piece | where |
|---|---|
| DOL + symbols | `tools/mex-import/src/dol.rs` (header parse, `symbols.txt`, `Dol::find`: `$REFEREE_DOL`, else `orig/` of this checkout or the workspace's main `melee/`) |
| retail runner | `tools/mex-import/src/referee.rs` (`Referee::check`) |
| CLI | `mex-import referee --capture F[,F..] [--fns a,b] [--out DIR] [--cov-in C --cov-out C]`, `mex-import referee-plan --fns a,b` |
| capture | `rust/melee_core/src/referee.rs` (`referee_hook!`, feature `referee`; `melee --features referee`) |

**Guest memory.** Every DOL section at its retail address, read-only, kinds named from symbols.txt (text, constants,
.data/.sdata, .bss/.sbss as zeros). r2 = `_SDA2_BASE_` 0x804DF9E0, r13 = `_SDA_BASE_` 0x804DB6A0, so .sdata2 constants load
as the game loads them. At setup the DOL's static initialisers (`_ctors`, as `__init_cpp` runs them at boot) run once
with .data/.bss writable: MSL's `__sinit_trigf_c` fills `__four_over_pi_m1`, which sinf/cosf read (without it the first run
had 209 false sinf/cosf mismatches). A stack (0x81700000) and one region per group of the call's pointer arguments
(native addresses grouped by overlap, so aliasing such as `lbVector_Diff(a, b, a)` stays aliasing).

**A run.** Integer and pointer arguments go to r3.. in order, floats to f1.., LR = 0 (returning there ends the run). Code
is fetched from the text only; every callee inside the text is interpreted too (the retail tree, not the Rust one), and the
report names them; a call out of the text faults. A store outside the stack and the argument regions ends the run as "not a
leaf of the checked class" (not compared); a read of .data/.sdata/.bss/.sbss is listed per function ("mutable globals":
image values after the static initialisers, not the engine's). Budget 2,000,000 instructions.

**Compare.** Return value (r3, f1 as a single, or the returned pointer mapped back to the argument it names) and every
32-bit word of every argument group, bit-exact; a mismatch names the argument, the offset, both values and the frame.
Negative control: flipping one bit of a captured output or return value is reported as a mismatch (checked).

**Capture.** `referee_hook!(name, [P(ptr, bytes), I(int), F(float)...], v|i|f|p, call)` at the top of a Rust function
records the inputs (the bytes of every pointed-to f32 record before the call), calls the function itself (the nested entry
is not captured, nor are hooked callees of a captured call), then the bytes after and the return. Env:
`MELEE_REFEREE_OUT=<file>`, `MELEE_REFEREE_FNS=a,b`, `MELEE_REFEREE_MAX` (calls kept per function, default 400),
`MELEE_REFEREE_EVERY`. Without the feature the macro expands to nothing (normal builds unchanged). Captured replays still
match the console frame for frame (slpcheck "match" on all five below), so capturing does not disturb the run.

Hooked (30): lbVector_Normalize, NormalizeXY, Add, Add_xy, Sub, Diff, Angle, AngleXY, RotateAboutUnitAxis, Rotate,
Mirror, CosAngle, Lerp, 8000DE38, EulerAnglesFromONB, ApplyEulerRotation, sqrtf_accurate, CreateEulerMatrix, 8000E838;
atan2f, acosf, asinf, atanf, sinf, cosf; lbColl_80005C44, 80005EBC, 80005FC0, 80006094, 800067F8 (the capsule
distance / closest-point math of hit detection). Chosen with `referee-plan`: inputs are registers plus f32 records, and
the retail callee tree is pure and has no paired singles. Not hookable yet in this class: lbVector_CrossprodNormalized and
EulerAnglesFromPartialONB (retail calls PSVECCrossProduct, paired singles), lbColl_800077A0 / 80006E58 (PSMTXMultVec,
PSVECNormalize, PSMTXCopy).

## 3. Retail branch coverage

Every conditional branch (BO not "always") the interpreter executes is counted by outcome (taken / not taken). Per
checked function the report gives its own body's outcomes hit / total and its interpreted callees' outcomes;
`uncovered.tsv` lists each missing (address, outcome); `--cov-out` writes the cumulative counts and `--cov-in` reads them
back, so a run reports the outcomes it adds. "Done" for a function = every reachable outcome hit with 0 mismatches.

## 4. Numbers (5 online replays of the hero set, fast build)

Replays: Game_20251031T213013, 20260411T224941, 20260613T000702, 20260801T234358, 20260912T233947 (all `slpcheck`
"match" with capture on). Up to 2,000 calls kept per function per replay. 18 of the 30 hooked functions were reached.

| function | calls compared | mismatches | own outcomes | callee outcomes (interpreted) |
|---|---|---|---|---|
| lbVector_Normalize | 10,000 | 0 | 2/4 | - |
| lbVector_Add | 10,000 | 0 | 0/0 | - |
| lbVector_Sub | 536 | 0 | 0/0 | - |
| lbVector_Diff | 10,000 | 0 | 0/0 | - |
| lbVector_Angle | 5,343 | 0 | 6/10 | 26/28 (acosf, atanf) |
| lbVector_AngleXY | 1,555 | 0 | 5/10 | 26/28 (acosf, atanf) |
| lbVector_Rotate | 10,000 | 0 | 9/18 | - |
| lbVector_RotateAboutUnitAxis | 10,000 | 0 | 8/14 | - |
| lbVector_CreateEulerMatrix | 2,065 | 0 | 14/24 | - |
| lbVector_EulerAnglesFromONB | 268 | 0 | 2/6 | 33/40 (atan2f, asinf, lb_sqrtf, atanf) |
| lbColl_80005EBC | 5,538 | 0 | 4/4 | - |
| lbColl_80006094 | 156 | 0 | 40/102 | - |
| atan2f | 10,000 | 0 | 9/12 | 23/24 (atanf) |
| acosf | 10,000 | 0 | 3/4 | 23/24 (atanf) |
| asinf | 1,972 | 0 | 0/0 | 24/28 (lb_sqrtf, atanf) |
| atanf | 10,000 | 0 | 23/24 | - |
| sinf | 10,000 | 0 | 6/6 | (fabsf) |
| cosf | 10,000 | 0 | 6/6 | (fabsf) |
| **total** | **117,433** | **0** | 137/244 (+ "done": lbColl_80005EBC, sinf, cosf) | |

Not reached by these replays: lbVector_NormalizeXY, Add_xy, Mirror, CosAngle, Lerp, 8000DE38, ApplyEulerRotation,
sqrtf_accurate, 8000E838, lbColl_80005C44, 80005FC0, 800067F8 (some are reached only nested inside a captured call).
108 outcomes uncovered (62 of them in lbColl_80006094); "done" functions: lbColl_80005EBC, sinf, cosf (all outcomes, 0
mismatches), and the branch-free lbVector_Add/Sub/Diff. Referee time for the 117k calls: under 1 s.

**Mismatches: none.** The engine's Rust port of these 18 functions gave the retail result bit for bit on every compared
call.

## 5. Picking replays that reach code (layers 2 and 3; layer 1 not run in this round)

1. Server-side search (Lunar Melee filters: matchup, stage, characters) chooses what to download:
   `tools/rust-port/slp/lunar_fetch.py` (polite: searches under the rate limit, one bulk job per batch, back-off, no player
   names, git-ignored dirs). Not run in this round.
2. `tools/rust-port/referee/slpscan.py EXPR FILES|DIRS [--list]`: a local scan of the Post-Frame records (action, state
   frame, last attack landed, last hit by, percent change, position, ...) with a Python predicate per fighter and frame
   (`a`, the other port `o`, the previous frame `pa`), e.g. Zelda f-tilt connecting on a running Link:
   `"a.char==0x13 and a.last_attack==9 and pa and pa.last_attack!=9 and o and o.action==0x15"`. ~0.12 s a file
   (428 files in 50 s). Prints matching files and frames; `--list` feeds layer 3.
3. `tools/rust-port/referee/pick.py --melee <capture build> --mex <mex-import> --fns ... --work DIR REPLAYS`: per replay, the
   capture run (`slpcheck`, hidden, no input, adapter ignored, volume 3, below-normal) then the referee with
   `--cov-in/--cov-out`; a replay is kept only if it adds retail branch outcomes of the functions under check. The five
   replays above went through it: +88, +4, +14, +23, +8 outcomes, all kept.

The exact "what the target code saw" hook is the capture itself (the function's inputs at the call); the uncovered list of
section 3 is the target list.

## 6. How to run

```
# step 1 (light):
REFEREE_FUZZ=2000000 bash tools/rust-port/cargo_fast.sh test --profile fast -p mex_import --test gekko_trust -- --nocapture --test-threads 1
bash tools/rust-port/cargo_fast.sh test --profile fast -p mex_import --test dol_census -- --nocapture
# capture build (heavy):
bash tools/rust-port/cargo_fast.sh build --profile fast -p melee -p mex_import --features melee/referee
# one replay:
MELEE_REFEREE_OUT=_build/referee-mvp/cap.txt melee slpcheck --slp R.slp --full
mex-import referee --capture _build/referee-mvp/cap.txt --out _build/referee-mvp/report
# or the picker over many: python tools/rust-port/referee/pick.py --melee ... --mex ... --fns ... --work DIR R1.slp R2.slp ...
```
`REFEREE_TRACE=1` prints every retail instruction of a referee run (debugging the referee).

## 7. Limits

- Records: f32 records behind pointers only (Vec, Mtx, f32 out-params); native records with pointers (Fighter, Item,
  HSD_GObj, HitCapsule) need the in-process mode (next steps). So the audit's suspects (pub/port/dol-audit) are not
  reachable yet: ftCo_8008E9D0 / ftCo_8008DA4C, ftColl_8007A06C, ftCo_800A229C (Fighter / gobj records, many callees),
  grCorneria_801E08CC / 801E0A74, mpLib_80055E9C (stage gobjs, globals, HSD callees), HSD_MtxInverse / InverseConcat /
  InverseTranspose (Mtx-only arguments, but their retail tree calls PSMTXCopy / PSMTXIdentity: paired singles).
  Verdict for all: **unchecked** in this round.
- Paired singles are not in the interpreter: PSMTX*/PSVEC* callers are excluded.
- Mutable globals read by a checked function come from the boot image (after the static initialisers), not from the
  engine's state at the call; listed per function (here only MSL constants filled by `__sinit_trigf_c`, and
  `MSL_TrigF_80400774`, an initialised .data float).
- Rust writes outside the captured records are not seen; retail writes outside them end the run (counted, not compared).
- FPSCR assumed RN = 0, NI = 0.
- Slippi netplay codes (owner's step after this one): the 29 [affects-gameplay] injections of `list_netplay.json`
  (ssbm-asm d0ce23a) hook fighter, stage and player-init functions (UCF x8, NeutralSpawn, FreezeGlitchFix, Init Stage /
  Player Data, Castle wind, Kongo log, BrawlOffscreenDamage, FreezeDeadUpFallPhysics x3, FD DesyncProofBGTransformations,
  Stadium x4, WhispyBlowDirFix, NanaDeterminism, PSCameraIndependentMonitor, PreventWobbling x3). None is inside a function
  this harness can check yet, so applying them to the guest image is not built in this round: **all 29 unchecked**.

## 8. Next steps

1. Paired singles in Gekko mode (ps_* + psq_l/psq_st with GQR 0, Dolphin semantics, the same trust test): unlocks
   PSMTX/PSVEC, HSD_Mtx*, lbColl_800077A0 / 80006E58, lbVector_CrossprodNormalized.
2. (Built 2026-11-27, section 10.) In-process mode for native records: snapshot the records a call touches, run retail on the live objects through
   `remap::GuestSpace` (handles for pointers), restore, run Rust, compare field by field through the GC tables; plus a
   sync table of engine globals (p_ftCommonData etc., as mex_guest's `sync_globals`). That reaches ftCommon physics,
   ftColl, mpLib and the dol-audit suspects.
3. Slippi codes: apply the netplay list (04 writes, C2 hooks: a branch from the hooked address to the inserted block,
   which branches back; per Dolphin's GeckoCode.cpp) to the guest image, then gate against `slippi_np::online_codes`.
4. Use `uncovered.tsv` + slpscan + a small Lunar bulk job to find replays for the 108 missing outcomes.

## 9. Slippi codes on the guest image (2026-11-27, port/slipcodes; next-steps item 3, first half)

`tools/mex-import/src/gecko.rs`: a Dolphin game INI's enabled codes (`parse_ini`: `[Gecko_Enabled]` names, `[Gecko]`
bodies) applied to the DOL image (`apply`) as the Gecko handler does at boot: 00/02/04 writes, 06 strings, C2 inserts
(block copied to a new text section at 0x81600000, hook word = `b block`, block's last word = `b hook+4`; a hook
inserted twice keeps the later block). C0 / 08 / po-relative / conditional types are listed, not applied. Code bytes
are read at run time from the local ssbm-asm checkout; nothing is committed. `Referee::new(dol, syms)` takes the
patched image as it takes the plain one.

`tests/gecko_apply.rs` (local; skips without main.dol or ssbm-asm): Slippi's `Output/Netplay/GALE01r2.ini` at d0ce23a,
6 enabled groups (Required General / Recording / Online, Recommended Normal Lag Reduction / Apply Delay / Lagless FoD):
86 writes, 198 inserts, 0 skipped types, 5 writes outside the DOL sections (0x80452F54..64, in .bss: not applied, the
referee's .bss starts zero), 1 hook inserted twice (0x8016EA30, gm_Scene_Vs_OnExit). Every insert's hook branch and
return branch check out; all 29 [affects-gameplay] hooks are patched. 275 words inside the blocks do not decode (the
`blrl` data tables and strings Slippi's asm keeps inline).

Not done: running the patched functions against the engine. Every [affects-gameplay] hook sits in a function that takes
Fighter / Ground / gobj records or reads engine globals (ftCo_Turn_IASA, Fighter_procInput, grStadium_801D4548, ...),
which needs the native-records mode (section 8 item 2), not built in this round. Per-code verdicts: slippi-codes.md.


## 10. Native-records mode (2026-11-27, port/livereferee; next-steps item 2)

`rust/melee_engine/src/live_referee.rs`, feature `referee` (`melee --features referee`), on with
`MELEE_REFEREE_NATIVE=<report>`. A Rust function with `melee_core::referee_native!(name, [R(gobj, "HSD_GObj"), I(..),
F(..), P(mtx, 48)], v|i|f, call)` is checked inside the running match (slpcheck). Before the Rust call, the retail
function of the same name runs in the Gekko interpreter on the engine's live records. Then the Rust function runs and the
two are compared. In normal builds the macros expand to nothing.

**Guest image.** main.dol plus a Gecko list, applied the way Dolphin's handler applies it (`gecko::apply`). The default
list is the replay's own; `MELEE_REFEREE_GECKO=ini:<path>` takes a Dolphin INI (Slippi's netplay list), and `none`
gives vanilla. The boot initialisers run once on the image with .data/.bss writable: the static ctors (MSL's trig
tables) and `JObjInfoInit` (hsdJObj's methods). The bytes they write can then be read as constants.

**Records** are reached through `remap::GuestSpace`. The arguments get handles. Every pointer the retail code follows
registers the native object it names:
- gobj user_data by class: Fighter, Item, Ground;
- hsd_obj: the root JObj;
- native callbacks: by their retail address;
- the native hsdJObj: the retail one.

**Sync table.** Engine globals at their retail addresses, rebuilt before each check:
- Native records in place: player_slots (`_StaticPlayer`[6]), stage_info, StartMeleeRules (0x8046DB68).
- Native words, journaled: the RNG seed (0x804D5F90, the engine's current seed word) and the mpLib / mpColl scalar
  statics.
- Raw bytes in place: the 64 flags of Ground_804D6950.
- Read-only guest words: HSD_RandSeedPtr, and the record pointers p_ftCommonData, Fighter_804D64FC, it_804D6D28,
  mpLib_804D64B4, groundCollVtx/Line/Joint, jointListStart/End and Big Blue's yakumono_param.
- Read-only guest tables: ftPartsTable, HSD_GObjPLinkHead.
- Read-only, built from replay data:
  - the HSD pad queue (HSD_PadLibData plus the PADStatus ring at 0x8046B108), made from the replay's raw sticks; the
    UCF 0.7x/0.8 codes read it;
  - UCF 0.84's pad buffer: the engine's ftUcf_Pad, placed in the block of C2 8006B460.

**Compare.** `GuestSpace.journal` records every host byte that a store changes. After the retail run, the journal gives
what retail wrote, and it is then undone in reverse order. The Rust function then runs, and these are compared:
- the return value;
- every byte retail wrote;
- every byte Rust changed in an object retail reached, where retail did not write that byte;
- at a boundary callee (default `Fighter_ChangeMotionState`; set with `MELEE_REFEREE_BOUNDARY=a,b`), the call itself
  and its arguments. Retail's run ends at the callee's entry; Rust's state is taken at its own `referee_boundary!`.

**Not checkable.** Counted per function with the address and symbol; never counted as a pass:
- a read of .bss;
- a read of a .data object that is neither compiler-constant (@NNN, strings, words holding code addresses,
  `CONST_DATA`) nor written by the boot initialisers;
- a store to the image or to a read-only copy;
- an unmapped address, or a field with no native counterpart;
- an unsupported instruction, or running out of budget.

OS interrupt masking is stubbed, since it touches no game state. `MELEE_REFEREE_NATIVE_CALLEES=HSD_Randi,HSD_Randf` runs
those two as the engine's functions, with their seed writes journaled.

**Tools.**
- `MELEE_REFEREE_FNS`; `_MAX` (checks per function, default 2000); `_FROM` / `_TO` (frame window; referee frames are
  slippi + 123).
- `_LOG` prints one line per check.
- `_TRACE=<frame>` prints every retail instruction on that frame.
- `_NEGCTL` flips one retail byte (negative control). On the Fox replay it gave 143/168 mismatches: every call in which
  retail wrote a byte.

**Report lines.**
- `S`: one line per function: calls, compared, match, mismatch, notcheck, and own retail branch outcomes hit/total.
- `B`: boundary.
- `N`: not-checkable reasons.
- `M`: mismatches.
- `D`: .data read as constant.
- `G`: Gecko-area loads.
- `C`: per-branch counts.

**Hooked functions** (about 60):
- 25 ftCommon state functions: the Wait / Walk / Dash / Run / Squat / Turn / Fall / Landing / Guard / GuardOn IASAs,
  their Phys / Anim, Damage_OnEveryHitlag, DamageFall_IASA, 8008EC90, 80093240, 80099894, 8009A080, SquatRv_CheckInput,
  Jump_CheckInput;
- the Bob-omb's 24 state callbacks;
- lbColl_8000805C and lbColl_80007ECC (hurtbox bone positions plus the capsule test);
- HSD_JObjSetupMatrixSub and HSD_JObjMakeMatrix (the jobj fast_matrix path);
- grBigBlue_801EA05C and grBigBlue_801EBAF8;
- the functions Slippi's gameplay codes hook (slippi-codes.md section 7).

### 10.1 Numbers (fast build, `slpcheck --full`, headless; literal report output)

| run | functions | calls compared | mismatches | not checkable |
|---|---|---|---|---|
| lunar2 Peach ditto ...f1243f34 (its own 0.84 list), all hooks | 34 | 13,736 | 0 | 406 |
| six hero online replays, Slippi netplay INI (d0ce23a) | 39 | about 103,000 | 6 (5 DeadUpFall, 1 Walk) | about 87,000 (mostly camera .bss, stage, audio) |
| lunar2 Fox ditto ...f1239a6e (its own 0.8 list), Turn_IASA only, before / after fix 1 | 1 | 168 / 276 | 1 / 0 | 0 |

Every mismatch:

1. **Fox Turn_IASA**, frame 3918 (slippi 3795, the replay's hard desync). Retail, with the replay's UCF 0.8 dashback
   insert, sets fp+0x2340 = 1 and facing -1. The engine's 0.73 rule did neither. The engine was wrong. **Fixed in
   de86fec54.**
2. **ftCo_DeadUpFall_Phys** with the netplay list (FreezeDeadUpFallPhysics UpdateFallVelocity), hero
   Game_20260321T214020, frames 9994-9996. fp+0x2348 was 1 ULP over (0x3F4CCCCD against retail's 0x3F4CCCCC): the code
   stores a double with stfs, which truncates. **Fixed in f6a7f2166**; 94/94 calls match after the fix.
3. **ftCo_Walk_IASA**, hero Game_20251114T234228, frame 10526 (Samus). Retail calls ChangeMotionState(0x35) where Rust
   calls (0xD4). The trace shows retail's fn_800D952C reading fp->u.ss.x223C as non-null. This is a **referee
   artifact**, not an engine bug: Fighter_FighterVars is mapped as native 32-bit words at GC offsets, but Samus's
   variant has an 8-byte pointer at that place natively. The replay matches the console.

Earlier mismatches removed by sync fixes, not engine bugs:
- the Fall_IASA airdodge velocity, which came from sinf/cosf reading zeroed trig tables before the ctors ran;
- 0.84 Turn_IASA, before the pad buffer was synced;
- a wrong player_slots record name.

### 10.2 Hard-desync suspects

**(a) Bob-omb one frame early** (lunar2 ...f1243f34, slippi 3049-3053).

In the window, retail agrees with the engine on:
- all 42 lbColl_8000805C calls (item hitbox against fighter hurtbox: lb_8000B1CC bone positions from the hurtbox
  joints' matrices, then the capsule test);
- every compared HSD_JObjSetupMatrixSub call (1,354 in the window; 1,717 of the first 2,000 of the replay);
- the bomb's Anim / Phys callbacks.

So on the engine's state, neither the hurtbox math, nor the jobj fast_matrix path, nor the hit test disagrees with
retail.

Not checkable here:
- the thrown state's Coll (itBombhei_UnkMotion10_Coll). It stores into ECBSource's union, which is laid out natively as
  its first member, and that member holds pointers;
- 270 of the window's SetupMatrixSub calls: joints whose class method has no retail address (not hsdJObj).

Remaining candidates:
- the inputs to the bone matrices (the animation interpolation that feeds the joints' TRS);
- the thrown state's collision;
- the unchecked joints.

No fix.

**(b) Big Blue.** Only the drift case (3.19.1 ...72a57258) was run, and grBigBlue_801EA05C / 801EBAF8 are not
checkable yet:
- 801EA05C reaches Ground_804D6954 and other Ground .sbss statics through Ground_UpdateMapColl;
- 801EBAF8 hits a null at +0x44, even after yakumono_param was mapped.

The jump cases (...daec8, ...12d593) were not run. No verdict.

**(c) Yoshi's Story respawn slot** (hero Game_20251114T233428): not run. fn_8016758C / fn_80167638 work on gm's
`controller` block (0x8046B6A0); a sync entry for VsSceneState is needed first.

### 10.4 Regression set before and after the fixes (1556 replays, `hard_desync_sweep.sh`, JOBS 3-4)

`exe-base` is rust-port before de86fec54; `exe-after` has both fixes. Columns: `slpcheck` status and
`hard_desync.py`'s `first_hard` verdict. Only a frame number in `first_hard` is a real hard desync (Slippi would have
ended the game). `old` (below Slippi 3.0, or no end-of-frame state), `gap` (frames missing) and `error` (unreadable
raw block) are scorer markers, not desyncs.

| set | status | first_hard | before | after |
|---|---|---|---|---|
| ext | match | none | 125 | 125 |
| gang | match / diverged | old | 60 / 132 | 60 / 132 |
| gang | match / diverged | error | 14 / 1 | 14 / 1 |
| hero | match | none | 420 | 420 |
| hero | match / diverged | error | 6 / 1 | 6 / 1 |
| hero | diverged | real hard | 1 | 1 |
| lunar | match / diverged | none | 119 / 2 | 119 / 2 |
| lunar | diverged | gap | 1 | 1 |
| lunar2 | match / diverged | none | 457 / 83 | 467 / 74 |
| lunar2 | diverged | gap | 1 | 1 |
| lunar2 | diverged | real hard | 3 | 2 |
| v320 | match | none | 128 | 128 |
| v320 | diverged | real hard | 2 | 2 |

Totals: match 1329 -> 1339, diverged 227 -> 217. Real hard desyncs 6 -> 5. The other 216 rows with a non-empty
`first_hard` before (192 `old`, 22 `error`, 2 `gap`) are scorer markers, so "rows with first_hard set" is not a
hard-desync count; count only numeric `first_hard`.

Moved: 10 replays, all lunar2, all carrying the UCF 0.8 `DB.asm` insert (26 such replays in the set), all
diverged -> match, including Fox ...f1239a6e (real hard at 3800 -> matches its 8796 frames). Nothing else moved
in any column. Of the 26 UCF 0.8 replays, 23 now match; 3 still diverge (lunar mewtwo/...1245f0c at 8965, lunar2
6ab9717e...ba55 at 6045, ...baeb at 4040), cause not looked at. Fix 2 (DeadUpFall stfs) moved no replay in this set; its proof is the
referee's 94/94 calls (10.1).

Tiers (regress-set.md, "Replay tiers"): the 192 `old` rows (all gang, pre-3.0) are tier 2, pinned; they are not
open bugs. Tier-1 hard rows after port/hardfix (e44ef86cf): 4, of which Yoshi's Story hero Game_20251114T233428 is a
recording artifact (retail Dolphin reproduces the engine) and 3 are Big Blue (open).

### 10.3 Limits and next steps

- (2026-11-28: the Fighter unions, dat_attrs, the camera, Fighter_804D653C, the audio driver, the gm scene block and
  mpIsland are done; see 10.5. Item_ItemVars is still on the word mapping.)
- **Per-kind unions** (Fighter_FighterVars / MotionVars / ItemVars, ECBSource_x4): the word mapping is right only for
  members without pointers. Next step: a union-member hook in remap that picks the variant record by the owner's kind or
  tag.
- **Unsynced globals** cause most not-checkable checks:
  - the camera (0x80452C68, 0x80452F24);
  - Fighter_804D653C;
  - the audio driver;
  - ftData_SpecialS (.data read through the kind table);
  - Fighter.dat_attrs (a void*: needs the kind's attribute record);
  - the gm scene block;
  - Ground's .sbss.
- Rust-only writes are seen only in objects that retail reached.
- Writes after a boundary are not compared.

### 10.5 Coverage breadth (2026-11-28, port/refbreadth)

Six steps, each measured on the same 52 tier-1 replays (the first 52 rows of the covmap subset), `agg.py` as in
coverage-map.md. Full table: coverage-map.md section 7.

**What the referee does now that it did not before**

- **Leaf hooks (`referee_leaf!`).** The math leaves are now live hooks, generated from
  `tools/rust-port/referee/leaf_hooks.tsv` by `gen_leaf_hooks.py`:
  - PSMTX*, the MSL trig, lbVector_* and lbColl_8000xxxx;
  - `--check` reports drift between the list and the code;
  - every name is checked against symbols.txt;
  - without the feature the hooks compile to nothing.

  A value function (Mtx, Vec3 or f32 by value) goes through `melee_runtime::referee_leaf`. That module copies the
  arguments into guest-visible buffers, and a thread-local guard stops the check from recursing.
- **`MELEE_REFEREE_SPREAD=n`.** Spreads the checks over a whole replay instead of the first N calls. Past the first
  n calls, a call is taken when k is a multiple of 2^floor(log2(k/n)).
- **Animation core.** HSD_JObjAnimAll, HSD_AObjInterpretAnim and HSD_FObjInterpretAnimAll (JObjUpdateFunc
  callback) are now hooked.
  - The FObj key streams reachable from the arguments map as raw bytes starting at 0x86000000.
  - Overlapping streams are merged into one region. Separate regions broke the parser's pointer compares and gave
    97 false FObjInterpretAnimAll mismatches.
  - The parser reads before it tests the end of a stream, so each region gets 0x40 bytes of slack.
- **Camera and scene.** cobj.c `current` (0x804D765C) and gm's `state_machine` (0x80479D30) are synced, read-only.
- **Per-kind views.**
  - Fighter.dat_attrs and dat_attrs_backup are typed per kind, from each kind's `PUSH_ATTRS`.
  - FighterVars and MotionVars use a host member pick (`Layouts::union_pick` in `locate_at`):
    - pointer fields map as pointers;
    - a kind's own vars go through the member record, because the native layout shifts 4 bytes after every
      pointer;
    - byte and halfword accesses to ftCommon_MotionVars map as u8 / u16 fields;
    - everything else stays on the word mapping. The m-ex guest sets no pick, so its behaviour is unchanged.
- **Colour-overlay scripts.** ColorOverlay_x8_t data maps as raw bytes at its own low address inside the archive
  image, through the `GuestSpace::raw_pointee` hook.
- **Untyped pointer fields.** `mex-import/build.rs` now puts fields declared as
  `v.f = d.ptr::<c_void>(..) as *mut T` into the native layout (11 fields). Before, a guest load there read
  padding (0).
- **Sound.**
  - HSD_Audio*, lbAudioAx_* and the void crowdsfx calls run as no-ops inside a checked tree.
  - `MELEE_REFEREE_AUDIO=1` interprets them instead.
  - gCrowdConfig is synced.
- **Character callbacks.** Every MotionState callback with a retail symbol is wrapped in
  `referee_native!(name, [R(gobj, "HSD_GObj")], v, ..)` in `melee_link/src/retail_ms.rs`. The wrapping is done by
  `gen_retail_ms.py --referee-only` (6,268 callbacks):
  - callbacks already hooked in source are skipped;
  - so are callbacks with no retail .text symbol;
  - the wrappers are behind melee_link's `referee` feature, which `melee/referee` enables.
- **Map collision.**
  - groundCollVtx, groundCollLine and groundCollJoint each get one guest span sized by MapCollData's counts
    (`GuestSpace::add_native_array`).
  - Every joint is registered at base + k × size, so `joint - groundCollJoint` gives the index.
  - mpIsland_80458E88 is synced.

**Mismatches that were referee artifacts, now gone**

- **ftCo_8008EC90 (Fighter+0x408 / 0x410, 217 of 656 compared).** Fighter_804D653C_t.unk was missing from the
  native layout (the untyped pointer decode above). Retail lb_800144C8 therefore started every overlay with a null
  script. Fixed by the build.rs change and the raw script mapping. Other mismatches remain: see the next list.
- **grBigBlue_801EC58C (-FLT_MAX against -24.99 or -30 on every call) and mpCheckMultiple.**
  - Each CollJoint reached through `joint->next` had been registered with its own guest handle, so
    `joint - groundCollJoint` never equalled `joint_id_only` and retail found no floor.
  - 2,000 of 2,000 calls now match on v320 …12d593.
- **grBigBlue_801EBAF8 and mpLib_80055E9C (stores labelled "CollLine+0x0", plus vertex writes off by one
  element).**
  - The default guest span holds 64 elements, and Big Blue has more vertices than that.
  - Vertex writes past element 64 landed in the line array's guest range.
  - Both functions now match fully.
- **Engine bugs.** None of the Big Blue mismatches was an engine bug. The 3 Big Blue hard replays still diverge,
  and their cause is outside these functions.
- **Samus common-state IASA (10.1).** Matches now that dat_attrs and the FighterVars pointers are typed.
- **Step-1 NaN-sign mismatches** (PSMTXConcat, PSMTXMultVec, lbVector_Normalize, lbVector_RotateAboutUnitAxis;
  only in lunar2 6ab9717e…).
  - NaN inputs appear only with the full hook set, after boot-time PSMTXIdentity check #51.
  - They don't reproduce in a line-tables build. With only those two hooks, 1 M calls show no NaN.
  - Explanation: referee-perturbed state (likely an uninitialised read that depends on the build), plus x86
    against Gekko NaN rules (default NaN FFC00000 against 7FC00000, and operand order after LLVM swaps commutative
    operands).
  - They are gone from the step-2 build onward. Not an engine bug.

**Artifacts kept (explained, not fixed)**

- Step 5's new mismatches (about 45 action-callback functions; not triaged one by one):
  - Most are per-kind union views. Item_ItemVars is still on the word mapping: Item+0xe78, for example, gets retail
    1 where the word mapping puts Rust's bytes. Fighter mv fields are written by states the referee cannot name.
  - A few look like float differences in Phys callbacks: ftCo_CliffWait_Phys and ftCa_SpecialHiThrow0_Phys
    (Fighter+0x80 / 0xb0).
  - Every listed replay passes slpcheck, so none of these has turned into a sim divergence. They are leads, not
    fixes.

- **ftDrawCommon_80080E18, Fighter+0x221F bit 0 (x221F_b0, the off-camera flag).** The PC port moved this write
  from the draw callback into logic on purpose (ftLib_UpdateLogicOffCamera). A headless run's render CObj is also
  not the console's draw-time camera.
- **Common-state IASA mismatches (about 50 in 250 k).** Two kinds:
  - writes into ftCommon_MotionVars state members the referee cannot name. A per-state union whose state has a
    pointer field moves later fields by 4 bytes natively. Example: retail mv+0x14 against Rust +0x18.
  - Fighter_ChangeMotionState special ids (0x155 against 0x166 / 0x168).
- **Fighter_procAnim, Fighter+0x428 (ColorOverlay+0x20: retail -1, Rust 0).** Newly visible now that the colour
  scripts run in retail. It is render-side overlay state. Unresolved: a lead for one colour-script command.
- **lbColl_8000805C, HSD_JObj matrix and hurt-capsule positions (4 in 98 k).** The same family as the
  HSD_JObjSetupMatrixSub spread mismatches: retail recomputes a chain of dirty parents from the referee's view of the
  flags. Unresolved.
- **grStadium_801D2344, Rust writes to Ground+0xf0 / +0x100 (6 in 6,000).** This is display-screen state
  (`u.display`). Unresolved.
- **Not checkable, remaining:**
  - TObj+0x68 in TObjUpdateFunc;
  - null spline records (splArcLengthGetParameter);
  - HSD_ObjAlloc's .bss pools;
  - grDatFiles reads (grBigBlue_801EA05C);
  - Rust-only callback pointers (Fighter.take_dmg_cb / death1_cb), which have no retail address;
  - the read-only jointListEnd word (mpJointListAdd stores to it).

**Regression check.** I ran `hard_desync_sweep.sh` with LIST=regress-pre1128.tsv and JOBS=4, using a fast build
without the referee feature, and compared the result with `_build/agents/hardfix/regress/rows.csv`. Hard desyncs
are counted only where `first_hard` is numeric.

| | match | diverged | hard desyncs |
|---|---:|---:|---:|
| before (hardfix baseline) | 1,342 | 214 | 4 |
| after (port/refbreadth) | 1,342 | 214 | 4 |

All 1,556 rows are identical in status, first divergence and first_hard, so nothing regressed. That is the
expected outcome: everything this lane added is either behind the referee feature (it compiles to nothing without
it) or in the shared remap / layout code that the m-ex guest also uses.

### 10.6 Big Blue hard desync, v320 ...12d593 (2026-11-28, port/bigblue2332)

**Symptom.** slpcheck first diverges at frame 2332: port 1, falling (Fall, 29), lands on car line 156 (map joint 25)
in the engine, while the console keeps falling.

**Ruling out the collision code.** On the engine's state, retail ftCo_Fall_Coll lands too: all 15 checkable calls in
2317..2332 match, and the landing call reaches ft_80082B1C. So the car under the fighter was in the wrong place.

**Car tree, referee'd live.** grBigBlue_801EF424 and its callees 801ECB50, 801ED694, 801EDF44, 801EE398 and 801EEF00
are now live hooks. Two engine bugs turned up:
1. **grBigBlue_801ED694**, the else branch of the heading convergence. Retail is `fmsubs`, then a separate `fmuls`
   and `fadds` (801EDDEC..801EDDF4). The port fused the last step into `fmadds`, which put rotation.z 1 ULP off from
   referee frame 10.
2. **grBigBlue_801ECB50** was missing its "find closest car" block (the C's inlined grBigBlue_FindClosestCar: the
   nearest active lane goes to state 10, and lanes leaving on its near side go to state 4). In the C, its `rlwimi`
   state inserts sit under `#ifdef MUST_MATCH`, so the PC build never changes the state, and the port followed the
   C. At referee frame 2361 (slippi 2238), retail put lane 0 in state 10; the engine kept it in state 6.

After both fixes, the 3 Big Blue replays match end to end: lunar2 ...72a57258 (was 459), v320 ...daec8 (was 2229)
and ...12d593 (was 2332).

**Referee changes** (feature `referee` only):
- **Car buffers.** car.ranks is mapped as raw bytes in place. car.collision_jobjs is a read-only table of joint
  handles, reached through a ptr_override on Ground+0xC8.
- **Lane status union.** The car lane status union (`grBigBlue_CarLane_x0`) now picks its bitfield-byte member.
  The u16 word view read the state from the wrong byte, which gave false mismatches on every call.
- **mpColl statics.** mpColl_80458810, 804D6488 and 804D648C are synced. 804D64A0..A8 (fn and gobj pointers that
  retail writes before it reads them) are guest scratch.
- **Other globals.** grDynamicAttr_804D6960 is mapped as a read-only head handle. fn_801E8560 and fn_801EF60C (the
  joint callbacks) map by retail address. lbl_803E2DFC (the car joint ids) is in CONST_DATA.
- **Labelling.** A "rust wrote X" label inside Big Blue's GroundVars is resolved through the union's first member
  (x0_s), so it can name a GC offset 0x10 below the real one.

**Open lead, not resolved.** From referee frame 2625 (slippi 2502), one mpCheckMultiple call (joint 49, line 374,
x 202.6), made from grBigBlue_801EC58C for a car lane, hits in Rust but not in retail. The retail trace shows
mpCheckFloor walking the joint list without testing joint 49's lines (a bounding or joint-flag decision). After it,
lane 3's direction bit differs. No fighter state in the 3 replays depends on it. It could be a referee mapping
artifact in the joint list or a real mpLib difference.

### 10.7 Step-5 triage (2026-11-28, port/refstep5)

The about 45 step-5 mismatches (10.5) were triaged on 13 tier-1 replays: a greedy cover of all 26 characters from
regress.tsv rows with status `match` (ext 1, hero 6, lunar2 6; the laptop's set). Each was run with `slpcheck --full`
and MELEE_REFEREE_NATIVE (MAX 2000), using the replay's own Gecko list. One engine bug (the command slots); the rest
are referee mapping artifacts. Before → after, on the same 13 replays (fast build, `--features referee`):

| | functions compared | mismatching functions | mismatched calls / compared |
|---|---:|---:|---:|
| port/refbreadth (7a9885d87) | 981 | 36 | 2,316 / 1.93 M |
| port/refstep5 | 982 | 10 | 87 / 1.95 M |

**Engine bug: the CommandInfo loop / subroutine slots** (lbcommand.c Command_03..06, lbcommand.rs `er`).
- The console keeps `event_return[k]` as word k at +0x10 + 4k: 5 slots in the 0x24-byte record, and 6 in a
  ColorOverlay before x28_colanim.
- Natively the slots were pointer-wide (8 bytes at +0x18 + 8k). Slot 4 left the record: the fighter's
  x3E4_fighterCmdScript ran into the x408 overlay. A ColorOverlay's slot 5 was its x28_colanim, which retail reaches
  only at slot 6.
- The referee showed it as Fighter_procAnim's Fighter+0x428 (retail -1 in x408.x20, a loop count Rust kept in x24).
- Fix: u32 slots from event_return. A record now holds 8 slots, a ColorOverlay 10, at least the console's 5 / 6. No
  gen.rs change and no hash field.
- Test: tests/lbcommand_raw.rs `nested_loops_keep_the_console_slots`. It now also runs on Linux.
- port/refstep5b: refstep5's `slot_of` asserted that a cursor is below 4 GiB. m-ex / Akaneia streams are not always
  in a raw archive image, and 23 hero replays panicked there. Now a cursor below 4 GiB is still its own 32-bit
  address, the guest's value. Any other cursor is a handle 1..=0xFFFF into `HIGH_CURSORS`, an append-only, lock-free
  table of full native addresses; no mapping can sit below 64 KiB, so the range tells the two apart. Command_04 /
  Command_06 read slots through `cursor_of`. A handle stays valid for the whole process, so a rollback that rewinds a
  slot always resolves it. The referee and the m-ex guest see a handle, not an address, in a slot that holds such a
  cursor; the DOL referee's vanilla streams are all below 4 GiB. Tests: the `*_above_4_gib*` cases in lbcommand_raw.rs
  (loops, a subroutine into a low stream, handle stability, full depth in a ColorOverlay and in a CommandInfo).
  Bound: 0xFFFF distinct high cursor addresses per process. A new one past that gets the sentinel 0 (a null cursor:
  the script ends, as after Command_00). This is logged once and never panics. Test: lbcommand_high_limit.rs.

**Referee artifacts, fixed in the mapping:**
- **Item_ItemVars by kind** (Item+0xe78: the Fox SpecialN* / ThrowHi Anim; linkhookshot / samusgrapple.x14 in
  CatchPull_Anim). `referee_item_vars.rs` is generated by `gen_item_vars.py`. Each kind's state-table TU names its
  member; 171 kinds are covered.
- **Fighter_MotionVars by the running function.** `referee_mv_views.rs` (`gen_mv_views.py`) lists the view and member
  that each function's Rust port accesses. Examples:
  - ftKp_SpecialHi_Anim steps `mv.co.walk` in Bowser's own state;
  - ftCo_8008DCE0 writes `mv.co.damage` before the damage state;
  - ftFx_SpecialAirSStart_Enter writes SpecialS from Fall_IASA, before Fighter_ChangeMotionState.

  When the table has no entry, the pick goes by the code's TU (splits.txt: ftCommon or a character), then by the motion
  state. A named ftCommon member maps its scalars at their native offsets.
- **Nested union by access width** (ftCa_SpecialAirHi_IASA mv+0x2). ftCaptain_MotionVars' first member is a float.
  The byte store is specialhi's bitfield byte. This applies only with a host pick, so the m-ex guest is unchanged.
- **Command slots** in remap (CommandInfo / ColorOverlay GC 0x10 + 4k map to native u32 word k). Cursors (`CmdUnion`
  / `u32` pointees in an archive image) map raw at their own address.
- **Callback identity** (shield_hit_cb in GuardSetOff_Anim, Fighter+0x21ec in Dash / Walk / FallAerial_IASA,
  reflect_hit_cb in Zelda SpecialN). A retail code address maps through fn_native to the bridge's GOBJ_FN entry, while
  Rust stores its TU's own fn. When both resolve to the same retail name (`code_name`), it counts as a match.

**Checked, not a difference:**
- **ftCo_CliffWait_Phys / ftCa_SpecialHiThrow0_Phys (Fighter+0x80 / 0xb0).** ftCo_CliffWait_Phys matched all 1,816
  of its compared calls. ftCo_CliffCatch_Phys's retail code uses `fmadds` for cur_pos.x, as the port does.
  ftCa_SpecialHiThrow0_Phys (a successful Falcon Dive grab) was not reached in these 13 replays, so it stays open
  for a replay that has one.
- **lbColl_8000805C / HSD_JObjSetupMatrixSub.** All compared calls matched: 22,378 and 22,841.

**Artifacts kept, not fixed:**
- ftDrawCommon_80080E18 x221F_b0 (10.5).
- grStadium_801D2344 (Ground+0xf0 / 0x100). The Stadium display gobj uses `u.stadium` and `u.display` on one gobj, so
  no member pick fits.
- **Callback identity, half fixed.** The retail side now resolves (for example ftPk_SpecialN_80124DC8 for
  Fighter+0x21ec in ftCo_Dash_IASA). Rust's stored pointer is a C-ABI shim with no symbol, so `code_name` cannot
  name it. Calls left: Dash / Walk / FallAerial_IASA, GuardSetOff_Anim, Zelda SpecialN / SpecialAirN (13 in all).
  `MELEE_REFEREE_FNLOG=1` prints both sides.
- **ftCo_8008EC90 Fighter+0x2384 / 0x2386** (18 calls, one lunar2 replay). This is the replay's PreventWobbling
  Gecko code (slippi-codes.md row 29): it keeps its counters in mv+0x44 / +0x46. The port keeps them in its own
  `WOBBLE` table (ftCo_Damage.rs `wobble_check`), so Rust writes none there.
- **ftCo_ThrowB_Anim mv+0x18 / 0x1c and ftCo_8008EC90 mv+0x8.** 2 calls each, Rust-only writes; not traced.

**Open lead (not sim).** ftCo_8008EC90 shows "rust wrote _StaticPlayer+0xb2c", 2 to 4 per replay. The address is
StaleMoveTable.x904[91], a bonus counter. Retail's pl_80040270 takes no branch there (kb 123.6 < 150). Which Rust
store lands there was not found. Slippi checksums and the replays are unaffected.

**Regression check.**
- The 4 main goldens, synctest and the audio check pass (gate.sh RELEASE=1; its semantics lint and snapguard cannot
  run on the laptop).
- 25 tier-1 replays (the 13 above, 6 v320, 6 rec1128) were run with the release build: all match.
- The full regress.tsv sweep is the desktop's.


### 10.8 Breadth 2: moveset items, legal stages, map collision and the hit path (2026-11-29, port/refbreadth2)

Scope (the owner's): what a Slippi online match can run. Items are off online, so the only items are the ones a moveset
creates; Pokemon, non-legal-stage hazards and single-player modes are out (coverage-map.md section 8 lists them as "not
reachable in Slippi online").

**The item list, from the code.** ItemKind's character range (It_Kind_Character_Start 48 .. It_Kind_Character_End 158:
fireballs, lasers, needles, arrows, boomerangs, bombs, missiles and the charge shot, eggs, ice, turnips, Game & Watch's
objects, the PK moves, Sheik's chain, Yoshi's and Kirby's stars, Kirby's copies, ...) without the Master / Crazy Hand
items (125..129), plus the three regular items Peach's down-B pulls from her attribute table (ftpeachspeciallw.rs
`pickVeg`: Bob-omb 6, Mr. Saturn 7, Beam Sword 12). Cross-checked against the item spawn calls of melee_fighter /
melee_chara (`it_802*` spawners and their It_Kind arguments). The TUs are agg.py's ONLINE_IT_KINDS (69 TUs).

**What is checked now** (all behind the `referee` feature; normal builds unchanged):
- Item callbacks. The 1,241 logic-table callbacks (spawned, destroyed, picked_up, dropped, thrown, dmg_dealt,
  dmg_received, entered_air, reflected, clanked, absorbed, shield_bounced, hit_shield, evt_unk) through
  `melee_core::referee_call!` in retail_it.rs (gen_retail_it.py --referee-only). The state callbacks at their call
  sites: Item_80269528 (animated), Item_802697D4 (physics_updated), Item_80269978 (collided), Item_80269A9C
  (on_accessory), through `referee_call_dyn!`, which names the retail function from the code pointer
  (`NativeHooks::name_of`).
- Stage callbacks. Every stage gobj proc (HSD_GObj_RunProcs, classifier 3: the StageCallbacks gobj_proc), the map gobjs'
  on_init (each stage's setup), Ground's x8 / xC / x1C callbacks (Ground_801C1CD0, Ground_801C1D38,
  Ground_801C4A08).
- Entry hooks (tools/rust-port/referee/gen_entry_hooks.py, 1,915): every public function with mappable arguments of
  mpColl, mpLib, mpIsland, lbCollision, ftColl, itColl, itGroundColl; the six legal stages' TUs and the shared ground
  TUs (ground, grlib, granime, grdatfiles, grdynamicattr, grzakogenerator, stage); the item core and the 69 moveset item
  TUs. Arguments: gobj -> R(HSD_GObj), a record pointer or reference -> R(record), f32 / int words -> P, scalars -> I / F,
  code pointers -> R(f, ""). A function with any other parameter, or a pointer return, stays unhooked (`-v` lists them).
  The lower-case seam ports (ftcoll_8007925c) map to their retail names.
- Retail names of native code pointers: the item logic / state tables and the StageData / StageCallbacks tables are
  mapped native pointer -> retail word from the image (map_item_tables, map_stage_tables); other pointers by their exe
  symbol. fn_guest uses the same answer, so a callback retail reads out of an Item or Ground record maps.
- Checks run on the match thread only: some hooked functions also run on the asset worker (a check there crashed a run).

**Sync table additions** (live_referee.rs `sync`): gm's whole VS scene controller (0x8046B6A0; was only StartMeleeRules),
selected_stage (L1), HSD_PadGameStatus built from the replay's processed input (L5), the UCF 0.84 pad buffer as a
writable translating mapping onto ftUcf_Pad (L5; projects-ff's call: a referee mapping, the engine's UcfPad unchanged),
ftColl's dmg_log0/1_idx, ft_804D6570, ftDevice_BuryThingCount, it_804D6D18, it_804D6D04, Fighter_804D6548 (PlCo's
staling decrements), Pokemon Stadium's yakumono_param, gm_80479D58 (L6). CONST_DATA: MSL_TrigF_80400774,
HSD_GObj_804085F0 (L2), ftMapping_list (L5), stage_id_map and grLast_804D4968 (L1). With a Gecko list,
0x80005520..0x80005940 (extab / extabindex) is fetched as code: Slippi injects FN_ShouldRecord (0x80005604),
FN_CaptureSavestate, FN_LoadSavestate and AdjustNullCharID there (L6).

**Mapping fixes** (each one a false mismatch before):
- Struct2070 (Fighter.x2070, dmg.x18d4, Item.xD90) through its byte member: natively its bytes are in GC order
  (x2070_int is a 4-byte copy of the GC-ordered bytes). Under the word view pl_80038144 (under ftColl_80078754) read the
  attack id from the wrong byte. Item.xC74 holds the same word (ftColl_80077464 copies x2070_int there): mapped raw
  (remap `Layouts::raw_field`).
- Code pointers typed inline (`Option<unsafe extern "C" fn(..)>`: itLinkHookshot_ItemVars.x10,
  itSamusGrapple_ItemVars.unk_10, ...) had no GcDecode line, so mex-import's native layout lacked them and retail's code
  address and Rust's native fn pointer were compared as words (every itLinkhookshot / itSamusgrapple Phys call, and
  it_802A2418). build.rs now adds them from their GcField offsets. This also reaches the m-ex guest's layouts.
- GroundVars by the running function (referee_gr_views.rs, gen_gr_views.py, as the MotionVars views), except Pokemon
  Stadium's monitor member grStadium_Display: picking it sent retail down the monitor's text path (HSD_SisLib windows,
  not mappable) and grStadium_801D2344 fell from 8,000 compared calls to 4 in L's guard (code 26). Fixed in 27d68ea55.
- A gobj's hsd_obj is a joint only when its object kind says so (a stage light gobj holds an HSD_LObj:
  Ground_801C461C); otherwise not mappable.
- TextWrapper (grpstadium.rs's own gc_layout!) registered with remap (`Layouts::add_record`) for the Stadium text gobjs.
- Code pointers are symbolised one byte in: backtrace::resolve takes a return address and looks up the byte before it,
  so the exe-symbol fallback (name_of, fn_guest, code_name) named the function before the pointer.
  `MELEE_REFEREE_FNMAPCHECK=1` compares each table-mapped callback with its exe symbol: 1 same / 356 other before, 1,691
  same / 64 other after (the 64 are empty stage callbacks the linker folded into one body).
- A watched record is snapshotted only when its native range is mapped (mincore): a record typed bigger than its object
  faulted the snapshot (ftDrawCommon_80080E18, lunar2 6ab9717e; the one crashed report of the pass).
- An ECBSource_x4 pick added on the way duplicated remap's TAGGED_UNIONS and was removed.

**Numbers** (52 subset replays, 51 reports; coverage-map.md section 8 has the per-family tables): functions compared
1,670 -> 2,597, compared calls 8.78 M -> 17.72 M. By family, (a) all executed / (b) Slippi-online scope, share of the
functions compared after: items 44.1% / 45.5% (from 4 functions), stages 23.8% / 37.7% (from 9 / 1), collision + hit
61.3% / 61.4% (from 29 / 25), all 32.9% / 34.0% (from 21.4% / 22.5%). L's check20 guard (20 replays, the Slippi-code
functions) has no function with fewer compared calls than at ff8ac338b or 27d68ea55; all 20 match.

**Regression.** Full 1,593-row sweep of 54271b235 (the branch with the mex-import build.rs change, which also reaches the
m-ex guest) on the laptop, chunked under fullsweep.lock: 0 rows changed against the 5a57933f3 baseline (status,
first_divergence, first_hard).

**Mismatch verdicts** (functions of the new families with a mismatch; no engine bug confirmed):
- Referee artifacts fixed in this lane: Struct2070 / Item.xC74 byte order (ftColl_80078754, ftColl_80077464), the inline
  code-pointer fields (itLinkhookshot_* / itSamusgrapple_* Phys, it_802A2418), the symboliser offset, the Stadium
  monitor regression (grStadium_801D2344).
- Kept, explained: ftDrawCommon_80080E18 Fighter+0x2188 (S32Vec2, the fighter's screen position): the PC port computes it
  in logic with its own camera (ftLib), retail at draw time from the current CObj (the 10.5 x221F_b0 class). It became
  comparable when HSD_GObj_804085F0 went CONST (L2) and is render-only. grStadium_801D1EF8 / fn_801D5074: the Stadium
  monitor's panel halfwords (u.display.xE6 / xE8) stay on the word mapping for functions that reach the monitor text;
  render state (JOBJ_HIDDEN of the screens). ftCo_*_Coll ECB words (pre-existing at ff8ac338b, the HSD_JObj matrix family
  of 10.5). mpColl_SetECBSource_JObj (pre-match only, frame -1).
- Open leads, handed to the port/leads lane (projects-ff, 2026-11-29): itLinkbomb_UnkMotion2_Coll,
  itPeachturnip_UnkMotion3_Coll, itLinkboomerang_UnkMotion2_Coll and Item_802697D4 (Item CollData / position floats),
  Item_80269528, it_80278800 / it_8027B730 / it_8027C56C (item hit code, "rust wrote Item+0xbc0"),
  stageGObj3/4_GObjProc (Stadium map-collision joints and mpIsland: Rust-only writes), mpColl_8004B108 / 8004B21C /
  800473CC (ECB words), mpLib_80057BC0 (joint-list unlink before the match), itTincle_UnkMotion2_Phys (Great Bay: out of
  scope), L7 (codes 4 / 21 / 22: Slippi's r13 buffers at 0x804D6CEC / 0x804D6CF4) and code 19 (grDatFiles_801C6330's slot
  table, read faulted at +0x9C).

### 10.9 Verdicts on the refbreadth2 leads (2026-11-29, port/leads)

Each lead from the breadth-2 run (10.8 on port/refbreadth2) is a referee artifact; none is an engine bug. Runs: fast build
`--features referee`, `slpcheck --full`, the replay's own Gecko list, MELEE_REFEREE_FNS narrowed to the lead. Every replay
still matches the console.

| lead | verdict | cause | fix |
|---|---|---|---|
| itLinkbomb_UnkMotion2_Coll, itPeachturnip_UnkMotion3_Coll, itLinkboomerang_UnkMotion2_Coll (Item+0x388..0x3b0, Rust a frame behind, "rust wrote Item+0x40/0x44") | artifact | the call was the item's **Phys** callback, named after the function laid out before it: backtrace::resolve treats a code pointer as a return address (exe: `itLinkboomerang_UnkMotion2_Phys` at +0x280 after `_Coll`). Retail ran the Coll, Rust the Phys, which writes the velocity | port/refbreadth2 3b01a661e (sym_probe, p + 1). On port/leads without it, itLinkbomb_UnkMotion2_Coll is 412 / 412 mismatches on lunar2 ...4c10c; with it 0 (refbreadth2 after5, all 30 replays) |
| Pokemon Stadium stageGObj3_GObjProc / stageGObj4_GObjProc / stageGObj4_OnInit (match 0, 1 retail instruction a call) | artifact | 51 retail function names are statics in several TUs. `by_name` kept the last one, so the retail side ran grHeal's empty 8021F620 / 8021F704 (`blr`) instead of grStadium's 801D19D8 / 801D16DC (Ground_UpdateMapColl) | `fn_names` keys an ambiguous name only as `name@ADDR`; `name_of` reports it so (`stageGObj3_GObjProc@801D19D8`); MELEE_REFEREE_FNS takes the bare name for all of them. After the layout fix below: 2,000 / 2,000 and 1,970 / 1,970 match (hero Game_20260815T233116) |
| grDatFiles_801C6330 "read faulted 0000009C" (code 19 under grLast_8021AAB0; also the Stadium procs above, through Ground_UpdateMapColl) | artifact | mex-import's build.rs built the native layouts only from `<T as GcDecode>` and `d.ptr::<..>` lines. The 27 counted `d.ptr_array::<T>(at + N, n)` fields (UnkStageDat.unk0..unk28, HSD_Spline.cv, _HSD_TexAnim.imagetbl, ...) and the 5 records with a hand-written decoder (HSD_Joint, HSD_RObjDesc, HSD_PObjDesc, FtPartsDesc, HSD_CObjDesc: `gc_decode_fields`) were missing, so map_head's unk8 read the padding's 0 and `*mut HSD_Joint` had no pointee record | build.rs reads both forms. The shared layout code is also what the m-ex guest uses (hence the full sweep). Code 19 now stops on lb_804D63B0 (.sbss, lb_800115F4): request R2 |
| mpLib_80057BC0 "rust wrote CollJoint+0x0, retail did not" (1 to 10 a replay) | artifact | the sync gives jointListEnd a handle before the joint array's elements are registered at joint 0 + k * 0x34, so the last joint has two handles and retail mpJointListUnlink's `cur->next == joint` never matches (trace: next = 9004FFC0, joint = 90010074) | request R1 (registration order, then writable jointListStart / End). Tested locally: 0 mismatches on 4 replays (19 / 18 / 298 / 447 compared) |
| codes 4 / 21 / 22: ".bss mnCharSel_804D6CEC / 804D6CF4" | artifact | the words are Slippi's primaryDataBuffer (r13-0x49b4) and frameIndex (r13-0x49ac). Slippi's **recording** inserts read them: SendGamePreFrame (C2 8006B0E0 in Fighter_procInput) and SendStadiumInfo (C2 801D4FD8 in grStadium_801D4548), after FN_ShouldRecord returns 1 for scene 0x0202. They only fill the EXI transfer buffer; none is tagged [affects-gameplay] | request R3: FN_ShouldRecord (0x80005604) returns 0 in the referee |
| code 19: grDatFiles_801C6330 null archive slot | artifact | the layout gap above, not the slot table (grDatFiles_801C6038 / 801C6330 match the C) | as above; next stop R2 |

`tools/mex-import/tests/remap.rs` `rewrite_matches_gc_bytes` fails at Fighter +0x230b on rust-port 5a57933f3, with and without
these changes (not this lane's).

### 10.10 grStadium_801D4548 "rust wrote Ground+0xe8, retail did not" (2026-11-29, port/psfreeze)

After R3 (FN_ShouldRecord returns 0), grStadium_801D4548 went from 0 to 8,000 compared calls, and all 8,000 mismatched with
"rust wrote Ground+0xe8, retail did not". Two things were behind it:

- **Mapping (every PS replay).** `gen_gr_views.py` skips grStadium_801D4548, because the function names both
  grStadium_GroundVars and grStadium_Display (only for `Ground_GetMapGObj(1)->u.display.xF4` in the
  `Stage_80225194() == 0xF0` branch). Ground.u therefore stays on the word mapping, and native u.stadium.xD8 (the
  transformation countdown, native u+0x24) is reported as GC 0xC4+0x24 = 0xE8. On an unfrozen replay (hero
  Game_20251031T214231), retail's own reads land on the wrong bytes: `lha r0,0xDC(r31)` at 801D45C8 read 0x0E76, so
  `cmplwi 6` went to the epilogue (801D4FD8), and retail never ran its state machine. With the view picked
  (`("grStadium_801D4548", "grStadium_GroundVars")`, tested locally): 6,986 / 6,988 match, 606 not checkable (datfiles .data
  in case 0's file load). The 2 left (frames 3795 / 5925) are case 2's call to grStadium_801D2528 on the monitor gobj.
  That gobj's u.display stays on the word mapping on purpose (code 26, 10.8). Filed as S1 in ctl/referee_requests.md.
- **Engine (frozen PS with the 3.5+ list; 6 of the 209 Stadium rows).** Slippi's IngameCheckIfFrozen (C2 801D457C:
  `bl gm_8018841C`; if 0, `lbz r3` of its own toggle byte, which the replay's list carries as 01) replaces the training test. With
  `bne 801D4FD8`, a frozen stadium returns before the 0xF0 test and the case dispatch: 71 retail instructions, nothing
  written (trace, hero Game_20260801T230103). The port entered case 0, decremented xD8, and then returned on
  Slippi_FrozenStadium. That is the older FreezePokemon behaviour (04 801D45FC, whose `b 0x9dc` comes after the decrement).
  Fixed: grStadium_801D4548 returns at entry when `ps_freeze_at_entry() && Slippi_FrozenStadium()`. After the fix:
  7,416 / 7,416 match. Harmless before the fix: xD8 is read only by grStadium_801D4548's own cases 0/3/4/5, which a frozen
  stadium never reaches. It is not in NHV1 (fighters and items only) and not in the camera, platform layout or
  monitor code. No replay changed (209 Stadium rows, full sweep).

### 10.11 Verdicts on the second set of leads (2026-11-29, port/leads2)

| lead | verdict | cause | fix |
|---|---|---|---|
| gm_8016C5C0 / gm_8016C6C0 / gm_8016C75C: VsSceneController per-player fields | **engine bug** | Retail writes these fields, and so does Rust: both refresh MatchEnd through gm_80166378. The only differing bytes were MatchPlayerData.xE (VsSceneController+0x2b0 / 0x358 / 0x400). fn_80166A8C is `psq_st x,0(dst),1,qr3` with GQR3 = 0x00050005 (u16, OSInitFastCast in main, boot_gqr). The port had the PC build's empty stub, so xE was always 0. xE is the VS coin reward (gm_801688AC -> gm_8016247C, the save-data coin totals). It is not in NHV1, stocks, the timer, the results ranking or rematch | def97bb07: Dolphin's u16 Helper_Quantize (clamp, truncate, NaN -> 0). 6 replays: 1,480 / 4,801 / 2,822 matching calls before, 5,706 / 7,212 / 6,000 of 5,706 / 7,212 / 6,000 after. tests/tu_gm_1601: op 149 is compared without xE, a known C-stub difference (33300cc93) |
| Fighter_procMap Fighter+0x210 (one byte, the Kirby games) | artifact | Slippi's ExtendPlayerBlock allocates the Fighter as 0x2600 bytes. ResetLCancelStatus (C2 8006C324, in Fighter_procMap) stores `stb 0, 0x25FF(fp)` (LCancelStatus). remap's find_mut took fp+0x25FF as array element 1 of the Fighter (base + 0x23EC + 0x213) and registered native memory past the Fighter as a second Fighter: a "co_attrs" byte, written out of bounds and then undone by the journal (trace, hero Game_20260613T224148 frame 5) | c24905746: remap GUEST_TAILS, guest-only zero bytes [0x23EC, 0x2600) after a Fighter. Mismatches on the 6 replays: 591 / 926 / 952 / 6 / 2 / 2 -> 0 / 2 / 0 / 5 / 0 / 0 (the rest are the HSD_GObj / JObj 10.5 family) |
| code 19: lb_804D63B4 | artifact (sync) | lb_800115F4 reads and writes the shake state lb_804D63B4 (.sbss) | request T1 (writable native word). Tested: grLast_8021AAB0 0 -> 1,885 / 1,885 per FD replay; then T2 (grNLa_803E8010 is constant .data) -> 5,487 / 5,487; then T3 (__setjmp's mffs in grAnime_801C8318: run it natively) |
| code 4: "store to Text gecko-area+0x724..0x736" (not in the lead list; found on the way) | artifact | the UCF 0.84 pad buffer is a translating mapping of 1-byte regions (L5); the insert's sth / lhz span two of them, so `covers` failed. A load fell back to the image's bytes with no notice | f24ac14a3: Live::ld / st go byte by byte when every byte of the access is mapped. Fighter_procInput 6,442 -> 36,639 compared on check20, 0 mismatches |

Report additions (cb42f79c2): **X** lines (each Gecko insert whose block retail ran, per checked function: calls, compared,
match), MELEE_REFEREE_INSERTS=1 (the C2 table), and MELEE_REFEREE_FNLOG naming code pointers that have no retail name.
Regression: full 1,593-row sweep of the release build of 33300cc93's code (fullsweep.lock, JOBS 8): 0 rows changed against
the 2a6992d64 baseline (status, first_divergence, first_hard; 1,379 match, 214 diverged, as before). check20's compared-call guard (check20_cmp.py with check20_exceptions.tsv; slippi-codes.md 7.5)
passes, with the five nesting drops under Fighter_procInput listed.

### 10.12 Breadth 3: the "other" bucket's next 500 (2026-11-29, port/refbreadth3)

Coverage numbers: coverage-map.md 8.2. Tools on the laptop: `~/melee_out/refbreadth3/rank3.py` (the set), `ref_run.sh`,
`famtable.py`, `newmism.py` (functions mismatching after but not before).

**Generator** (gen_entry_hooks.py): the set's TUs (52 ftCo / ft TUs, 33 character TUs, adapt.rs, lb_013B, lb_020A,
lbbgflash, gm_1601, gm_1879, lblanguage, globals); melee_types' integer typedefs, MtxPtr -> P(m, 48), &Vec3 -> P(v, 12),
Vec4, Rust fn-pointer aliases (`Ev = fn(G)`), an imported `G`, module-qualified types, record / gobj pointer returns
(`p`: compared as the object retail's handle names), private retail-named fns, top-level one-line fns split onto lines.
SKIP_NAMES (fn_80166A8C: a u16 store through a Vec3*, which P()'s word mapping cannot show) and RET_IGNORE (fn_80165AC0 /
80165FA4 / 801661E0 return their MatchEnd* through an int: handle against native bits; their stores are compared).

**Mappings** (live_referee.rs, remap.rs, mex-import build.rs), each a cause of not-checkable or mismatching calls before:
- Action scripts: CommandInfo.x8.ptr is a `u32*` (Kind::Ptr, no pointee), so the raw-archive identity mapping was never
  asked, and the fighters' Pl*.dat images sit at the low arena's start (0x81000000), below RAW_IDENTITY. Byte / word
  pointers are now typed by their scalar (remap SCALAR_POINTEES; otherwise they behave as untyped pointers, so the m-ex
  guest is unchanged), raw_pointee answers them, and a second window 0x81000000..0x81600000 (below the Gecko area and
  the referee stack) maps there. Pointer tables (T**) stay untyped: an untyped answer mapped UnkStageDat's `anims` table
  raw and retail read native 8-byte pointers as words. Command_01..07, ftAction_80071xxx / 80072xxx now compare (Command_02
  1,540 / 1,540 on one replay, 0 before).
- Camera: in the camera TU (0x80028B9C..0x800315C8) a camera gobj's hsd_obj is its HSD_CObj (the sync registers the
  current CObj as HSD_CObj, so naming it a joint failed: Camera_8002A4AC / 80030BBC faulted on gobj+0x28 every call).
  Everywhere else it stays a joint: with the CObj everywhere, ftDrawCommon_80080E18 (code 18) went from 10 to 30,031
  mismatching calls in check20 (Fighter+0x2188). cm_803BCCA0 as native words, cm_803BCB64 as its native record,
  cm_804D6458..6468 writable native pointer words.
- Synced: gmMainLib_804D3EE0 (save data), staleAttackInstance / unk_804D6480, lb_804D63B4 (T1), grNLa_803E8010 const
  (T2), HSD_PadLibData's conversion fields (HSD_PadADConvertCheck1 read zero thresholds: ~25% matching, now all).
- Native callees: HSD_PadRumble* (no-ops), grAnime_801C8318 and grAnime_801C83D0 (T3: setjmp / longjmp; retail inlines
  801C8318 into 801C83D0, whose own setjmp is at +0x68); their hooks stay off while they run (IN_NATIVE).
- Calls: arguments past r10 / f8 go to the caller's parameter area (sp + 8): mpRemap2d's 9th / 10th floats were in
  f9 / f10 and every call mismatched (0 -> 2,000 / 2,000); ftCo_800ADE48 gets r31 = fp (it reads its caller's r31,
  ftCo_0A01.rs ftCo_800ADE48_r31: 1,464 of 1,815 mismatched, now 1,815 / 1,815).
- Compare: a pointer return may name an interior field or an array element of a registered record (Player_GetActionStats,
  ftData_80085FD4); a `_cb` shim names its retail function (ftCo_800DE7C0's x21EC); rotate.w of an Euler joint is not
  compared (lb_020A's IK passes a Vec3 through a Quaternion*, retail stores its stack's garbage there).
- Crash: a watched record is snapshotted only when readable (process_vm_readv), not merely mapped (mincore): a
  PROT_NONE page under a record typed bigger than its object faulted (ftParts_80074D7C, lunar2 6ab9717e).

**Verdicts on the new mismatches** (functions mismatching after, not before; 48 on the 52 replays). No engine bug found
in this lane; the one engine bug behind several of them is lane T's (10.11, fn_80166A8C, merged).
| function(s) | verdict | cause |
|---|---|---|
| gm_80166378, fn_80165xxx, gm_GetMatchEndPlayerScore, fn_800DAADC (MatchPlayerData.xE) | engine bug, lane T's | 10.11 (fixed in fd090ab7e; 2,000 / 2,000 after the merge) |
| gm_80168BF8 (stock icon frame, 14,000 of 103,778) | render (HUD) | the PC build's m-ex / Geno stock-frame path (TARGET_PC block of gm_80168BF8) answers before the vanilla table |
| Camera_RequestQuake (5,004 of 14,803) | referee artifact, render only | the replay's optional "screen shake" code makes it `blr` (trace: one instruction); the engine does not apply that code (slippi-codes.md 1.1: render only, untagged) |
| ft_80082708, ft_CheckGroundAndLedge, ft_80081D0C (CollData ECB words, Fighter+0x778..0x7ac) | artifact, 10.5 | ECB corners from bone matrices: the HSD_JObj matrix / dirty-flag family |
| lbBgFlash_80020E38 / 80021410 (JObj rotation / translation floats, 0.1% of calls) | artifact, 10.5 | leg IK over the same joint matrices |
| ft_80082C74, ftCo_LandingAir_EnterWithLag (Fighter+0x210) | artifact | lane T's GUEST_TAILS (10.11); the before pass predates it |
| lbVector_CreateEulerMatrix / Normalize / RotateAboutUnitAxis (frame <= 0) | NaN sign (nan.md) | x86's FFC00000 against Gekko's 7FC00000 from a degenerate input before the match; also in the before build at frames <= 0 (MAX=2000 now samples those calls) |
| grAnime_801C7FF8 / 8098 / 8138, grStory_801E31C0, grIzumi_801CBE10, grLast_8021A91C, grOldPupupu_*, other stage inits (frame -1) | referee artifact | retail reads UnkStageDat_x8_t[map].anims as 0 (trace: guest element at unk8 + map * 0x34) while the native pointer is set (debug print: map 4 / 5 / 6 on hero Game_20260502T230601), so retail adds no animation; the guest view of that table past element 0 is wrong. Open: the mapping fix |
| ftFx_SpecialLw_CreateLoopGFX (Fighter+0x21d4 / 0x21d8) | artifact | callback words: the Rust callbacks' exe names are not the retail ones (as the `_cb` case) |
| ftCommon_8007F824 (rust wrote Fighter+0x221c) | artifact, 10.5 | the x221C flag byte class (ftDrawCommon) |
| ftCo_800D105C, gm_8016895C, gm_GetNumCostumesForCKind, Stage_80225074, Fighter_ChangeMotionState (frame -1) | pre-match | attribute words in GC order, MObj / costume tables of the PC build, the stage-init RNG draws |
| ftCo_Fall_IASA_Inner (5 of 1,659), Fighter_procInput (5 of 93,622) | open lead | Fighter_ChangeMotionState's msid differs (rust 0x165 / retail 0x15C, lunar2; Fighter+0x2200 / 0x2204 flags) |
| fn_80037F00 (35 of 5,495), ftSk_SpecialS_80110BCC (2 of 11), lbAnim_8001E6D8, ftpickupitem_80094818 (1 each) | open lead | a dmg.x18d8 bitfield bit; Sheik's chain hitbox fields; single calls |

Regression: full 1,593-row sweeps (chunked under fullsweep.lock, JOBS 8; status, first_divergence, first_hard) of the
branch's non-referee exe: e6fb06d18's code against 2a6992d64, the fd090ab7e merge against fd090ab7e, and the 1f6a41680
merge (cb5d5e788) against the 1f6a41680 laptop baseline: 0 rows changed each time (the last includes the 11 gang rows
1f6a41680 itself moved to match). check20 (check20_cmp.py, BASE = a referee build of 1f6a41680): PASS;
grLast_8021AAB0 0 -> 7,992 compared, all match (code 19 checked-match).

### 10.13 Stage / player init checks: per-function boundaries and allocation pairing (2026-11-29, port/codes1114)

For Slippi codes 11-14 (slippi-codes.md 7.6). `FN_BOUNDARY` gives four checks a boundary of their own (the first
callee after the code's insert: grCastle_801CD37C -> Ground_GetYakumonoParam, grKongo_801D69B0 -> Ground_801C3FA4,
Ground_GetStageGObj / Fighter_Create -> GObj_InitUserData); the shared `MELEE_REFEREE_BOUNDARY` list is unchanged.
`ALLOC_SITES` (Ground_GetStageGObj, Fighter_Create): retail's GObj_Create / HSD_MemAlloc / HSD_ObjAlloc return scratch
objects (raw GC bytes, 0xA5 fill), paired with the engine's allocations (`referee_alloc!`, `NativeHooks::alloc`) by
allocator and key, and compared field by field through the layout tables at the boundary (report line `A`). The
checker's state is a pointer set once plus `arena::SysScope` allocations, so it survives rollback loads and
`Engine::next_vs`; mu-netplay runs it (`tools/rust-port/referee/codes1114_pair.sh`, two games or more in one process).
Limit: in word / byte sync regions (`add_words`, `add_raw`) only bytes retail wrote are compared; a Rust-only write
there is not seen (no record to watch).

### 10.14 Stand-in callees (2026-11-29, port/codeslast)

For Slippi codes 1, 20 and 23 (slippi-codes.md 7.7). `STANDINS` lists, per checked function, callees whose retail run the
referee cannot reach (fighter creation, the heap, the DVD and archive layers): inside that check retail's call does not
run; it is recorded (r3..r10) and answered by an `SRet` (nothing, a scratch object, a scratch record, r3 as given, the
engine's `lbFileGetSize`, the engine's lb_8000B1CC). With the fourth field set, only a call made from a Gecko insert's
block is stood in. The engine's call of the same callee in the Rust run (`referee_standin!`, through a wrapper on the
code's own path) is recorded with its arguments and return value; the compared bytes it changes are compared at their
value before the call, the watched bytes it changes are not counted as Rust-only, and a boundary or allocation inside it
is not counted. The two call lists are compared (`STANDIN_OMIT`: retail calls the port does not make), and scratch
objects pair with the engine call's returned pointer (`pair_compare`, line `A`; a native pointer field holding a
scratch matches the paired object). Remap additions in the same lane: `no_materialize` ranges, zero-byte stores into a
pointer field of a fixed-address record, the low word of a GC u32 widened to usize; `INSERT_GR_VIEWS` (an insert's
Ground view). Limit: a stood-in call is checked only as a call (callee and arguments), not its effect.

### 10.15 The dol-audit suspects and the open sim leads (2026-11-30, port/refrisk)

The risk-ranked suspects of dol-audit.md, aimed at with the live referee. Runs: fast `--features referee` build,
`slpcheck --full`, the replay's own Gecko list, MELEE_REFEREE_MAX 4000 with SPREAD 2000. Set: 11 replays picked by
what they reach (`~/melee_out/refrisk/set1.tsv`): five with 0-percent damage-state entries (slpscan:
rec1128 fox-falco / mario-dk items, lunar2 ...df7b8, hero Game_20260801T234358, ext ...383fcf15), lunar2 ...a5722e
(0-percent hits in ftCo_8008EC90), two hero rows with leg IK, the three Big Blue rows; plus three Yoshi rows (rec1128
yoshi-ness / yoshi-mewtwo, lunar yoshi ...bb2) for JumpAerial. All 14 still match the console.

| suspect | compared / mismatched | verdict |
|---|---|---|
| ftCo_8008DA4C / ftCo_8008E9D0 uninitialised `result` | (see text) | **engine bug, fixed** |
| HSD_MtxInverseConcat | 12,000 / 0 as a root (Big Blue rows), and every retail call inside fn_80020AEC's 19,196 compared calls (2,848 + 15,664 retail calls on lunar2 ...df7b8 alone, by the branch counts) | matches retail |
| HSD_MtxInverse (same helpers) | 19,632 / 0 | matches retail |
| ftCo_800CF6E8 (37 inlined fmadds) | 0 compared, 4 not checkable (.bss Fighter_804D6524; request Y2) | not checked; items only (x34_scale.y != 1); the inlined form is ftCo_CalcYScaledKnockback's `fmadds(arg2, (s-1)*a0, a0)` (800CF678), which the port's helper does: CalcYScaledKnockback 822 / 0 |
| lbColl_800096B4 / lbColl_80008FC8 | not hooked | render only: the hit-capsule debug display (callers lbColl_8000A244.., lbColl_80009F54..; GXLoadPosMtxImm / GXCallDisplayList). The count gap is the audit folding the port's matrix helpers while retail calls PSMTX* |
| QuatSlerp (HSD_QuatLib_8037EF28) | 44,000 / 0 (hook added by hand) | matches retail. Op order read off 8037EF28: cosom `fmuls` y then 3 `fmadds` (x, z, w), each blend `fmuls sq*q` + `fmadds sp*p`; the antipodal branch's `1 - 2t` is `fmuls` + `fsubs` where the port has `fmadds(-2, t, 1)`, the same value since `2t` is exact; the perpendicular quaternion retail stores into `out` there is overwritten by the blend (dead unless `out` aliases `q`) |
| ftColl_8007A06C (r23 / f22 / r18 / r22 / f24 reads, fusion) | inside ftColl_8007AB48 42,073 / 0 and ftColl_8007AB80 42,314 / 0 (its only callers), Fighter_procCollResolve 42,237 / 0 | matches retail |
| ftYs_JumpAerial_* fnmsubs | Anim_Cb 730 / 0 (its fnmsubs path 800CC40C..60 taken 49 times), Enter 29 / 0 (ends at the ChangeMotionState boundary before its fnmsubs), ft_800CB6EC 614 / 0 | matches retail: the port's `HSD_JObjAddRotationYFnmsubs` (melee_types inline.rs, a `jset!` macro the audit's counter does not see) is the same `rotate.y - k * (180 / n)` fnmsubs |
| ftCo_Fall_IASA_Inner, ftSk_SpecialS_80110BCC, fn_80037F00 | lane W's verdicts (port/refbreadth4 b8ba8edb2) | referee artifacts: m-ex fighter kinds reading main.dol's 33-entry tables; ItemSpecialAttributes' first member; ifMagnify's logic flag |
| lbColl_8000805C | 41,716 / 0 | matches retail (the 10.5 family is gone) |
| Big Blue joint 49 (10.6) | grBigBlue_801EC58C 12,000 / 0 on the three Big Blue rows; on v320 ...12d593 frames 2500-2800 4,000 / 0 (280 / 280 in 2620-2639, the lead's window), mpCheckMultiple 22,451 / 0 | referee artifact, already fixed by R1 (ed3c099d6): the last CollJoint had two guest handles, so retail's joint-list walk never reached joint 49's lines |

**ftCo_8008DA4C.** The C leaves `result` unassigned when `dmg.x1838_percentTemp == 0`. Retail returns a nonzero word
on every path. The out-of-line body keeps `result` in r0 and starts with `mflr r0`, so it returns its own return
address (8008DAFC `mr r3, r0`; called from ftCo_8008EB58 and from three sites in ftCo_8008EC90, each followed by
`cmpwi r3, 0` and `bl ftCo_800C0408`). ftCo_8008E9D0 inlines it with `result` in r31, which that path never writes,
and both callers hold the gobj there (Fighter_procCollResolve 8006D204, ftCo_8008EC90 8008ECA4 `mr r31, r3`). So a
0-percent hit always runs ftCo_800C0408 (one more colour-overlay step and x2221_b3); the port returned false. Fixed:
the else branch returns true. Evidence: retail's branch counts on lunar2 ...a5722e (8008DA68 taken 5 times, then
8008F128 falls through to the `bl`). The bytes matched before and after the fix on every compared call (no overlay
script was running at those hits), so no replay changes; the fix is retail's control flow. The referee's own entry r31
is 0, so hooking ftCo_8008E9D0 as a root needs `gpr[31] = gpr[3]` like ftCo_800ADE48 (request Y1).

Requests filed for lane W (ctl/referee_requests.md): Y1 (the two hand-added hooks, ftCo_8008EB58 and QuatSlerp; the
E9D0 r31 mapping), Y2 (Fighter_804D6524 as a read-only pointer global).

### 10.16 Breadth 4: stage animation tables, the object pools, the four leads, the "other" bucket's phase 4 (2026-11-29, port/refbreadth4)

Coverage numbers: coverage-map.md 8.3. Tools on the laptop (`~/melee_out/refbreadth4`): `rank4.py` (the set), `ref_run.sh`,
`famtable.py`, `newmism.py`, `tools/dis.py` (retail disassembly of the private main.dol through llvm-mc).

**Stage animation tables (task 1).** Retail read `UnkStageDat_x8_t[map].anims` as NULL while the native pointer was set
(10.12). Cause: mex-import's build.rs knew three decode forms (`<T as GcDecode>`, `d.ptr::<..>`, `d.ptr_array::<..>`), and
the 12 pointer tables decoded with `d.ptr_table::<T>` / `d.ptr_table_arrays::<T>` (UnkStageDat_x8_t.anims / matanims /
shapeanims / x18, DynamicModelDesc's tables, SceneDesc.models / lights, ftData.x1C) matched none, so they were not in the
native layout and a guest load read the padding's 0. They are now `Kind::PtrTo("T*")`; remap maps one as a guest table of
the entries' handles (the decoder's tables are null-terminated), made once per check, only when the host sets
`Layouts::ptr_tables` (the DOL referee). For the m-ex guest the field stays padding, as before. Test:
tests/remap.rs `pointer_tables_map_as_handle_tables`.

With the tables mapped, retail runs the stages' animation setup and stops one level deeper. Each stop was mapped in turn:
- **HSD object pools.** HSD_ObjAlloc / HSD_ObjFree on a pool's .bss HSD_ObjAllocData (aobj, fobj, robj, rvalue, fighter
  parts, item dynamic bones) run as native callees on the engine's pool (`pool_callee`). They pop / push the free list as
  objalloc.c does, and every byte they change (the pool record, a freed object's link word) goes into the undo journal,
  so the Rust run starts from the same pool and takes the same object. An empty free list is topped up natively first, by
  a batch of 256 (objalloc.c's own HSD_ObjAllocAddFree, not journaled, kept), so every pop of a check comes off one free
  list the undo restores whole: with one AddFree(1) per empty pop the undo kept only the first block, the Rust run carved
  others, and the stage inits compared with every AObj / FObj pointer different. The limit flags are not checkable. This was also phase 3's largest not-checkable class: about 510 k
  calls of 102 functions on the 52 replays (ftAnim_*, lb_8000C1C0, the HSD animation paths).
- **memset** (MSL) fills by words where aligned. __fill_mem fills a block under 32 bytes byte by byte (its `stbu` tail),
  and remap maps a pointer field only as its whole word, so HSD_AObjAlloc's memset of a new AObj faulted at +0x14.
- **HSD_RObj.u** picks its `jobj` member when the owner's flags say REFTYPE_JOBJ (robj.h ROBJ_TYPE_MASK). The native layout
  leads with `limit`, so retail's `robj->u.jobj = o` (HSD_RObjSetConstraintObj under lb_8000C1C0, it_802742F4) landed as a
  raw word. remap names a pointer member by its pointee ("HSD_JObj").
- **Final Destination's GroundVars.** grLast_8021B920 / 8021B2E8 name both Map_GroundVars and Last_GroundVars, so
  gen_gr_views.py gives them no view. grlast.c keeps u.last (the HSD_Generator at xE0) on map gobj 7 and u.map (lv_gobj[])
  on the others, so the pick goes by the object's map_id inside grlast.c's text. On the word mapping retail read
  `lv_gobj[i]` as a native pointer's low word and faulted at grAnime_801C8098+0x2C (`lwz r31,0x2c(r3)`).

Also found on the way (each a not-checkable or crashing case the new depth exposed):
- **remap raw identity mapping.** handle_for's raw_pointee branch returned the identity address whenever a region already
  started at the buffer's base, without checking that it covered the pointer. A re-parsed archive keeps its older,
  shorter image at the same address, so retail HSD_FObjInterpretAnim's `fobj->ad + 1` store faulted under
  Fighter_procAnim (1,098 calls in check20). The region now grows to the buffer unless that would overlap another.
- **holds_joint before the first fighter.** The key-data walk learned the joint object kind from the first fighter gobj and
  assumed a joint before that. Since the codes 11-14 hooks, a stage proc's check can come first, and Ground_801C461C's
  stage light gobj (an HSD_LObj) was walked as a joint (SIGSEGV in KeyData::jobj on every replay of the 52). Before a
  fighter is seen, the object's class (hsdJObj) decides.

Before → after: see coverage-map.md 8.3 for the stages family. On hero Game_20260502T230601 (the 10.12 debug replay):
grAnime_801C7FF8 0 / 5 → 5 / 5 matching, grAnime_801C8098 35 / 41 → 41 / 41, grAnime_801C8138 0 / 1 → 3 / 3,
grLast_8021A91C 0 / 1 → 1 / 1. Code 19 (FD DesyncProof) on hero Game_20251031T213013, MAX
8000: grLast_8021AAB0 6,415 → 6,421 of 6,423 compared, all match, own branches 6/8 → 7/8 (the transformation frames from
~1885 now run through grAnime_801C8098 / 801C7C1C and the pools). The last 2 stop on the particle generator list
hsd_804D78FC (generator.c, effects: left not checkable, projects-ff).

**The four leads (task 3): no engine bug.**

| lead | verdict | cause | fix |
|---|---|---|---|
| ftCo_Fall_IASA_Inner (5 of 1,659: Fighter_ChangeMotionState rust 0x165 / retail 0x15C) | artifact: m-ex fighter | hero Game_20260801T225437 loads 7 m-ex fighter slots, and the fighter is kind 35 (past Sandbag 32). Retail ftCo_SpecialAir_CheckInput indexes ftData_SpecialAirS (0x803C1574, 33 words) at kind × 4 = 0x803C1600, which is ftData_SpecialAirN[2], and calls ftCa_SpecialAirN_Enter (msid 0x15C; trace, frame 2875). The engine runs the m-ex fighter's own special (0x165) | a call whose fighter argument has kind ≥ 33 and that reads ftdata.c's .data (0x803C0EC0..0x803C2800) is not checkable ("m-ex fighter kind N: main.dol per-kind table ..."). After: 833 / 833 compared, 8 not checkable |
| Fighter_procInput (5 of 93,622: msid 0x15E / 0x158, 0x155 / 0x168) | artifact: m-ex fighter | the same overrun: hero Game_20260502T230601 and Game_20260411T223434 carry MxDt (kind 33): ftCo_Landing_IASA → ftCo_800D6824 → ftFx_SpecialLw_Enter (trace) | as above: 9,125 / 9,125 on Game_20260502T230601 (MAX 100000) |
| fn_80037F00 (35 of 5,495: Fighter+0x18E9, dmg.x18d8.x11 bit 0x40) | artifact: port design | x11_b1 is `ifMagnify_802FB6E8(player_idx) != 0`. The port computes the magnifier's off-screen flag in logic (ifMagnify_UpdateLogicOffscreen → ifMagnify_LogicOffscreen, ifmagnify.c TARGET_PC: logic read a stale render-pass flag and two runs of one replay parted on a 1% hit). Retail ifMagnify_802FC998 read the render-written `is_offscreen` in the synced ifMagnify_804A1DE0, which a headless run never sets | ifMagnify_802FC998 is a native callee (the engine's answer). After: 118 / 118 on hero Game_20260508T224939 (2 mismatches before) |
| ftSk_SpecialS_80110BCC (2 of 11: retail set mv.sk.specials.x1C = 14 and activated the chain hitboxes, Rust did not) | artifact: layout | ItemSpecialAttributes' native layout was its first member, ItCapsuleAttr (8 bytes), so for every item retail read the special attributes past +8 as padding. Here that was `chain->x4C` = 0, and every movement exceeded 0². Natively the block is a word-swapped copy of the image block (dat_custom.rs fix_articles) or, for the typed kinds, a decoded record (typed_article_attrs: Sheik's chain as itSeakChain_Attrs, whose pad_4C bytes keep GC order, the reason ftseakspecials.rs swaps x4C) | `Layouts::word_record`: ItemSpecialAttributes maps as native words unless the item kind's typed record names the member (itSeakChain_Attrs, itYoyoAttributes, Link's boomerang / hookshot / arrow, itSamusGrappleAttributes, itClimbersStringAttributes; the live items' blocks, rebuilt by each sync). After: 50 / 50 on lunar ness …124a05d |

m-ex fighters (kind ≥ 33) are out of the referee's scope: main.dol's per-kind tables end at kind 32. check20's guard has a
second exception kind for them (check20_cmp.py, projects-ff): a compared-call drop in F passes when HEAD's N lines for F
with the reason "m-ex fighter kind" count at least the drop and F's mismatches did not rise. On check20 this covers one
replay (hero Game_20260502T224457, kind 35): Fighter_procInput 36,639 → 35,754, ftCo_Turn_IASA 6,655 → 6,589,
ftCo_DamageFall_IASA 7,631 → 7,630, ftDrawCommon_80080E18 31,229 → 30,839.

**Phase 4 (task 2)**: coverage-map.md 8.3. Generator (gen_entry_hooks.py): the set's TUs (19 ftCo / pl TUs, 31 character
TUs, gm_17DB, gm_16A2, gm_16a2, lb_0219, ftcamera; +474 hooks, 5,142 in total); KEEP for the per-frame `Check*Remove` item
checks the teardown SKIP dropped (ftGw_*_ItemCheck*Remove, ftMt_SpecialN_CheckShadowBallRemove,
ftNs_AttackS4_CheckNessBatRemove, ...); gm_1601_GetUnkData's return not compared (the address of gm_16A2's .bss block
lbl_8046B488, not registered). Mapping: HSD_RObj.u picks its jobj member when the owner's flags say REFTYPE_JOBJ
(robj.h ROBJ_TYPE_MASK; the native layout leads with `limit`, so lb_8000C1C0 / it_802742F4 stored the constraint joint as
a raw word once the RObj pool answered); remap names a pointer member of a union by its pointee.


**New mismatches after** (functions mismatching after, not before; 8 on the 52 replays). No engine bug:
| function(s) | verdict | cause |
|---|---|---|
| HSD_AObjLoadDesc (61 of 102,293), HSD_JObjAddAnimAll (129 of 32,358), grAnime_801C7C1C (3 of 3): "HSD_AObj+0x18 rust wrote", JObj+0x4 | referee artifact, newly reached | HSD_AObjDesc.obj_id decodes as `v.obj_id = if d.is_reloc(..) { d.ptr::<HSD_Joint>(..) } else { .. }`, a form build.rs does not parse, so it is not in the native layout and retail reads 0 (no `aobj->jobj`, no ref_INC). Visible now that the AObj pool answers. Mapping it would stop at HSD_IDGetDataFromTable's .bss hash table; left as a lead |
| ftGw_AttackAirN_ItemTurtleOnLand / ItemSparkyOnLand (8 of 8 each; new hooks) | artifact, 10.12 | Fighter+0x21d4 / 0x21d8 callback words: the Rust callbacks' exe names are not the retail ones |
| ftCo_ThrowF_Anim (6 of 2,994: dmg.x18d8.x10 bit 0x01), ftKb_SpecialNDrink_Anim (3 of 103: mv+0x0), lbAnim_InitFrames (1 of 95,653) | open leads | not traced |

Regression: full 1,593-row sweep (chunked under fullsweep.lock, JOBS 8) of the non-referee exe at fd53d227e (every engine
and remap change of this lane; later commits are referee-feature code and rust-port merges) against the 1f6a41680
baseline: 0 rows changed (1,390 match, 203 diverged). check20 PASS against referee bases built at 64b29b074 (head
d0421f50a), 7fbee8075 (head 393a326f9) and d44565476 (head 2627f8688), with the m-ex exception kind. gate.sh: goldens,
synctest, audio, sfx, baselines, viewlogic and rbstatics OK; the semantics lint cannot run on the laptop (clippy
+toolchain).
### 10.17 The goalpost: every online-reachable fight-scene function, against main.dol (2026-12-04, port/refgoal)

Goalpost (owner): all code reachable online during a fight scene is checked against retail main.dol (vanilla only, no
m-ex or mods), and every mismatch is resolved. This section fixes the denominator and gives the first full status.

**Definition.** "Fight scene, online-reachable": a main.dol function that can run between GO and game end in a Slippi
online 1v1 / doubles under vanilla online rules (items off, legal stages, the Slippi online code set) and can affect
sim state, the checksum or the replay. Two sources, combined:
- static: `tools/rust-port/covmap/reach.py` walks main.dol from the VS scene (gm_Scene_Vs_OnEnter / _OnFrame,
  gm_Scene_SuddenDeath_OnEnter, the scene loop gm_801A4D34) through `bl`, tail `b`, code-built addresses (lis/addi/ori,
  r13 / r2 relative) and every word of initialised data that points at code or data (action-state tables, item / stage /
  collision callbacks, per-kind ftData tables, GObj procs). A function passed as r4 to GObj_SetupGXLink* is a render edge,
  not followed from logic;
- observed: the 1,045-replay tier-1 online count (data/covmap_counts.tsv). An observed function the static pass does not
  reach is in scope only when some static caller chain ends in scope (a pointer the pass cannot see); 2 such functions.

Out of scope, each with its reason (goalpost.tsv `out_reason`): items not created by a moveset (items off; the Shy Guys
of Yoshi's Story stay in: grzakogenerator.c creates them), non-legal stages, single-player fighters, single-player modes
and menus, CPU AI (ftcpu: Slippi online has no CPU players), render TUs and render-only callbacks, audio, the platform
layer the port replaces (DVD / card / OS / heap / archive / GX / VI / pad hardware), boot and mode setup, the DevText
overlay, debugger / C runtime IO. Cut nodes are reached but not followed.

Status of an in-scope function (`tools/rust-port/covmap/goalpost.py`): **compared** (the live referee compared at least
one call), **mismatching** (compared, at least one mismatch), **covered by a compared parent** (not hooked or not compared
itself, but its retail code ran inside a compared call: the C lines, which the referee records only for compared calls,
hit its address range, so every byte it wrote was compared as the parent's), **unchecked: hooked, not checkable**,
**unchecked**.

**Numbers** (12 full referee passes of tier-1 replays: lunar2 x6, lunar ness / zelda / pichu / roy / kirby / mewtwo,
hero Game_20260718T231440; data/goalpost.tsv, one row per function, names and addresses only):

| | functions | share | share of observed calls |
|---|---:|---:|---:|
| in scope | 9,577 | | |
| compared (incl. mismatching) | 2,717 | 28.4% | 72.2% |
| of which mismatching | 51 | 0.5% | 0.2% |
| covered by a compared parent | 696 | 7.3% | 13.9% |
| unchecked: hooked, not checkable | 550 | 5.7% | 0.1% |
| unchecked | 5,563 | 58.1% | 13.6% |
| out of scope | 5,000 | | |

So 3,413 of 9,577 (35.6%) are checked, carrying 86.1% of the observed calls. 3,093 in-scope functions are static only
(never observed in 1,045 replays): character specials of the six characters these 12 replays do not play (Yoshi, DK,
Bowser, Jigglypuff, Luigi, Dr. Mario, Falco, Ganon, Pichu's own, ...), rare item / stage paths, HUD (if, 120) and
effects (97). The family table is goalpost.py's output.

**Triage of the mismatches** (2 or more replays, or the large ones; first frame in the report):

| function(s) | verdict | cause / fix |
|---|---|---|
| it_802A2428 (36 of 53: Item+0x38 scl, JObj scale; Link hookshot / Samus grapple) | **engine bug, fixed** | `GET_ITEM(item->owner)->scl` on a fighter-owned item: on the console that is the Fighter's GC +0x38, x34_scale.y; the native cast read another Fighter field (-1.0 for 1.0). itlinkhookshot.rs reads x34_scale.y when the owner is a fighter. After: 14 / 14 (lunar2 …c10c) |
| ftLib_GetGroundAir (3 of 2,000: returned 0x1C5 for 0) | **engine bug, fixed** | itmariocape's it_2725_Logic41_PickedUp passes the cape item's own gobj; GC +0xE0 of an Item is xD4_dynamicBones[0].dyn_desc.count. ftlib.rs reads that for an item gobj. After: 2,000 / 2,000 (lunar ness …008f) |
| it_8027B4A4 / it_8027B508 (9 of 95 / 1 of 2: _StaticPlayer+0x294, +0x2c8 hit stats) | **engine bug, fixed** | pl_800384DC reinterprets its int arg as `union Struct2070`; on the console the attack id lands in x2073. The native int put it in x2070, so item hits never counted (match stats only, not sim). it_279C.rs passes the GC int's bytes (gc_int_as_2070); the mtu hook traces the int's value (specs.py arg_trace_r). After: 9 / 9 (lunar2 …9b8) |
| Fighter_ChangeMotionState (43 of 43) | **referee bug, fixed** | its own `referee_boundary!` at the top of its body counted as a boundary call of its own check, so the Rust run ended before the body. live_referee.rs drops the checked function from its own boundary list. After: the body compares; the 11 / 11 left are the callback words below |
| Fighter+0x219c..0x21ec callback words: ftCo_800DE7C0, ftCo_80093BC0, ftCo_DamageFall_IASA, ftCo_GuardSetOff_Anim, Fighter_procCollPos, ftFx_SpecialLw_CreateLoopGFX, ftPp_SpecialS_0/1_Coll, ftZd_SpecialN_Anim, ftPe_SpecialAirN(Hit)_Anim, ftGw_AttackAirN_Item*OnLand, Fighter_ChangeMotionState | artifact: Windows code-pointer naming | the referee names a Rust code pointer by its exe symbol; the fast profile's PDB carries publics only (wrong neighbours) and the lane bin ships without it (no name), so a correct callback compares as a different function. NOICF did not help. Lead: name callbacks through fn_identity's black_box ids instead of symbols |
| ftCo_8009DD94 / ftCo_8009E0A8 / Fighter_procDynamics (all calls: JObj +0x14 flags, +0x44.. matrix), Ground_801C461C / ftCo_8009F480 (rust wrote JObj+0x10..) | open lead, 10.5 matrix family | ftdynamics.rs matches ftdynamics.c line for line; the difference is lazy (retail: dirty flag, recompute on read) vs eager (port) JObj matrix recompute. Sim-neutral so far (every pass's slpcheck matches) |
| HSD_AObjLoadDesc, HSD_JObjAddAnimAll, lbAnim_8001E6D8, lbAnim_InitFrames, grAnime_801C7FF8 (VsSceneController+0x55240, HSD_FObj+0x0, AObj+0x18) | artifact, 10.16 | AObjDesc.obj_id / the FObj pool words are not in the native layout; retail and Rust objects are not paired |
| grStadium_801D1EF8 / 801D1390 / 801D2344 / 801D2528 / 801D2A60 / 801D4548, fn_801D5074 (Ground+0xe0..0x100, 2 PS replays) | referee mapping gap, 10.10 | Ground.u stays on the word mapping where the function names both grStadium_GroundVars and grStadium_Display; gen_gr_views.py needs the view per function (S1 in ctl/referee_requests.md). Not fixed here |
| Fighter_procMap, ftCo_AttackAir_Coll, ftCo_LandingAir_EnterWithLag (HSD_GObj+0x24) | benign: render state | GObj+0x24 is the low word of gxlink_prios, read only by the render pass |
| Ground_801C2090 (40 of 46: fog colour alpha 0x00 vs 0xFF), Ground_801C205C | benign: render state | the stage fog colour (grlast); read only by render. The alpha byte's decode is a render lead |
| Player_80032610 (2 of 4, frame -1: returned FFFFFFFF vs 000000FF) | referee artifact | an s8 return compared as a word: the low byte matches |
| Stage_80225074 (frame -1: StageInfo, seed) | benign: setup | the per-frame online seed (Slippi) overwrites it before frame 0 |
| ftCo_ThrowF_Anim / ftCo_ThrowHi_Anim (Fighter+0x18e8: dmg.x18d8.x10 0 vs 1) | open lead (10.16) | not traced |
| ftCo_8008EC90 (_StaticPlayer+0xb2c), it_8027B0C4 (Item+0xda4), mpColl_80046904 (1 of 5,691), Camera_RequestQuake (Camera+0x9c), it_2725_Logic39_Destroyed (Pikachu thunder: Fighter+0x2344 mv), it_8027B730 (Shy Guys, newly in scope: Item+0xdd8.. xDD4 union) | open leads | not traced in this lane |

Lane fixes are verified in the referee build on the replays above (verify/ runs: it_802A2428 14 / 14,
ftLib_GetGroundAir 2,000 / 2,000, it_8027B4A4 9 / 9); every slpcheck of the lane (12 passes, 3 verify runs) matches.
The mtu oracle tests that call through these casts (tu_itlinkhookshot, native_ftlib, tu_it_279C) compare against the C
built natively, which shares the native-layout cast; tu_it_279C's hook trace is adjusted, the other two were not run
(no raw cargo in lanes) and may need their expected data refreshed.

**What remains.** (1) The 5,563 unchecked: mostly static-only character specials of uncovered characters (add one replay
per character: Yoshi, DK, Bowser, Jigglypuff, Luigi, Dr. Mario, Falco, Ganon, Young Link), items per kind (918) and
stages (293); (2) the 550 hooked but not checkable (top N reasons in goalpost.tsv `top_notcheck`); (3) the code-pointer
naming on Windows, which hides callback-word mismatches; (4) the open leads above, the 10.5 matrix family first by call
share; (5) the Stadium views (10.10 S1).

### 10.18 The move matrix: brute-forcing the never-observed specials (2026-12-04, port/refmatrix)

10.17 left 3,093 in-scope functions that 1,045 real replays never reach: mostly the specials of the characters the
tier-1 set barely plays. Replays cannot be made to reach them, so the referee now drives the game itself.

**Harness.** `melee matrix` (rust/melee/src/matrix.rs), compiled only with `--features referee` (the scratch referee
build; the release and owner builds do not contain it). One process per attacker: for each stage of `--stage` a
headless 4-player VS match (attacker in port 1, three victims: Jigglypuff, Bowser, Fox, or Mario in place of the
attacker's own character), vanilla on both sides (no Gecko list on the guest image, no codes in the engine), items
off, 4 stocks, 8 minutes. The first stage boots, the next ones are `Engine::next_vs`. Per stage:
- the referee is paused (`live_referee::pause`) through the boot, the 130-frame countdown and the setup, so nothing the
  harness writes is ever an input or an output of a check;
- setup: each fighter is placed by position and facing, then the game's own `ftCo_Fall_Enter` and a collision reset
  (`mpColl_80043680`) put it in the air, and it lands by itself over 60 settle frames. Centre base: attacker at x 0
  facing right, victims at +14 and +32 (facing it) and -16 (behind). Ledge base: the attacker 25 units in from the
  right ledge, one victim hanging on it (CliffWait, checked in the setup line), the others standing;
- each base is a snapshot (`snapshot::Base`, the rollback snapshot); every case loads it, writes only the percents
  (`Player_SetHUDDamage` and `dmg.x1830_percent`, between ticks, with the referee paused), then runs the case's pads
  for 120 frames (longer for the long holds) with the referee on.

Moves (attacker facing right; 50): jab, jab combo, the three tilts, the three smashes (C-stick) and a charged forward
smash, dash attack, the five aerials, neutral B (tap, hold, mash, hold to full, charge cancel, turn while charging,
air hold, swallow-and-use, then item throw), side B (tap, follow-ups, hold), up B (aimed, held and steered, from the
air, after a double jump), down B (tap, hold, jump-cancel, twice, then item throw), the four throws with pummels, dash
grab, cargo carry (walk, jump, throw), shield, roll, spot dodge, air dodge, taunt. Situations (9): victims standing,
shielding, airborne (jump and double jump), on the ledge, each at 0% and 120%, and "attacked" (the victims jab the
attacker, at 80%, through its move). The first stage runs every situation; the other five run stand_lo, shield_hi and
ledge_hi (`--other-sits`): the attacker's code is mostly stage-blind, the stage's own code runs in every case.

Referee settings: `MELEE_REFEREE_MAX=300`, `MELEE_REFEREE_SPREAD=50` per process (a function's first 50 calls, then
log-spaced up to 300), so the common code saturates within the first cases and the rest of the run is the new code.

**Output and rerun.** `<out>/cases.tsv` (case, frames, mismatches, functions newly compared, ms), the referee report
(`report.txt`, flushed every 25 cases), `current.txt` (the case running; a crash leaves its name) and, for each case
with a mismatch only, `fail/<attacker>-<stage>-<move>-<situation>.txt`: the scene, the base, the pad spans of the
attacker and the victims, the referee lines (`M` / `P`) and the rerun command. The whole run is deterministic from the
boot, so the saved "snapshot" is the recipe: `melee matrix --attacker A --stage S --case <case>` rebuilds it and runs
the one case in about 20 seconds (`MELEE_REFEREE_LOG=1`, `MELEE_REFEREE_TRACE=<frame>`,
`MELEE_MATRIX_STEPLOG_CASE=<case>` for detail; case frames are engine frames 190 and up). `--after <case>` resumes a
crashed run past the case `current.txt` names; `--tag` keeps its files apart.

**Driver.** `tools/rust-port/covmap/matrix.py plan OUT` prints one run per attacker (args and env for the workspace's
`run_game`, which bounds the parallelism and runs below normal priority); `matrix.py agg goalpost.tsv OUT new.tsv
summary.md` folds every `report*.txt` into the goalpost statuses (compared / mismatching from the S lines, covered from
the C lines) with a `matrix` column (new-compared, new-covered, new-mismatching) and lists the mismatches by function,
attacker and move.

**Entry hooks for every legal fighter's TUs.** The state callbacks (Anim / Phys / Coll / IASA) are checked through the
dynamic call sites, but the specials' Enter functions and helpers are called directly and were never hooked: the first
pilot compared DK's SpecialLw states but not `ftDk_SpecialN_Enter`. gen_entry_hooks.py now covers every melee_chara TU
of the 26 legal fighters (single-player fighters left out): +740 hooks.

**Referee fixes the matrix found.**
- `mapped()` answered true on Windows: the watched-record snapshot of a record typed bigger than its object faulted
  (Jigglypuff's ftParts_800750C8 under ftPr_Init_UnkIntBoolFunc0, the case the Linux mincore / process_vm_readv path
  already handled). Now ReadProcessMemory (gxbridge::readable).
- `name_of` (called by game code inside a tick, `referee_call_dyn!`) allocated its cache entries and leaked names in
  the game arena; a snapshot load rewound them under the stats map (report() panicked on a key whose bytes changed).
  Now on the system heap like every other entry point. Replay passes never load a snapshot, so they never saw it.
- Without a replay, the HSD game-pad block the sync table gives retail is built from the engine's own
  HSD_PadGameStatus (before: the replay seams, all zero).
- Retail's Gecko-free Ground block: the engine clears the Ground user data at alloc (`alloc_user_data_ground`, as
  Slippi's Init Stage Data code does); vanilla retail leaves the scratch fill. `pair_compare` now skips an object
  neither side wrote (the guest still all 0xA5 and the native all 0). Ground_GetStageGObj on Dream Land matches.
- The guest's pointer loads check the native object is readable (`GuestSpace::readable`, set to `mapped`): a
  garbage pointer the game holds in an item still being built (Yoshi's egg, it_802742F4 under it_802B2A10) became
  a native record and the next sync faulted. Unreadable now faults the guest load (Fault::Mem) as an unmapped
  address does (tools/mex-import/tests/remap.rs `unreadable_pointer_faults_the_guest`).
- The sync's special-attributes walk reads an item's article pointer only if it is mapped (Link's boomerang,
  it_802A013C: the gobj is linked before Item_80267978 fills the record).
- Union member views: Bowser's motion vars map as `ftKoopa_SpecialSVars` (the first member, unk1, declares
  pointers; ftKp_SpecialSHit_IASA / SpecialAirSHit_IASA in every Koopa Klaw case), Pikachu's and Pichu's in Thunder
  as `ftPikachu_SpecialLwVars` (ftPk_SpecialLw_SetState_Unk0, ftPk_SpecialLw_8012765C, ftPk_SpecialLwLoop0_Anim and
  10.17's open lead it_2725_Logic39_Destroyed, Fighter+0x2344), and the Game & Watch chef's special attributes
  (and Kirby's copy) as `itGamewatchchefAttributes` (native [8-byte pointer][words]; itGamewatchchef_UnkMotion0_Anim
  / _Phys read another launch entry, 300 calls in 15 cases).
- gen_entry_hooks.py: a file-local (static) name that is unique in symbols.txt is hooked only in the Rust file of
  its own C TU (splits.txt). Before, Peach's `reset` and Sheik's `doIasa` hooks in other TUs resolved to the other
  TU's static and mismatched on every call (Peach 433 -> 388 cases with mismatches, Sheik Dream Land 95 -> 90 with
  no doIasa left). `it_802C4D10` joins RET_IGNORE (declared u32 with no return; its one caller drops the value;
  Mewtwo 345 -> 324). Files are written UTF-8 (the Windows code page truncated grpstadium.rs mid-write once).

**The full grid (2026-12-04).** 26 attackers x 6 legal stages, 31,200 cases (1,200 per attacker: 450 on Final
Destination, 150 on each other stage), three processes at a time below normal priority (the workspace runner caps a
lane at 3). One attacker is 575-635 s of process time (0.5 s a case), the grid about 4.4 h of process time, 1.6 h of
wall time. Free RAM stayed above 12 GB with three running; the outputs are 48 MB in all (fail files and reports).

Pilot (Donkey Kong, Jigglypuff, Yoshi; 3,600 cases): checked 3,464 -> 3,798 (+334), new-compared 453, about 480 s per
attacker with three in parallel. Full grid (data/goalpost-matrix.tsv: data/goalpost.tsv with the matrix folded in and
a `matrix` column):

| status | replays only (10.17) | + matrix |
|---|---:|---:|
| compared | 2,717 | 4,512 |
| mismatching | 51 | 73 |
| covered by a compared parent | 696 | 409 |
| unchecked: hooked, not checkable | 550 | 734 |
| unchecked | 5,563 | 3,849 |
| checked (compared + mismatching + covered) | 3,464 (36.2%) | 4,994 (52.1%) |

(10.17's 3,413 counted the 51 mismatching inside the 2,717; the goalpost rows say 2,717 compared plus 51 mismatching,
3,464.) Of the 3,093 static-only functions (never reached by a replay), 480 are now checked. Matrix changes:
new-compared 1,803, new-hooked-not-checkable 199, new-covered 35, new-mismatching 22, mismatching again 20. The gain
by family: common fighter states 225, item kinds 170, then every character's own TUs (Kirby 116, Yoshi 100, Bowser
88, Game & Watch 85, Jigglypuff 81, Luigi 82, ...), collision 75, fighter core 65. Reports from before a referee fix
are counted with the fixed functions' mismatches as artifacts (`matrix.py agg --ignore
Ground_GetStageGObj,it_2725_Logic39_Destroyed,ftPk_SpecialLw_SetState_Unk0,ftPk_SpecialLw_8012765C,ftPk_SpecialLwLoop0_Anim`;
the Bowser, Pikachu, Peach, Sheik, Yoshi, Mario, Game & Watch and Mewtwo grids were rerun on the fixed builds).

**Triage** (42 functions with a mismatch in the grid; the 10.17 classes; calls and cases summed per function):

| class | functions | calls / cases | reason |
|---|---|---|---|
| artifact: callback words (Fighter+0x21a0..0x21fc) | ftCo_800DE7C0, ftCo_80093BC0, Fighter_ChangeMotionState, ftCo_GuardSetOff_Anim, ftPk_SpecialS_Enter, ftPk_SpecialAirS_Enter, ftPe_SpecialS_Enter, ftPe_SpecialAirS_Enter, ftPe_SpecialN_Anim, ftPe_SpecialAirN_Anim, ftPe_SpecialAirNHit_Anim, ftPp_SpecialS_0_Coll, ftPp_SpecialS_1_Coll, ftMt_SpecialHi_SetEndGFX, ftPr_SpecialS_8013DC64, ftZd_SpecialN_Anim, ftZd_SpecialAirN_Anim, ftGw_AttackAirN_ItemSparkyOnLand, ftGw_AttackAirN_ItemTurtleOnLand, ftDk_SpecialLwStart_Anim, ftDk_SpecialLwLoop_Anim, ftFx_SpecialHi_CreateLaunchGFX, ftCo_ThrowB_Anim, ftCo_Dash_IASA, ftCo_Fall_IASA_Inner | 5,513 / 4,356 | retail stores a PPC function address, Rust its native fn; the words differ by design (10.17) |
| artifact: pool allocation inside a non-ALLOC_SITES check | it_802742F4, it_80274F48, lb_8000C2F8, HSD_JObjAddAnimAll, ftCommon_8007E690, Item_80268BE0, it_8026FCF8 | 869 / 866 | robj_alloc_data / VsSceneController+0x551e8 free lists and pointer identity of freshly pooled objects |
| mapping gap (known, 10.10) | fn_801D5074, grStadium_801D1EF8 | 5,980 / 52 | Pokemon Stadium's transformation stage views |
| mapping gap (new) | ftCo_8009F480, Ground_801C461C | 996 / 54 | a light gobj's hsd_obj is an HSD_LObj, mapped as a joint for every gobj (the hsd_obj rule in void_pointee); HSD_LObjAnimAll writes land at "HSD_JObj+0x10". Sheik / Zelda jab-family cases on Fountain of Dreams only |
| benign | ftCo_800D105C | 1,223 / 1,223 | the unnamed padding words (_48, _60, _B0) of _ftPurinAttributes in disagreeing byte order; Jigglypuff is a victim; no code reads them |
| benign: union aliasing | ftCo_ThrowF_Anim, ftCo_800DD724, ftCo_ThrowHi_Anim | 13 / 13 | Kirby's throws write mv throw_.xC through the fighterthrow view; Rust keeps the value in its own field |
| open lead (10.17); resolved in 10.19: referee mapping | it_8027B0C4 | 196 / 185 | Item+0xda4 halfword: retail 0x0000, Rust 0x0008 |
| open lead (new); resolved in 10.19: referee mapping | ftCo_800DE2A8 | 8 / 8 | Ice Climbers dash grab: Fighter+0x18e8 (dmg.x18d8's flag byte) retail 0, Rust 1; written in a callee (ftColl_80078710 -> pl_80038144 -> fn_80037F00) that is not hooked separately |

No engine (gameplay) bug was confirmed: every mismatch the matrix found that was not an artifact was in the referee's
mapping (fixed above, or the two gaps).

**Harness limitations.**
- Sheik and Zelda: the second `next_vs` stage change asserts `lbmemory.c:186 memp_kouho` (the heap is exhausted by
  the transforming pair's two fighter files). They run one process per stage (`--stage X --tag X --sits
  stand_lo,shield_hi,ledge_hi`, `report-X.txt`; Final Destination with all nine situations).
- Dream Land's ledge: the victim does not catch the ledge from the constant corner (77.27, 0.01) even with 20
  placements (setup line: p2 motion 29, falling); the ledge_hi cases there run with a falling victim.
- One case is one 120-frame window from one base: moves that need a hit (throws need a grab, follow-ups need the
  first part to land) only reach their later states when the geometry works out, and charge states longer than the
  window are covered only by the long holds.

**What remains.**
- The light-gobj mapping gap (name hsd_obj by its class when it is an HSD_LObj, checking ftDrawCommon_80080E18
  still matches; a0645175f's warning) and Pokemon Stadium's views (10.10).
- ftCo_800DE2A8 (Fighter+0x18e8) and it_8027B0C4 (Item+0xda4): reruns with `MELEE_REFEREE_TRACE` on the fail file's
  frame (`fail/ics-*-dash_grab-*.txt`).
- 3,849 in-scope functions are still unchecked (2,585 of them static only): mostly code no fight can reach from these
  bases (item kinds not spawned with items off, the stages' other states, the single-player fighters' shared code),
  and 734 hooked but never checkable (void returns with no watched record).
- Items on (the item kinds' 170 new compared came from the fighters' own articles only), and the remaining legal
  stage situations (platforms, Randall, the Stadium transformations by time).

### 10.19 The two open matrix leads: both referee mapping, not engine bugs (2026-12-04, port/refleads)

Both leads of 10.18 trace to one record the referee mapped with the wrong byte order: **Struct2074_x10**, the attack's
flag bytes (Fighter.x2074.x10: x2084_b0..x2085_b4; the C union of `u32 x2084` and the bitfield bytes). The engine keeps
the bitfield bytes natively in GC byte order (melee_types `bf_0`, as Struct2070 and Fighter_x2210) and copies the word
raw (`x2084` into Item.xC88 / Item.xDA4_word, the whole Struct2074 as ft_800898B4_t into dmg.x18d8), but the referee
mapped the union through its first member, the u32, byte-swapped. So a flag in native byte 0 reached retail in GC byte
3, and the u32 copies in the Item likewise. The engine's own state is right: every reader goes through the bitfield
bytes or copies the bytes as they are, so no gameplay or replay is affected (it is stats-only data besides:
pl_80038144 / fn_80037F00 fill the victim's hit record for the match stats).

**ftCo_800DE2A8 (Ice Climbers dash grab, Fighter+0x18e8).** Rerun: `melee matrix --attacker ics --stage
fd,bf,dl,ys,fod,ps --moves dash_grab --other-sits stand_lo,shield_hi,ledge_hi` (24 cases, 205 s), then the one case
`--stage dl --case ics-dl-dash_grab-stand_lo` with `MELEE_REFEREE_FNS=ftCo_800DE2A8 MELEE_REFEREE_TRACE=244` (the
single case puts the throw on frame 244, the full run on 274). The write is fn_80037F00's struct copy
`fp->dmg.x18d8 = *ev` (ev = the thrower's &x2074, through ftCo_800DDDE4 -> ftColl_80078710 -> ftColl_8007861C ->
pl_80038144 -> fn_80037F00):

    rtrace fn_80037F00+0x74 80037F74 Store { s: 0, a: 29, ea: Disp(6376), size: 4 } ... r0 00000001
    livereferee: ftCo_800DE2A8 frame 244 ... Fighter+0x18e8: retail [0:00 1:00] rust [0:01 1:00]

Retail stored the word 0x00000001 at +0x18e8: the thrower's x2084_b7 (the "this attack already hit" bit fn_80037F00
sets on the attacker's record, native byte 0 = 0x01) handed to the guest as GC byte 3. The C and the Rust copy the same
bytes; only the mapping moved them. Only a thrower whose flag byte is non-zero at the release shows it (here the Ice Climbers' record had x2084_b7
already set by an earlier hit; which one was not traced); a zero byte maps the same either way.

**it_8027B0C4 (Item+0xda4, 196 calls / 185 cases in the grid).** Item.xDA4_word is the u32 copy of x2084 (it_8027B070,
it_8027B1F4, it_8027B288; item.c copies xC88 into it), and the no-fighter branch clears its bits through
ft_80089768(&xD94) byte by byte. On the u32 mapping GC bytes 0..1 of the word were the native pad bytes 2..3 (never
written by the engine: they keep the previous pooled item's bytes), which retail then cleared or overwrote. The
reproduced case: `ics-dl-dash_grab-ledge_hi` in the full dash_grab run, frame 1474, `Item+0xda4: retail [1:00 0:00]
rust [1:C8 0:D8]` (stale pool bytes; alone, `--case` does not reproduce it: the pool is fresh). The grid's
"retail 0x0000, Rust 0x0008" was the same offset with another stale value.

**Fix (referee only).** tools/mex-import/src/remap.rs: `Struct2074_x10` joins BYTE_UNIONS (byte k is native byte k, as
Fighter_x2210); live_referee.rs: Item.xC88 and Item.xDA4 join `raw_field` (as Item.xC74, the punned Struct2070 word).
No engine code changed, so no slpcheck was needed.

**Evidence** (same args, before / after the fix; `_build/refleads-matrix/ics-dg` and `ics-dg-after`):

| function | before (compared / mismatch) | after |
|---|---:|---:|
| ftCo_800DE2A8 | 6 / 5 | 6 / 0 |
| it_8027B0C4 | 3 / 1 | 3 / 0 |
| all functions | 201,403 compared, 578 mismatching calls | 201,403 compared, 572 |

The remaining mismatches of that run are 10.18's classes (callback words at Fighter+0x21a0..0x21ec: ftCo_80093BC0,
ftCo_800DE7C0, ftCo_800DD724, ftCo_Throw*_Anim, Fighter_ChangeMotionState; Pokemon Stadium's views: fn_801D5074,
grStadium_801D1EF8), unchanged. A second after-run with many item creations, `--attacker mario --stage ys` (all nine situations, 450
cases; `_build/refleads-matrix/mario-ys-after`): it_8027B0C4 120 compared, 120 match; the rest are 10.18's
classes (callback words, ftCo_800D105C's padding words, it_802742F4's pool allocation).

**Goalpost.** The two functions leave the mismatching column: 73 -> 71 mismatching, 4,512 -> 4,514 compared (by the fix;
goalpost-matrix.tsv is not re-aggregated, the grid's per-attacker reports were deleted with the 10.18 lane). 10.17's
ftCo_ThrowF_Anim / ftCo_ThrowHi_Anim lead (Fighter+0x18e8, dmg.x18d8.x10 0 vs 1) has the same signature and is
expected to be this mapping too (the throws reach fn_80037F00 through ftCo_800DD724 -> ftCo_800DE2A8); not rerun.
