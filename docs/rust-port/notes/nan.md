# NaN audit: can a NaN reach game state or a Slippi checksum? (2026-11-28, port/nanaudit)

Short answer: **no NaN reaches hashed state or the Slippi checksum in anything checked**, on the console or in the
engine. The only real NaN the engine makes in a match is render-side (MTXOrtho), and it now stores the console's bits.
The rest of the invalid operations the engine runs are thrown away: speculated divisions and padding lanes of
vectorised divisions. Evidence is in section 3.

## 1. Which NaN each side makes (Dolphin probes, not the C build)

The brief had the signs the wrong way round. **Gekko's default NaN is positive: 7FC00000** (double 7FF8...).
**x86's is negative: FFC00000** (SSE "real indefinite"). The probes run on Dolphin's interpreter
(`tools/rust-port/referee/nanprobe.c`, rows 0-30; `nanprobe2.c`, rows 0-28, new here;
`bash tools/rust-port/referee/run.sh nanprobe2 OUT`).

| case | Gekko (Dolphin) | x86 / plain Rust at run time | port |
|---|---|---|---|
| invalid op, no NaN operand: inf-inf, 0*inf, 0/0, inf/inf, fmadds 0*inf+1 (single, double, ps_mul, ps_sub) | 7FC00000 / 7FF8... | FFC00000 / FFF8... | `fp::fmadds`/`fmsubs`/`fnm*`/`fmadd` canonicalise; `fp::invalid_nan` for a plain op |
| one NaN operand | that NaN, quieted, sign and payload kept | same | same |
| two or three NaN operands | the first: frA, then frB, then frC | the one LLVM's instruction order picks | known gap (fp.rs), never seen in play |
| fneg, fabs, fnabs | sign-bit operations (a NaN's sign flips or clears) | same (xorps / andps) | same |
| fnmsubs / fnmadds with a NaN result | not negated | (no such op) | `fp::fnmsubs`/`fnmadds` |
| frsqrte: -x, +0, -0, -QNaN (nanprobe2 0-3) | 7FF8..., +inf, -inf, the NaN kept | (no such op) | `fp::frsqrte`, same |
| fres(0) (row 4) | +inf | - | `fp::fres`, same |
| fsel with a NaN frA (row 13) | selects frB | - | the port's `if a >= 0 {c} else {b}` does the same |
| frsp / stfs of a double NaN | sign kept, payload truncated | `as f32`: the same | same |
| fctiwz of +-NaN (rows 17-18); out of range (19-20) | 0x80000000; saturates (7FFFFFFF / 80000000) | cvttss2si: 0x80000000 for both NaN and any overflow; Rust `as`: 0 for NaN | `ppc::fctiwz` (semantics_lint I3 forces every float->int through it) |
| compares (fcmpu/fcmpo vs ucomiss) | unordered | unordered | identical, so a NaN steers every branch the same way on both |
| constant-folded NaN arithmetic (rustc/LLVM) | - | APFloat's positive NaN, not the run-time FFC00000 | tests use `black_box` |

So a NaN can only make the two sides differ through **stored bits**: a hashed float word, a `to_bits` test, a value
re-read by a sign-bit branch (`atan2f_fp`'s `sx == sy`), or a float->int conversion. A branch on a compare cannot differ.

PSVECNormalize of a zero vector (nanprobe2 rows 21-25): frsqrte(0) = inf, then `fnmsubs(inf, 0, 3)` is the default
NaN, and every component is 7FC00000. The port (`mtx::vec_normalize`, `melee_world::vec::ps_vec_normalize`) gets
x86's FFC00000 from `inf*0`. It then negates it (`-(n0*sqsum - 3)`), so it lands on 7FC00000 too. That is right by
coincidence, and it is now pinned by `melee_runtime/tests/nan_rules.rs`.

## 2. The sim's NaN sources (static audit)

| source | what the code does | can it make a NaN? |
|---|---|---|
| MSL `sqrtf` / `sqrtf_accurate` (math_ppc.h; `gekko::sqrtf`, `melee_world::mp::geom::sqrtf`, `melee_chara::pure::my_sqrtf`, the item copies) | `if x > 0 { 3 Newton steps on frsqrte } else { x }` | no: the square root of a negative returns the negative, as retail does |
| host `f32::sqrt`/`acos`/`atan2`/`powf`/`ln` | semantics_lint M1 bans them in the game crates. The hits left are host files: drive_draw, petey_model, the bytecode `ln` op, axdriver `powf` | not in the vanilla sim |
| `lbtrigf` `acosf` / `asinf` / `lb_sqrtf_fp` out of range | loads MSL's NaN constant (`MSL_TrigF_80400770`, 7FFFFFFF), then single-NaN propagation | same bits on both (a load, then one-operand ops) |
| `atan2f_fp` | branches on the operands' sign bits | only differs for a NaN operand of a different sign, and none occurs (section 3) |
| `lbVector_Normalize` / `NormalizeXY` | returns early on a zero length | no |
| PSVECNormalize of zero | see section 1 | yes, 7FC00000 on both |
| divisions by a game value that can be 0 (`x / len`, `1 / (r - l)`, item timers, IK) | plain `/` | 0/0 gives x86's sign. The census in section 3 lists the ones that run |
| float->int of a NaN | `ppc::fctiwz` / `cabi::f2i*` (0x80000000, then truncation) | Gekko-exact. `cabi`'s unit test still asserted Rust's 0 and now asserts i32::MIN |

## 3. Evidence that nothing reaches state

**Console side.** `tools/rust-port/nan/slpnan.py` reads every float field of every Pre-Frame (0x37), Post-Frame (0x38)
and Item Update (0x3B) event. A Slippi recording copies these words from the console's own game state. They cover
every float of the NHV1 fighter word except the CPU block and `frame_count`: position, self/kb/ground velocity,
percent, facing, hitlag, shield, the action frame. They also cover the items' position and velocity, and every float
of Slippi's desync checksum (`pos_x`, `pos_y`, `percent`).

All 7 sets were scanned (ext, hero, lunar, gang, lunar2, v320, rec1128): **12,432 files, 6,119,439,478 float words,
0 NaN, 0 inf.** The only words with an all-ones exponent are 7,743 `post.misc_as` values FFFFFFED..FFFFFFFF. Those are
-19..-1, integers in that union (Peach's actions 365/367, for example), not float NaNs.

**Engine side.** `melee_core::nanwatch` (`MELEE_NAN_WATCH=<file>`, in `golden` and `slpcheck`) clears MXCSR.IE before
each tick and logs the frames on which the tick set it. IE is set by every op that makes a NaN from non-NaN operands
(exactly the ops whose bits differ) and by a NaN or out-of-range float->int conversion. A NaN that only propagates does
not set it.

`MELEE_NAN_TRAP=<file>` adds `melee_engine::nantrap`, a census:
- the invalid exception is unmasked during the tick;
- the SIGFPE handler counts the instruction, masks the exception in the interrupted context and single-steps it with
  x86's masked result;
- SIGTRAP unmasks it again.

So every such instruction is counted and the run's results are unchanged. The 4 gate goldens with the watch on still
match their CSVs 1801/1801/3601/3601. In census mode the handlers clear IE, so the `.nan` file stays empty and the trap
file is the record.

Census runs, all addresses resolved with addr2line (release build, `--full` slpcheck, all 16 replays `match`):
- the gate goldens pad_falcon_fox_fd and cpu_peach_samus_ys_items;
- 16 replays picked for content: 4-player, teams, ICs, Kirby copies, Peach, Zelda/Sheik, Link, G&W, Ness, Samus,
  Stadium, and 6 rec1128 item/stage recordings. That is 148,194 frames.

| site | hits (16 replays) | what it is | reaches state? |
|---|---|---|---|
| `mtx::ortho` (`MTXOrtho`) | 183,846: every frame | a zero-width box (the engine builds one every tick): `tmp = 1/0 = inf`, then `inf * -0` | a real NaN in a projection matrix, render-side, never hashed. **Changed:** the three products go through `fp::invalid_nan` and store 7FC00000 as retail's fmuls does |
| `mpCheckFloor` / `mpCheckCeiling` / `mpCheckLeftWall` / `mpCheckRightWall` (inlined `mpLineIntersection`) | 1,789 / 6 / 1,789 / 1,022 | `t = .../area`: a `divsd` LLVM hoisted above the `abs(area) > 0.0001` guard | no: the quotient is used only when the guard holds |
| `ftParts_JObjMakePositionMtx` (`1/scale`) | 29,883 (one hero replay, a z-scaled fighter) | `divps` of `[1,1,0,0] / [sx,sy,0,0]` (movsd zeroes the upper lanes) | no: only lanes 0-1 are used |
| `lb_020A` IK (`len_ab` / `cos1` / `cos2`) | 1,410 | packed `divps`, whose upper lanes are constant padding or stale register bits | no: only lanes 0-1 are used |
| `itBombhei_Logic6_Spawned`, `it_8029DD58` (Link bomb) | 4 / 6 | packed `divps` of two timer reciprocals, upper lanes 0/0 | no: lanes 0-1 only, and the divisor is nonzero |

Every tier-1 replay in the census matches the recorded Post-Frame field for field. A NaN in any compared field on
the engine side would have been a mismatch (the console never had one), and slpcheck found none.

Not covered: the NHV1 CPU block floats (`x38`/`x3C`/`x40`) and `frame_count` are not in a Slippi record. The gate
goldens hash them and match, and the census shows no invalid op in the CPU code. Some sites the census did not reach
could still make a NaN on unusual input; such a site would show up in a census run (command in section 5).

## 4. What changed

- `melee_runtime::mtx::ortho`: the three NaN-producing products use `fp::invalid_nan`, so they store Gekko's default
  NaN. Render-only, and hash-neutral: the goldens are unchanged.
  - `melee_runtime/tests/data/pure_mtx44.txt`: 11 ortho lines re-blessed from the engine. The old lines are the x86 C
    oracle's FFC00000. For each one, flipping the port's single 7FC00000 word back to FFC00000 gives the C's line
    exactly (checked by a throwaway test).
- `melee_runtime::cabi` unit test: `f2i32(NaN)` is 0x80000000 (fctiwz, Dolphin intprobe), not 0. It had failed since
  the int audit routed f2i32 through fctiwz.
- `melee_runtime/tests/nan_rules.rs` (new) pins the port's NaN results to the Dolphin rows. It covers:
  - frsqrte/fres specials;
  - fctiwz of both NaNs and out of range;
  - MSL sqrtf of negatives;
  - PSVECNormalize of zero;
  - MTXOrtho of a zero box.
- `melee_core::nanwatch`, `melee_engine::nantrap`, the hooks in `golden` / `slpcheck`, and `tools/rust-port/nan/slpnan.py`:
  diagnosis only. They are off unless the env vars are set, and read-only.
- `tools/rust-port/referee/nanprobe2.c`: the second Dolphin probe (section 1).

### The legacy C-oracle tests (ft0df_ref, ftdmgfall_ref, ftleaf_ref)

Their expected files are the cut-verbatim C compiled and run **natively on x86**. Their generators feed 7FC00000 (and,
in ftleaf, random bit patterns). For any case with a NaN input or an invalid op, the C's answer is x86's (FFC00000,
LLVM's operand order, cvttss2si's 0x80000000), not the console's. Re-basing them on the DOL referee is not possible
today. The leaf referee takes only f32 records, and the native-records referee needs live match records. These tests
build synthetic zeroed `Fighter`s with random fields (referee.md sections 7 and 10).

What they do now:
- A case still has to equal the C.
- A case that differs is excused only if it drew a NaN input or its run raised MXCSR.IE (`ie_take`, the same flag as
  nanwatch). The excused cases are counted and printed.
- Every other difference fails the test as before.

The console's NaN behaviour is checked by `fp::tests::gekko_nan_rules` and `nan_rules.rs` against Dolphin instead.

Results:

| test | before | now |
|---|---|---|
| ft0df_ref | failed (op 2 case 368, a NaN case) | pass; 1 case excused |
| ftleaf_ref | not run (cargo stopped at ft0df) | pass; 34 excused |
| ftdmgfall_ref | failed (triage.md) | fails; 2,084 excused. The 51 left have no NaN input and no invalid op: op 1 `calc_shift` (11), op 2 (7), op 6 (33, a missing hook call). These are pre-existing engine-vs-C differences, not NaN ones, and are left for a fighter lane |

### Regression and gate

- Full regression set: 1,593 rows of `regress.tsv` (`hard_desync_sweep.sh`, JOBS=8, run on the desktop at 72beb7c36).
  Compared with the 625161283 rows: 0 changed fields across status / first_divergence / first_hard. The 5 hard
  desyncs are the known ones.
- `cargo check -p melee --features real-net`: OK.
- `RELEASE=1 gate.sh` at 7fb9c93fb (laptop): every correctness check OK. Goldens 1801/1801/3601/3601, synctest 0
  mismatches, audio, sfx, baselines, logic lint. Semantics lint (no nightly toolchain) and snapguard (a loaded laptop) fail
  there as they always do.

## 5. How to rerun

```
python3 -I tools/rust-port/nan/slpnan.py -j 4 <replay dirs>                     # console side
MELEE_NAN_WATCH=f.nan MELEE_NAN_TRAP=f.trap melee slpcheck --slp R.slp --full    # census (or `melee golden ...`)
awk '{print "0x"$1}' f.trap | addr2line -f -i -C -e build/cargo/release/melee    # sites
MELEE_NAN_WATCH=f.nan MELEE_NAN_TRAP=1 gdb --args melee ...                      # stop at the first one
```
