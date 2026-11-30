# Stale C-oracle tests re-checked against retail (2026-11-28, port/staletests)

The C build is legacy (STATUS.md): its x86 goldens are frozen baselines, and the correctness reference is retail
`main.dol`. This round takes every Rust test that failed on rust-port 435b7ae25 regardless of changes:
- `ftdmgfall_ref` (melee_fighter);
- the melee_runtime targets that fail under `tools/rust-port/oracle_tests.sh` on the laptop (Linux). That is 33
  targets, not the 11 the brief sampled.

For each one it asks: where the engine differs from the C, which of the two is retail?

## Method: the DOL referee in capture mode, on the tests' own inputs

The referee (referee.md) runs a retail function from main.dol in the Gekko-exact interpreter and compares it bit for
bit. Here it is fed with the inputs of the failing tests instead of a replay:

- **Pointer-ABI hooks** (`referee_hook!` / `referee_leaf!`: lbVector_*, the MSL trig, lbColl_8000xxxx) capture as
  they are. The steps:
  1. Build the test with `--features melee_runtime/referee`.
  2. Run it with `MELEE_REFEREE_OUT=cap.txt MELEE_REFEREE_MAX=100000`.
  3. Run `mex-import referee --capture cap.txt`.
- **By-value leaves** (PSMTX*, PSVEC*, C_MTXLookAt, MTXLight*: `referee_leaf.rs`) are live-only. For this round,
  a scratch edit (not committed) made them capture too:
  - `referee_native!` becomes `referee_leaf!` in `referee_leaf.rs`;
  - the `active()` test is dropped.

  Every PS leaf call inside any failing test was then checked on its real inputs: 13 tests, up to 150k calls each.
- **A function that is not a hook** gets a scratch wrapper with `referee_hook!` in the test (HSD_MtxQuat,
  HSD_MtxGetRotation, HSD_MtxSRTQuat, MatToQuat, MatToEuler, AngleAxisToQuat, lbColl_80006E58). The wrapper sets the
  frame field to the case number, so each referee verdict maps back to a test case.
- **Harness options added for the triage and the re-base:**
  - `MTU_ALL=1` (lbtu / mtu harnesses, oracle_fog): list every differing case instead of stopping at the first.
    It still fails at the end.
  - `PURE_GOT=<dir>`: the pure tests write the engine's lines to that directory.
  - `ORACLE_REBASE` / `ORACLE_HSD_REBASE` / `ORACLE_FOG_REBASE=<file>`: write the data file back with the engine's
    values for the checks the test lists as re-based.
  - A line ending in ` NAN` (lbtu, mtu and pure files) is not compared. Retail differs there from both the x86 C
    and the engine only in NaN bits.
- **Referee change** (`tools/mex-import/src/referee.rs`): integer and pointer arguments past r10 now go to the
  caller's parameter area at 8(r1), as the PPC EABI puts them. Before, lbColl_80006E58's 9th pointer (out_overlap)
  read as 0, and 853 of 1,500 calls faulted.

The DOL is read from `REFEREE_DOL` (a private copy under `~/melee_out/staletests`, never printed or committed).

## Engine bugs found (fixed here)

| # | retail function | engine | fix |
|---|---|---|---|
| 1 | PSVECNormalize (80342DB8): `fnmsubs f6, f6, f4, f1`, NaN result not negated | `-(n0*sqsum - 3.0)`: a release build folds the negation into the operands, and a zero vector gives FFC00000 (debug: 7FC00000); `nan_rules` failed in release | `fp::fnmsubs` in `mtx::vec_normalize`, `mtx::vec_mag`, `melee_world::vec::ps_vec_normalize` (same bits for every non-NaN input) |
| 2 | asinf (80022DBC): `fnmsubs`, lb_sqrtf, then `fmuls f1, f31, f1` (frA = x) | `x * lb_sqrtf(..)`: for a NaN x, LLVM returned lb_sqrtf's NaN constant 7FFFFFFF; retail keeps x's NaN | new `fp::fmuls(a, c)`: frA's NaN, then frC's, then the default NaN for an invalid op (Dolphin NI_mul) |
| 3 | PSMTXConcat, Inverse, RotAxisRad, Quat, MultVec, MultVecSR, Transpose (all but m[2][2] and m[2][3]), PSVECAdd, Subtract, Scale, Normalize, CrossProduct: results stored with `psq_st` (GQR0 float) | the stores were plain f32: a denormal result stayed a denormal. Retail stores a signed zero (Dolphin ConvertToSingleFTZ). Seen in oracle_tobj (Concat, 96 words) and pure_cobj_world (Subtract, LookAt through its PSVEC callees) | new `fp::psq_st`, applied at each routine's store (`mtx::st_m` / `st_v`) |
| 4 | MTXLightOrtho (80342A20): `fmuls` then `fadds` for the translation terms (the SDK is built with contraction off) | `fmadds` (the C's contraction): 1-ULP differences in 54 pure_mtx_pc cases and 111 oracle_vectors cases | plain `trans + scale * (tmp * -(r + l))`. Render-only (shadow / refraction texture matrices) |
| 5 | MTXLightPerspective: invalid products give Gekko's default NaN | x86's FFC00000 | `fp::invalid_nan` / `fp::fmuls`. Render-only |

Bugs 1, 2 and 5 only change NaN bits, and job G's census (nan.md) found no NaN reaching hashed state. Bug 4 is
render-only. Bug 3 can change sim state, but only where a PS routine's result is a single denormal; the
regression set below is the check.

**Not fixed, NaN-only.** With two NaN operands, or a NaN met by a negation, the engine still differs from retail in
NaN sign or payload (the fp.rs known gap). Seen in lbVector_RotateAboutUnitAxis, Rotate, ApplyEulerRotation,
CreateEulerMatrix, CosAngle, CrossprodNormalized, EulerAnglesFromPartialONB, PSMTXRotAxisRad, MultVecSR,
C_MTXLookAt and HSD_MtxSRTQuat, on synthetic NaN and inf inputs only. Every referee mismatch left in every capture
of this round is of that kind. The single exception is lbColl_80006E58, below.

## Per-test outcome

Measured on the laptop at 435b7ae25 + this branch; "C" is the frozen x86 expected file.

| test | before | cause | retail check | outcome |
|---|---|---|---|---|
| melee_fighter ftdmgfall_ref | 51 non-NaN diffs | op 1 / 2 (18): retail inlines calcShift in ftCo_80090594 as `fmadds; fctiwz; sth` (a negative shift stores fctiwz's low 16 bits); the C saturated through u32 and stored 0. op 6 (33): ftCo_DamageFall_Phys calls ft_80084DB0 (retail `bl ft_80084DB0`) through its TU's ext table, which the test did not hook | disassembly of ftCo_80090594 and ftCo_DamageFall_Phys; fctiwz semantics from the Dolphin intprobe | **pass**: 18 lines re-based, the ext hook set in the test |
| nan_rules | fail (release) | engine bug 1 | Dolphin nanprobe2 rows 21-25 | **pass** (engine fixed) |
| lbtu_lbtrigf | op 2 case 81 | engine bug 2 | referee: atan2f / acosf / asinf / atanf 1,600 calls, 0 mismatched after the fix | **pass** (engine fixed) |
| lbtu_lbvector | 250 cases differ from the C | the C is stale: retail equals the engine on 160 of the 250 (lbVector_Normalize, NormalizeXY, CosAngle, 8000DE38, Angle, AngleXY...); 90 differ from retail only in NaN bits | referee on every case. Functions whose callees the test stubs (Angle, CrossprodNormalized, EulerAngles*) were re-run with the real callees | **pass**: 160 lines re-based, 90 marked ` NAN` |
| oracle_hsd | 5,008 of 69,000 checks | the C is stale (C_MTX-style HSD math; the engine has the retail PS dataflow) | referee: HSD_MtxQuat, MtxGetRotation, MtxSRTQuat (both ps forms), MatToQuat, MatToEuler, AngleAxisToQuat: 10,500 calls, 0 non-NaN mismatches (150 NaN-only in SRTQuat) | **pass**: those 7 checks re-based (`ORACLE_HSD_REBASE`) |
| oracle (oracle_vectors) | passed; failed after fix 4 | MTXLightOrtho | referee (fix 4) | **pass**: 111 lightortho rows re-based (`ORACLE_REBASE`) |
| pure_mtx_pc | 385 lines | quat (382): PSMTXQuat, retail PS dataflow; lighto / lightp after fixes 4 and 5; 3 vnorm lines fixed by bug 1 | referee per call: quat 382, lighto 53, lightp 24 equal to retail; 1 lighto NaN-only | **pass**: re-based, 1 line ` NAN` |
| pure_mtx_world | 1 line (op0 133) | engine bug 1 (zero-vector normalize NaN sign) | nanprobe2 | **pass** (engine fixed) |
| tu_lbcollision | 13 cases | op 0 (11): the C's last hashed float is -0, the engine's +0 | referee lbColl_80006E58 on all 1,500 op-0 cases: the 11 equal retail | 11 lines re-based; **still fails**: op 1 (lbColl_80007BCC, 2 cases, not checked). Also open: retail differs from engine *and* C on 180 of 1,500 op-0 cases (NaN / inf where both builds give finite values, on synthetic inputs where the 4-entry Vec array aliases inputs and outputs). Not chased in this round |
| oracle_fog | line 67 op 9 | HSD_FogAdjInit with a NULL desc: retail `fctiwz; sth` of the viewport width (the engine's 65535 / 32767); the C's 2816 / 1408 are x86's truncation. The fog record carries the value forward, so every later row differs | disassembly of HSD_FogAdjInit; the other 700 differing rows are all narrow int fields (u8 / u16 packing), the int-audit class | **still fails**: not re-based. The rows after the first carry its state, so each other kind needs its own retail check |
| oracle_bytecode | 33 of 48,000 | 15: float->int of NaN / inf / out of range gives fctiwz's 80000000 against the C's 0 (int audit, 6c72a9dfa); 1 sign flip (ce011948 / 4e011948); 1 ULP; 1 result 0/1 | intprobe (fctiwz); the others not checked | **still fails**; 29 after this round's fixes |
| oracle_cobj | 50 (stops at 50) | first diffs: op 52 (roll2upvec, 1-ULP z of the up vector; the state hash agrees), then op 14 (SetRoll, the state diverges and cascades) | every leaf the test calls equals retail (355 calls). HSD_CObjGetUpVector's inlined roll2upvec does `fmuls, fmuls, fadds` (unfused, as the engine); fusing it as the C does still fails | **still fails**: TU glue not localised |
| pure_cobj_world | 89 lines (op15 / 17 / 18) | GetUpVector / SetRoll / GetViewingMtxPtr | leaves equal retail after fix 3 | **still fails**: 46 lines (43 fixed by bug 3, the FTZ fix) |
| oracle_tobj | 2,548 | PSMTXConcat denormals (bug 3) and TU-level differences | Concat equals retail after the fix | **still fails**: 2,615, since the C keeps the denormals retail flushes |
| oracle_ik, oracle_mobj, oracle_lobj, oracle_robj, oracle_generator | 4,596 / 1,850 / 563 / 1,088 / 50 | TU-level differences. The leaves they call (ik 111,849, robj 147,974, generator 11,526, lobj 1,426 calls) all equal retail; the likely causes are the DOL-measured unfused squares (fp-audit.md, 234bc0371) and the retail PS dataflow (b3760bc03, 9ccebc60f), which changed the engine without regenerating these C files | leaves only | **still fail**: stale-baseline suspects, not proven per function |
| oracle_lobj_complete | panic | `TODO: HSD_AObjInterpretAnim is not ported`: the test does not install the AObj hook that melee_link installs in the game (the function is ported and live-refereed, referee.md 10.5) | n/a | **still fails**: harness wiring |
| tu_particle, tu_psdisp | 17 / 38 cases | the last hashed word differs only in its sign bit (a signed zero or a NaN sign) | not checked | **still fail** |
| tu_object, tu_state_native, tu_tev_native | 50 / 121 / 796 cases | one op each (0, 4, 0) | not checked | **still fail** |
| tu_cobj, dobj, fog, jobj, mobj, pobj, tobj, wobj, lbcardnew | thousands of cases from op 0 case 0 | the state hash differs from the first case: the mtu glue / walker, not float (triage.md: retyped fields filled differently since the C data was regenerated) | n/a | **still fail**: harness / data, not engine |
| tu_lbheap | line 1 | the log hash differs from the first op (same log text) | n/a | **still fails**: harness |

**Totals.** 8 targets pass now that failed before (ftdmgfall_ref, nan_rules, lbtu_lbtrigf, lbtu_lbvector, oracle_hsd,
pure_mtx_pc, pure_mtx_world, plus oracle kept passing). The other 27 runtime targets still fail; the table gives
the cause found so far for each.

**melee_world / melee_core.** 59 melee_world targets fail on the laptop in oracle mode, the same 59 at 435b7ae25 and with this branch (same target list; not triaged here). melee_core passes.

## How to rerun

```
set -a; . ~/melee_out/staletests/ref.env; set +a            # REFEREE_DOL (private copy, never printed)
ORACLE_TARGET_DIR=<private>/oracle-ref bash tools/rust-port/oracle_tests.sh -p melee_runtime --features melee_runtime/referee --test <t> --no-run
MTU_ALL=1 MELEE_REFEREE_OUT=cap.txt MELEE_REFEREE_MAX=100000 <test binary>
mex-import referee --capture cap.txt --out rep          # rep/mismatches.tsv: function, source, frame, what
```

## melee_items oracle_round5 / oracle_round13 (2026-11-30, port/refrisk)

Three stale x86-64 C expectations, each checked against main.dol (the engine follows retail):

| case | retail | x86-64 C | change |
|---|---|---|---|
| R13_80285300 | `addi r3, r3, 0x1C` (8028530C): attrs + 0x1C, the GC record (the engine's word-swapped special attributes) | &attrs->x1C = 0x28 (three 8-byte pointers) | assert 0x1C, hash the C's 0x28 |
| R5H_PEACHTURNIP_EVTUNK (case 3 on) | compares / clears the word at item+0xDE4 (802BDA14..28), xDE8_scl at +0xDE8 | 8-byte owner over the C's xDE8 slot | the case mirrors the C's var words around the call (the port keeps the GC slots since c28807b1c) |
| R5H_802F23AC_FMA (hidden behind the case above) | fmuls x3 + fadds x2, not fused (802F23D0..E4) | clang contraction: fmadds(dz, dz, fmadds(dx, dx, dy * dy)) | check the port's unfused form, hash the C's |

Seen on the way, not changed: `melee_fighter` tu_ftCo_Damage fails at op 0 case 3 on clean rust-port (7,174 of 37,200
lines differ from tests/data/tu_ftCo_Damage.txt on this laptop); its output is identical with and without the
ftCo_8008DA4C change (ORACLE_BLESS diff), so the harness does not reach a 0-percent hit.
