#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Insert DOL-referee entry hooks into the map-collision and hit / damage TUs, the legal stages' TUs and the moveset
item TUs (notes/referee.md 10.8).

    python3 -I tools/rust-port/referee/gen_entry_hooks.py [--check] [--strip] [-v]

Every `pub [unsafe] [extern "C"] fn` of the files in FILES whose name is a retail .text function (or its lower-case seam form, ftcoll_8007925c for ftColl_8007925C), with no referee hook
yet anywhere in rust/, and whose parameters all map to a referee argument, gets a first statement

    melee_core::referee_native!(NAME, [ARGS], v|i|f, NAME(params)); // referee: entry hook (gen_entry_hooks.py)

(after its fn-identity and `ct!` lines): the retail function then runs in the Gekko interpreter on the engine's live
records before the Rust port, and the two are compared (live_referee.rs). Without the `referee` feature the macro is
empty. Arguments: a gobj -> R(x, "HSD_GObj"); a pointer to a GC record (CollData, HitCapsule, Item, Fighter, ...) ->
R(x, "Record"); a pointer to f32 / int words (Vec, Vec3, Mtx, *mut i32, *mut f32) -> P(x, bytes); an integer or bool
-> I(x) (melee_types' integer typedefs too: GroundOrAir, MatchOutcome); f32 -> F(x); a code pointer (an Option fn
field type or a Rust `fn(..)` alias such as ft_081b.rs `Ev`) -> R(f, "") (mapped by its retail address); a matrix row
pointer (MtxPtr, *mut [f32; 4]) -> P(m, 48); &Vec3 / &mut Vec -> P(v, 12). A record or gobj pointer return is compared
as the object retail's handle names (`p`). A parameter of any other type (a struct by value, *mut c_void, a
pointer-to-pointer, a Rust-only record) leaves the function unhooked; -v lists them. --strip removes the generated lines (they are marked), --check reports whether the files are up to date.
"""
import os
import re
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
RUST = os.path.join(ROOT, "rust")
FILES = [
    "melee_world/src/tu/mpcoll.rs", "melee_world/src/tu/mplib.rs", "melee_world/src/tu/mpisland.rs",
    "melee_runtime/src/tu/lbcollision.rs",
    "melee_fighter/src/tu/ftcoll.rs",
    "melee_items/src/tu/itcoll.rs", "melee_items/src/tu/itgroundcoll.rs",
] + [
    # the stages a Slippi online match can run (the six legal ones) and the shared ground code (not the render TUs
    # grdisplay / grmaterial)
    f"melee_world/src/tu/{g}.rs" for g in "ground grdatfiles granime grlib grdynamicattr grzakogenerator stage grbattle grlast "
                                         "groldpupupu grizumi grstory grpstadium".split()
] + [
    # the item core and the item kinds a moveset creates (covmap agg.py ONLINE_IT_KINDS)
    f"melee_items/src/tu/{t}.rs" for t in "item it_26B1 itspawn itdrop it_3F14 it_2725 ithitbox itmaplib iteffect itanimlist "
                                         "it_279C it_3F2F itzako".split()
] + [f"melee_items/src/tu/{k}.rs" for k in __import__("re").findall(r'"([^"]*)"', open(os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "..", "covmap", "agg.py")).read().split("ONLINE_IT_KINDS = (")[1].split(").split()")[0]) for k in k.split()] + [
    # the "other" bucket, first round (coverage-map.md section 8): the TUs of the 500 unchecked functions with the most
    # calls in the tier-1 online set (fighter internals, player, lb, gm in-match, the HSD animation / matrix / object
    # paths), render, audio, HUD, effects, file / card IO and menus left out
    "melee_runtime/src/tu/fobj.rs",
    "melee_runtime/src/tu/mtx.rs",
    "melee_runtime/src/tu/jobj_ptr.rs",
    "melee_runtime/src/tu/jobj.rs",
    "melee_items/src/tu/jobj.rs",
    "melee_fighter/src/tu/ftparts.rs",
    "melee_runtime/src/tu/list.rs",
    "melee_runtime/src/tu/lb_00B0.rs",
    "melee_fighter/src/tu/ftCo_09f4.rs",
    "melee_runtime/src/tu/gobj.rs",
    "melee_runtime/src/tu/aobj.rs",
    "melee_runtime/src/tu/hsd_3910.rs",
    "melee_items/src/tu/ftlib.rs",
    "melee_world/src/tu/camera.rs",
    "melee_fighter/src/tu/player.rs",
    "melee_runtime/src/tu/random.rs",
    "melee_modes/src/tu/gm_1A36.rs",
    "melee_fighter/src/tu/plbonus.rs",
    "melee_fighter/src/tu/ftCo_0A01.rs",
    "melee_runtime/src/tu/quatlib.rs",
    "melee_modes/src/tu/gmmain_lib.rs",
    "melee_runtime/src/tu/lbanim.rs",
    "melee_runtime/src/tu/controller.rs",
    "melee_world/src/tu/gm_1a3f.rs",
    "melee_modes/src/tu/gmscene.rs",
    "melee_modes/src/tu/gmvs.rs",
    "melee_fighter/src/tu/pltrick.rs",
    "melee_runtime/src/tu/hsd_3A76.rs",
    "melee_runtime/src/tu/lb_00F9.rs",
    "melee_runtime/src/tu/hsd_3915.rs",
    "melee_chara/src/tu/ftpurin.rs",
    "melee_runtime/src/tu/robj.rs",
    "melee_modes/src/tu/gmpause.rs",
    "melee_fighter/src/tu/ftCo_Jump.rs",
    "melee_fighter/src/tu/ftanim.rs",
    "melee_fighter/src/tu/ftaction.rs",
    "melee_fighter/src/tu/fighter.rs",
    "melee_world/src/tu/ftlib.rs",
    "melee_fighter/src/tu/plbonuslib.rs",
    "melee_runtime/src/tu/lb_00CE.rs",
    "melee_fighter/src/tu/ft_0899.rs",
    "melee_fighter/src/tu/ft_0d31.rs",
    "melee_fighter/src/tu/ftCo_CapturePulled.rs",
    "melee_chara/src/tu/ftkirby.rs",
    "melee_fighter/src/tu/ftCo_Attack100.rs",
    "melee_fighter/src/tu/ftCo_SpecialS.rs",
    "melee_fighter/src/tu/ftCo_Bury.rs",
    "melee_fighter/src/tu/ftdynamics.rs",
    "melee_runtime/src/tu/lbcommand.rs",
    "melee_fighter/src/tu/ftCo_FallSpecial.rs",
    "melee_fighter/src/tu/ftCo_HammerWait.rs",
    "melee_runtime/src/tu/jobj_world.rs",
    "melee_runtime/src/tu/spline_world.rs",
    "melee_runtime/src/tu/mtx_world.rs",
    "melee_fighter/src/tu/ftCo_Catch.rs",
    "melee_fighter/src/tu/ft_081b.rs",
    "melee_fighter/src/tu/ftCo_SpecialAir.rs",
    "melee_fighter/src/tu/ftCo_ItemThrow.rs",
    "melee_fighter/src/tu/ftCo_JumpAerial.rs",
    "melee_fighter/src/tu/ftCo_AttackAir.rs",
    "melee_fighter/src/tu/ftCo_AppealS.rs",
    "melee_fighter/src/tu/ftCo_EscapeAir.rs",
    "melee_fighter/src/tu/ftCo_DownAttack.rs",
    "melee_chara/src/tu/ftpeachfloat.rs",
    "melee_fighter/src/tu/ftCo_ItemParasolOpen.rs",
    "melee_fighter/src/tu/ftCo_Guard.rs",
    "melee_fighter/src/tu/ftCo_StopCeil.rs",
    "melee_fighter/src/tu/ftCo_AttackS4.rs",
    "melee_fighter/src/tu/ftCo_AttackHi4.rs",
    "melee_fighter/src/tu/ftCo_AttackLw4.rs",
    "melee_fighter/src/tu/ftCo_AttackS3.rs",
    "melee_fighter/src/tu/ftCo_AttackHi3.rs",
    "melee_fighter/src/tu/ftCo_AttackLw3.rs",
    "melee_fighter/src/tu/ftCo_Attack1.rs",
    "melee_fighter/src/tu/ftdata.rs",
] + [
    # the "other" bucket, phase 3 (coverage-map.md 8.2): the TUs of the next 500 unchecked functions by tier-1 online
    # calls; effects / particles, HUD and text, file / archive / heap IO, menus, debug and the GObj list plumbing
    # (proc queues, p-link / gx-link lists) left out
    f"melee_fighter/src/tu/{t}.rs" for t in "ftCo_Turn ftCo_Squat ftCo_Escape ft_0881 ftCo_Fall ftCo_Dash ft_084e ftwaitanim "
        "ftcmdscript ftcommon ftCo_Walk ft_0d4d ftCo_StopWall ftCo_09f7 ftCo_AttackDash ftcpuattack ftCo_KneeBend "
        "ftCo_HammerFall ftCo_Pass ft_08a1 ftCo_Throw ftCo_CliffAttack ftCo_Landing ftCo_JumpAerialF1 ftattacks4combo "
        "ftCo_Thrown ftCo_CliffClimb ftCo_CaptureWait ftco_0dc2 ftCo_CliffJump ftCo_CliffWait ftCo_TurnRun "
        "ftCo_LandingAir ft_0c31 ftCo_CatchPull ftCo_RunBrake ftCo_CatchWait ft_0892 ftCo_Run plstale ftswing "
        "ftpickupitem ftchangeparam ftCo_DownDamage ftCo_SquatWait ftCo_CatchAttack ftCo_Down ftCo_DownStand "
        "ftCo_FlyReflect ftCo_PassiveStand ftCo_DownBound".split()
] + [
    f"melee_chara/src/tu/{t}.rs" for t in "ftfoxappeals ftfoxspecialn ftfoxspeciallw ftkoopaspecialn ftdonkey ftseak ftkoopa "
        "ftcaptainspecialhi ftkirbyspecialn ftseakspecials ftyoshi ftsamusspecialn ftmewtwospecialn ftsamus "
        "ftfoxspecials ftsamusspeciallw0 ftpeachfloatattack ftmariospecialn ftcaptainspeciallw ftpeachspeciallw "
        "ftpeachspecialhi ftpopospeciallw ftyoshispecialhi ftsamusspeciallw1 ftseakspecialn ftpopospecials "
        "ftlinkspecialhi ftluigispecialn ftlinkspeciallw ftfalco ftpopospecialn ftmariospeciallw ftmariospecials".split()
] + [
    "melee_chara/src/adapt.rs",
    "melee_modes/src/tu/lb_013B.rs",
    "melee_modes/src/tu/lb_020A.rs",
    "melee_modes/src/tu/gm_1601.rs",
    "melee_modes/src/tu/gm_1879.rs",
    "melee_runtime/src/tu/lblanguage.rs",
    "melee_runtime/src/tu/lbbgflash.rs",
    "melee_runtime/src/tu/globals.rs",
] + [
    # the "other" bucket, phase 4 (coverage-map.md 8.3): the TUs of the next 500 unchecked functions by tier-1 online
    # calls after phase 3; effects / particles, HUD and text, file / archive / heap / DVD / card IO, menus, debug, the
    # scene loop (gm_1A3F) and the GObj / class plumbing left out, as in phase 3
    f"melee_fighter/src/tu/{t}.rs" for t in "ftCo_PassiveWall ftmetal ftCo_Ottotto ftCo_PassiveCeil ftCo_CargoThrow ft_0819 "
        "plattack ftCo_Lift ftCo_SquatRv ftCo_CargoJump pl_040d ftco_09c4 ftCo_FallAerial ftCo_Passive ftCo_CargoTurn "
        "ftCo_CargoWalk ftCo_CargoWait ftCo_Shouldered ftCo_MissFoot".split()
] + [
    f"melee_chara/src/tu/{t}.rs" for t in "ftfox ftlinkspecialn ftmars ftlinkattackair ftnessspecialhi ftdrmario ftgamewatch "
        "ftfoxspecialhi ftclink ftpurinspecialn ftluigi ftlinkspecials ftluigispecials ftgamewatchattackair ftmewtwo "
        "ftpikachuspeciallw ftpeach ftpopo ftyoshispecials ftnanaspecials ftnessattacks4 ftcaptain ftpopospecialhi "
        "ftpikachuspecialhi ftnanaspecialhi ftgamewatchspecialhi ftgamewatchattacklw3 ftmarsspecials ftcaptainspecials "
        "ftganon ftnessspecials".split()
] + [
    "melee_modes/src/tu/gm_17DB.rs",
    "melee_modes/src/tu/gm_16A2.rs",
    "melee_world/src/tu/gm_16a2.rs",
    "melee_modes/src/tu/lb_0219.rs",
    "melee_fighter/src/tu/ftcamera.rs",
] + [
    # the move matrix (notes/referee.md 10.18): every TU of the 26 legal fighters, so their specials' Enter / helper
    # functions (called directly, not through a state table, so never named by a dynamic call) are checked too; the
    # single-player fighters (Master / Crazy Hand, Giga Bowser, the wireframes, Sandbag) left out
    f"melee_chara/src/tu/{f}" for f in sorted(os.listdir(os.path.join(RUST, "melee_chara/src/tu")))
    if f.startswith("ft") and f.endswith(".rs") and not re.match(r"ft(boy|girl|crazyhand|masterhand|gkoopa|sandbag|mariostrings|inl)", f)
]
MARK = "// referee: entry hook (gen_entry_hooks.py)"
# a top-level one-line function: (head, _, name, params, ret, body)
ONELINE = re.compile(r'(?m)^(((?:pub(?:\(crate\))? )?(?:unsafe )?(?:extern "C" )?fn (\w+)\s*\(([^)\n]*)\)\s*(?:->\s*([^{()\n]+?))?\s*))\{ (.*\S) \}[ \t]*\n')
SKIP = re.compile(r"(Release|Free|Remove|Destroy|Unref|Delete|Dealloc|Destruct|_free|_remove|_release|_destroy|ObjAlloc|ClassInfo|_Alloc|Alloc$)")
INTS = {"i32", "u32", "i16", "u16", "i8", "u8", "s32", "s16", "s8", "bool", "enum_t", "isize", "usize", "c_int",
        "c_uint", "FtPartIdx", "FighterKind", "ItemKind", "HurtCapsuleState", "MotionFlags", "CollLineKind"}
WORDS = {"Vec": 12, "Vec3": 12, "Vec2": 8, "Vec4": 16, "Mtx": 48, "Quaternion": 16, "f32": 4, "i32": 4, "u32": 4, "s32": 4}
# by name: fn_80166A8C stores a u16 through its Vec3* (psq_st quantize, gm_1601.rs), which P()'s native-word mapping
# cannot show byte for byte
SKIP_NAMES = {"fn_80166A8C"}
# not teardown: the per-frame checks whether a move's item should go (ftGw_AttackAirN_ItemCheckParachuteRemove,
# ftMt_SpecialN_CheckShadowBallRemove, ftNs_AttackS4_CheckNessBatRemove), sim logic despite the "Remove"
KEEP = re.compile(r"Check\w*Remove$")
# hooked with the return not compared: the C returns its MatchEnd* argument through an int (gm_1601.rs `arg0 as usize as
# i32`), a guest handle on one side and native pointer bits on the other; their stores are compared
RET_IGNORE = {"fn_80165AC0", "fn_80165FA4", "fn_801661E0",
              # returns the address of gm_16A2's .bss block lbl_8046B488, which the sync does not register (retail's
              # guest address against the native static)
              "gm_1601_GetUnkData",
              # declared u32 with no return statement: retail's r3 is whatever HSD_JObjSetTranslate left there; its one
              # caller (the shadow ball's UnkMotion7 physics) drops it (notes/referee.md 10.18)
              "it_802C4D10"}
SCALARS = set()
GOBJ = {"HSD_GObj", "Fighter_GObj", "Item_GObj", "Ground_GObj"}
SIG = re.compile(r'(?m)^((?:pub(?:\(crate\))? )?(?:unsafe )?(?:extern "C" )?fn (\w+)\s*\(([^)]*(?:\([^)]*\)[^)]*)*)\)\s*(?:->\s*([^{()]+?))?\s*\{)[ \t]*\n')


def scalar_aliases():
    # melee_types' C typedefs of integer enums / flags (GroundOrAir, MatchOutcome, ...): integers
    gen = open(os.path.join(RUST, "melee_types/src/gen.rs")).read()
    return set(re.findall(r"(?m)^pub type (\w+) = (?:u32|i32|u16|i16|u8|i8);", gen))


def records():
    gen = open(os.path.join(RUST, "melee_types/src/gen.rs")).read()
    return set(re.findall(r"(?m)^impl GcDecode for (\w+) \{", gen))


def hooked_elsewhere():
    out = set()
    for dp, _, fs in os.walk(RUST):
        if os.sep + "target" in dp:
            continue
        for f in fs:
            if f.endswith(".rs"):
                for l in open(os.path.join(dp, f), encoding="utf8", errors="replace"):
                    if MARK in l:
                        continue
                    out.update(re.findall(r"referee_(?:native|leaf|call)!\(\s*(\w+)", l))
    return out


def arg_of(name, ty, recs, alias):
    ty = alias.get(ty.strip(), ty.strip())
    ty = re.sub(r"\s+", " ", ty)
    # a module path names the same type (mt::ColorOverlay, melee_types::Vec)
    ty = re.sub(r"\b(?:mt|melee_types|crate::types|types)::", "", ty)
    if ty in INTS or ty in SCALARS:
        return f"I({name})"
    if ty == "f32":
        return f"F({name})"
    m = re.fullmatch(r"&(?:mut )?(\w+)", ty)
    if m and alias.get(m.group(1), m.group(1)) in recs:
        return f'R({name} as *const _ as *mut u8, "{alias.get(m.group(1), m.group(1))}")'
    # a reference to f32 / int words (&Vec3, &mut Vec)
    if m and alias.get(m.group(1), m.group(1)) in WORDS:
        return f"P({name} as *const _ as *const u8, {WORDS[alias.get(m.group(1), m.group(1))]})"
    # a matrix row pointer (MtxPtr, *mut [f32; 4]: an Mtx, 3 rows)
    if re.fullmatch(r"\*(?:mut|const) \[f32; 4\]", ty):
        return f"P({name}, 48)"
    # a Rust fn pointer to a ported retail function (ft_081b.rs `Ev = fn(G)`): mapped by its retail address
    if re.fullmatch(r"(?:unsafe )?(?:extern \"C\" )?fn\(.*\)(?: -> [\w:]+)?", ty):
        return f'R({name} as *mut u8, "")'
    m = re.fullmatch(r"\*(?:mut|const) (\w+)", ty)
    if m:
        t = alias.get(m.group(1), m.group(1))
        if t in GOBJ:
            return f'R({name}, "HSD_GObj")'
        if t in WORDS:
            return f"P({name}, {WORDS[t]})"
        if t in recs:
            return f'R({name}, "{t}")'
        return None
    if re.fullmatch(r"(?:HSD_GObjEvent|HSD_GObjPredicate|Option<unsafe extern \"C\" fn\(.*\)(?: -> \w+)?>)", ty):
        return f'R({name}.map_or(core::ptr::null_mut(), |f| f as *mut u8), "")'
    return None


def ret_of(ty, recs, alias):
    if ty is None or ty.strip() in ("", "()"):
        return "v"
    t = alias.get(ty.strip(), ty.strip())
    if t in INTS or t in SCALARS:
        return "i"
    # a pointer to a GC record (or a gobj): compared as the native object retail's handle names
    m = re.fullmatch(r"\*(?:mut|const) (\w+)", t)
    if m and (alias.get(m.group(1), m.group(1)) in recs or alias.get(m.group(1), m.group(1)) in GOBJ):
        return "p"
    if t == "f32":
        return "f"
    return None


def main():
    global SCALARS
    strip = "--strip" in sys.argv
    recs = records()
    SCALARS = scalar_aliases()
    symtxt = open(os.path.join(ROOT, "config/GALE01/symbols.txt")).read()
    syms = set(re.findall(r"(?m)^(\w+) = \.text:", symtxt))
    # a static (scope:local) is hooked only in the Rust file of its own C TU (splits.txt): `reset` is ftpeachspecials.c's
    # (8011C2F4), and the Rust statics of that name in ftpeachspecialn / ftyoshispeciallw / itmariocape (inlined in
    # retail, no symbol) ran Peach's side-B reset as their retail side (notes/referee.md 10.18)
    tu_text = [(int(a, 16), int(b, 16), os.path.splitext(os.path.basename(t))[0].lower()) for t, a, b in re.findall(
        r"(?m)^(\S+\.c):\n\s*\.text\s+start:0x([0-9A-F]+) end:0x([0-9A-F]+)", open(os.path.join(ROOT, "config/GALE01/splits.txt")).read())]
    # (a name several TUs define is keyed only as name@ADDR by the referee and stays as it was)
    count = {}
    for n in re.findall(r"(?m)^(\w+) = \.text:", symtxt):
        count[n] = count.get(n, 0) + 1
    local_tu = {}
    for n, a in re.findall(r"(?m)^(\w+) = \.text:0x([0-9A-F]+); // type:function size:0x[0-9A-F]+ scope:local", symtxt):
        if count[n] == 1:
            a = int(a, 16)
            local_tu[n] = next((t for lo, hi, t in tu_text if lo <= a < hi), None)
    # the seam ports named in lower case (ftcoll_8007925c for ftColl_8007925C): the retail name by address suffix
    lower = {x.lower(): x for x in syms if re.search(r"_[0-9A-F]{8}$", x)}
    hooked = hooked_elsewhere()
    stale = n_all = 0
    for rel in FILES:
        p = os.path.join(RUST, rel)
        src = open(p, encoding="utf8").read()
        old = src
        src = "".join(l for l in src.splitlines(True) if MARK not in l)
        if not strip:
            alias = {a: b.strip() for a, b in re.findall(r"(?m)^(?:pub )?type (\w+) = ([^;]+);", src)}
            # the gobj alias imported from a sibling module (`use crate::ft084e::{G, ..}`, `G as G_ftcommon3`): every
            # crate's `G` is `*mut HSD_GObj`
            alias.setdefault("G", "*mut HSD_GObj")
            for a in re.findall(r"\bG as (\w+)", src):
                alias.setdefault(a, "*mut HSD_GObj")
            def plan(fname, params, ret):
                name = fname if fname in syms else lower.get(fname) if re.search(r"_[0-9a-f]{8}$", fname) else None
                if name is None or name in hooked:
                    return None
                if name in local_tu and local_tu[name] != os.path.splitext(os.path.basename(rel))[0].lower():
                    return None
                # object teardown: retail would run on a record the native code is freeing (JObjRelease under
                # HSD_GObjFree read freed memory); allocator / class plumbing likewise
                if (SKIP.search(name) and not KEEP.search(name)) or name in SKIP_NAMES:
                    return None
                args, names = [], []
                for prm in [x.strip() for x in re.split(r",(?![^<(]*[>)])", params) if x.strip()]:
                    pm = re.fullmatch(r"(?:mut )?(\w+)\s*:\s*(.+)", prm)
                    a = arg_of(pm.group(1), pm.group(2), recs, alias) if pm and pm.group(1) != "_" else None
                    if a is None:
                        if "-v" in sys.argv:
                            print(f"skip {name} ({rel}): ({params}) -> {ret}")
                        return None
                    args.append(a)
                    names.append(pm.group(1))
                r = "v" if name in RET_IGNORE else ret_of(ret, recs, alias)
                if r is None:
                    if "-v" in sys.argv:
                        print(f"skip {name} ({rel}): ({params}) -> {ret}")
                    return None
                return name, args, names, r

            # a one-line function at the top level (`pub fn ftPartSetRotY(..) { melee_core::ct!(..); body }`): split
            # into lines so the hook gets its own (marked) line; the split stays when the hooks are stripped
            def split1(m):
                if plan(m.group(3), m.group(4), m.group(5)) is None:
                    return m.group(0)
                lead = re.match(r"(?:(?:melee_core::ct!\([^)]*\);|core::hint::black_box\([^)]*\);)\s*)*", m.group(6)).group(0)
                parts = re.findall(r"\S[^;]*;", lead) + [m.group(6)[len(lead):].strip()]
                return m.group(1) + "{\n" + "".join(f"    {x}\n" for x in parts) + "}\n"
            src = ONELINE.sub(split1, src)
            out, pos, n = [], 0, 0
            for m in SIG.finditer(src):
                fname, params, ret = m.group(2), m.group(3), m.group(4)
                pl = plan(fname, params, ret)
                if pl is None:
                    continue
                name, args, names, r = pl
                # insert after the fn-identity / ct! lines that open the body
                body_at = m.end()
                lines = src[body_at:].splitlines(True)
                k = 0
                while k < len(lines) and re.match(r"\s*(core::hint::black_box\(|melee_core::ct!\()", lines[k]):
                    k += 1
                at = body_at + sum(len(x) for x in lines[:k])
                indent = re.match(r"[ \t]*", lines[k] if k < len(lines) else "    ").group(0) or "    "
                if indent == "":
                    indent = "    "
                hook = f"{indent}melee_core::referee_native!({name}, [{', '.join(args)}], {r}, {fname}({', '.join(names)})); {MARK}\n"
                out.append(src[pos:at])
                out.append(hook)
                pos = at
                n += 1
            out.append(src[pos:])
            src = "".join(out)
            n_all += n
            print(f"{rel}: {n} hooks")
        if src != old:
            stale += 1
            if "--check" not in sys.argv:
                # utf8 both ways: a Windows code page write died mid-file on a non-ASCII comment and truncated the TU
                open(p, "w", encoding="utf8", newline="\n").write(src)
    if "--check" in sys.argv:
        print("up to date" if not stale else f"stale: {stale} files")
        sys.exit(1 if stale else 0)
    print(f"total {n_all}")


if __name__ == "__main__":
    main()
