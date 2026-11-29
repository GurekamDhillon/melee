# Attribute reapply (ftCo_800D105C): every path, the retail evidence, the tests

`ftCo_800D105C` (ftchangeparam.c) rebuilds a fighter's attributes from its DAT and then applies the modifiers in this
order: `co_attrs = *ft_data->x0`, then `x294_itPickup` and `x2C4`. After that come size (`ftCo_800CF6E8` and the pickup
offsets), bunny hood (`Fighter_804D6520`), metal (`Fighter_804D651C`) and `x2229_b1` (`Fighter_804D6518`). Then comes the
per-kind entry `ftKindCalcIndiviParamTable[kind]` (`ftXx_Init_LoadSpecialAttrs`: `dat_attrs = ext_attr`), then
`ftCo_800D0CBC` (Kirby / Jigglypuff `x2D0->x14[0..x28] *= size x bunny x14 x metal x4`, in place), and last DK's `x2CC`
x14 / x18 / x1C size scale (in place, when `x2222_b0`). Because the last two scale in place, the per-kind reload has to
run on every reapply. 9e2e35d43 fixed the engine seam (`gw_Mex_OnReapplyAttrDispatch`), which had skipped it (notes/regress-set.md, ps_items 4196).

## Retail call chains (main.dol)

How these were found: the `bl` / `blrl` sequence of each function was read from the retail DOL (symbols.txt sizes). A
`bl` graph walk from each entry checked whether it reaches `ftCo_800D105C`, `ftCo_800D0FA0`, `ftCo_800CF6E8` or
`ftCo_800D0CBC`. The live referee (referee.md section 10) does not cover these functions: `Fighter_804D6524` / `6520` /
`651C` / `6518` and `ft_data` are not in its sync table. So the order was checked against the DOL and the decomp, and
the values are checked by the tests below.

| path | retail chain | Rust |
|---|---|---|
| bunny hood on | `ftCommon_8007FA58` -> `ftCommon_8007F948` (x197C, x2014) -> `ftCo_800D105C` -> `ft_80081C88` (a hood already on only refreshes x2014: no reapply) | ftcommon.rs `ftcommon_8007fa58` |
| bunny hood off | `ftCommon_8007F9B4` (x197C = NULL) -> `ftCo_800D105C` -> `ft_80081C88`; from the x2014 timer (fighter.c), the damage drop (fighter.c), death (ft_0D31.c) | `ftcommon_8007f9b4` |
| metal on | `ftLib_ApplyMetalBox` -> `ftCo_800C8348` (timer / health; enableMetal once) -> `ftCo_800D105C` -> `ft_80081C88` (a second box reapplies too) | ftlib.rs, ftmetal.rs |
| metal off | `ftCo_800C8540` (unless always metal) -> `ftCo_800D105C` -> `ft_80081C88` -> `ft_800C8170` -> `ftCommon_80080474`; also `ftCo_800C8438` (always-metal reset) | ftmetal.rs |
| super mushroom grow / expiry | `ftCo_800D15D0` (to = `mv.co.walk.fast_anim_frame`) / `ftCo_800D1B04` (to = `x34_scale.x`) -> `ftCo_800D2770` -> `ftLib_SetScale` -> `ftCo_800D105C` -> `ftCamera_80076064` -> `ft_80081C88` | ftCo_KinokoGiantStart/End.rs, ft_0d27.rs |
| poison mushroom shrink / expiry | `ftCo_800D1F6C` / `ftCo_800D23F4` -> `ftCo_800D2770` (as above) | ftCo_KinokoSmallStart/End.rs |
| starman | `ftColl_8007B7FC`: x221D_b6, x2004, colour overlay, `ft_80088080`. **No reapply** | ftcoll.rs |
| Kirby copy gain / loss | `ftKb_SpecialN_800F1BAC` (800F190C, the `ftKb_Init_803C9CC8[kind*2]` hat-load callback, 800F16D0) / `ftKb_SpecialN_800F5D04` (800F19AC, 800F190C, 800EEEC4, the star item). All 50 `ftKb_Init_803C9CC8` entries load or free the hat JObj and dynamic bones only. **No reapply** | ftkirby.rs, ftkirbyspecialn.rs |

Other callers, which these tests do not exercise: `Fighter_Spawn` (fighter.c), the Zelda / Sheik transform copy
(`ftCommon_8007EFC8`, ftcommon.c, on the new fighter), and the script_game LAB paths. The Rust order of every chain above
matches retail.

## Tests: `rust/melee_engine/tests/reapply_attrs.rs`

The tests run on the engine's installed wiring (`melee_link::install` + `install_retail` + `seams::install` +
`geno_host::install`, as `Engine::boot` installs them), so the m-ex seam is the one the game runs. No disc is needed.
The fighters and multiplier tables are built in the test from dyadic values, so every product is exact. Kinds: Mario
(no in-place table), DK (`x2CC`), Kirby and Jigglypuff (`x2D0`). `Ft::check` recomputes the expected `co_attrs`
(gravity, weight, jump_v, dash_accel_mul, an unmodified field) from the DAT values and the current size / bunny / metal.
It also checks that `coll_data.x50` (`ft_80081C88`'s weight) and the ECB scale follow the reapply. Each kind's
`dat_attrs` must equal `ext_attr`, with exactly one scale of the in-place tables, and the per-kind entry must run once
per reapply.

- `reapply_runs_indivi_param_once_and_is_idempotent`: three reapplies with size 2 + bunny + metal. The result is the
  same each time.
- `bunny_hood_on_off`: hood on, a second hood (timer only, no reapply), hood off.
- `metal_box_on_off`: box on, a second box, metal + bunny, metal off with the hood kept, then all off.
- `mushrooms_grow_shrink_expire`: super grow (2.0), bunny while giant, super expiry, poison shrink (0.5), poison expiry.
- `mushrooms_two_fighters_interleaved`: Kirby (player 0) grows and Jigglypuff (player 4) shrinks in the same frames
  (`fn_800D2A3C` per frame, then the end callbacks).
- `kirby_copy_kept_across_reapply`: Kirby with Fox / Jigglypuff / no copy through metal + giant and back. The copy and
  ftKb_DatAttrs are right afterwards.
- `starman_does_not_reapply`: `ftColl_8007B7FC` leaves `co_attrs` / `dat_attrs` alone and makes no per-kind call.

Negative control: with the seam put back to pass no vanilla (the state before 9e2e35d43), 6 of the 7 tests fail. The
starman test is the one that still passes.

## The mushroom scale pair (fixed here)

`fn_800D299C` keeps the (from, to) scale pair in `mv.co.walk.middle_anim_frame` / `fast_anim_frame` (GC mv+0xC / +0x10,
the same words in retail). `fn_800D2A3C` (each frame) and `ftCo_800D15D0` / `ftCo_800D1F6C` (the end of the start state)
read it. Natively the two 8-byte `mushroom.x0` / `x4` callbacks put `x4` over +0xC and `x8` on +0x10. Because of that,
the port kept the pair in a static outside the fighter, indexed by `(player_idx & 3) * 2 + sub`. Player slots 4 / 5
(6-port modes) shared slots 0 / 1, so two overlapping mushroom transitions there read each other's pair.

The static was inside the rollback snapshot (all game-crate statics are), but outside the fighter. It was also not hashed,
and neither is mv (NHV1 does not hash mv). Now `gen/native_unions.py` gives `ftCommon_MotionVars_mushroom` a native layout
in which `x0` stays at native 0 (`fn_800D2890` stores it through
`unk_800D2890.x0`), `x8` sits on its GC word, and `x4` moves past common's native end (0x68). The walk pair therefore sits in
the fighter's own mv words, as in the C. GC offsets are unchanged.

The legacy C oracles (`tu_ftCo_KinokoGiantStart` / `SmallStart` / `SmallEnd`) were built natively, with the same
aliasing: `mushroom.x8` read the bits of `fast_anim_frame`. With the test inputs aliased the same way, all three matched
the C fully. Before this change GiantStart and SmallStart failed at op 1, the port's static against the C's mv. They were
re-blessed (tu_ftco_harness `ORACLE_BLESS`). In `tu_ft_0d27`, `fn_800D2A3C` (op 2) now matches the C in every case. Its
op 5 / 6 mismatches (300 each) were there before this change and are unchanged.
