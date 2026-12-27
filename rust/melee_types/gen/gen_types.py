#!/usr/bin/env python3
"""Generate rust/melee_types/src/gen.rs: native Rust types + GameCube layout tables for group 0.

  python rust/melee_types/gen/gen_types.py [--check]      (run from the worktree root, Windows)

Mechanical, never hand-edited. Two clang parses of gen/all_types.c (every group-0 header):
  * ppc32-none-eabi -DTARGET_PC  -- the layout the game (and the PC build's guest memory) uses;
    gives every GC offset / size / align / PPC bit position. Same ASTRecordLayout that
    `clang -Xclang -fdump-record-layouts-complete` prints; gen/ppc32_layouts.txt is that dump,
    and this script cross-checks every record size against it.
  * x86_64-pc-windows-msvc -DTARGET_PC -- the native C layout; for every record with no
    bitfields the generated Rust gets a compile-time size assert against it.

Type mapping (native): C long = i32 (LLP64, as on GC), long double = f64, bool (MSL int) = i32,
size_t = usize, pointers = *mut T / *const T, function pointers = Option<unsafe extern "C" fn>,
enums = integer type alias + pub consts. Bitfields are stored as one byte array per run, holding
the GameCube bytes in GameCube (big-endian, MSB-first) order, with generated get/set accessors:
endian-neutral, and the bit positions are the GC ones by construction.
Needs: pip install --user libclang==18.1.1 (bindings; the dll is LLVM's own).
"""
import os, re, subprocess, sys
from collections import OrderedDict
from pathlib import Path
import clang.cindex as ci

RAW_STREAM_TYPES = {"CmdUnion"}
# Raw words kept in pointer-typed slots (the decoder reads an unrelocated non-zero word as null): KirbyHatStruct.hat_dynamics[1]
# [2] is the second part model (an HSD_Joint tree), and when GC +0 is not a pointer it is the model_num of a FtPartsDesc at +0 (LOAD_HAT passes `(FtPartsDesc*) hat`; hats with a real hat_joint pointer keep the struct):
# decoded by the hand-written FtPartsDesc rule and written over native +0..16 (the decomp labels them hat_joint/desc.model_num). [1] is a bit mask of fighter bones (ftKb_SpecialN_800EF040: `(u32) hat->hat_dynamics[1]`).
# (ftDynamics.x10 needed a post-decode while it was typed FigaTree***: the bone-set words are s32 counts, typed so upstream now)
POST_DECODE = {"KirbyHatStruct": ["        if !d.is_reloc(at + 0x10) { v.hat_dynamics[1] = d.u32_at(at + 0x10) as usize as *mut ftDynamics; }", "        if !d.is_reloc(at) { let fd = <FtPartsDesc as GcDecode>::gc_decode(d, at); unsafe { core::ptr::write(&mut v as *mut Self as *mut FtPartsDesc, fd); } }"]}
LLVM = Path(os.environ.get("LLVM_DIR", r"C:\Program Files\LLVM"))
ci.Config.set_library_file(str(LLVM / "bin" / "libclang.dll"))
import ctypes
_lib = ctypes.CDLL(str(LLVM / "bin" / "libclang.dll"))
_lib.clang_Cursor_isAnonymousRecordDecl.argtypes = [ci.Cursor]
_lib.clang_Cursor_isAnonymousRecordDecl.restype = ctypes.c_uint
for _f in ("clang_Cursor_isMacroFunctionLike", "clang_Cursor_isMacroBuiltin"):
    getattr(_lib, _f).argtypes = [ci.Cursor]; getattr(_lib, _f).restype = ctypes.c_uint
ci.Cursor.is_anonymous_record_decl = lambda self: bool(_lib.clang_Cursor_isAnonymousRecordDecl(self))
K = ci.CursorKind
T = ci.TypeKind
ROOT = Path(__file__).resolve().parents[3]
GEN = Path(__file__).resolve().parent
GALE = os.environ.get("GALE_INCLUDE") or str((ROOT / "../../melee/build/GALE01/include").resolve())
COMMON = ["-std=c99", "-nostdinc", "-fno-builtin", "-DLINT", "-DTARGET_PC", "-fno-short-enums",
          "-fsigned-char", "-mlong-double-64", "-fno-strict-aliasing", "-fwrapv", "-fcommon",
          "-fgnu89-inline", "-w", "-Isrc", "-Ipc", "-Ipc/gameworld", "-isystem", "src/MSL",
          "-isystem", "libs/dolphin/include", "-isystem", "libs/dolphin/src", "-isystem", GALE,
          "-include", "src/MSL/math_ppc.h"]
PPC = ["--target=ppc32-none-eabi"] + COMMON
NAT = ["--target=x86_64-pc-windows-msvc", "-D_Static_assert(a,b)=", "-Dsize_t=gc_size_t"] + COMMON
SRC = GEN / "all_types.c"
# Port-side records also live in source files and their .inc fragments. Parse those
# separately (including them in all_types.c would collide on private C names), then
# merge by source location so shared headers still have one authoritative type.
EXTRA_SOURCES = [
    "src/sysdolphin/baselib/card.c",
    "libs/dolphin/src/dolphin/thp/THPDec.c",
    "pc/tests/mex_tests.c",
    "pc/gameworld/script_game.c",
    "pc/geno/geno_game.c",
    "pc/geno/geno_tests.c",
]
# Records whose GcDecode is hand-written in src/decode.rs (a union chosen by a flags field).
# The generator still emits `gc_decode_fields` for them (fields at GC offsets, union = first
# member); the hand impl calls it and then fixes the union.
HAND_DECODE = {"HSD_Joint", "HSD_RObjDesc", "HSD_PObjDesc", "FtPartsDesc", "HSD_CObjDesc"}

# Pointer fields that point at an ARRAY whose length is another field (or a constant): `gen/arrays.tsv`,
# lines `Struct.field<TAB>count` where count is a sibling field name or an integer. The GcDecode of such a field
# decodes `count` consecutive elements (`GcDecoder::ptr_array`) instead of the single pointee the bytes alone imply.
def load_array_fields():
    out = {}
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "arrays.tsv")
    if os.path.exists(path):
        for ln in open(path, encoding="utf8"):
            ln = ln.split("#", 1)[0].strip()
            if ln:
                parts = [p.strip() for p in ln.split("	") if p.strip()]
                out[parts[0]] = (parts[1], parts[2] if len(parts) > 2 else None)
    return out
ARRAY_FIELDS = load_array_fields()
# Integer fields the C stores a relocated POINTER in (HSD_IDKey is pointer sized): when the word is in the relocation
# table the native field holds the decoded pointee's address (`usize`), else the plain value. `Struct.field` -> pointee type.
POINTER_KEY_FIELDS = {"HSD_AObjDesc.obj_id": "HSD_Joint"}
# `void*` fields that hold a pointer to a known record (the C casts at the use): decode the pointee so pointer identity
# with the typed views of the same object holds.
VOID_TYPED_FIELDS = {"UnkStageDat_x8_t.x10": "HSD_CObjDesc"}
# Pointers upstream typed (doldecomp #3583 ff.) that the port still reads as the raw GameCube bytes in place (the `void*`
# rule: GcPointee for c_void hands out the image address): item state scripts and attribute blocks (the engine's
# dat_custom.rs builds the typed ones), vertex / TLUT / texture data, effect data, the rumble and tournament tables.
# Decoding them as the header's record would materialise one native record where the port expects the block.
OPAQUE_FIELDS = {"Article.x4_specialAttributes", "ItemStateDesc.xC_script", "HSD_VtxDescList.vertex", "_HSD_TlutDesc.lut",
                 "HSD_ImageDesc.image_ptr", "EF_DAT_Entry.data", "Fighter_804D653C_t.unk",
                 "TmBoxArrays.box2", "TmBoxArrays.box3", "TmBoxArrays.box4"}

# TU-local records needed by native ports. Parse the original declarations on both
# targets rather than copying their fields into Rust or a second layout generator.
# Selector is a record/typedef name, or a variable whose element type is the record.
TU_RECORDS = {
    "src/melee/gr/ground.c": {"LightOverrideEntry": "LightOverrideEntry"},
    "src/melee/lb/lbdvd.c": {"PreloadFile": "lbDvd_803B72C0_t"},  # upstream #3548 named it PreloadFile; the port keeps its name
    "src/melee/lb/lbcollision.c": {"lbColl_803B9928": "LbCollColorPair"},
    "src/sysdolphin/baselib/pobj.c": {"GenoPalPObj": "GenoPalPObj"},
    # upstream #3583 moved the baselib .static.h records into their TUs
    "src/sysdolphin/baselib/devcom.c": {"HSD_DevCom": "HSD_DevCom"},
    # grzebes.c's acid state view over the zebes4/zebes5 ground vars (the port's fn_801DA9D8 / fn_801DA9F0 use it)
    "src/melee/gr/grzebes.c": {"grZe_AcidState": "grZe_AcidState"},

    "src/melee/lb/lbaudio_ax.c": {
        "lbAudioAx_UserData": "lbAudioAx_UserData", "SoundParams": "SoundParams",
        "lbl_804D6454": "LbAudioAxHeapData", "lbl_803BB3C0": "LbAudioAxBankMask",
        "lbl_803BC918_t": "lbl_803BC918_t",
    },
}


def local_records(args):
    out = []
    for source, selectors in TU_RECORDS.items():
        tu = ci.Index.create().parse(source, args=args)
        errors = [d for d in tu.diagnostics if d.severity >= ci.Diagnostic.Error]
        if errors:
            raise SystemExit("clang local records: " + "\n".join(map(str, errors)))
        found = {}
        for c in tu.cursor.walk_preorder():
            if c.spelling not in selectors:
                continue
            t = c.type.get_canonical()
            while t.kind in (T.CONSTANTARRAY, T.INCOMPLETEARRAY, T.POINTER):
                t = (t.get_pointee() if t.kind == T.POINTER else t.element_type).get_canonical()
            if t.kind == T.RECORD:
                record = t.get_declaration().get_definition()
                if record is not None:
                    found[c.spelling] = record
        missing = selectors.keys() - found.keys()
        if missing:
            raise SystemExit(f"{source}: missing local records {missing}")
        out.extend((found[n], name, tu) for n, name in selectors.items())
    return out


# C-local records needed by native TU ports. Their declarations are harvested verbatim,
# then parsed by the same PPC/native passes as the headers; no second type generator.
LOCAL_RECORDS = {
    # LbMcSnapMemSnapIconData (a union read only through .ptr) became a plain `u8**` field upstream (#3643)
    "src/melee/lb/lbsnap.c": ["Unk80433380_48", "Unk80433380_0", "Unk80433380", "Unk803BACC8"],
    "src/melee/lb/lb_00F9.c": ["lb_Collider"],
    "src/melee/vi/vi0502.c": ["Vi0502Data"],
}


def local_record_declarations():
    out = []
    for source, names in LOCAL_RECORDS.items():
        text = (ROOT / source).read_text(encoding="utf-8")
        for name in names:
            matches = list(re.finditer(r"^(?:typedef\s+)?(?:struct|union)\s+" +
                                      re.escape(name) + r"\s*\{", text, re.M))
            if len(matches) != 1:
                raise ValueError(f"{source}: expected one definition of {name}, got {len(matches)}")
            start = matches[0].start()
            depth, end = 0, None
            # Comments and string/character literals cannot affect the brace depth.
            tokens = re.finditer(r'/\*.*?\*/|//[^\n]*|"(?:\\.|[^"\\])*"|'
                                 r"'(?:\\.|[^'\\])*'|[{};]", text[start:], re.S)
            for token in tokens:
                value = token.group()
                if value == "{":
                    depth += 1
                elif value == "}":
                    depth -= 1
                elif value == ";" and depth == 0:
                    end = start + token.end()
                    break
            if end is None:
                raise ValueError(f"{source}: unterminated definition of {name}")
            line = text.count("\n", 0, start) + 1
            out.append(f"/* Verbatim {source}:{line}. */\n" + text[start:end])
    return out


# TU-private records still need one generated native layout and GC offset table. Extract the
# original declarations (not copies) into the probe, in dependency order, using clang extents.
TU_PRIVATE_RECORDS = {
    "src/melee/lb/lb_0192.c": ["strings"],
    "src/melee/lb/lb_0195.c": ["UnkArrElem", "lb_804329F0_t"],
    "src/melee/lb/lb_01F8.c": ["lbl_804335B8_t"],
    "src/melee/lb/lb_0219.c": ["BgFlashUserData"],
    # MnSelectChrModels / MnSelectChrDataTable are in mncharsel.h since upstream #3594 (included below)
    "src/melee/mn/mncharsel.c": ["MexSelectChr", "CSSCursorData", "CSSCharModel"],
}


def tu_record_declarations():
    lines = []
    for source, names in TU_PRIVATE_RECORDS.items():
        tu = ci.Index.create().parse(source, args=PPC)
        errors = [str(d) for d in tu.diagnostics if d.severity >= ci.Diagnostic.Error]
        if errors:
            raise SystemExit("TU record parse failed: " + "\n".join(errors[:10]))
        raw = (ROOT / source).read_bytes()
        decls = {c.spelling: c for c in tu.cursor.get_children()
                 if c.kind in (K.STRUCT_DECL, K.UNION_DECL) and c.is_definition()
                 and c.location.file and Path(c.location.file.name).resolve() == ROOT / source}
        for name in names:
            c = decls[name]
            # Named typedef records use their tag as the generated Rust name. Add the C alias
            # here because subsequent private declarations may use the typedef spelling.
            text = raw[c.extent.start.offset:c.extent.end.offset].decode("utf-8")
            lines.append(f"/* Extracted from {source}:{c.location.line}; do not edit. */\n{text};")
            lines.append(f"typedef struct {name} {name};")
    return "\n".join(lines)


# Integer slots that the C trophy code uses exclusively for native addresses.
# Their GameCube field tables still come from the unmodified PPC declaration.
# Fighter/item/effect command streams (lbcommand.c, CmdUnion) are walked as raw big-endian 4-byte words
# in the archive's raw image; the two jump targets are 32-bit guest addresses there (readable as native
# addresses: the raw image lives below 4 GiB), kept big-endian as stored: `u32::from_be(w) as usize`.
# CmdUnion is therefore 4 bytes / align 4 natively, so `u.add(1)` is the C's NEXT_CMD.
# unions whose bytes do not say which member is live: the member the data files use (ftwaitanim.h: {anim id, weight} ints)
UNION_LIVE_MEMBER = {"WaitStruct_u": "i"}
STREAM_WORD_TYPES = {"Command_05", "Command_07", "CmdUnion"}
NATIVE_FIELD_TYPES = {
    ("ftData", "x24"): "*mut WaitStruct",  # ftwaitanim.c: the wait-animation table ({anim id, weight} pairs, x == -1 ends it)
    ("Command_05", "ptr"): "u32",
    ("Command_07", "ptr"): "u32",
} | {
    ("un_804D6EF4_t", n): "usize" for n in ("x00", "x08", "x0C")
} | {
    ("TyFiguponED4", n): "usize" for n in ("x0", "x4", "xC")
} | {
    ("ToyED8Data", "x54"): "usize",
    ("TyDisplayData", "pad_144"): "[*mut HSD_Text; 4]",
    ("Toy6E68", "pad10"): "[*mut c_void; 2]",
    ("TyFiguponData", "x10"): "usize",
    ("_objheap", "top"): "usize",
    ("_objheap", "curr"): "usize",
}
# Native names for slots the C code declares as padding but uses as a view's fields.
NATIVE_FIELD_NAMES = {
    ("TyDisplayData", "pad_144"): "texts",
    ("Toy6E68", "pad10"): "x10",
}

TY_TU_RECORDS = {
    "src/melee/ty/toy.c": ["ToyUnkJObjData", "TySortRow", "ModelNamesDesc"],  # ToyPanelLabelData: gone upstream (#3585), no port use
    "src/melee/ty/tyfigupon.c": ["TyFiguponDigitInit"],
    "src/melee/ty/tydisplay.c": ["TySortElemInt"],
}


def _brace_block(src, start):
    """Index just past the `;` that ends the record whose `{` is the first one at/after start."""
    i = src.index("{", start)
    depth = 0
    while True:
        c = src[i]
        if c == "{":
            depth += 1
        elif c == "}":
            depth -= 1
            if depth == 0:
                break
        i += 1
    return src.index(";", i) + 1


def ty_record_declarations():
    """Keep TU-local records under the same generator, extracted from their C source."""
    out = ["#define TY_SORT_KEY_COUNT 3"]
    for path, names in TY_TU_RECORDS.items():
        source = (ROOT / path).read_text(encoding="utf-8")
        for name in names:
            found = None
            for m in re.finditer(r"(?:typedef\s+)?(?:struct|union)\s*(\w*)\s*\{", source):
                end = _brace_block(source, m.start())
                text = source[m.start():end]
                tail = re.search(r"\}\s*(\w*)\s*;$", text)
                if m.group(1) == name or (tail and tail.group(1) == name):
                    found = text
                    break
            if found is None:
                raise ValueError(f"TU-local record {name} not found in {path}")
            out += [f"/* Extracted verbatim from {path}. */", found]
    out.append("#undef TY_SORT_KEY_COUNT")
    return chr(10).join(out) + chr(10)

def write_probe():
    """Regenerate gen/all_types.c: group 0's headers plus every header the fighter (g3),
    character (g4) and item/trophy/vi (g5) crates need, so ONE generator covers all of them."""
    import glob
    os.chdir(ROOT)
    def g(pat, excl_static=True):
        return sorted(f.replace("\\", "/")[4:] for f in glob.glob(pat, recursive=True)
                      if not (excl_static and f.endswith(".static.h")) or "baselib" in f)
    base = g("src/sysdolphin/baselib/*.h", False)
    fwd = [f"melee/{m}/forward.h" for m in "cm ef ft gm gr if it lb mn mp pl sc ty vi".split()]
    tys = [f"melee/{m}/types.h" for m in "cm ef ft gm gr if it lb mn mp pl sc ty vi".split()]
    ft = g("src/melee/ft/*.h") + g("src/melee/ft/kinds/**/*.h") + g("src/melee/pl/*.h")
    it = g("src/melee/it/**/*.h") + g("src/melee/ty/**/*.h") + g("src/melee/vi/**/*.h")
    # Single headers whose records other groups' TU ports need (appended, never removed).
    extra = ["melee/lb/lbanim.h", "melee/lb/lbcardnew.h", "melee/gm/gmresultplayer.h", "melee/gm/gmfrontend_items.h", "melee/gm/gmtoulib.h", "melee/lb/lbmemory.h", "melee/lb/lbheap.h", "dolphin/thp/thp.h"]
    # shard 857-864 (mn/ menus): records of the mn headers the TU ports use
    extra += ["melee/mn/mnmain.h", "melee/mn/mncount.h", "melee/mn/mndatadel.h", "melee/mn/mndiagram2.h",
              "melee/mn/mndiagram3.h", "melee/mn/mnevent.h", "melee/mn/mnmainrule.h",
              "melee/mn/inlines.h", "melee/mn/mnruleplus.h", "melee/mn/mnstagesel.h"]
    extra += ["melee/sfx/crowdsfx.h"]
    extra += ["melee/mn/mncharsel.h"]  # upstream #3594 hoisted the CSS dat records here from mncharsel.c
    extra += ["dolphin/ax.h"]  # AXPB* types of the synth.c voice entry (came through the removed axdriver.static.h)
    extra += ["dolphin/axfx.h"]  # AXFX_* effect records of axdriver.c (same)
    seen, lines = set(), []
    for h in base + fwd + tys + ft + it + extra:
        if h not in seen:
            seen.add(h); lines.append(f"#include <{h}>")
    lines.append('#include "port_legacy.h"  /* records upstream dropped that the port still relies on */')
    # TU-local records still belong to the one type generator. Extract their declarations
    # verbatim, preserving source locations, instead of maintaining a second layout by hand.
    tu_records = {
        "src/melee/mn/mngallery.c": {"mnGallery_804D6C88_userdata", "mnGallery_child_userdata"},
        # upstream #3562 removed mnDiagram_CleanupData / _AnimData / _MainOverlay (no port use)
        "src/melee/mn/mndiagram.c": {"mnDiagram_Assets", "mnDiagram_PopupAnimTableHead", "mnDiagram_AnimTable",
                                    "RankEntry", "mnDiagram_PopupData"},
        # upstream #3583: the mn/gm .static.h records live in their TUs now
        "src/melee/mn/mndiagram3.c": {"mnDiagram3_PosTable", "mnDiagram3_StatTable", "mnDiagram3_DataTable"},
        "src/melee/mn/mndatadel.c": {"MnDataDelData", "MnDataDelGObjUserData", "WarnCommonJoints"},
        "src/melee/gm/gmtoulib.c": {"lbl_803D9DAC_t", "lbl_803D9DD0_t"},
        # StageListInfo closes inside its `#if defined(TARGET_PC)` branch (no verbatim extent): port_legacy.h declares it
        "src/melee/mn/mnstagesel.c": {"StageSelUserData"},
    }
    for src, names in tu_records.items():
        source = (ROOT / src).read_bytes()
        tu = ci.Index.create().parse(src, args=PPC, options=ci.TranslationUnit.PARSE_SKIP_FUNCTION_BODIES)
        declarations = []
        for cur in tu.cursor.get_children():
            if (cur.spelling in names and cur.location.file and Path(cur.location.file.name).resolve() == ROOT / src
                    and cur.kind in (K.STRUCT_DECL, K.UNION_DECL, K.TYPEDEF_DECL, K.ENUM_DECL)):
                declarations.append(cur)
        # A typedef struct appears twice in clang's cursor list; keep the containing typedef.
        declarations = [c for c in declarations if not any(
            d.extent.start.offset < c.extent.start.offset and d.extent.end.offset >= c.extent.end.offset
            for d in declarations)]
        found = {c.spelling for c in declarations}
        if found != names:
            raise SystemExit(f"missing TU records in {src}: {names - found}")
        for cur in declarations:
            lines.append(f'#line {cur.extent.start.line} "{src}"')
            lines.append(source[cur.extent.start.offset:cur.extent.end.offset].decode("utf-8") + ";")
    # TU-local records used by native ports. Extract the declarations verbatim so
    # the one generator owns both native types and PPC layout metadata.
    tu_records = [
        ("hsd_3915", "typedef void (*GlyphFn)", "GlyphEntry lbl_80408898"),
        ("hsd_3924", "struct EventPriority {", "HSD_SList* fn_80392480"),
        ("hsd_3924", "typedef struct {", "static inline s32 count_bar_units"),
        ("hsd_392A", "typedef struct {", "static PerfDispItem hsd_804CE3F8"),
        ("hsd_392C", "struct ParticleConsoleState {", "/* 4D7890 */"),
        ("hsd_3933", "typedef struct {", "/// Host-IO USB"),
        ("hsd_3933", "struct ParticleUsbMessages {", "ASSERT_SIZE"),
    ]
    for stem, start, end in tu_records:
        source = ROOT / f"src/sysdolphin/baselib/{stem}.c"
        body = source.read_text()
        first = body.index(start)
        lines.append(f"// From {source.relative_to(ROOT).as_posix()}")
        lines.append(body[first:body.index(end, first)].rstrip())
    nl = chr(10)
    hdr = ("/* Layout probe for melee_types (generated by gen_types.py write_probe): group 0 + fighter," + nl +
           " * characters, items/trophies/vi headers, so every record they define gets laid out. */" + nl)
    # TU-private records are taken from the C source, never duplicated in a Rust port.
    # Keep extraction anchors checked so an upstream layout edit regenerates metadata.
    # synth.c's records (in synth.static.h before upstream #3583; the nested user_vol record needs the TU's USERVOL_NUM)
    synth_local = ["#define USERVOL_NUM 2"]
    for source, tag, alias in [
        ("src/sysdolphin/baselib/synth.c", "HSD_SynthSFXGroup", "HSD_SynthSFXGroup"),
        ("src/sysdolphin/baselib/synth.c", "HSD_SynthSFXNode", "HSD_SynthSFXNode"),
        ("src/sysdolphin/baselib/synth.c", "SfxLoadStreamNode", "SfxLoadStreamNode"),
        ("src/sysdolphin/baselib/synth.c", "foo", "HSD_SynthVoiceEntry"),
    ]:
        body = (ROOT / source).read_text(encoding="utf-8")
        match = re.search(r"^struct " + re.escape(tag) + r" \{.*?^\};", body, re.M | re.S)
        if match is None:
            raise RuntimeError(f"missing TU-private record {source}:{tag}")
        declaration = re.sub(r"\b" + re.escape(tag) + r"\b", alias, match.group())
        synth_local.append(f"/* Extracted from {source}:{body.count(chr(10), 0, match.start()) + 1}. */\n" + declaration)
    # `static struct <tag> {...} <var>[n];` tables of synth.c: the record keeps its C tag as the Rust name
    body = (ROOT / "src/sysdolphin/baselib/synth.c").read_text(encoding="utf-8")
    for var in ["HSD_Synth_804C2A60", "voicelist_1784", "pstHakoHeader"]:
        match = re.search(r"^static struct (\w+) \{[^{}]*^\} " + re.escape(var) + r"(?:\[[^\]]*\])?;", body, re.M | re.S)
        if match is None:
            raise RuntimeError(f"missing synth.c record {var}")
        synth_local.append(f"/* Extracted from src/sysdolphin/baselib/synth.c:{body.count(chr(10), 0, match.start()) + 1}. */" + chr(10)
                           + re.sub(r"^\} " + re.escape(var) + r"(?:\[[^\]]*\])?;$", "};", match.group().replace("static struct", "struct", 1), flags=re.M))
    body = (ROOT / "src/sysdolphin/baselib/state.c").read_text(encoding="utf-8")
    # upstream #3583 named the record (`static struct matstate_t {`); the port keeps HSD_MaterialState
    match = re.search(r"^static struct (?:\w+ )?\{.*?^\} matstate;", body, re.M | re.S)
    if match is None:
        raise RuntimeError("missing state.c matstate record")
    synth_local.append(re.sub(r"^static struct (?:\w+ )?\{", "struct HSD_MaterialState {", match.group(), count=1).replace("} matstate;", "};"))
    # (the Ground_801C34AC per-joint entry record is `struct Ground_801C34AC_entry` in gr/types.h since upstream #3583)
    from local_records import source_records
    # A few TUs keep their records private rather than in a header. Pull the actual
    # declarations into this same dual-target probe: there must still be only one
    # generator, and a change to the C declaration must change the Rust layout.
    private_records = {
        "src/sysdolphin/baselib/hsd_3B34.c": {
            "JpegByteBuffer", "JpegComment", "JpegHuffDc", "JpegHuffAc",
            "JpegMetadata", "JpegEncodeTables",
        },
        "src/sysdolphin/baselib/hsd_3B5C.c": {
            "JpegWorkData", "JpegState", "JpegQuantTables", "JpegOutput",
        },
        "src/sysdolphin/baselib/leak.c": {"HSD_LeakChecker"},
        # psdisp_Tlut went away upstream (#3627: a stack HSD_TlutDesc); the port's psdisp.rs keeps its own local copy
        "src/sysdolphin/baselib/psdisp.c": {
            "psdisp_ParticleSortBucket", "psdisp_Mtx",
        },
    }
    for source, wanted in private_records.items():
        text = (ROOT / source).read_text()
        found = set()
        for match in re.finditer(r"^typedef\s+(?:struct|union)\b[^;{]*\{", text, re.M):
            depth, pos = 1, match.end()
            while depth:
                depth += (text[pos] == "{") - (text[pos] == "}")
                pos += 1
            end = text.index(";", pos) + 1
            name = text[pos:end - 1].strip()
            if name in wanted:
                line = text.count("\n", 0, match.start()) + 1
                lines.extend([f'#line {line} "{source}"', text[match.start():end]])
                found.add(name)
        if found != wanted:
            raise SystemExit(f"missing private records in {source}: {wanted - found}")

    # TU-private records also belong to the one type generator. Extract the exact
    # declaration rather than maintaining a second description of its fields.
    lab_source = (ROOT / "pc/geno/geno_lab_mode.c").read_text(encoding="utf-8")
    fly_cursor = re.search(r"typedef struct \{\s*Fighter\* fighter;.*?\} FlyCursor;", lab_source, re.S)
    assert fly_cursor, "geno_lab_mode.c FlyCursor declaration moved"
    SRC.write_text(hdr + nl.join(lines) + nl + source_records(ROOT) + nl.join(local_record_declarations()) + nl + tu_record_declarations() + nl + ty_record_declarations() + nl + nl.join(synth_local) + nl + fly_cursor.group(0) + nl, newline=nl)
    return len(lines)

RUST_KW = set("as break const continue crate else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while async await dyn abstract become box do final macro override priv typeof unsized virtual yield try gen".split())
NORAW = {"self", "Self", "super", "crate", "_"}
PRIM_TYPEDEFS = {"u8": "u8", "s8": "i8", "u16": "u16", "s16": "i16", "u32": "u32", "s32": "i32",
                 "u64": "u64", "s64": "i64", "f32": "f32", "f64": "f64", "bool": "i32",
                 "size_t": "usize", "gc_size_t": "usize", "uintptr_t": "usize", "intptr_t": "isize", "ptrdiff_t": "isize", "char": "i8",
                 "f128": "f64", "i8": "i8", "i16": "i16", "i32": "i32", "i64": "i64", "usize": "usize",
                 "isize": "isize", "str": "str"}
PRIM = {T.CHAR_S: "i8", T.SCHAR: "i8", T.CHAR_U: "u8", T.UCHAR: "u8", T.SHORT: "i16", T.USHORT: "u16",
        T.INT: "i32", T.UINT: "u32", T.LONG: "i32", T.ULONG: "u32", T.LONGLONG: "i64",
        T.ULONGLONG: "u64", T.FLOAT: "f32", T.DOUBLE: "f64", T.LONGDOUBLE: "f64", T.BOOL: "bool",
        T.VOID: "c_void"}
SIGNED = {"i8", "i16", "i32", "i64"}


def ident(n):
    if n in NORAW:
        return n + "_"
    return "r#" + n if n in RUST_KW else n


def loc(c):
    l = c.location
    f = Path(l.file.name).resolve().as_posix() if l.file else "?"
    return (f, l.line, l.column)


def rel(f):
    try:
        return Path(f).resolve().relative_to(ROOT).as_posix()
    except ValueError:
        return f


def parse(args, src=SRC):
    idx = ci.Index.create()
    opts = ci.TranslationUnit.PARSE_DETAILED_PROCESSING_RECORD
    cwd = os.getcwd(); os.chdir(ROOT)
    try:
        tu = idx.parse(str(Path(src).relative_to(ROOT) if Path(src).is_absolute() else src),
                       args=args, options=opts)
    finally:
        os.chdir(cwd)
    errs = [d for d in tu.diagnostics if d.severity >= ci.Diagnostic.Error]
    if errs:
        raise SystemExit("clang errors:\n" + "\n".join(str(e) for e in errs[:20]))
    return tu


class Gen:
    def __init__(self, tu, native, locals=(), extra_tus=()):
        self.tu = tu
        self.locals = locals
        self.extra_tus = extra_tus
        self.native_size = native          # loc -> (size, has_bitfields)
        self.rec_name = {}                 # canonical decl loc -> rust name
        self.records = OrderedDict()       # loc -> cursor (definitions)
        self.enums = OrderedDict()
        self.typedefs = OrderedDict()
        self.opaque = OrderedDict()
        self.used_names = set()
        self.out = []

    # ---------- naming ----------
    def collect(self):
        def walk(c, include_locals=False):
            for ch in c.get_children():
                if ch.kind in (K.STRUCT_DECL, K.UNION_DECL) and ch.is_definition():
                    self.records.setdefault(loc(ch), ch)
                    walk(ch, include_locals)
                elif ch.kind == K.ENUM_DECL and ch.is_definition():
                    self.enums.setdefault(loc(ch), ch)
                elif ch.kind == K.TYPEDEF_DECL:
                    self.typedefs.setdefault(ch.spelling, ch)
                elif ch.kind == K.FIELD_DECL:
                    pass
                elif include_locals and ch.kind in (K.FUNCTION_DECL, K.COMPOUND_STMT,
                                                     K.DECL_STMT, K.VAR_DECL,
                                                     K.IF_STMT, K.FOR_STMT, K.WHILE_STMT,
                                                     K.SWITCH_STMT, K.CASE_STMT):
                    walk(ch, include_locals)
        walk(self.tu.cursor)
        for c, name, owner_tu in self.locals:
            self.records.setdefault(loc(c), c)
            self.rec_name[loc(c)] = name
            self.used_names.add(name)
        for tu in self.extra_tus:
            walk(tu.cursor, True)
        # typedef names for anonymous records/enums
        anon_td = {}
        for n, td in self.typedefs.items():
            u = td.underlying_typedef_type
            while u.kind == T.ELABORATED:
                u = u.get_named_type()
            if u.kind in (T.RECORD, T.ENUM):
                d = u.get_declaration()
                if self.is_anon(d):
                    anon_td.setdefault(loc(d), n)
        self.anon_td = anon_td
        for l, c in self.records.items():
            self.rec_name[l] = self.name_record(c)
        for l, c in self.enums.items():
            if self.is_anon(c):
                self.rec_name[l] = anon_td.get(l)  # None -> constants only
            else:
                self.rec_name[l] = c.spelling

    @staticmethod
    def is_anon(c):
        s = c.spelling
        return (not s) or "(unnamed" in s or "(anonymous" in s or c.is_anonymous()

    def name_record(self, c):
        l = loc(c)
        if l in self.rec_name:
            return self.rec_name[l]
        if not self.is_anon(c):
            n = c.spelling
        elif l in self.anon_td:
            n = self.anon_td[l]
        else:
            p = c.semantic_parent
            pn = self.name_record(p) if p and p.kind in (K.STRUCT_DECL, K.UNION_DECL) else "Anon"
            fld = None
            if p is not None:
                for ch in p.get_children():
                    if ch.kind == K.FIELD_DECL:
                        t = ch.type
                        while t.kind in (T.CONSTANTARRAY, T.INCOMPLETEARRAY):
                            t = t.element_type
                        t = t.get_canonical()
                        if t.kind == T.RECORD and loc(t.get_declaration()) == l:
                            fld = ch.spelling or None
                            break
            n = f"{pn}_{fld}" if fld else f"{pn}_anon_{c.location.line}"
        base = n; i = 2
        while n in self.used_names:
            n = f"{base}_{i}"; i += 1
        self.used_names.add(n)
        self.rec_name[l] = n
        return n

    # ---------- types ----------
    def rty(self, t, in_param=False):
        """Native Rust spelling of clang type t (from the ppc parse)."""
        if "__builtin_va_list" in t.spelling or t.spelling == "va_list":
            return "*mut c_void"
        if t.kind == T.ELABORATED:
            return self.rty(t.get_named_type(), in_param)
        if t.kind == T.TYPEDEF:
            n = t.get_declaration().spelling
            if n in PRIM_TYPEDEFS:
                return PRIM_TYPEDEFS[n]
            u = t.get_declaration().underlying_typedef_type
            uc = u.get_canonical()
            # C adjusts array parameters even when the brackets are hidden by
            # a typedef (notably HSD display callbacks taking Mtx).
            if in_param and uc.kind in (T.CONSTANTARRAY, T.INCOMPLETEARRAY, T.VARIABLEARRAY, T.DEPENDENTSIZEDARRAY):
                q = "*const" if uc.element_type.is_const_qualified() else "*mut"
                return f"{q} {self.rty(uc.element_type)}"
            if uc.kind in (T.RECORD, T.ENUM):
                d = uc.get_declaration()
                if d.is_definition() or uc.kind == T.ENUM:
                    return self.decl_name(d, uc)
            return n
        if t.kind in PRIM:
            return PRIM[t.kind]
        if t.kind == T.POINTER:
            p = t.get_pointee()
            pc = p.get_canonical()
            if pc.kind in (T.FUNCTIONPROTO, T.FUNCTIONNOPROTO):
                if p.kind in (T.TYPEDEF, T.ELABORATED) and self.fn_typedef_name(p):
                    return f"Option<{self.fn_typedef_name(p)}>"
                return f"Option<{self.fnty(pc if p.kind not in (T.FUNCTIONPROTO, T.FUNCTIONNOPROTO) else p)}>"
            q = "*const" if p.is_const_qualified() else "*mut"
            return f"{q} {self.rty(p)}"
        if t.kind == T.CONSTANTARRAY:
            if in_param:
                return f"*mut {self.rty(t.element_type)}"
            return f"[{self.rty(t.element_type)}; {t.element_count}]"
        if t.kind in (T.INCOMPLETEARRAY, T.VARIABLEARRAY, T.DEPENDENTSIZEDARRAY):
            if in_param:
                return f"*mut {self.rty(t.element_type)}"
            return f"[{self.rty(t.element_type)}; 0]"
        if t.kind == T.RECORD:
            return self.decl_name(t.get_declaration(), t)
        if t.kind == T.ENUM:
            return self.decl_name(t.get_declaration(), t)
        if t.kind in (T.FUNCTIONPROTO, T.FUNCTIONNOPROTO):
            return self.fnty(t)
        if "__builtin_va_list" in t.spelling or t.kind == T.UNEXPOSED and "va_list" in t.spelling:
            return "*mut c_void"
        c = t.get_canonical()
        if c.kind != t.kind:
            return self.rty(c, in_param)
        raise ValueError(f"unmapped type {t.spelling} kind={t.kind}")

    def fn_typedef_name(self, p):
        while p.kind == T.ELABORATED:
            p = p.get_named_type()
        if p.kind == T.TYPEDEF:
            n = p.get_declaration().spelling
            if n not in PRIM_TYPEDEFS:
                return n
        return None

    def fnty(self, t):
        args = []
        if t.kind == T.FUNCTIONPROTO:
            args = [self.rty(a, True) for a in t.argument_types()]
            if t.is_function_variadic():
                args.append("...")
        r = t.get_result()
        rs = "" if r.get_canonical().kind == T.VOID else f" -> {self.rty(r)}"
        if "..." in args and len(args) == 1:
            args = []  # Rust needs at least one fixed arg before ...
        return f"unsafe extern \"C\" fn({', '.join(args)}){rs}"

    def decl_name(self, d, t):
        if d.kind == K.ENUM_DECL:
            # find definition
            dd = d.get_definition() or d
            n = self.rec_name.get(loc(dd))
            return n if n else PRIM[dd.enum_type.get_canonical().kind]
        dd = d.get_definition()
        if dd is None:
            n = d.spelling
            self.opaque.setdefault(n, None)
            return n
        return self.rec_name[loc(dd)]

    # ---------- emission ----------
    def emit(self, s=""):
        self.out.append(s)

    def gen(self):
        self.collect()
        e = self.emit
        e("// @generated by rust/melee_types/gen/gen_types.py from rust/melee_types/gen/all_types.c.")
        e("// Do not edit. Regenerate: python rust/melee_types/gen/gen_types.py")
        e("#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals, dead_code, clippy::all)]")
        e("use core::ffi::c_void;")
        e("use melee_core::gc::{GcField, GcLayout};")
        e("use melee_core::gcdecode::{GcDecode, GcDecoder, GcPointee};")
        e()
        e("/// GameCube C typedef names that are not Rust primitives.")
        e("pub type s8 = i8;\npub type s16 = i16;\npub type s32 = i32;\npub type s64 = i64;")
        e("/// MSL `bool` is `typedef int bool` (4 bytes, as on the GameCube).")
        e("pub type c_bool = i32;")
        e()
        body = []
        self.out, saved = body, self.out
        ok = 0
        for l, c in self.enums.items():
            self.gen_enum(c)
        typedef_lines = []
        self.emitted_td = set()
        for n, td in self.typedefs.items():
            s = self.gen_typedef(n, td)
            if s:
                typedef_lines.append(s)
                if s.startswith("pub type"):
                    self.emitted_td.add(n)
        self.gen_consts()
        self.emit("// ---- typedefs ----")
        self.out.extend(typedef_lines)
        self.emit()
        registry = []
        for l, c in self.records.items():
            nm = self.rec_name[l]
            self.gen_record(c, nm)
            registry.append(nm)
        self.out = saved
        # opaque decls (only for names never defined)
        defined = set(v for v in self.rec_name.values() if v) | self.emitted_td
        e("// ---- incomplete C types (only ever used behind pointers) ----")
        for n in self.opaque:
            if n not in defined:
                e(f"#[repr(C)] pub struct {n} {{ _opaque: [u8; 0] }}")
                e(f"impl GcPointee for {n} {{ fn gc_pointee(d: &mut GcDecoder<'_>, t: u32) -> *mut Self "
                  f"{{ d.issue(format!(\"pointer to incomplete {n} at {{t:#x}}: read as null\")); core::ptr::null_mut() }} }}")
        e()
        self.out.extend(body)
        e("/// Every generated GameCube record layout, for the DAT loader, serialisers and the m-ex map.")
        e("pub static GC_RECORDS: &[(&str, u32, u32, &[GcField])] = &[")
        for n in registry:
            e(f"    (<{n} as GcLayout>::GC_NAME, <{n} as GcLayout>::GC_SIZE, <{n} as GcLayout>::GC_ALIGN, <{n} as GcLayout>::GC_FIELDS),")
        e("];")
        return "\n".join(self.out) + "\n"

    GROUP_RE = re.compile(r"src/(melee/[a-z]+/(types|forward)\.h|melee/(ft|pl|it|ty|vi)/.+\.h|sysdolphin/baselib/[^/]+\.h)$")

    def gen_consts(self):
        """#define NAME <numeric expr> and `static T const NAME = expr;` from group-0 headers."""
        lib = _lib
        self.emit("// ---- #define / static const constants (group-0 headers) ----")
        n = 0
        for c in self.tu.cursor.get_children():
            if not c.location.file or not self.GROUP_RE.search(rel(c.location.file.name)):
                continue
            if c.kind == K.MACRO_DEFINITION:
                if lib.clang_Cursor_isMacroFunctionLike(c) or lib.clang_Cursor_isMacroBuiltin(c):
                    continue
                toks = [t.spelling for t in c.get_tokens()][1:]
                cty = None
            elif c.kind == K.VAR_DECL and c.storage_class == ci.StorageClass.STATIC and c.type.is_const_qualified():
                toks = [t.spelling for t in c.get_tokens()]
                if "=" not in toks:
                    continue
                toks = toks[toks.index("=") + 1:]
                if toks and toks[-1] == ";":
                    toks = toks[:-1]
                try:
                    cty = self.rty(c.type)
                except ValueError:
                    continue
            else:
                continue
            name = c.spelling
            if name in self.used_names or not toks or name.startswith("__"):
                continue
            r = self.const_expr(toks, cty)
            if r is None:
                continue
            self.used_names.add(name)
            self.emit(f"pub const {ident(name)}: {r[0]} = {r[1]};  // {rel(c.location.file.name)}:{c.location.line}")
            n += 1
        self.emit()
        self.n_consts = n

    INT_RE = re.compile(r"^(0[xX][0-9a-fA-F]+|\d+)[uUlL]*$")
    FLT_RE = re.compile(r"^(\d+\.\d*|\.\d+|\d+)([eE][-+]?\d+)?([fF])?$")

    def const_expr(self, toks, cty):
        if len(toks) >= 2 and toks[0] == "(" and toks[-1] == ")" and all(t not in "()" for t in toks[1:-1]):
            toks = toks[1:-1]
        neg = ""
        if toks and toks[0] == "-" and len(toks) == 2:
            neg, toks = "-", toks[1:]
        if len(toks) == 1 and ("." in toks[0] or toks[0][-1] in "fF") and not toks[0].lower().startswith("0x"):
            m = self.FLT_RE.match(toks[0])
            if not m:
                return None
            ty = cty if cty in ("f32", "f64") else ("f32" if m.group(3) else "f64")
            lit = toks[0].rstrip("fF")
            if lit.endswith("."):
                lit += "0"
            if lit.startswith("."):
                lit = "0" + lit
            if "." not in lit and "e" not in lit.lower():
                lit += ".0"
            return ty, f"{neg}{lit}"
        py = []
        for t in toks:
            if self.INT_RE.match(t):
                py.append(str(int(t.rstrip("uUlL"), 0)))
            elif t in ("+", "-", "*", "<<", ">>", "|", "&", "~", "(", ")", "^"):
                py.append(t)
            else:
                return None
        try:
            v = eval(" ".join(neg and ["-"] or []) + " ".join(py), {"__builtins__": {}})
        except Exception:
            return None
        if not isinstance(v, int):
            return None
        if cty and cty in set(PRIM_TYPEDEFS.values()) | {"u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64"} | set(self.typedefs):
            ty = cty
            if ty in ("u8", "u16", "u32", "u64") or (ty in self.typedefs and v >= 0x80000000):
                v &= (1 << 64) - 1 if ty == "u64" else 0xFFFFFFFF
            return ty, str(v)
        if -2**31 <= v < 2**31:
            return "i32", str(v)
        if 0 <= v < 2**32:
            return "u32", str(v)
        return "i64", str(v)

    def gen_enum(self, c):
        nm = self.rec_name.get(loc(c))
        ut = PRIM[c.enum_type.get_canonical().kind]
        src = rel(loc(c)[0])
        if nm and nm not in PRIM_TYPEDEFS:
            self.emit(f"/// C enum `{nm}` ({src}:{c.location.line})")
            self.emit(f"pub type {nm} = {ut};")
            cty = nm
        else:
            cty = ut
        for k in c.get_children():
            if k.kind == K.ENUM_CONSTANT_DECL:
                if k.spelling in self.used_names:
                    continue
                self.used_names.add(k.spelling)
                v = k.enum_value
                if ut.startswith("u") and v < 0:
                    v &= 0xFFFFFFFF
                self.emit(f"pub const {ident(k.spelling)}: {cty} = {v};")
        self.emit()

    def gen_typedef(self, n, td):
        # These typedefs describe native addresses, although the layout probe is
        # PPC32. GcDecode for usize/isize still reads exactly one GC word.
        if n in ("uintptr_t", "intptr_t"):
            return f"pub type {n} = {'usize' if n == 'uintptr_t' else 'isize'};"
        if n in PRIM_TYPEDEFS:
            return None
        u = td.underlying_typedef_type
        uc = u
        while uc.kind == T.ELABORATED:
            uc = uc.get_named_type()
        if uc.kind in (T.RECORD, T.ENUM):
            d = uc.get_declaration()
            dd = d.get_definition()
            if dd is not None:
                tgt = self.rec_name.get(loc(dd))
                if tgt == n:
                    return None
                if tgt is None:
                    return f"pub type {n} = {PRIM[dd.enum_type.get_canonical().kind]};"
                return f"pub type {n} = {tgt};"
            # typedef of an incomplete struct
            if d.spelling == n:
                self.opaque.setdefault(n, None)
                return None
        try:
            r = self.rty(u)
        except ValueError as ex:
            return f"// skipped typedef {n}: {ex}"
        if r == n:
            return None
        return f"pub type {n} = {r};"

    def gen_record(self, c, nm):
        union = c.kind == K.UNION_DECL
        ppc_t = c.type
        size, align = ppc_t.get_size(), ppc_t.get_align()
        fields = [f for f in c.get_children() if f.kind == K.FIELD_DECL or
                  (f.kind in (K.STRUCT_DECL, K.UNION_DECL) and f.is_anonymous_record_decl())]
        packed = any(ch.kind == K.PACKED_ATTR for ch in c.get_children()) or any(
            f.kind == K.FIELD_DECL and not f.is_bitfield() and f.type.get_align() > 0
            and (f.get_field_offsetof() // 8) % f.type.get_align() != 0 for f in c.get_children())
        src = rel(loc(c)[0])
        rust_fields, gc_fields, accessors = [], [], []
        dec = []  # (rust field, GC byte offset, rust type) for the GcDecode impl
        used = set()

        def fname(n, off):
            n = n or f"anon_{off:x}"
            if n == "_" or n in used:
                n = f"_x{off:x}" if n == "_" else f"{n}_{off:x}"
            while n in used:
                n += "_"
            used.add(n)
            return n

        i = 0
        has_bf = False
        while i < len(fields):
            f = fields[i]
            if f.kind != K.FIELD_DECL:  # C11 anonymous struct/union member
                off = self.anon_offset(c, f)
                nm2 = self.rec_name[loc(f)]
                fn_ = fname(None, off)
                rust_fields.append(f"    /// anonymous C member\n    pub {fn_}: {nm2},")
                dec.append((fn_, off, nm2))
                gc_fields.append(f'        GcField::new("(anon)", 0x{off:X}, {f.type.get_size()}, "{nm2}"),')
                for lf, lo_ in self.leaves(f, off * 8):
                    if lf.is_bitfield():
                        us = lf.type.get_size(); unit = (lo_ // (us * 8)) * us
                        gc_fields.append(f'        GcField::bitfield("{lf.spelling}", 0x{unit:X}, {us}, {lo_ - unit * 8}, {lf.get_bitfield_width()}, "{lf.type.spelling}"),')
                    else:
                        gc_fields.append(f'        GcField::new("{lf.spelling}", 0x{lo_ // 8:X}, {max(lf.type.get_size(), 0)}, "{lf.type.spelling}"),')
                i += 1
                continue
            boff = f.get_field_offsetof()
            if f.is_bitfield():
                has_bf = True
                run = []
                while i < len(fields) and fields[i].is_bitfield():
                    if fields[i].get_bitfield_width() > 0:
                        run.append(fields[i])
                    i += 1
                    if union:
                        break
                if not run:
                    continue
                lo = min(r.get_field_offsetof() for r in run) // 8
                hi = max((r.get_field_offsetof() + r.get_bitfield_width() + 7) // 8 for r in run)
                store = fname(f"bf_{lo:x}", lo)
                rust_fields.append(f"    /// bitfield bytes GC +0x{lo:X}..+0x{hi:X}, GameCube byte order\n    pub {store}: [u8; {hi - lo}],")
                dec.append((store, lo, f"[u8; {hi - lo}]"))
                for r in run:
                    bo, w = r.get_field_offsetof(), r.get_bitfield_width()
                    us = r.type.get_size()
                    unit = (bo // (us * 8)) * us
                    cn = r.spelling or f"anon_bf_{bo:x}"
                    gc_fields.append(f'        GcField::bitfield("{cn}", 0x{unit:X}, {us}, {bo - unit * 8}, {w}, "{r.type.spelling}"),')
                    ty = self.rty(r.type)
                    canon = r.type.get_canonical()
                    signed = PRIM.get(canon.kind, "u32") in SIGNED
                    is_bool = canon.kind == T.BOOL
                    gty = "bool" if is_bool else ty
                    shift = (hi - lo) * 8 - (bo - lo * 8) - w
                    mask = (1 << w) - 1
                    a = ident(cn) if r.spelling else cn
                    rd = f"melee_core_bits_get(&self.{store}, {shift}, {w})"
                    if is_bool:
                        getter = f"{rd} != 0"
                    elif signed:
                        getter = f"((({rd} as i64) << (64 - {w})) >> (64 - {w})) as {ty}"
                    else:
                        getter = f"{rd} as {ty}"
                    accessors.append(
                        f"    /// C bitfield `{cn}:{w}` at GC +0x{bo // 8:X} bit {bo % 8} (MSB = 0)\n"
                        f"    #[inline] #[allow(unused_unsafe)] pub fn {a}(&self) -> {gty} {{ unsafe {{ {getter} }} }}\n"
                        f"    #[inline] #[allow(unused_unsafe)] pub fn set_{cn}(&mut self, v: {gty}) {{ unsafe {{ melee_core_bits_set(&mut self.{store}, {shift}, {w}, (v as u64) & 0x{mask:X}) }} }}")
                continue
            off = boff // 8
            ty = NATIVE_FIELD_TYPES.get((nm, f.spelling), self.rty(f.type))
            fn_ = NATIVE_FIELD_NAMES.get((nm, f.spelling)) or fname(f.spelling, off)
            rust_fields.append(f"    pub {ident(fn_)}: {ty},")
            dec.append((ident(fn_), off, ty))
            cn = f.spelling or "(anon)"
            gc_fields.append(f'        GcField::new("{cn}", 0x{off:X}, {f.type.get_size() if f.type.get_size() > 0 else 0}, "{f.type.spelling}"),')
            i += 1
        kw = "union" if union else "struct"
        nat = self.native_size.get(loc(c))
        rep = "C, packed" if packed else "C, align(4)" if nm in STREAM_WORD_TYPES else f"C, align({nat[1]})" if nat and nat[1] > 0 else "C"
        e = self.emit
        e(f"/// C `{c.spelling or nm}` ({src}:{c.location.line}); GameCube size 0x{size:X}, align {align}.")
        e(f"#[repr({rep})]")
        e("#[derive(Clone, Copy)]")
        e(f"pub {kw} {nm} {{")
        if not rust_fields and not union:
            rust_fields.append("    _empty: [u8; 0],")
        for rf in rust_fields:
            e(rf)
        e("}")
        if accessors:
            e(f"impl {nm} {{")
            for a in accessors:
                e(a)
            e("}")
        e(f"impl {nm} {{ /// All-zero value (every generated record is plain data: null pointers, None fns). ")
        e("    #[inline] pub fn zeroed() -> Self { unsafe { core::mem::zeroed() } } }")
        # GcDecode: each field from its GC offset (fn pointers stay None; a union takes its
        # first member, see melee_core::gcdecode).
        live = [x for x in dec if "fn(" not in x[2]]
        uni = None
        if union and nm in UNION_LIVE_MEMBER:
            live = sorted(live, key=lambda x: x[0] != UNION_LIVE_MEMBER[nm])
        if union:
            # Which member is live is not in the bytes; the relocation table says whether the
            # first word is a pointer. Pointer member if it is, else a pointer-free scalar one.
            scal = re.compile(r"^(\[)*(u8|i8|u16|i16|u32|i32|u64|i64|f32|f64|usize|isize|bool)(; \d+\])*$")
            ptr_m = next((x for x in live if x[2].startswith("*")), None)
            sc_m = next((x for x in live if scal.match(x[2]) or self.is_int_alias(x[2])), None)
            if ptr_m and sc_m:
                uni = (ptr_m, sc_m)
                live = []
            else:
                live = live[:1]
        hand = nm in HAND_DECODE
        if hand:  # tag-selected unions: impl in src/decode.rs; this one is unused
            e(f"/// GcDecode for `{nm}` is hand-written (src/decode.rs): its union is selected by a tag field.")
            e(f"impl {nm} {{ #[allow(unused_variables, unused_mut, unused_unsafe, dead_code)]")
            e("    pub(crate) fn gc_decode_fields(d: &mut GcDecoder<'_>, at: u32) -> Self {")
        else:
            e(f"impl GcDecode for {nm} {{")
            e(f"    const GC_BYTES: u32 = 0x{size:X};")
        if not hand:
            e("    #[inline] fn gc_zeroed() -> Self { Self::zeroed() }")
            e("    #[allow(unused_variables, unused_mut, unused_unsafe)]")
            e("    fn gc_decode(d: &mut GcDecoder<'_>, at: u32) -> Self {")
        e("        let mut v = Self::zeroed();")
        for fn_, off, ty in live:
            if f"{nm}.{fn_}" in OPAQUE_FIELDS:
                e(f"        v.{fn_} = d.ptr::<c_void>(at + 0x{off:X}) as {ty};")
                continue
            vt = VOID_TYPED_FIELDS.get(f"{nm}.{fn_}")
            if vt is not None:
                e(f"        v.{fn_} = d.ptr::<{vt}>(at + 0x{off:X}) as {ty};")
                continue
            pk = POINTER_KEY_FIELDS.get(f"{nm}.{fn_}")
            if pk is not None:
                e(f"        v.{fn_} = if d.is_reloc(at + 0x{off:X}) {{ d.ptr::<{pk}>(at + 0x{off:X}) as usize as {ty} }} else {{ <{ty} as GcDecode>::gc_decode(d, at + 0x{off:X}) }};")
                continue
            cnt, over = ARRAY_FIELDS.get(f"{nm}.{fn_}", (None, None))
            if cnt is not None and (ty.startswith("*mut ") or ty.startswith("*const ")):
                inner = over or ty.split(" ", 1)[1]
                if cnt == "extent":
                    e(f"        v.{fn_} = d.ptr_array_extent::<{inner}>(at + 0x{off:X}) as {ty};")
                    continue
                if cnt.startswith("until="):
                    # array ended by the element whose first word is <value> (HSD_VtxDescList: attr == 0xFF)
                    e(f"        v.{fn_} = d.ptr_array_until_word::<{inner}>(at + 0x{off:X}, {cnt[6:]}) as {ty};")
                    continue
                if cnt == "null[untilnull]":
                    e(f"        v.{fn_} = d.ptr_table_null_arrays::<{inner.split(' ', 1)[1]}>(at + 0x{off:X}) as {ty};")
                    continue
                if cnt.startswith("tab[") and cnt.endswith("]"):
                    # table of pointers to the next boundary, each entry an array of <expr> records
                    def sibread3(mm):
                        sib = next((x for x in dec if x[0] == mm.group(0)), None)
                        if sib is None:
                            raise SystemExit(f"arrays.tsv: {nm}.{fn_}: no sibling field {mm.group(0)} in `{cnt}`")
                        return f"(<{sib[2]} as GcDecode>::gc_decode(d, at + 0x{sib[1]:X}) as i64)"
                    cexpr3 = "(" + re.sub(r"(?<![.\w])[A-Za-z_]\w*(?!\()", sibread3, cnt[4:-1]) + ").max(0) as usize"
                    e(f"        {{ let n = {cexpr3}; v.{fn_} = d.ptr_table_extent_arrays_n::<{inner.split(' ', 1)[1]}>(at + 0x{off:X}, n) as {ty}; }}")
                    continue
                if cnt.startswith("null[") and cnt != "null[]":
                    # NULL-terminated `T**` table whose entries are arrays of `<expr>` records
                    cnt_expr = cnt[5:-1]
                    def sibread2(mm):
                        sib = next((x for x in dec if x[0] == mm.group(0)), None)
                        if sib is None:
                            raise SystemExit(f"arrays.tsv: {nm}.{fn_}: no sibling field {mm.group(0)} in `{cnt}`")
                        return f"(<{sib[2]} as GcDecode>::gc_decode(d, at + 0x{sib[1]:X}) as i64)"
                    cexpr2 = "(" + re.sub(r"(?<![.\w])[A-Za-z_]\w*(?!\()", sibread2, cnt_expr) + ").max(0) as usize"
                    e(f"        {{ let n = {cexpr2}; v.{fn_} = d.ptr_table_arrays_n::<{inner.split(' ', 1)[1]}>(at + 0x{off:X}, n) as {ty}; }}")
                    continue
                if cnt == "null[]":
                    # NULL-terminated `T**` table whose entries are arrays of T running to the next boundary
                    e(f"        v.{fn_} = d.ptr_table_arrays::<{inner.split(' ', 1)[1]}>(at + 0x{off:X}) as {ty};")
                    continue
                if cnt == "null":
                    # NULL-terminated `T**` table
                    if not inner.startswith("*mut "):
                        raise SystemExit(f"arrays.tsv: {nm}.{fn_}: `null` needs a T** field, not {ty}")
                    e(f"        v.{fn_} = d.ptr_table::<{inner.split(' ', 1)[1]}>(at + 0x{off:X}) as {ty};")
                    continue
                if cnt.isdigit():
                    cexpr = cnt
                else:
                    # a count expression over sibling fields: `line_count`, `numcv.max(1)*3+4`, ...
                    def sibread(mm):
                        sib = next((x for x in dec if x[0] == mm.group(0)), None)
                        if sib is None:
                            raise SystemExit(f"arrays.tsv: {nm}.{fn_}: no sibling field {mm.group(0)} in `{cnt}`")
                        return f"(<{sib[2]} as GcDecode>::gc_decode(d, at + 0x{sib[1]:X}) as i64)"
                    cexpr = "(" + re.sub(r"(?<![.\w])[A-Za-z_]\w*(?!\()", lambda mm: sibread(mm), cnt) + ").max(0) as usize"
                e(f"        {{ let n = {cexpr}; v.{fn_} = d.ptr_array::<{inner}>(at + 0x{off:X}, n) as {ty}; }}")
                continue
            e(f"        v.{fn_} = <{ty} as GcDecode>::gc_decode(d, at + 0x{off:X});")
        for line in POST_DECODE.get(nm, []):
            e(line)
        if uni:
            (pf, po, pt), (sf, so, st) = uni
            e(f"        if d.is_reloc(at) {{ v.{pf} = <{pt} as GcDecode>::gc_decode(d, at + 0x{po:X}); }}")
            e(f"        else {{ v.{sf} = <{st} as GcDecode>::gc_decode(d, at + 0x{so:X}); }}")
        e("        v")
        e("    }")
        e("}")
        if nm in RAW_STREAM_TYPES:
            # a byte stream the C walks with pointer arithmetic (fighter command scripts): when a raw archive image is
            # attached, a pointer to it points into that image (big-endian bytes, read through the bitfield accessors)
            e(f"impl GcPointee for {nm} {{ fn gc_pointee(d: &mut GcDecoder<'_>, t: u32) -> *mut Self {{ match d.raw_addr(t) {{ Some(p) => p as *mut Self, None => d.object::<{nm}>(t) }} }} }}")
        else:
            e(f"impl GcPointee for {nm} {{ fn gc_pointee(d: &mut GcDecoder<'_>, t: u32) -> *mut Self {{ d.object::<{nm}>(t) }} }}")
        e(f"impl GcLayout for {nm} {{")
        e(f'    const GC_NAME: &\'static str = "{c.spelling or nm}";')
        e(f"    const GC_SIZE: u32 = 0x{size:X};")
        e(f"    const GC_ALIGN: u32 = {align};")
        e("    const GC_FIELDS: &'static [GcField] = &[")
        for g in gc_fields:
            e(g)
        e("    ];")
        e("}")
        native_widened = any(record == nm for record, _ in NATIVE_FIELD_TYPES)
        if nat and not has_bf and not packed and fields and not self.has_bf_deep(c) and not native_widened:
            e(f"const _: () = assert!(core::mem::size_of::<{nm}>() == {nat[0]});")
        e()

    def is_int_alias(self, ty):
        """A typedef/enum name that maps to a scalar (enums are int aliases here)."""
        td = self.typedefs.get(ty)
        if td is None:
            return False
        c = td.underlying_typedef_type.get_canonical()
        return c.kind in PRIM and c.kind != T.VOID or c.kind == T.ENUM

    def leaves(self, rec, base_bits):
        """Named fields reachable through anonymous members (C lets the parent name them)."""
        for ch in rec.get_children():
            if ch.kind == K.FIELD_DECL and ch.spelling:
                yield ch, base_bits + rec.type.get_offset(ch.spelling)
            elif ch.kind in (K.STRUCT_DECL, K.UNION_DECL) and ch.is_anonymous_record_decl():
                yield from self.leaves(ch, base_bits + self.anon_offset(rec, ch) * 8)

    def anon_offset(self, parent, anon):
        for lf, lo in self.leaves(anon, 0):
            return (parent.type.get_offset(lf.spelling) - lo) // 8
        return 0

    def has_bf_deep(self, c, seen=None):
        seen = seen or set()
        if loc(c) in seen:
            return False
        seen.add(loc(c))
        for f in c.get_children():
            if f.kind in (K.STRUCT_DECL, K.UNION_DECL) and f.is_anonymous_record_decl():
                if self.has_bf_deep(f, seen):
                    return True
            if f.kind == K.FIELD_DECL:
                if f.is_bitfield() or re.search(r"size_t", f.type.spelling):
                    return True
                t = f.type.get_canonical()
                while t.kind in (T.CONSTANTARRAY, T.INCOMPLETEARRAY):
                    t = t.element_type.get_canonical()
                if t.kind == T.RECORD:
                    d = t.get_declaration().get_definition()
                    if d is not None and self.has_bf_deep(d, seen):
                        return True
        return False


def native_sizes(extra_tus=()):
    tu = parse(NAT)
    out = {}

    def walk(c):
        for ch in c.get_children():
            if ch.kind in (K.STRUCT_DECL, K.UNION_DECL) and ch.is_definition():
                out[loc(ch)] = (ch.type.get_size(), ch.type.get_align())
            walk(ch)
    walk(tu.cursor)
    for extra in extra_tus:
        walk(extra.cursor)
    return out


def dump_check(records):
    """Cross-check sizes against clang's -fdump-record-layouts-complete text."""
    clang = str(LLVM / "bin" / "clang.exe")
    r = subprocess.run([clang, *PPC, "-fsyntax-only", "-Xclang", "-fdump-record-layouts-complete",
                        str(SRC.relative_to(ROOT))], cwd=ROOT, capture_output=True, text=True)
    if r.returncode:
        raise SystemExit(r.stderr)
    dumps = [r.stdout]
    for source in [*TU_RECORDS, *EXTRA_SOURCES]:
        extra = subprocess.run([clang, *PPC, "-fsyntax-only", "-Xclang", "-fdump-record-layouts-complete", source],
                               cwd=ROOT, capture_output=True, text=True)
        if extra.returncode:
            raise SystemExit(extra.stderr)
        dumps.append(extra.stdout)
    dump = "\n".join(dumps)
    (GEN / "ppc32_layouts.txt").write_text(dump, newline="\n")
    sizes = re.findall(r"\| \[sizeof=(\d+), align=(\d+)", dump)
    want = sorted((c.type.get_size(), c.type.get_align()) for c in records.values())
    got = sorted((int(a), int(b)) for a, b in sizes)
    missing = [w for w in want if w not in got]
    return len(sizes), len(missing)


def check_field_rules(txt):
    """arrays.tsv / VOID_TYPED_FIELDS / POINTER_KEY_FIELDS name `Record.field`s of the generated code: a key an upstream
    rename orphaned would silently drop its decode rule (the stage anim tables did on the 363720e12 sync)."""
    recs = {m.group(1): set(re.findall(r"^\s*pub (?:r#)?(\w+):", m.group(2), re.M))
            for m in re.finditer(r"^pub (?:struct|union) (\w+) \{" + chr(10) + r"(.*?)^\}", txt, re.M | re.S)}
    bad = [k for k in [*ARRAY_FIELDS, *VOID_TYPED_FIELDS, *POINTER_KEY_FIELDS, *OPAQUE_FIELDS]
           if k.split(".", 1)[0] not in recs or k.split(".", 1)[1] not in recs[k.split(".", 1)[0]]]
    if bad:
        raise SystemExit("gen_types: field rules name members the headers no longer have: " + ", ".join(bad))


def main():
    sys.path.insert(0, str(ROOT / "tools/rust-port"))
    import attic
    attic.need("c")  # reads the retired C tree (docs/rust-port/notes/attic.md)
    nprobe = write_probe()
    nat = native_sizes([parse(NAT, src) for src in EXTRA_SOURCES])
    for c, name, owner_tu in local_records(NAT):
        nat[loc(c)] = (c.type.get_size(), c.type.get_align())
    tu = parse(PPC)
    g = Gen(tu, nat, local_records(PPC), [parse(PPC, src) for src in EXTRA_SOURCES])
    txt = g.gen()
    check_field_rules(txt)
    n_dump, miss = dump_check(g.records)
    helpers = (
        "\n/// Read `w` bits of a GameCube big-endian bitfield byte run, `shift` bits up from its LSB.\n"
        "#[inline]\nfn melee_core_bits_get(b: &[u8], shift: u32, w: u32) -> u64 {\n"
        "    let mut v: u128 = 0;\n    for &x in b { v = (v << 8) | x as u128; }\n"
        "    ((v >> shift) as u64) & (((1u128 << w) - 1) as u64)\n}\n"
        "#[inline]\nfn melee_core_bits_set(b: &mut [u8], shift: u32, w: u32, val: u64) {\n"
        "    let mut v: u128 = 0;\n    for &x in b.iter() { v = (v << 8) | x as u128; }\n"
        "    let m = ((1u128 << w) - 1) << shift;\n    v = (v & !m) | (((val as u128) << shift) & m);\n"
        "    for x in b.iter_mut().rev() { *x = v as u8; v >>= 8; }\n}\n")
    out = ROOT / "rust/melee_types/src/gen.rs"
    sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
    import native_unions  # the MH/CH motion-var union's native item slots
    txt = native_unions.apply(txt)
    out.write_text(txt + helpers, newline="\n")
    print(f"gen_types: {nprobe} headers, {len(g.records)} records, {len(g.enums)} enums, {len(g.typedefs)} typedefs, "
          f"{len(g.opaque)} opaque refs, {g.n_consts} constants; dump has {n_dump} layouts, {miss} generated layouts missing from dump -> {out}")


if __name__ == "__main__":
    main()
