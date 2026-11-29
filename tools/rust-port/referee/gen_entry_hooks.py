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
-> I(x); f32 -> F(x); a code pointer -> R(f, "") (mapped by its retail address). A parameter of any other type (a Rust
reference, a struct by value, *mut c_void, a pointer-to-pointer) or a pointer return leaves the function unhooked; -v
lists them. --strip removes the generated lines (they are marked), --check reports whether the files are up to date.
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
]
MARK = "// referee: entry hook (gen_entry_hooks.py)"
SKIP = re.compile(r"(Release|Free|Remove|Destroy|Unref|Delete|Dealloc|Destruct|_free|_remove|_release|_destroy|ObjAlloc|ClassInfo|_Alloc|Alloc$)")
INTS = {"i32", "u32", "i16", "u16", "i8", "u8", "s32", "s16", "s8", "bool", "enum_t", "isize", "usize", "c_int",
        "c_uint", "FtPartIdx", "FighterKind", "ItemKind", "HurtCapsuleState", "MotionFlags", "CollLineKind"}
WORDS = {"Vec": 12, "Vec3": 12, "Vec2": 8, "Mtx": 48, "Quaternion": 16, "f32": 4, "i32": 4, "u32": 4, "s32": 4}
GOBJ = {"HSD_GObj", "Fighter_GObj", "Item_GObj", "Ground_GObj"}
SIG = re.compile(r'(?m)^(pub (?:unsafe )?(?:extern "C" )?fn (\w+)\s*\(([^)]*(?:\([^)]*\)[^)]*)*)\)\s*(?:->\s*([^{()]+?))?\s*\{)[ \t]*\n')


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
    if ty in INTS:
        return f"I({name})"
    if ty == "f32":
        return f"F({name})"
    m = re.fullmatch(r"&(?:mut )?(\w+)", ty)
    if m and alias.get(m.group(1), m.group(1)) in recs:
        return f'R({name} as *const _ as *mut u8, "{alias.get(m.group(1), m.group(1))}")'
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


def ret_of(ty):
    if ty is None or ty.strip() in ("", "()"):
        return "v"
    t = ty.strip()
    if t in INTS:
        return "i"
    if t == "f32":
        return "f"
    return None


def main():
    strip = "--strip" in sys.argv
    recs = records()
    syms = set(re.findall(r"(?m)^(\w+) = \.text:", open(os.path.join(ROOT, "config/GALE01/symbols.txt")).read()))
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
            out, pos, n = [], 0, 0
            for m in SIG.finditer(src):
                fname, params, ret = m.group(2), m.group(3), m.group(4)
                name = fname if fname in syms else lower.get(fname) if re.search(r"_[0-9a-f]{8}$", fname) else None
                if name is None or name in hooked:
                    continue
                # object teardown: retail would run on a record the native code is freeing (JObjRelease under
                # HSD_GObjFree read freed memory); allocator / class plumbing likewise
                if SKIP.search(name):
                    continue
                args, names, ok = [], [], True
                for prm in [x.strip() for x in re.split(r",(?![^<(]*[>)])", params) if x.strip()]:
                    pm = re.fullmatch(r"(?:mut )?(\w+)\s*:\s*(.+)", prm)
                    if not pm or pm.group(1) == "_":
                        ok = False
                        break
                    a = arg_of(pm.group(1), pm.group(2), recs, alias)
                    if a is None:
                        ok = False
                        break
                    args.append(a)
                    names.append(pm.group(1))
                r = ret_of(ret)
                if not ok or r is None:
                    if "-v" in sys.argv:
                        print(f"skip {name} ({rel}): ({params}) -> {ret}")
                    continue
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
                open(p, "w", newline="\n").write(src)
    if "--check" in sys.argv:
        print("up to date" if not stale else f"stale: {stale} files")
        sys.exit(1 if stale else 0)
    print(f"total {n_all}")


if __name__ == "__main__":
    main()
