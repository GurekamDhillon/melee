//! DOL referee, native-records mode (docs/rust-port/notes/referee.md section 10).
//!
//! A Rust function carrying `melee_core::referee_native!` is checked in the running match: before the Rust call, the
//! retail function of the same name runs from main.dol (plus a Gecko list, when one is configured) in the Gekko-exact
//! interpreter on the engine's live records. Records are reached through `remap::GuestSpace`: the call's arguments
//! (an `HSD_GObj`, ...) get guest handles and every pointer the retail code follows registers the native object it
//! names, so retail reads and writes the very objects the engine simulates. Engine globals the retail code reads at
//! their retail addresses come from a sync table (player slots, stage data, ftCommonData, the RNG seed, the gobj
//! lists, the pad queue): native records mapped at their retail addresses, or read-only guest copies.
//!
//! Every host byte retail stores is journaled; after the run the journal gives "what retail wrote" and is undone, the
//! Rust function then runs on the untouched state, and the two are compared: the return value, every byte retail
//! wrote, and every byte Rust changed in a record retail touched that retail did not write.
//!
//! Not checkable (counted with the address and its symbol, never a pass): a read of .bss or of a mutable-looking
//! .data/.sdata object outside the sync table, a store to the image or to a read-only sync copy, an unmapped address,
//! a native field without a GC counterpart, a native callback without a retail address, an unsupported instruction,
//! the budget.
//!
//! Callees are interpreted. A boundary callee (default `Fighter_ChangeMotionState`; `MELEE_REFEREE_BOUNDARY`) ends the
//! retail run at its entry: the outcome is "calls X with these arguments", compared with the state and arguments of
//! the Rust run's own call of X (its `referee_boundary!`). A native callee (`MELEE_REFEREE_NATIVE_CALLEES`, only
//! functions whose effect the sync table covers: HSD_Randi, HSD_Randf) runs as the engine's function instead.
//!
//! Env: `MELEE_REFEREE_NATIVE=<report file>` turns it on; `MELEE_REFEREE_FNS=a,b`; `MELEE_REFEREE_MAX` (checks per
//! function, default 2000); `MELEE_REFEREE_SPREAD=n` (about n checks per doubling of a function's call count, so the
//! checks reach the whole match; default 0 = the first MAX calls); `MELEE_REFEREE_GECKO=none|replay|ini:<path>` (default: replay when the replay has a list);
//! `MELEE_REFEREE_FROM`/`MELEE_REFEREE_TO` (frame window). The report holds engine values and addresses, no disc bytes.
#![allow(static_mut_refs, clippy::type_complexity)]

use melee_core::referee::{Arg, NativeHooks, Ret};
use mex_import::dol::{Dol, Sym};
use mex_import::ppc::ir::{decode, Op};
use mex_import::ppc::{Bridge, Cpu, Fault, Machine, Mem, Step};
use mex_import::referee::{boot_gqr, conditional};
use mex_import::remap::{GuestSpace, Loc};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;

const R13: u32 = 0x804D_B6A0;
const R2: u32 = 0x804D_F9E0;
const STACK_BASE: u32 = 0x8170_0000;
const STACK_SIZE: u32 = 0x10000;
/// Guest copies the sync table builds (gobj list heads, ...).
const COPY_BASE: u32 = 0x8580_0000;
/// The low guest range: the DOL image, the Gecko area, the stack. Accesses there go to a sync region when one covers
/// them, else to the image; everything above is GuestSpace's (native record handles).
const LOW_END: u32 = 0x8180_0000;
const BUDGET: u64 = 3_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum IKind {
    Text,
    Const,
    Data,
    Bss,
}

struct Img {
    base: u32,
    bytes: Vec<u8>,
    kind: IKind,
}

#[derive(Default)]
struct FnStats {
    calls: u64,
    compared: u64,
    matched: u64,
    mismatched: u64,
    notcheck: u64,
    boundary: BTreeMap<String, u64>,
    reasons: BTreeMap<String, (u64, i32)>,
    mismatches: Vec<String>,
    insns: u64,
    /// calls offered (MELEE_REFEREE_SPREAD sampling), taken or not
    seen: u64,
    data_reads: BTreeSet<String>,
    gecko_reads: BTreeSet<u32>,
    pad_stores: u64,
    /// per Gecko insert (its C2 hook) whose block retail ran in a call: (calls, compared, matched)
    ins: BTreeMap<u32, (u64, u64, u64)>,
    /// allocation pairing (ALLOC_SITES): objects paired, GC bytes compared, GC bytes without a native field (skipped)
    alloc: (u64, u64, u64),
}

/// How a retail run ended.
enum ROut {
    Ret { r3: u32, f1: u64 },
    Boundary { name: &'static str, gpr: [u32; 8], fpr: [u64; 4] },
    NotCheckable(String),
}

struct Open {
    name: &'static str,
    frame: i32,
    out: ROut,
    /// journaled host bytes: native address -> (byte before, byte retail left, guest address)
    wrote: BTreeMap<usize, (u8, u8, u32)>,
    /// watched native objects: (native address, native size, record, guest base) and their bytes before the Rust run
    watched: Vec<(usize, usize, &'static str, u32)>,
    before: Vec<Vec<u8>>,
    /// Rust's state at its first boundary call: (name, args, journal-address bytes, watched bytes)
    rust_b: Option<(&'static str, Vec<Arg>, Vec<u8>, Vec<Vec<u8>>)>,
    boundaries: Vec<&'static str>,
    /// the engine's allocations in the Rust run (`referee_alloc!`): (allocator, key, pointer)
    rust_allocs: Vec<(&'static str, usize, usize)>,
    /// scratch native pointer -> the paired engine object, and the field compare's findings (both at the boundary)
    pairs: Vec<(usize, usize)>,
    alloc_mism: Vec<String>,
    /// STANDINS: retail's stood-in calls (callee, r3..r10), the engine's (callee, args, return bits), the engine call
    /// now open (its bytes before), and the bytes the engine's stand-in calls changed: compared bytes (index into
    /// `wrote` -> value before, value after the call) and watched bytes left out of the Rust-only test
    retail_si: Vec<(&'static str, [u32; 8])>,
    rust_si: Vec<(&'static str, Vec<Arg>, usize)>,
    si_open: Option<(Vec<u8>, Vec<Vec<u8>>)>,
    si_over: BTreeMap<usize, (u8, u8)>,
    si_excl: BTreeSet<(usize, usize)>,
}

/// What a stood-in callee returns to retail (STANDINS).
#[derive(Clone, Copy)]
enum SRet {
    /// nothing (r3 = 0)
    Void,
    /// a scratch object of this many bytes (raw, zero), paired with the engine call's returned pointer
    Scratch(u32),
    /// a scratch record (0xA5 fill), paired with the engine's returned pointer and compared field by field (`pair_compare`)
    Rec(&'static str),
    /// the engine's `lbFileGetSize` of the path string in r3 (a pure query of the disc's file table)
    FileSize,
    /// r3 as it came in (lbFileGetFullName: retail's static name buffer is .bss; the name is used as given)
    Passthrough,
    /// the engine's lb_8000B1CC on the native joint (r3), the guest offset (r4, may be null), into the guest vector
    /// (r5): a joint's world position. Its own effect (the joint's world matrix brought up to date) is the engine's,
    /// the same the Rust run would do
    JointPos,
}

/// Stand-in callees (notes/slippi-codes.md 7.7): in a check of `.0`, retail's call of `.1` does not run. The referee
/// records it (r3..r10) and returns `.2`; with `.3` only a call made from a Gecko insert's block (the code's own call; the
/// same callee from the retail function's body runs as before). The engine's call of `.1` in the Rust run of the same check
/// (`referee_standin!`, placed on the port's call paths of that code only) is recorded too, and the bytes it changes are kept out of the compare (the compared value is
/// the one before that call; a Rust-only change inside it is not counted). The two call lists are compared: callee,
/// integer arguments, record / string arguments, scratch objects through their pairing. For setup calls whose own run
/// the referee cannot reach (fighter creation, the heap, the DVD and archive layers), so that the code hooked
/// around them is checked:
/// - code 1, NeutralSpawn (C2 8016E510 in fn_8016E2BC's slot loop): Player_80031AD0 creates the slot's fighter;
/// - code 20, CustomZeroBuffer (C2 801C65C8 in grAnime_801C65B0): HSD_FreeToHeap (lbHeap_80015CA8);
/// - code 23, StadiumFileLoad (C2 800165AC in lbFile_80016580, reached from grStadium_801D4548's case 0): the file's
///   size and read, the archive's allocation and set-up, its map_head, and the stage's archive slot.
const STANDINS: [(&str, &str, SRet, bool); 13] = [
    // the per-match allocator / fighter-table init before the slot loop
    ("fn_8016E2BC", "Player_80036DA4", SRet::Void, false),
    ("fn_8016E2BC", "Player_80031AD0", SRet::Void, false),
    // the spawn joints' world positions (Stage_80224E64 -> lb_8000B1CC): the joint matrix set-up allocates the
    // scale-compensation vector (HSD_VecAlloc, a .bss pool); the vanilla spawn point is not the code's, the insert
    // overwrites it
    ("fn_8016E2BC", "lb_8000B1CC", SRet::JointPos, false),
    ("grAnime_801C65B0", "lbHeap_80015CA8", SRet::Void, true),
    ("grStadium_801D4548", "lbHeap_80015CA8", SRet::Void, true),
    // lbFile_80016580's own first call, before the insert (+0x2C); the port's Slippi path does not go through
    // lbFile_80016580 (grpstadium.rs case 0), so it is recorded, not compared
    ("grStadium_801D4548", "lbFileGetFullName", SRet::Passthrough, false),
    ("grStadium_801D4548", "lbFileGetSize", SRet::FileSize, true),
    ("grStadium_801D4548", "lbFile_8001668C", SRet::Void, true),
    ("grStadium_801D4548", "lbHeap_80015BD0", SRet::Scratch(0x44), true),
    ("grStadium_801D4548", "lbArchive_InitializeDAT", SRet::Void, true),
    ("grStadium_801D4548", "HSD_ArchiveGetPublicAddress", SRet::Scratch(0x40), true),
    ("grStadium_801D4548", "grDatFiles_801C62B4", SRet::Rec("UnkArchiveStruct"), true),
    // the RENDER_SHADOW pass StadiumFileLoad ends with; the port leaves it out (slippi-codes.md section 2: Slippi
    // hands it the slot's head pointer's address, so on the console it flags no material; render only). Recorded, not
    // compared
    ("grStadium_801D4548", "grDatFiles_801C6228", SRet::Void, true),
];
/// Stood-in retail calls the port does not make (render only, see STANDINS): left out of the call-list compare.
const STANDIN_OMIT: [&str; 3] = ["grDatFiles_801C6228", "lbFileGetFullName", "lb_8000B1CC"];

struct St {
    /// the Gecko list's C2 inserts (hook, block start, block words), by block start
    inserts: Vec<(u32, u32, u32)>,
    /// the inserts whose block the current (last) retail run executed
    ins_run: BTreeSet<u32>,
    img: Vec<Img>,
    syms: Vec<Sym>,
    funcs: Vec<(u32, u32, usize)>,
    by_name: HashMap<String, u32>,
    text: Vec<(u32, u32)>,
    gecko_area: (u32, u32),
    gecko_desc: String,
    only: Option<Vec<String>>,
    max: u64,
    /// MELEE_REFEREE_SPREAD=n: take about n calls per doubling of a function's call count (calls 0..n, then every
    /// 2nd up to 2n, every 4th up to 4n, ...), so a hot function's checks reach the whole match, not its first frames
    spread: u64,
    from: i32,
    to: i32,
    boundary_names: Vec<&'static str>,
    native_callees: Vec<&'static str>,
    boundary_at: HashMap<u32, &'static str>,
    native_at: HashMap<u32, &'static str>,
    /// the checked call's fighter argument when it is an m-ex fighter (kind 33 and up; see Live::ld)
    mex_kind: Option<i32>,
    space: GuestSpace,
    stats: BTreeMap<&'static str, FnStats>,
    cov: BTreeMap<u32, (u64, u64)>,
    open: Option<Open>,
    out: std::path::PathBuf,
    /// read-only sync copies (guest ranges)
    ro: Vec<(u32, u32, &'static str)>,
    /// sync regions mapped onto native memory: (guest base, len, name)
    synced: Vec<(u32, u32, &'static str)>,
    inv: HashMap<&'static str, Vec<Option<u32>>>,
    retail_fn: HashMap<usize, u32>,
    /// `name_of`'s answers by native code pointer (the call-site hooks ask once per pointer)
    name_cache: HashMap<usize, Option<&'static str>>,
    copy_next: u32,
    /// UCF 0.84's pad buffer in the Gecko area (block of the C2 at 0x8006B460, + 4)
    ucf084_buf: Option<u32>,
    /// image bytes the boot initialisers wrote (static ctors, class info inits): readable as constants
    init_written: std::collections::HashSet<u32>,
    /// the scratch objects retail's allocators handed out in the current check (`site`)
    scratch: Vec<Scratch>,
    /// `pause(true)`: no checks start (the move-matrix harness's setup ticks, melee/src/matrix.rs)
    paused: bool,
    /// every mismatch line since the last `take_case_log` (the matrix harness keeps a case's lines; capped)
    case_log: Vec<String>,
}

/// The checks that end at a callee of their own (not `MELEE_REFEREE_BOUNDARY`'s list, which every check shares): the
/// stage / player init functions Slippi's Recording-set codes 11-14 hook (notes/slippi-codes.md 7.6). The code's insert
/// runs before that callee, so the outcome compared is the insert's (and the retail prologue's) effect.
const FN_BOUNDARY: [(&str, &str); 4] = [
    // Reset Castle Wind (C2 801CD37C, the first instruction): two .sdata statics, then Ground_GetYakumonoParam
    ("grCastle_801CD37C", "Ground_GetYakumonoParam"),
    // Reset Kongo Log Bridge (C2 801D69B0, the first instruction): 15 velocities, then the loop's first Ground_801C3FA4
    ("grKongo_801D69B0", "Ground_801C3FA4"),
    // Init Stage Data (C2 801C154C, after HSD_MemAlloc): the Ground zeroed, then GObj_InitUserData
    ("Ground_GetStageGObj", "GObj_InitUserData"),
    // Init Player Data (C2 80068EEC, after the first HSD_ObjAlloc): the Fighter zeroed, then GObj_InitUserData
    ("Fighter_Create", "GObj_InitUserData"),
];

/// Functions whose retail run allocates before its boundary: GObj_Create / HSD_MemAlloc / HSD_ObjAlloc run as the
/// referee's own callees (`site_callee`), each handing out a scratch object (raw GC-order bytes, filled 0xA5 so an
/// unwritten byte shows); GObj_SetupGXLink is a no-op there. The engine's allocations in the Rust run of the same
/// check (`referee_alloc!`) are paired with them by allocator and key, and at the boundary the Rust object is read
/// through the layout tables and compared with retail's scratch bytes, field by field.
const ALLOC_SITES: [&str; 2] = ["Ground_GetStageGObj", "Fighter_Create"];
const SCRATCH_BASE: u32 = 0x8500_0000;
/// Fighter_Create's pool descriptors (.bss): the Fighter's, and the attribute copy's (Fighter.x2D8, dat_attrs_backup)
const FT_ALLOC_DATA: u32 = 0x8045_8FD0;
const FT_ATTRS_ALLOC_DATA: u32 = 0x8045_8FFC;

struct Scratch {
    /// allocator (the retail symbol, as `referee_alloc!` names the engine's)
    kind: &'static str,
    /// the engine's matching key: the native size (HSD_MemAlloc), the descriptor's address (HSD_ObjAlloc), 0
    key: usize,
    /// the record retail's bytes are compared as (None: the object is only paired, retail does not write it)
    rec: Option<&'static str>,
    guest: u32,
    buf: Box<[u8]>,
    /// the bytes retail left (taken before the journal is undone)
    retail: Vec<u8>,
}

/// The checker's state: a pointer set once by `init` to a system-heap block. A rollback load rewinds the executable's
/// statics (snapshot.rs); a pointer that never changes after `init` rewinds to itself, and everything it owns is
/// allocated outside the game arena (`SysScope` in every entry point), so loads and `Engine::next_vs` (a second game
/// in the process: the loopback of notes/slippi-codes.md 7.6) leave it alone.
static mut ST: *mut St = core::ptr::null_mut();

/// The retail instruction being stepped (set before each `Machine::step`), so a union member can be picked by the
/// code that touches it (see [`ft_tu_class`]).
static CUR_PC: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// The fighter TUs' .text ranges from splits.txt: (start, end, common). `common` is a melee/ft/kinds/ftCommon TU;
/// the others are a character's (melee/ft/kinds/ftFox, ...). Other code (ft/, lb/, ...) is not listed.
fn ft_tus() -> &'static [(u32, u32, bool)] {
    static FT_TUS: std::sync::OnceLock<Vec<(u32, u32, bool)>> = std::sync::OnceLock::new();
    FT_TUS.get_or_init(|| {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/GALE01/splits.txt");
        let txt = std::fs::read_to_string(p).unwrap_or_default();
        let mut v = vec![];
        let mut tu: Option<bool> = None;
        for l in txt.lines() {
            if !l.starts_with(char::is_whitespace) {
                tu = l.strip_prefix("melee/ft/kinds/").map(|r| r.starts_with("ftCommon/"));
                continue;
            }
            let (Some(c), Some(rest)) = (tu, l.trim().strip_prefix(".text")) else { continue };
            let num = |k: &str| rest.split_whitespace().find_map(|t| t.strip_prefix(k)).and_then(|x| u32::from_str_radix(x.trim_start_matches("0x"), 16).ok());
            if let (Some(a), Some(b)) = (num("start:"), num("end:")) {
                v.push((a, b, c));
            }
        }
        v.sort();
        v
    })
}

/// The Fighter_MotionVars view (and member) the retail function at `pc` uses, by the accesses of its Rust port
/// (referee_mv_views.rs, generated by tools/rust-port/referee/gen_mv_views.py).
fn mv_view(pc: u32) -> Option<(&'static str, Option<&'static str>)> {
    static MV_VIEW_MAP: std::sync::OnceLock<HashMap<&'static str, (&'static str, Option<&'static str>)>> = std::sync::OnceLock::new();
    let t = MV_VIEW_MAP.get_or_init(|| crate::referee_mv_views::MV_VIEWS.iter().map(|&(n, v, m)| (n, (v, m))).collect());
    let s = st()?;
    t.get(func_at(s, pc)?.name.as_str()).copied()
}

/// The GroundVars member the retail function at `pc` uses, by the accesses of its Rust port (referee_gr_views.rs,
/// generated by tools/rust-port/referee/gen_gr_views.py).
fn gr_view(pc: u32) -> Option<&'static str> {
    static GR_VIEW_MAP: std::sync::OnceLock<HashMap<&'static str, &'static str>> = std::sync::OnceLock::new();
    let t = GR_VIEW_MAP.get_or_init(|| crate::referee_gr_views::GR_VIEWS.iter().copied().collect());
    let s = st()?;
    // inside a Gecko insert's block: the view of the Ground the insert works on (INSERT_GR_VIEWS), else the hooked
    // function's. Without it the insert's own stores went through the word mapping: StadiumFileLoad's xC8 / xD0 landed
    // on the native padding and pointer halves (slippi-codes.md 7.7)
    if pc >= s.gecko_area.0 && pc < s.gecko_area.1 {
        let k = s.inserts.partition_point(|i| i.1 <= pc);
        let &(hook, start, words) = s.inserts.get(k.checked_sub(1)?)?;
        if pc >= start + 4 * words {
            return None;
        }
        if let Some(v) = INSERT_GR_VIEWS.iter().find(|x| x.0 == hook).map(|x| x.1) {
            return Some(v);
        }
        return t.get(func_at(s, hook)?.name.as_str()).copied();
    }
    t.get(func_at(s, pc)?.name.as_str()).copied()
}

/// Gecko inserts whose hooked function is not a stage function but which work on a stage's GroundVars: (hook, view).
/// StadiumFileLoad (C2 800165AC, in lbFile_80016580) writes Pokemon Stadium's xC8 / xD0 (the map gobj 2's Ground).
const INSERT_GR_VIEWS: [(u32, &str); 1] = [(0x8001_65AC, "grStadium_GroundVars")];

/// Whether the retail code at `pc` is a fighter TU: Some(true) ftCommon, Some(false) a character's, None other code.
fn ft_tu_class(pc: u32) -> Option<bool> {
    let t = ft_tus();
    let i = t.partition_point(|r| r.0 <= pc).checked_sub(1)?;
    (pc < t[i].1).then_some(t[i].2)
}

fn st() -> Option<&'static mut St> {
    unsafe { (*core::ptr::addr_of!(ST)).as_mut() }
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

/// Turn the native-records mode on (MELEE_REFEREE_NATIVE) for a replay whose Gecko list is `gecko` (raw list bytes,
/// may be empty). Called once by the replay runner before the match.
pub fn init(gecko: &[u8]) {
    let _sys = crate::arena::SysScope::enter();
    if st().is_some() {
        return;
    }
    let Some(out) = std::env::var_os("MELEE_REFEREE_NATIVE") else { return };
    let Some(path) = Dol::find() else {
        eprintln!("livereferee: no main.dol (REFEREE_DOL)");
        return;
    };
    let mut dol = match Dol::load(&path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("livereferee: {e}");
            return;
        }
    };
    let syms = match mex_import::dol::symbols() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("livereferee: {e}");
            return;
        }
    };
    // the Gecko list: the replay's own (default when it has one), a Dolphin INI, or none
    let mode = std::env::var("MELEE_REFEREE_GECKO").unwrap_or_else(|_| if gecko.is_empty() { "none".into() } else { "replay".into() });
    let codes: Vec<mex_import::gecko::Code> = if mode == "replay" {
        let lines = gecko.chunks_exact(8).map(|c| (u32::from_be_bytes(c[0..4].try_into().unwrap()), u32::from_be_bytes(c[4..8].try_into().unwrap()))).collect();
        vec![mex_import::gecko::Code { name: "replay list".into(), lines }]
    } else if let Some(p) = mode.strip_prefix("ini:") {
        match std::fs::read_to_string(p) {
            Ok(t) => mex_import::gecko::parse_ini(&t, false),
            Err(e) => {
                eprintln!("livereferee: {p}: {e}");
                return;
            }
        }
    } else {
        vec![]
    };
    let rep = mex_import::gecko::apply(&mut dol, &codes);
    let gecko_desc = format!("gecko={mode} codes={} writes={} inserts={} outside={} skipped={}", codes.len(), rep.writes, rep.inserts.len(), rep.outside.len(), rep.skipped.len());
    let gecko_area = dol.sections.iter().find(|s| s.addr == mex_import::gecko::AREA_BASE).map(|s| (s.addr, s.addr + s.bytes.len() as u32)).unwrap_or((0, 0));
    // MELEE_REFEREE_INSERTS=1: the C2 table (hook, block as gecko-area offset, words), to name the insert behind a
    // "gecko-area+N" address in a report
    if std::env::var_os("MELEE_REFEREE_INSERTS").is_some() {
        for (hook, start, n) in &rep.inserts {
            eprintln!("livereferee: insert C2 {hook:08X} block gecko-area+{:#x} words {n}", start.wrapping_sub(gecko_area.0));
        }
    }
    let (mut img, mut text) = image(&dol, &syms);
    // Slippi's helpers injected below .text (FN_ShouldRecord at 0x80005604, FN_CaptureSavestate / FN_LoadSavestate at
    // 0x80005608 / 0x8000560C, AdjustNullCharID at 0x80005694; Recording.s, list_netplay.json): the Gecko list writes
    // code into the extab / extabindex sections (0x80005520..0x80005940), which vanilla code never branches to; with a
    // list applied they are fetched as code (L6 in referee_requests.md: the Stadium inserts call FN_ShouldRecord)
    if !codes.is_empty() {
        text.push((0x8000_5520, 0x8000_5940));
        for r in img.iter_mut().filter(|r| r.base >= 0x8000_5520 && r.base < 0x8000_5940) {
            r.kind = IKind::Text;
        }
    }
    let mut funcs: Vec<(u32, u32, usize)> = syms.iter().enumerate().filter(|(_, s)| s.function && s.size > 0).map(|(i, s)| (s.addr, s.addr + s.size, i)).collect();
    funcs.sort();
    let by_name = fn_names(&syms);
    let list = |k: &str, d: &[&str]| -> Vec<&'static str> {
        match std::env::var(k) {
            Ok(v) => v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(leak).collect(),
            Err(_) => d.iter().map(|s| leak(s)).collect(),
        }
    };
    let boundary_names = list("MELEE_REFEREE_BOUNDARY", &["Fighter_ChangeMotionState"]);
    let native_callees = list("MELEE_REFEREE_NATIVE_CALLEES", &[]);
    let at = |names: &[&'static str]| -> HashMap<u32, &'static str> { names.iter().filter_map(|n| by_name.get(*n).map(|&a| (a, *n))).collect() };
    let boundary_at = at(&boundary_names);
    let mut native_at = at(&native_callees);
    if !codes.is_empty() {
        // FN_ShouldRecord (0x80005604) returns 0: the referee does not record, so Slippi's recording inserts inside the
        // checked functions (SendGamePreFrame in Fighter_procInput, SendStadiumInfo in grStadium_801D4548) take their exit
        // instead of reading primaryDataBuffer / frameIndex (r13 slots 0x804D6CEC / 0x804D6CF4; R3, L7)
        native_at.insert(0x8000_5604, "slippi: not recording");
    }
    // the sound calls in a checked tree (HSD_AudioSFX*, lbAudioAx_*, the crowd reactions: the SFX driver's .bss, no sim state) return as
    // no-ops (notes/referee.md 10.5); MELEE_REFEREE_AUDIO=1 leaves them interpreted
    if std::env::var_os("MELEE_REFEREE_AUDIO").is_none() {
        for s in syms.iter().filter(|s| s.function && (s.name.starts_with("HSD_Audio") || s.name.starts_with("lbAudioAx_") || CROWD_SFX.contains(&s.name.as_str()))) {
            native_at.entry(s.addr).or_insert("audio no-op");
        }
    }
    // grAnime_801C8318 (T3 in referee_requests.md): __setjmp, then HSD_ForeachAnim's callback fn_801C82E8 longjmps out at the first AObj it
    // finds (control flow only; it writes nothing). __setjmp saves the FPSCR with mffs, which the interpreter does not
    // run, so the engine's function answers (its AObj as the guest handle)
    // grAnime_801C83D0 inlines it in retail (its own setjmp at +0x68): the engine's function answers there too (r3: the
    // AObj's 0x40000000 flag as a bool)
    for n in ["grAnime_801C8318", "grAnime_801C83D0"] {
        if let Some(&a) = by_name.get(n) {
            native_at.entry(a).or_insert(n);
        }
    }
    // the HSD object pools (objalloc.c HSD_ObjAlloc / HSD_ObjFree on a pool's .bss HSD_ObjAllocData: aobj / fobj / robj
    // / rvalue, fighter parts, item dynamic bones): the native pool answers, its bytes journaled (`pool_callee`), so the
    // retail run and the Rust run take the same object off the free list
    // memset (MSL; __fill_mem) by words where aligned: a block under 32 bytes is filled byte by byte (the `stbu` tail of
    // __fill_mem), and remap maps a pointer field only as its whole word, so HSD_AObjAlloc's memset of a new AObj
    // (+0x14, a pointer) faulted once the pools answered
    // ifMagnify_802FC998 (is the player's magnifier bubble showing): the port computes the off-screen flag in logic
    // (ifMagnify_UpdateLogicOffscreen, ifmagnify.c TARGET_PC: logic read a stale render-pass flag and two runs of a replay
    // parted on a 1% hit), so the engine's answer stands for the render-written is_offscreen retail reads in the synced
    // ifMagnify_804A1DE0 (never set in a headless run): fn_80037F00's dmg.x18d8.x11_b1 (notes/referee.md 10.16)
    for n in ["HSD_ObjAlloc", "HSD_ObjFree", "memset", "ifMagnify_802FC998"] {
        if let Some(&a) = by_name.get(n) {
            native_at.entry(a).or_insert(n);
        }
    }
    // the pad rumble queue (HSD_PadRumble*: the rumble library's .bss, motor commands only): no-ops as the sound calls.
    // Fighter_ChangeMotionState stops its rumble (HSD_PadRumbleRemoveId) on every state change and was not checkable on
    // every call.
    for s in syms.iter().filter(|s| s.function && s.name.starts_with("HSD_PadRumble")) {
        native_at.entry(s.addr).or_insert("rumble no-op");
    }
    let only = std::env::var("MELEE_REFEREE_FNS").ok().map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect());
    let num = |k: &str, d: i64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let mut space = GuestSpace::new();
    space.void_pointee = Some(void_pointee);
    space.readable = Some(mapped);
    // Pokemon Stadium's monitor text record (grpstadium.rs TextWrapper: an HSD_ImageDesc, then the static and dynamic
    // HSD_Text windows), the user_data of the text gobjs grStadium_801D2344 / 801D3460 / 801D3F40 read through
    // u.display.xD4; not in the generated tables (its own gc_layout!)
    {
        use mex_import::remap::{Kind, NField, Ty};
        use melee_world::tu::grpstadium::TextWrapper;
        static DESC: Ty = Ty { gc: 0x18, nat: core::mem::size_of::<melee_types::HSD_ImageDesc>(), kind: Kind::Rec("HSD_ImageDesc") };
        static TEXT: Ty = Ty { gc: 4, nat: core::mem::size_of::<usize>(), kind: Kind::PtrTo("HSD_Text") };
        static FIELDS: std::sync::OnceLock<[NField; 3]> = std::sync::OnceLock::new();
        let f = FIELDS.get_or_init(|| {
            [
                NField { gc: 0, nat: core::mem::offset_of!(TextWrapper, desc), ty: &DESC },
                NField { gc: 0x18, nat: core::mem::offset_of!(TextWrapper, win_static_p), ty: &TEXT },
                NField { gc: 0x1C, nat: core::mem::offset_of!(TextWrapper, win_dynamic_p), ty: &TEXT },
            ]
        });
        space.layouts.add_record("TextWrapper", 0x20, core::mem::size_of::<TextWrapper>(), f);
        // one-field pointer records for the writable pointer words of the sync table (jointListStart, lb_804D63B0, ...)
        static P_JOINT: Ty = Ty { gc: 4, nat: core::mem::size_of::<usize>(), kind: Kind::PtrTo("CollJoint") };
        static P_LB: Ty = Ty { gc: 4, nat: core::mem::size_of::<usize>(), kind: Kind::PtrTo("lb_80011A50_t") };
        static F_JOINT: [NField; 1] = [NField { gc: 0, nat: 0, ty: &P_JOINT }];
        static F_LB: [NField; 1] = [NField { gc: 0, nat: 0, ty: &P_LB }];
        space.layouts.add_record("ptr->CollJoint", 4, core::mem::size_of::<usize>(), &F_JOINT);
        space.layouts.add_record("ptr->lb_80011A50_t", 4, core::mem::size_of::<usize>(), &F_LB);
        static P_CMS: Ty = Ty { gc: 4, nat: core::mem::size_of::<usize>(), kind: Kind::PtrTo("CmSubject") };
        static P_COBJ: Ty = Ty { gc: 4, nat: core::mem::size_of::<usize>(), kind: Kind::PtrTo("HSD_CObj") };
        static F_CMS: [NField; 1] = [NField { gc: 0, nat: 0, ty: &P_CMS }];
        static F_COBJ: [NField; 1] = [NField { gc: 0, nat: 0, ty: &P_COBJ }];
        space.layouts.add_record("ptr->CmSubject", 4, core::mem::size_of::<usize>(), &F_CMS);
        space.layouts.add_record("ptr->HSD_CObj", 4, core::mem::size_of::<usize>(), &F_COBJ);
    }
    space.layouts.union_pick = Some(union_pick);
    // pointer tables (T**: UnkStageDat_x8_t.anims / matanims / shapeanims / x18, ...) map as guest tables of handles
    // (remap Layouts::ptr_tables); before, they were not in the layout and retail grAnime_801C7C1C / 801C8138 read the
    // stage's anims table as NULL (notes/referee.md 10.16)
    space.layouts.ptr_tables = true;
    // an article's special attributes: native words (the word-swapped copy, dat_custom.rs fix_articles) unless the item
    // kind's typed record names a member (special_attrs_record)
    space.layouts.word_record = Some(|r| r == "ItemSpecialAttributes");
    // Item.xC74: a Struct2070 word kept in GC byte order (ftColl_80077464 copies fp->x2070.x2070_int there, item.c reads it
    // back into xD90): its bytes map raw (ftColl_80077464 mismatched with every byte swapped)
    // Item.xC88 / xDA4_word: raw copies of the attacker's Struct2074_x10 flag word (ftcoll.c `item->xC88 =
    // fp->x2074.x10.x2084`, it_8027B070 / it_8027B1F4 / it_8027B288 into xDA4_word; ft_80089768 clears its bits through
    // &xD94 as bytes): GC byte order natively, as the union itself (BYTE_UNIONS). On the u32 mapping retail saw the
    // flag bytes at +2 / +3 and the stale pad bytes at +0 / +1 (it_8027B0C4: Item+0xda4, notes/referee.md 10.19)
    space.layouts.raw_field = Some(|rec, off| rec == "Item" && matches!(off, 0xC74 | 0xC88 | 0xDA4));
    // _StaticPlayer.xDB0 (u8[0xE0]): the per-player stats block (pl_8003FAA8, Fighter_procPlayer, fn_8003EE2C) keeps
    // u32 / f32 words natively; mapped as words (retail's counters landed in the other end of each word)
    // (its last word, +0xE8C, is flag bytes: those stay byte for byte)
    space.layouts.word_field = Some(|rec, field, off| rec == "_StaticPlayer" && field == 0xDB0 && off < 0xE8C);
    unsafe {
        ST = Box::into_raw(Box::new(St {
            img,
            syms,
            funcs,
            by_name,
            text,
            gecko_area,
            gecko_desc,
            only,
            max: num("MELEE_REFEREE_MAX", 2000) as u64,
            spread: num("MELEE_REFEREE_SPREAD", 0).max(0) as u64,
            from: num("MELEE_REFEREE_FROM", i32::MIN as i64) as i32,
            to: num("MELEE_REFEREE_TO", i32::MAX as i64) as i32,
            boundary_names,
            native_callees,
            boundary_at,
            native_at,
            mex_kind: None,
            space,
            stats: BTreeMap::new(),
            cov: BTreeMap::new(),
            open: None,
            out: out.into(),
            ro: vec![],
            synced: vec![],
            inv: HashMap::new(),
            retail_fn: HashMap::new(),
            name_cache: HashMap::new(),
            copy_next: COPY_BASE,
            ucf084_buf: rep.inserts.iter().find(|i| i.0 == 0x8006_B460).map(|i| i.1 + 4),
            inserts: {
                let mut v = rep.inserts.clone();
                v.sort_by_key(|i| i.1);
                v
            },
            ins_run: BTreeSet::new(),
            init_written: Default::default(),
            scratch: vec![],
            paused: false,
            case_log: vec![],
        }));
    }
    let s = st().unwrap();
    s.space.fn_guest = Some(fn_guest);
    s.space.fn_native = Some(fn_native);
    build_retail_fn_map(s, &dol);
    boot_init(s);
    if std::env::var_os("MELEE_REFEREE_ANY_THREAD").is_none() {
        let _ = MATCH_THREAD.set(std::thread::current().id());
    }
    melee_core::referee::set_native(NativeHooks { wants, pre, post, boundary, name_of, alloc, standin });
    eprintln!("livereferee: on ({}); boundaries {:?}", s.gecko_desc, s.boundary_names);
}

/// The DOL (patched) as guest regions, each section kind named from symbols.txt; the bss range as zeros.
fn image(dol: &Dol, syms: &[Sym]) -> (Vec<Img>, Vec<(u32, u32)>) {
    let sec_name = |lo: u32, hi: u32| -> String {
        let mut n: HashMap<&str, u32> = HashMap::new();
        for s in syms.iter().filter(|s| s.addr >= lo && s.addr < hi) {
            *n.entry(&s.section).or_default() += 1;
        }
        n.into_iter().max_by_key(|e| e.1).map(|e| e.0.to_string()).unwrap_or_default()
    };
    let mut img = vec![];
    let mut text = vec![];
    for s in &dol.sections {
        let hi = s.addr + s.bytes.len() as u32;
        let kind = if s.text {
            IKind::Text
        } else {
            match sec_name(s.addr, hi).as_str() {
                ".data" | ".sdata" => IKind::Data,
                ".bss" | ".sbss" => IKind::Bss,
                _ => IKind::Const,
            }
        };
        if kind == IKind::Text {
            text.push((s.addr, hi));
        }
        img.push(Img { base: s.addr, bytes: s.bytes.clone(), kind });
    }
    let (blo, bhi) = (dol.bss_addr, dol.bss_addr + dol.bss_size);
    let mut lo = blo;
    while lo < bhi {
        if let Some(e) = img.iter().find(|r| lo >= r.base && lo < r.base + r.bytes.len() as u32).map(|r| r.base + r.bytes.len() as u32) {
            lo = e;
            continue;
        }
        let next = img.iter().filter(|r| r.base > lo && r.base < bhi).map(|r| r.base).min().unwrap_or(bhi);
        // .sbss2 is constant zeros
        let k = match syms.iter().find(|s| s.addr >= lo && s.addr < next).map(|s| s.section.as_str()) {
            Some(".sbss2") => IKind::Const,
            _ => IKind::Bss,
        };
        img.push(Img { base: lo, bytes: vec![0; (next - lo) as usize], kind: k });
        lo = next;
    }
    (img, text)
}

/// Native callbacks the retail code may read out of a record (fp->cb.*, MotionState rows), by their retail address.
fn build_retail_fn_map(s: &mut St, dol: &Dol) {
    for n in crate::mex_bridge::GOBJ_FN_NAMES {
        if let (Some(f), Some(&a)) = (crate::mex_bridge::gobj_fn(n), s.by_name.get(*n)) {
            s.retail_fn.insert(f as usize, a);
        }
    }
    for (f, n) in melee_fighter::tu::fighter::fighter_proc_fns() {
        if let Some(&a) = s.by_name.get(n) {
            s.retail_fn.insert(f, a);
        }
    }
    // the joint animation callback HSD_AObjInterpretAnim / HSD_FObjInterpretAnimAll are checked with (aobj.rs, fobj.rs)
    if let Some(&a) = s.by_name.get("JObjUpdateFunc") {
        s.retail_fn.insert(melee_runtime::tu::jobj_ptr::JObjUpdateFunc as usize, a);
    }
    // map-joint collision callbacks (CollJoint.cb_0, mpJointSetCb1; mpJointGetCb1 hands them to the collision code's
    // landing path): Big Blue's platforms (fn_801E8560) and cars (fn_801EF60C)
    let joint_cbs: [(usize, &str); 2] = [
        (melee_world::tu::grbigblue::fn_801E8560 as usize, "fn_801E8560"),
        (melee_world::tu::grbigblue::fn_801EF60C as usize, "fn_801EF60C"),
    ];
    for (f, n) in joint_cbs {
        if let Some(&a) = s.by_name.get(n) {
            s.retail_fn.insert(f, a);
        }
    }
    unsafe {
        map_item_tables(s);
        map_stage_tables(s);
    }
    // MELEE_REFEREE_FNMAPCHECK=1: every table-mapped callback whose exe symbol names another retail function is listed
    // (a row-order difference between a native table and the image would name the wrong retail callback)
    if std::env::var_os("MELEE_REFEREE_FNMAPCHECK").is_some() {
        let (mut same, mut other, mut anon) = (0, 0, 0);
        let v: Vec<(usize, u32)> = s.retail_fn.iter().map(|(&p, &a)| (p, a)).collect();
        for (p, a) in v {
            let mut sym = None;
            backtrace::resolve(sym_probe(p), |x| {
                if sym.is_none() {
                    sym = x.name().map(|n| sym_last(&format!("{n:#}")));
                }
            });
            let rn = func_at(s, a).map(|f| f.name.clone()).unwrap_or_default();
            match sym {
                Some(n) if n == rn => same += 1,
                Some(n) if s.by_name.contains_key(&n) => {
                    other += 1;
                    eprintln!("livereferee: fnmap {p:#x} exe {n} -> retail {rn}");
                }
                _ => anon += 1,
            }
        }
        eprintln!("livereferee: fnmap check: {same} same name, {other} other retail name, {anon} no retail-named symbol");
    }
    let _ = dol;
}

/// A data symbol's (address, size) by name.
fn data_sym(s: &St, name: &str) -> Option<(u32, u32)> {
    s.syms.iter().find(|x| !x.function && x.name == name).map(|x| (x.addr, x.size))
}

/// Map one native code pointer to the retail word at guest address `a` of the image (a table row's callback).
fn map_fn_word(s: &mut St, native: usize, a: u32) {
    if native == 0 {
        return;
    }
    if let Some(w) = img_word(s, a) {
        if w != 0 && func_at(s, w).is_some_and(|f| f.addr == w) {
            s.retail_fn.entry(native).or_insert(w);
        }
    }
}

/// The item logic tables (it_803F14C4 / it_803F3100 / it_803F23CC / it_803F4D20, filled by retail_it.rs: each
/// callback a C-ABI shim) and every ItemStateTable a row names (`states`): each native callback mapped to the retail
/// word of the same row and field in the image, so a callback retail reads out of an Item (xB8_itemLogicTable,
/// animated / physics_updated / collided) maps to its retail function, and the call-site hooks name it.
unsafe fn map_item_tables(s: &mut St) {
    use melee_items::tu::it_3F14 as t;
    let tables: [(&str, *const melee_types::ItemLogicTable, usize); 4] = [
        ("it_803F14C4", core::ptr::addr_of!(t::it_803F14C4) as *const _, 43),
        ("it_803F3100", core::ptr::addr_of!(t::it_803F3100) as *const _, 118),
        ("it_803F23CC", core::ptr::addr_of!(t::it_803F23CC) as *const _, 47),
        ("it_803F4D20", core::ptr::addr_of!(t::it_803F4D20) as *const _, 30),
    ];
    for (name, nat, n) in tables {
        let Some((base, size)) = data_sym(s, name) else { continue };
        let n = n.min((size / 0x3C) as usize);
        for k in 0..n {
            let r = &*nat.add(k);
            let a = base + 0x3C * k as u32;
            let fns: [usize; 14] = [
                r.spawned.map_or(0, |f| f as usize),
                r.destroyed.map_or(0, |f| f as usize),
                r.picked_up.map_or(0, |f| f as usize),
                r.dropped.map_or(0, |f| f as usize),
                r.thrown.map_or(0, |f| f as usize),
                r.dmg_dealt.map_or(0, |f| f as usize),
                r.dmg_received.map_or(0, |f| f as usize),
                r.entered_air.map_or(0, |f| f as usize),
                r.reflected.map_or(0, |f| f as usize),
                r.clanked.map_or(0, |f| f as usize),
                r.absorbed.map_or(0, |f| f as usize),
                r.shield_bounced.map_or(0, |f| f as usize),
                r.hit_shield.map_or(0, |f| f as usize),
                r.evt_unk.map_or(0, |f| f as usize),
            ];
            for (j, f) in fns.into_iter().enumerate() {
                map_fn_word(s, f, a + 4 + 4 * j as u32);
            }
            // the row's state table: as many rows as the retail symbol holds
            let st_nat = r.states;
            let Some(st_a) = img_word(s, a) else { continue };
            if st_nat.is_null() || st_a == 0 {
                continue;
            }
            let rows = s.syms.iter().find(|x| x.addr == st_a && !x.function).map_or(0, |x| x.size / 0x10);
            for i in 0..rows.min(64) as usize {
                let e = &*st_nat.add(i);
                let ra = st_a + 0x10 * i as u32;
                map_fn_word(s, e.animated.map_or(0, |f| f as usize), ra + 4);
                map_fn_word(s, e.physics_updated.map_or(0, |f| f as usize), ra + 8);
                map_fn_word(s, e.collided.map_or(0, |f| f as usize), ra + 0xC);
            }
        }
    }
}

/// The stages' StageData records (`stage_datas[grkind]`) and their StageCallbacks tables: each native callback mapped
/// to the retail word of the same field, as the item tables (the stage gobj procs, the map gobjs' init and the
/// StageData events then name their retail function).
unsafe fn map_stage_tables(s: &mut St) {
    use melee_world::tu::ground as g;
    let Some((base, size)) = data_sym(s, "stage_datas") else { return };
    let nat = core::ptr::addr_of!(g::stage_datas) as *const *mut melee_types::StageData;
    let n = (size / 4) as usize;
    let n = n.min(core::mem::size_of_val(&*core::ptr::addr_of!(g::stage_datas)) / core::mem::size_of::<usize>());
    for k in 0..n {
        let sd = *nat.add(k);
        let Some(ra) = img_word(s, base + 4 * k as u32) else { continue };
        if sd.is_null() || ra == 0 {
            continue;
        }
        let d = &*sd;
        let ev: [(usize, u32); 7] = [
            (d.on_init.map_or(0, |f| f as usize), 0xC),
            (d.on_demo_init.map_or(0, |f| f as usize), 0x10),
            (d.on_load.map_or(0, |f| f as usize), 0x14),
            (d.on_start.map_or(0, |f| f as usize), 0x18),
            (d.callback4.map_or(0, |f| f as usize), 0x1C),
            (d.on_touch_line.map_or(0, |f| f as usize), 0x20),
            (d.on_check_shadow_render.map_or(0, |f| f as usize), 0x24),
        ];
        for (f, o) in ev {
            map_fn_word(s, f, ra + o);
        }
        let Some(cb_a) = img_word(s, ra + 4) else { continue };
        if d.callbacks.is_null() || cb_a == 0 {
            continue;
        }
        let rows = s.syms.iter().find(|x| x.addr == cb_a && !x.function).map_or(0, |x| x.size / 0x14);
        for i in 0..rows.min(64) as usize {
            let c = &*d.callbacks.add(i);
            let a = cb_a + 0x14 * i as u32;
            map_fn_word(s, c.on_init.map_or(0, |f| f as usize), a);
            map_fn_word(s, c.callback1.map_or(0, |f| f as usize), a + 4);
            map_fn_word(s, c.gobj_proc.map_or(0, |f| f as usize), a + 8);
            map_fn_word(s, c.callback3.map_or(0, |f| f as usize), a + 0xC);
        }
    }
}

/// The address to symbolise for a code pointer `p` (a function's first byte): backtrace::resolve takes a return
/// address and looks up the byte before it, which for a function's entry is the previous function (every
/// MELEE_REFEREE_FNMAPCHECK lookup named the wrong neighbour). One byte in names the function itself.
/// The last path segment of a demangled exe symbol. A generic C-ABI shim instantiated with a TU function demangles as
/// `shim<..::itNessbat_UnkMotion0_Anim>` on Windows: the closing `>` is not part of the name.
fn sym_last(n: &str) -> String {
    n.rsplit("::").next().unwrap_or("").trim_end_matches('>').to_string()
}

fn sym_probe(p: usize) -> *mut core::ffi::c_void {
    (p + 1) as *mut core::ffi::c_void
}

/// The retail function a native code pointer stands for (`NativeHooks::name_of`, for the call-site hooks): the
/// table mapping above (`retail_fn`), else the symbol the pointer starts in the exe (the TU ports carry the retail
/// names: a callback a TU sets at run time, gp->x8_callback = grStadium_801D..., ip->on_accessory = it_802...),
/// accepted only when it names a retail function; such a pointer joins `retail_fn`. Cached per pointer.
fn name_of(p: usize) -> Option<&'static str> {
    if off_thread() {
        return None;
    }
    // called from game code inside a tick (referee_call_dyn!): the cache entries and the leaked names belong on the
    // system heap. Without the scope they were game-arena blocks, and a snapshot load (the move-matrix harness,
    // matrix.rs) rewound them under the stats map: report() panicked on a stats key whose bytes had changed
    // (Jigglypuff pilot) and the retail_fn / name_cache maps pointed at freed blocks.
    let _sys = crate::arena::SysScope::enter();
    let s = st()?;
    if p == 0 {
        return None;
    }
    if let Some(n) = s.name_cache.get(&p) {
        return *n;
    }
    let mut n = s.retail_fn.get(&p).and_then(|&a| func_at(s, a).filter(|f| f.addr == a)).map(|f| qual_name(s, f));
    if n.is_none() {
        let mut sym = None;
        backtrace::resolve(sym_probe(p), |x| {
            if sym.is_none() {
                if let Some(nm) = x.name() {
                    sym = Some(sym_last(&format!("{nm:#}")));
                }
            }
        });
        if let Some((nm, &a)) = sym.as_ref().and_then(|nm| s.by_name.get_key_value(nm.as_str())) {
            n = Some(leak(nm));
            s.retail_fn.entry(p).or_insert(a);
        } else if std::env::var_os("MELEE_REFEREE_FNLOG").is_some() {
            // a native code pointer with no retail name: the exe symbol it starts in
            eprintln!("livereferee: code pointer {p:#x} has no retail name (exe symbol {sym:?})");
        }
    }
    s.name_cache.insert(p, n);
    n
}

/// The common MotionState table (fp->x1C, 341 rows at ftData_MotionStateList) row callbacks by retail address: mapped
/// the first time a fighter is bound.
unsafe fn map_common_motion_table(s: &mut St, native: *const melee_types::MotionState) {
    static mut DONE: bool = false;
    if native.is_null() || DONE {
        return;
    }
    DONE = true;
    let a = 0x803C_2800u32;
    for k in 0..341usize {
        let r = &*native.add(k);
        let cbs = [r.anim_cb, r.input_cb, r.phys_cb, r.coll_cb, r.cam_cb];
        for (j, cb) in cbs.iter().enumerate() {
            let o = a + (k * 0x20 + 0xC + 4 * j) as u32;
            if let (Some(f), Some(w)) = (cb, img_word(s, o)) {
                if w != 0 {
                    s.retail_fn.entry(*f as usize).or_insert(w);
                }
            }
        }
    }
}

fn img_word(s: &St, a: u32) -> Option<u32> {
    let r = s.img.iter().find(|r| a >= r.base && a + 4 <= r.base + r.bytes.len() as u32)?;
    let o = (a - r.base) as usize;
    Some(u32::from_be_bytes(r.bytes[o..o + 4].try_into().unwrap()))
}

fn fn_guest(p: usize) -> Option<u32> {
    if let Some(&a) = st()?.retail_fn.get(&p) {
        return Some(a);
    }
    // a callback the tables do not name (set at run time): by its symbol (`name_of` adds it to retail_fn)
    let n = name_of(p)?;
    st()?.by_name.get(n).copied()
}

fn fn_native(a: u32) -> Option<usize> {
    let n = mex_import::layout::vanilla_name(a)?;
    crate::mex_bridge::gobj_fn(n).map(|f| f as usize)
}

/// The crowd-reaction sound calls (crowdsfx: the gasp / cheer queue in crowdsfx_ptr, .bss; void, nothing in the sim
/// reads it) a checked tree makes: no-ops like the other sound calls.
const CROWD_SFX: [&str; 6] = ["un_80321BF8", "un_80321CA4", "un_80321D30", "un_80322178", "un_80322314", "un_8032233C"];

/// A colour-overlay script (`ColorOverlay_x8_t`: Fighter_804D653C[i].unk, ColorOverlay.x8_ptr1, the cursor
/// lb_80014258 advances) is GC-order command bytes inside its archive's raw image: that image, mapped raw at its own
/// (low, 32-bit) address. Before the referee mapped it, `unk` was missing from the native layout and retail
/// lb_800144C8 started every overlay with a null script (the ftCo_8008EC90 Fighter+0x408 / 0x410 mismatches).
/// A command-script cursor (CommandInfo.u / ptr: `CmdUnion*`, `u32*`) is the same: the fighter, item and colour
/// streams Command_Execute walks are raw archive bytes, and the loop / subroutine slots keep a cursor as its 32-bit
/// address (lbcommand.rs `er`), which a raw identity mapping makes the guest's value too.
fn raw_pointee(rec: &str, p: usize) -> Option<(usize, usize)> {
    // a byte / word pointer (remap SCALAR_POINTEES: the script cursor through CommandInfo.x8.ptr (u32*), FigaTree.nodes
    // (i8*), UnkStageDat_x8_t.anim_loops (u8*)); never a pointer table (T**), whose words are native pointers
    if !matches!(rec, "ColorOverlay_x8_t" | "CmdUnion" | "u32" | "i32" | "u8" | "i8" | "s8" | "c_char") {
        return None;
    }
    let h = crate::host::Host::try_get()?;
    h.archives.values().chain(h.retired.iter()).find(|a| p >= a.raw && p < a.raw + a.raw_len).map(|a| (a.raw, a.raw_len))
}

/// What an untyped pointer field holds (as mex_guest's): HSD_GObj.user_data by class, hsd_obj the root joint,
/// HSD_JObj.u by the joint's flags.
fn void_pointee(rec: &'static str, off: u32, obj: *mut u8, _p: usize) -> Option<&'static str> {
    if rec == "HSD_JObj" && off == 0x18 {
        let f = unsafe { (*(obj as *mut melee_types::HSD_JObj)).flags };
        return Some(if f & (1 << 5) != 0 {
            "_HSD_SList"
        } else if f & (1 << 14) != 0 {
            "HSD_Spline"
        } else {
            "HSD_DObj"
        });
    }
    // Fighter.dat_attrs / dat_attrs_backup (void*): the kind's attribute record, as its OnLoad's PUSH_ATTRS types it
    // (the clones share their base kind's record)
    if rec == "Fighter" && (off == 0x2D4 || off == 0x2D8) {
        return fighter_attrs_record(unsafe { (*(obj as *mut melee_types::Fighter)).kind });
    }
    if rec != "HSD_GObj" {
        return None;
    }
    let g = obj as *mut melee_types::HSD_GObj;
    match off {
        // hsd_obj as a joint for every gobj, as before a0645175f: naming the non-joint kinds unmapped took the camera /
        // light gobjs' objects out of retail's view and ftDrawCommon_80080E18's screen position (Fighter+0x2188) stopped
        // matching (code 18: 31,219 -> 1,198 matching in check20). The key-data walk still takes joints only (holds_joint)
        // A camera gobj's CObj (its class is hsdCObj), read by the camera TU (camera.c .text 0x80028B9C..0x800315C8),
        // maps as the CObj: the sync already registers the current CObj as HSD_CObj, and naming the same object a joint
        // failed, so Camera_8002A4AC / Camera_80030BBC's read of gobj->hsd_obj faulted on every call. Elsewhere it stays
        // a joint: ftDrawCommon_80080E18's screen position (Fighter+0x2188, code 18) matches only that way (10 -> 30,031
        // mismatching calls in check20 with the CObj everywhere)
        0x28 => {
            let o = unsafe { (*g).hsd_obj } as *const melee_types::_HSD_Class;
            let pc = CUR_PC.load(core::sync::atomic::Ordering::Relaxed);
            let cobj = (0x8002_8B9C..0x8003_15C8).contains(&pc)
                && !o.is_null()
                && unsafe { (*o).class_info } as usize == core::ptr::addr_of!(melee_runtime::tu::cobj::hsdCObj) as usize;
            Some(if cobj { "HSD_CObj" } else { "HSD_JObj" })
        }
        0x2C => match unsafe { (*g).classifier } as i32 {
            melee_types::HSD_GOBJ_CLASS_FIGHTER => Some("Fighter"),
            melee_types::HSD_GOBJ_CLASS_ITEM => Some("Item"),
            melee_types::HSD_GOBJ_CLASS_STAGE | melee_types::HSD_GOBJ_CLASS_GROUND => Some("Ground"),
            // Pokemon Stadium's monitor text gobjs (GObj_Create(0x11, ..) in grpstadium.rs): a TextWrapper
            0x11 if unsafe { melee_world::tu::ground::stage_info.grkind } == melee_types::Gr_Kind_PStadium => Some("TextWrapper"),
            _ => None,
        },
        _ => None,
    }
}

thread_local! {
    /// The live items' special-attribute blocks the engine decoded as their kind's record (dat_custom.rs
    /// typed_article_attrs: Sheik's chain, Ness's yoyo, Link's boomerang / hookshot / arrow, Samus's grapple beam, the
    /// Climbers' string), by native address -> the ItemSpecialAttributes member; rebuilt by each sync. The rest are
    /// word-swapped copies (Layouts::word_record).
    static SPECIAL_ATTRS: core::cell::RefCell<HashMap<usize, &'static str>> = core::cell::RefCell::new(HashMap::new());
}

/// The typed special-attribute record of an item kind (dat_custom.rs typed_article_attrs' candidates).
fn special_attrs_record(kind: i32) -> Option<&'static str> {
    use melee_types::*;
    Some(match kind as ItemKind {
        It_Kind_Seak_Chain => "itSeakChain_Attrs",
        It_Kind_Ness_Yoyo => "itYoyoAttributes",
        It_Kind_Link_Boomerang | It_Kind_CLink_Boomerang => "itLinkBoomerangAttributes",
        It_Kind_Link_HShot | It_Kind_CLink_HShot => "itLinkHookshotAttributes",
        It_Kind_Link_Arrow | It_Kind_CLink_Arrow => "itLinkArrowAttributes",
        It_Kind_Samus_GBeam => "itSamusGrappleAttributes",
        It_Kind_IceClimber_GumStrings => "itClimbersStringAttributes",
        // Mr. Game & Watch's chef (and Kirby's copy): the block is rebuilt natively as [8-byte pointer][the words]
        // (dat_custom.rs gw_article_attr), so the launch-table entries sit 4 bytes later than the word mapping puts
        // them. Before: itGamewatchchef_UnkMotion0_Anim / _Phys read another entry's spin and velocity in every
        // chef case (notes/referee.md 10.18)
        It_Kind_GameWatch_Chef | It_Kind_Kirby_GameWatchChef => "itGamewatchchefAttributes",
        _ => return None,
    })
}

/// The GC record `Fighter.dat_attrs` points at for a kind (`PUSH_ATTRS(fp, T)` in each ft<Kind>_OnLoad).
fn fighter_attrs_record(kind: melee_types::FighterKind) -> Option<&'static str> {
    use melee_types::*;
    Some(match kind {
        Ft_Kind_Mario | Ft_Kind_DrMario => "ftMario_DatAttrs",
        Ft_Kind_Fox | Ft_Kind_Falco => "ftFox_DatAttrs",
        Ft_Kind_Captain | Ft_Kind_Ganon => "ftCaptain_DatAttrs",
        Ft_Kind_Donkey => "_ftDonkeyAttributes",
        Ft_Kind_Kirby => "ftKb_DatAttrs",
        Ft_Kind_Koopa | Ft_Kind_GKoops => "_ftKoopaAttributes",
        Ft_Kind_Link | Ft_Kind_CLink => "ftLk_DatAttrs",
        Ft_Kind_Seak => "_ftSeakAttributes",
        Ft_Kind_Ness => "ftNessAttributes",
        Ft_Kind_Peach => "ftPe_DatAttrs",
        Ft_Kind_Popo | Ft_Kind_Nana => "ftIceClimberAttributes",
        Ft_Kind_Pikachu | Ft_Kind_Pichu => "_ftPikachuAttributes",
        Ft_Kind_Samus => "_ftSamusAttributes",
        Ft_Kind_Yoshi => "_ftYoshiAttributes",
        Ft_Kind_Purin => "_ftPurinAttributes",
        Ft_Kind_Mewtwo => "_ftMewtwoAttributes",
        Ft_Kind_Luigi => "_ftLuigiAttributes",
        Ft_Kind_Mars | Ft_Kind_Emblem => "_MarsAttributes",
        Ft_Kind_Zelda => "ftZelda_DatAttrs",
        Ft_Kind_GameWatch => "_ftGameWatchAttributes",
        _ => return None,
    })
}

/// Fighter.u's member for a kind (Fighter_FighterVars: ca/gn, dk, fx/fc, ...).
fn fighter_vars_record(kind: melee_types::FighterKind) -> Option<&'static str> {
    use melee_types::*;
    Some(match kind {
        Ft_Kind_Captain | Ft_Kind_Ganon => "ftCaptain_FighterVars",
        Ft_Kind_Donkey => "ftDonkey_FighterVars",
        Ft_Kind_Fox | Ft_Kind_Falco => "ftFox_FighterVars",
        Ft_Kind_GameWatch => "ftGameWatch_FighterVars",
        Ft_Kind_Kirby => "ftKb_FighterVars",
        Ft_Kind_Koopa | Ft_Kind_GKoops => "ftKoopa_FighterVars",
        Ft_Kind_Link | Ft_Kind_CLink => "ftLk_FighterVars",
        Ft_Kind_Luigi => "ftLuigi_FighterVars",
        Ft_Kind_Mario | Ft_Kind_DrMario => "ftMario_FighterVars",
        Ft_Kind_Mars | Ft_Kind_Emblem => "ftMars_FighterVars",
        Ft_Kind_MasterH | Ft_Kind_CrezyH => "ftMasterhand_FighterVars",
        Ft_Kind_Mewtwo => "ftMewtwo_FighterVars",
        Ft_Kind_Ness => "ftNess_FighterVars",
        Ft_Kind_Peach => "ftPeach_FighterVars",
        Ft_Kind_Pikachu | Ft_Kind_Pichu => "ftPikachu_FighterVars",
        Ft_Kind_Popo | Ft_Kind_Nana => "ftPopo_FighterVars",
        Ft_Kind_Purin => "ftPurin_FighterVars",
        Ft_Kind_Samus => "ftSamus_FighterVars",
        Ft_Kind_Sandbag => "ftSandbag_FighterVars",
        Ft_Kind_Seak => "ftSeak_FighterVars",
        Ft_Kind_Yoshi => "ftYoshi_FighterVars",
        Ft_Kind_Boy | Ft_Kind_Girl => "ftZakoBoy_FighterVars",
        Ft_Kind_Zelda => "ftZelda_FighterVars",
        _ => return None,
    })
}

/// Fighter.mv's member for a kind in one of its own (special) states (Fighter_MotionVars).
fn motion_vars_record(kind: melee_types::FighterKind) -> Option<&'static str> {
    use melee_types::*;
    Some(match kind {
        Ft_Kind_Captain | Ft_Kind_Ganon => "ftCaptain_MotionVars",
        Ft_Kind_Donkey => "ftDonkey_MotionVars",
        Ft_Kind_Fox | Ft_Kind_Falco => "ftFox_MotionVars",
        Ft_Kind_GameWatch => "ftGameWatch_MotionVars",
        Ft_Kind_Kirby => "ftKb_MotionVars",
        Ft_Kind_Koopa | Ft_Kind_GKoops => "ftKoopa_MotionVars",
        Ft_Kind_Link | Ft_Kind_CLink => "ftLk_MotionVars",
        Ft_Kind_Luigi => "ftLuigi_MotionVars",
        Ft_Kind_Mario | Ft_Kind_DrMario => "ftMario_MotionVars",
        Ft_Kind_Mars | Ft_Kind_Emblem => "ftMars_MotionVars",
        Ft_Kind_MasterH | Ft_Kind_CrezyH => "ftMasterHand_MotionVars",
        Ft_Kind_Mewtwo => "ftMewtwo_MotionVars",
        Ft_Kind_Ness => "ftNess_MotionVars",
        Ft_Kind_Peach => "ftPe_MotionVars",
        Ft_Kind_Pikachu | Ft_Kind_Pichu => "ftPikachu_MotionVars",
        Ft_Kind_Popo | Ft_Kind_Nana => "ftPp_MotionVars",
        Ft_Kind_Purin => "ftPurin_MotionVars",
        Ft_Kind_Samus => "ftSamus_MotionVars",
        Ft_Kind_Seak => "ftSeak_MotionVars",
        Ft_Kind_Yoshi => "ftYoshi_MotionVars",
        Ft_Kind_Zelda => "ftZelda_MotionVars",
        _ => return None,
    })
}

/// A per-stage union's member, by what the engine knows: Ground.u is the stage's own vars (the first member,
/// grArwing's, has other words at the same offsets). Only Big Blue is named so far. Its vars are a union by gobj
/// (grbigblue.rs): the road (map id 34), the platform manager (32), the car manager (33) and the platforms (35, 36), except the first word,
/// which every gobj reads through x0_s's lane bitfield (GC byte order; x0_w only ever zeroes it).
fn union_pick(rec: &str, off: u32, obj: *const u8) -> Option<&'static str> {
    match rec {
        // the per-character unions (notes/referee.md 10.1 item 3, 10.3): the fighter's own kind's member, so its
        // pointer fields (Samus's x223C) map as pointers instead of word pairs
        "Fighter_FighterVars" => {
            let fp = unsafe { obj.sub(core::mem::offset_of!(melee_types::Fighter, u)) } as *const melee_types::Fighter;
            fighter_vars_record(unsafe { (*fp).kind })
        }
        // the motion vars: the view of the code touching them, as in the C (an ftCommon TU writes mv.co, a
        // character TU its own mv). A state's Enter writes the next state's vars before Fighter_ChangeMotionState
        // (ftFx_SpecialAirSStart_Enter's SpecialS.ghostGObj from Fall_IASA, ftCo_8008DCE0's mv.co.damage from a
        // special state; notes/referee.md 10.6). Other code (ft/, lb/): ftCommon's while the fighter is in a
        // common state (motion id below the 341 common rows), else its kind's.
        "Fighter_MotionVars" => {
            let fp = unsafe { obj.sub(core::mem::offset_of!(melee_types::Fighter, mv)) } as *const melee_types::Fighter;
            let (kind, ms) = unsafe { ((*fp).kind, (*fp).motion_id as i32) };
            let pc = CUR_PC.load(core::sync::atomic::Ordering::Relaxed);
            // the view the running function's own accesses name (ftKp_SpecialHi_Anim steps mv.co.walk in Bowser's
            // own state), else by its TU
            if let Some((v, _)) = mv_view(pc) {
                return Some(v);
            }
            let by_code = ft_tu_class(pc);
            if by_code == Some(true) || by_code.is_none() && (0..341).contains(&ms) {
                Some("ftCommon_MotionVars")
            } else {
                motion_vars_record(kind)
            }
        }
        // the item vars (Item.xDD4_itemVar): the member of the item's own kind (referee_item_vars.rs, generated from
        // the kind's state-table TU), so a member with pointers or sub-word fields maps at its native offsets
        // (notes/referee.md 10.6: retail stored 1 at Item+0xe78 where the word mapping put Rust's bytes)
        "Item_ItemVars" => {
            let ip = unsafe { obj.sub(core::mem::offset_of!(melee_types::Item, xDD4_itemVar)) } as *const melee_types::Item;
            crate::referee_item_vars::item_vars_record(unsafe { (*ip).kind } as i32)
        }
        "ItemSpecialAttributes" => SPECIAL_ATTRS.with_borrow(|m| m.get(&(obj as usize)).copied()),
        // HSD_RObj.u by the reference type in the owner's flags (robj.h ROBJ_TYPE_MASK): REFTYPE_JOBJ is the constraint's
        // joint pointer (HSD_RObjSetConstraintObj); the native layout leads with the float member (`limit`), so retail's
        // `robj->u.jobj = o` under lb_8000C1C0 / it_802742F4 landed as a raw word once the RObj pool answered
        "HSD_RObj_u" => {
            let r = unsafe { obj.sub(core::mem::offset_of!(melee_types::HSD_RObj, u)) } as *const melee_types::HSD_RObj;
            (unsafe { (*r).flags } & 0x7000_0000 == 0x1000_0000).then_some("HSD_JObj")
        }
        "GroundVars" if unsafe { melee_world::tu::ground::stage_info.grkind } == melee_types::Gr_Kind_BigBlue => Some("grBigBlue_GroundVars"),
        // the other stages: the member the running function's Rust port names (referee_gr_views.rs, gen_gr_views.py:
        // Randall, ShyGuys, grStadium_Display, Map_GroundVars, ...), else the word mapping
        "GroundVars" => {
            let pc = CUR_PC.load(core::sync::atomic::Ordering::Relaxed);
            gr_view(pc).or_else(|| {
                // Final Destination's two members by the object: grLast_8021B920 / 8021B2E8 name both (gen_gr_views.py
                // skips them), but u.last (the HSD_Generator at xE0) is map gobj 7's and u.map (lv_gobj[], the
                // backdrop's level gobjs) every other's (grlast.c: `GET_GROUND(Ground_GetMapGObj(7))->u.last.xE0`).
                // On the word mapping retail read lv_gobj[i] as a native pointer's low word and faulted in
                // grAnime_801C8098 (code 19's transformation frames, from slippi ~1885)
                if !(0x8021_A620..0x8021_C750).contains(&pc) {
                    return None;
                }
                let gp = unsafe { obj.sub(core::mem::offset_of!(melee_types::Ground, u)) } as *const melee_types::Ground;
                Some(if unsafe { (*gp).map_id } == 7 { "Last_GroundVars" } else { "Map_GroundVars" })
            })
        }
        "grBigBlue_GroundVars_x0" if off < 4 => Some("grBigBlue_GroundVars_x0_x0"),
        "grBigBlue_GroundVars_x0" => {
            // obj is Ground.u (bigblue.x0_u is at its start)
            let gp = unsafe { obj.sub(core::mem::offset_of!(melee_types::Ground, u)) } as *const melee_types::Ground;
            match unsafe { (*gp).map_id } {
                34 => Some("grBigBlue_RoadVars"),
                32 => Some("grBigBlue_ManagerVars"),
                33 => Some("grBigBlue_CarVars"),
                35 | 36 => Some("grBigBlue_PlatformVars"),
                _ => None,
            }
        }
        // the attack id record (Struct2070: Fighter.x2070, dmg.x18d4, Item.xD90): natively its bytes are in GC order
        // (x2070_int is "a 4-byte copy of the GC-ordered bytes", pltrick.rs), so every access maps through the byte
        // member; the word view put the attack id (x2073) in the wrong byte (pl_80038144 under ftColl_80078754 read 0x33
        // where retail had stored 0x3300A000; notes/referee.md 10.8)
        "Struct2070" => Some("Struct2070_x0"),
        "grBigBlue_GroundVars_x0_x0_x0" => Some("grBigBlue_GroundVars_x0_x0_x0_x0_2"),
        // a car lane's status halfword: the engine reads and writes it through the bitfield-byte members only
        // (state / direction byte, collision_slot; GC byte order), never as the native u16 `status`
        "grBigBlue_CarLane_x0" => Some("grBigBlue_CarLane_x0_x0_1"),
        // a MotionVars view's own union (ftCommon_MotionVars, ftKoopa_MotionVars, ...): the member the running
        // function's accesses name (ftCo_8008DCE0: mv.co.damage)
        // Bowser: unk1 declares pointers at x0 / x8 (8 bytes natively, moving GC +0xc onto specials.x10); the engine
        // stores every access through the all-word specials view (ftkoopaspecials.rs), as the C's words. Before:
        // ftKp_SpecialSHit_IASA / SpecialAirSHit_IASA mismatched at Fighter+0x2348 / 0x234c in every Koopa Klaw case
        "ftKoopa_MotionVars" => Some("ftKoopa_SpecialSVars"),
        // Pikachu / Pichu in Thunder (SpecialLwStart..SpecialAirLwEnd): the C stores the thunder flag through
        // specialhi.x4, GC +4, the word speciallw.x4 is; speciallw's x0 is a pointer, so natively the two differ and
        // the engine keeps the flag in speciallw.x4 (thunder_flag_set, ftpikachuspeciallw.rs). Before:
        // ftPk_SpecialLw_SetState_Unk0, ftPk_SpecialLw_8012765C, ftPk_SpecialLwLoop0_Anim and
        // it_2725_Logic39_Destroyed (10.17's open lead) mismatched at Fighter+0x2344 (notes/referee.md 10.18)
        "ftPikachu_MotionVars"
            if {
                let fp = unsafe { obj.sub(core::mem::offset_of!(melee_types::Fighter, mv)) } as *const melee_types::Fighter;
                let ms = unsafe { (*fp).motion_id as i32 };
                (melee_types::ftPk_MS_SpecialLwStart as i32..=melee_types::ftPk_MS_SpecialAirLwEnd as i32).contains(&ms)
            } =>
        {
            Some("ftPikachu_SpecialLwVars")
        }
        r => match mv_view(CUR_PC.load(core::sync::atomic::Ordering::Relaxed)) {
            Some((v, m)) if v == r => m,
            _ => None,
        },
    }
}

fn sym_at(s: &St, a: u32) -> String {
    let i = s.syms.partition_point(|x| x.addr <= a);
    if let Some(x) = i.checked_sub(1).map(|i| &s.syms[i]) {
        if a < x.addr + x.size.max(1) || x.size == 0 && a - x.addr < 0x100 {
            return format!("{}+{:#x}", x.name, a - x.addr);
        }
    }
    if a >= s.gecko_area.0 && a < s.gecko_area.1 {
        return format!("gecko-area+{:#x}", a - s.gecko_area.0);
    }
    format!("{a:08X}")
}

/// Retail function name -> address. A name that several TUs define as a static (51 in symbols.txt: Pokemon Stadium's
/// stageGObj3_GObjProc at 801D19D8 and grHeal's 4-byte one at 8021F620, doColl, onEnter, ...) is ambiguous: it is
/// keyed only as `name@ADDR` (`qual_name`), never by the bare name, which collected the last definition and ran another
/// TU's function as the retail side (leads R, referee.md 10.9).
fn fn_names(syms: &[Sym]) -> HashMap<String, u32> {
    let mut n: HashMap<&str, u32> = HashMap::new();
    for s in syms.iter().filter(|s| s.function) {
        *n.entry(s.name.as_str()).or_default() += 1;
    }
    syms.iter()
        .filter(|s| s.function)
        .map(|s| if n[s.name.as_str()] > 1 { (format!("{}@{:08X}", s.name, s.addr), s.addr) } else { (s.name.clone(), s.addr) })
        .collect()
}

/// The report / lookup name of the retail function that starts at `a`: its own name, or `name@ADDR` when the name is
/// ambiguous (`fn_names`).
fn qual_name(s: &St, f: &Sym) -> &'static str {
    if s.by_name.get(f.name.as_str()) == Some(&f.addr) {
        leak(&f.name)
    } else {
        leak(&format!("{}@{:08X}", f.name, f.addr))
    }
}

fn func_at(s: &St, a: u32) -> Option<&Sym> {
    let i = s.funcs.partition_point(|f| f.0 <= a);
    let f = s.funcs.get(i.checked_sub(1)?)?;
    (a < f.1).then(|| &s.syms[f.2])
}

fn where_(s: &St, pc: u32) -> String {
    match func_at(s, pc) {
        Some(f) => format!("{}+{:#x}", f.name, pc - f.addr),
        None => sym_at(s, pc),
    }
}

// ---- the sync table --------------------------------------------------------------------------------------------

/// Map the engine globals the retail code reads at their retail addresses. Rebuilt before each check (cheap: native
/// regions are registrations, the copies are a few hundred bytes).
unsafe fn sync(s: &mut St) {
    s.ro.clear();
    s.synced.clear();
    s.copy_next = COPY_BASE;
    let sp = &mut s.space;
    // player slots (StaticPlayer[6], 0x80453080) and the stage (StageInfo, 0x8049E6C8): native records in place
    {
        let ps = core::ptr::addr_of_mut!(melee_world::pl::player_slots) as *mut melee_types::StaticPlayer;
        let gs = sp.layouts.gc_size("_StaticPlayer").unwrap_or(0xE90);
        for i in 0..6u32 {
            if let Err(e) = sp.add_native(Some(0x8045_3080 + i * gs), "_StaticPlayer", ps.add(i as usize) as *mut u8) {
                once(&format!("player_slots: {e}"));
            }
        }
        s.synced.push((0x8045_3080, 6 * gs, "player_slots"));
        let si = core::ptr::addr_of_mut!(melee_world::tu::ground::stage_info) as *mut u8;
        match sp.add_native(Some(0x8049_E6C8), "StageInfo", si) {
            Ok(_) => s.synced.push((0x8049_E6C8, sp.layouts.gc_size("StageInfo").unwrap_or(0x748), "stage_info")),
            Err(e) => once(&format!("stage_info: {e}")),
        }
        // the game camera (Camera, .bss 0x80452C68: Camera_80030A50 / Camera_80031144 read it for the KO and
        // offscreen checks of Fighter_procAnim and ftDrawCommon_80080E18): the native record in place
        let gc = core::ptr::addr_of_mut!(melee_world::tu::camera::game_camera) as *mut u8;
        match sp.add_native(Some(0x8045_2C68), "Camera", gc) {
            Ok(_) => s.synced.push((0x8045_2C68, sp.layouts.gc_size("Camera").unwrap_or(0x39C), "game_camera")),
            Err(e) => once(&format!("game_camera: {e}")),
        }
        // the camera's tuning table (cm_803BCCA0, CameraUnkGlobals: 60 f32; Camera_80029AAC / 80029BC4 / 80029CF8 /
        // 8002A768 / Camera_ApplyQuake read it, Camera_80031044 sets x40): native words in place (journaled); its
        // perspective desc (cm_803BCB64, HSD_CameraDescPerspective, read by the CObj setup): the native record in place
        {
            use melee_world::tu::camera as cm;
            sp.add_words(0x803B_CCA0, core::ptr::addr_of_mut!(cm::cm_803BCCA0) as *mut u8, 0xF0);
            s.synced.push((0x803B_CCA0, 0xF0, "cm_803BCCA0"));
            match sp.add_native(Some(0x803B_CB64), "HSD_CameraDescPerspective", core::ptr::addr_of_mut!(cm::cm_803BCB64) as *mut u8) {
                Ok(_) => s.synced.push((0x803B_CB64, sp.layouts.gc_size("HSD_CameraDescPerspective").unwrap_or(0x3C), "cm_803BCB64")),
                Err(e) => once(&format!("cm_803BCB64: {e}")),
            }
        }
        // mpIsland's list heads (mpIsland_80458E88, .bss 0x80458E88: mpIsland_8005B334 relinks the floor / ceiling
        // islands when mpLib_80055E9C or grBigBlue_801EBAF8 moves a joint): the native record in place
        let mi = core::ptr::addr_of_mut!(melee_world::tu::mpisland::mpIsland_80458E88) as *mut u8;
        match sp.add_native(Some(0x8045_8E88), "mpIsland_80458E88_t", mi) {
            Ok(_) => s.synced.push((0x8045_8E88, 0x24, "mpIsland_80458E88")),
            Err(e) => once(&format!("mpIsland_80458E88: {e}")),
        }
        // the magnifying-glass HUD state (ifMagnify, .bss 0x804A1DE0: Fighter_procAnim's offscreen check reads it
        // through ifMagnify_802FC998): the native record in place
        let im = core::ptr::addr_of_mut!(melee_world::tu::ifmagnify::ifMagnify_804A1DE0) as *mut u8;
        match sp.add_native(Some(0x804A_1DE0), "ifMagnify", im) {
            Ok(_) => s.synced.push((0x804A_1DE0, sp.layouts.gc_size("ifMagnify").unwrap_or(0xF0), "ifMagnify_804A1DE0")),
            Err(e) => once(&format!("ifMagnify_804A1DE0: {e}")),
        }
        // the four stage archive slots (grDatFiles_8049EE10, UnkArchiveStruct[4]: Ground_UpdateMapColl finds a map's
        // archive through grDatFiles_801C6330): the native records in place
        {
            let a = core::ptr::addr_of_mut!(melee_world::tu::grdatfiles::grDatFiles_8049EE10) as *mut melee_types::UnkArchiveStruct;
            let gs = sp.layouts.gc_size("UnkArchiveStruct").unwrap_or(0xC);
            for i in 0..4u32 {
                if let Err(e) = sp.add_native(Some(0x8049_EE10 + i * gs), "UnkArchiveStruct", a.add(i as usize) as *mut u8) {
                    once(&format!("grDatFiles_8049EE10: {e}"));
                }
            }
            s.synced.push((0x8049_EE10, 4 * gs, "grDatFiles_8049EE10"));
        }
        // Big Blue's track pieces (grBb_TrackEntries, .data 0x803E2ED8, 12 x 0x14: four s16 then the Vec3 `delta`
        // grBigBlue_801EB004 measures at stage init): the engine's table in place, halves then words
        {
            let t = core::ptr::addr_of_mut!(melee_world::tu::grbigblue::grBb_TrackEntries) as *mut melee_world::tu::grbigblue::grBb_TrackEntry;
            for i in 0..12usize {
                let e = t.add(i);
                let a = 0x803E_2ED8 + 0x14 * i as u32;
                sp.add_halves(a, e as *mut u8, 8);
                sp.add_words(a + 8, core::ptr::addr_of_mut!((*e).delta) as *mut u8, 12);
            }
            s.synced.push((0x803E_2ED8, 12 * 0x14, "grBb_TrackEntries"));
        }
        // ftColl_804D6560 (.sbss, 8 bytes: ftColl_8007925C's per-hitbox "can clank" flags): raw bytes in place
        {
            let p = core::ptr::addr_of_mut!(melee_fighter::tu::ftcoll::ftColl_804D6560) as *mut u8;
            sp.add_raw(0x804D_6560, p, 8);
            s.synced.push((0x804D_6560, 8, "ftColl_804D6560"));
        }
        // DbLevel (.sdata 0x804D4A08, the debug level; mpCollPrev reads it): the engine's word, read-only
        sp.add_bytes(0x804D_4A08, (melee_runtime::shared::DbLevel as u32).to_be_bytes().to_vec());
        s.ro.push((0x804D_4A08, 4, "DbLevel"));
        // gm's VS scene controller (`controller`, .bss 0x8046B6A0, 0x2528 bytes: VsSceneState, then the match rules
        // StartMeleeRules at +0x24C8 = 0x8046DB68, which gm_8016B0FC reads; gm_8016B184 reads state.is_singleplayer
        // for grStadium_801D2344 / grStadium_801D1390): the engine's record in place
        {
            let c = core::ptr::addr_of_mut!(melee_runtime::tu::gmvs_state::controller) as *mut u8;
            match sp.add_native(Some(0x8046_B6A0), "VsSceneController", c) {
                Ok(_) => s.synced.push((0x8046_B6A0, sp.layouts.gc_size("VsSceneController").unwrap_or(0x2528), "VsSceneController controller")),
                Err(e) => once(&format!("VsSceneController: {e}")),
            }
        }
    }
    // gm's scene-debug block (gm_80479D58, .bss 0x80479D58, gm_80479D58_t: gm_GetDbPauseFlag reads +0x10, under
    // Fighter_procInput; L6): the engine's record in place
    {
        let g = core::ptr::addr_of_mut!(melee_modes::tu::gmscene::gm_80479D58) as *mut u8;
        match sp.add_native(Some(0x8047_9D58), "gm_80479D58_t", g) {
            Ok(_) => s.synced.push((0x8047_9D58, 0x40, "gm_80479D58")),
            Err(e) => once(&format!("gm_80479D58: {e}")),
        }
    }
    // engine counters the fighter / item hit code reads and writes: native words in place (journaled)
    //  - ftColl's damage-log indices dmg_log0_idx / dmg_log1_idx (.sbss 0x804D6558 / 0x804D655C: ftColl_800765E0
    //    zeroes them, ftColl_80076ED8 appends, ftColl_8007AB48 / 8007AB80 / 8007BBCC read them);
    //  - ft_804D6570 and ftDevice_BuryThingCount (.sbss 0x804D6570 / 0x804D6574: ftColl_8007BAC0, ftColl_8007BA0C);
    //  - it_804D6D18 (.sbss, the item hit log count: it_8026F9A0 zeroes it, it_80270E30 reads it)
    {
        let words: [(u32, *mut u8, &'static str); 5] = [
            (0x804D_6558, core::ptr::addr_of_mut!(melee_fighter::ftcoll::DMG_LOG0_IDX) as *mut u8, "dmg_log0_idx"),
            (0x804D_655C, core::ptr::addr_of_mut!(melee_fighter::ftcoll::DMG_LOG1_IDX) as *mut u8, "dmg_log1_idx"),
            (0x804D_6570, core::ptr::addr_of_mut!(melee_world::ftdevice::ft_804D6570) as *mut u8, "ft_804D6570"),
            (0x804D_6574, core::ptr::addr_of_mut!(melee_world::ftdevice::ftDevice_BuryThingCount) as *mut u8, "ftDevice_BuryThingCount"),
            (0x804D_6D18, core::ptr::addr_of_mut!(melee_items::tu::itcoll::ext::it_804D6D18) as *mut u8, "it_804D6D18"),
        ];
        for (a, p, name) in words {
            sp.add_words(a, p, 4);
            s.synced.push((a, 4, name));
        }
    }
    // the stage the match runs on (selected_stage, .sdata 0x804D49E8: Stage_80225194 reads the StKind, grLast_8021AAB0
    // and grStadium_801D4548 go through it; L1 in referee_requests.md): read-only, the StKind word, then `entry` as the
    // retail stage_id_map row (0x803E9960 + 0xC * row, the row of the engine's entry in its own map)
    {
        use melee_world::tu::stage as st;
        let sel = &*core::ptr::addr_of!(st::selected_stage);
        let base = core::ptr::addr_of!(st::stage_id_map) as usize;
        let e = sel.entry as usize;
        let row = if e >= base { (e - base) / core::mem::size_of::<st::StageIdMapEntry>() } else { usize::MAX };
        let mut b = (sel.stkind as u32).to_be_bytes().to_vec();
        let ea = if sel.entry.is_null() || row >= 0xD68 / 0xC { 0 } else { 0x803E_9960 + 0xC * row as u32 };
        b.extend_from_slice(&ea.to_be_bytes());
        sp.add_bytes(0x804D_49E8, b);
        s.ro.push((0x804D_49E8, 8, "selected_stage"));
    }
    // Fighter_804D6548 (.sbss: PlCo's staling decrements, f32[9]; ft_80089118 reads them in the hit code): the
    // pointer word read-only, the table as native words at a copy-area address (read-only data)
    {
        let p = melee_fighter::tu::fighter::Fighter_804D6548 as *mut u8;
        if !p.is_null() {
            let a = s.copy_next;
            s.copy_next += 0x100;
            sp.add_words(a, p, 9 * 4);
            s.synced.push((a, 9 * 4, "Fighter_804D6548[]"));
            sp.add_bytes(0x804D_6548, a.to_be_bytes().to_vec());
            s.ro.push((0x804D_6548, 4, "Fighter_804D6548"));
        }
    }
    // the item code's fighter-overlay pointer it_804D6D04 (.sbss, Fighter_804D653C_t*: Item_80268E5C reads it):
    // read-only word holding the record's handle
    {
        let p = melee_items::tu::it_3F14::it_804D6D04;
        let h = if p.is_null() { 0 } else { sp.handle(p as usize, Some("Fighter_804D653C_t")).unwrap_or(0) };
        sp.add_bytes(0x804D_6D04, h.to_be_bytes().to_vec());
        s.ro.push((0x804D_6D04, 4, "it_804D6D04"));
    }
    // Pokemon Stadium's yakumono_param (.sbss 0x804D6978, grpstadium.rs GrPStadiumYakumonoParam: 4-byte scalars
    // around the r, g, b bytes at +0x1C): native words, the three bytes raw, at a copy-area address; the pointer word
    // read-only
    if melee_world::tu::ground::stage_info.grkind == melee_types::Gr_Kind_PStadium {
        let y = melee_world::tu::grpstadium::yakumono_param as *mut u8;
        if !y.is_null() {
            let n = core::mem::size_of::<melee_world::tu::grpstadium::GrPStadiumYakumonoParam>() as u32;
            let a = s.copy_next;
            s.copy_next += (n + 0xFF) & !0xFF;
            sp.add_words(a, y, 0x1C);
            sp.add_raw(a + 0x1C, y.add(0x1C), 4);
            sp.add_words(a + 0x20, y.add(0x20), n - 0x20);
            s.synced.push((a, n, "grPStadium yakumono_param"));
            sp.add_bytes(0x804D_6978, a.to_be_bytes().to_vec());
            s.ro.push((0x804D_6978, 4, "grPStadium yakumono_param"));
        }
    }
    // the game pads (HSD_PadGameStatus, .bss 0x804C21CC, 4 x 0x44 HSD_PadStatus; Fighter_procInput reads its port's
    // nml_* values and buttons; L5): a read-only block built from the replay's processed input of this frame, so retail
    // runs its deadzone / LR / Z code on the values the engine consumed (idempotent; Slippi's RestoreGameFrame writes
    // the same values on the console). nml_analogR 0, the raw bytes 0.
    {
        use melee_fighter::platform as pf;
        let mut b = vec![0u8; 4 * 0x44];
        // no replay (the move-matrix harness, melee/src/matrix.rs): the fighters read the engine's own game pads, so
        // retail reads the same record (GC layout of HSD_PadStatus)
        let live_pads = pf::Replay_Active() == 0;
        if live_pads {
            let gs = &*core::ptr::addr_of!(melee_runtime::tu::controller::HSD_PadGameStatus);
            for (port, p) in gs.iter().enumerate() {
                let o = port * 0x44;
                for (k, v) in [p.button, p.last_button, p.trigger, p.repeat, p.release, p.repeat_count as u32].iter().enumerate() {
                    b[o + 4 * k..o + 4 * k + 4].copy_from_slice(&v.to_be_bytes());
                }
                let bytes = [p.stickX as u8, p.stickY as u8, p.subStickX as u8, p.subStickY as u8, p.analogL, p.analogR, p.analogA, p.analogB];
                b[o + 0x18..o + 0x20].copy_from_slice(&bytes);
                for (k, v) in [p.nml_stickX, p.nml_stickY, p.nml_subStickX, p.nml_subStickY, p.nml_analogL, p.nml_analogR, p.nml_analogA, p.nml_analogB].iter().enumerate() {
                    b[o + 0x20 + 4 * k..o + 0x24 + 4 * k].copy_from_slice(&v.to_bits().to_be_bytes());
                }
                b[o + 0x40] = p.cross_dir;
                b[o + 0x41] = p.err as u8;
            }
        }
        for port in (0..4i32).filter(|_| !live_pads) {
            let o = port as usize * 0x44;
            let w = |b: &mut Vec<u8>, at: usize, v: u32| b[o + at..o + at + 4].copy_from_slice(&v.to_be_bytes());
            w(&mut b, 0x0, pf::Replay_Buttons(port, 0));
            w(&mut b, 0x20, pf::Replay_StickX(port, 0).to_bits());
            w(&mut b, 0x24, pf::Replay_StickY(port, 0).to_bits());
            w(&mut b, 0x28, pf::Replay_CStickX(port, 0).to_bits());
            w(&mut b, 0x2C, pf::Replay_CStickY(port, 0).to_bits());
            w(&mut b, 0x30, pf::Replay_Trigger(port, 0).to_bits());
        }
        sp.add_bytes(0x804C_21CC, b);
        s.ro.push((0x804C_21CC, 4 * 0x44, "HSD_PadGameStatus"));
    }
    // scalar statics of mpLib / mpColl the collision code reads and writes: native words in place (journaled)
    {
        use melee_world::tu::{mpcoll as c, mplib as l};
        let words: [(u32, *mut u8, u32, &'static str); 18] = [
            (0x8045_8810, core::ptr::addr_of_mut!(c::mpColl_80458810) as *mut u8, 0x58, "mpColl_80458810"),
            (0x804D_6488, core::ptr::addr_of_mut!(c::mpColl_804D6488) as *mut u8, 4, "mpColl_804D6488"),
            (0x804D_648C, core::ptr::addr_of_mut!(c::mpColl_804D648C) as *mut u8, 4, "mpColl_804D648C"),
            (0x804D_6490, core::ptr::addr_of_mut!(c::mpColl_804D6490_max_x) as *mut u8, 4, "mpColl_804D6490_max_x"),
            (0x804D_6494, core::ptr::addr_of_mut!(c::mpColl_804D6494_line_id) as *mut u8, 4, "mpColl_804D6494_line_id"),
            (0x804D_6498, core::ptr::addr_of_mut!(c::mpColl_804D6498_flags) as *mut u8, 4, "mpColl_804D6498_flags"),
            (0x804D_649C, core::ptr::addr_of_mut!(c::mpColl_IsEcbTiny) as *mut u8, 4, "mpColl_IsEcbTiny"),
            (0x804D_64AC, core::ptr::addr_of_mut!(c::mpColl_804D64AC) as *mut u8, 4, "mpColl_804D64AC"),
            (0x804D_64B0, core::ptr::addr_of_mut!(l::didCheckBounding) as *mut u8, 4, "didCheckBounding"),
            (0x804D_64CC, core::ptr::addr_of_mut!(l::mpLib_804D64CC) as *mut u8, 4, "mpLib_804D64CC"),
            (0x804D_64D0, core::ptr::addr_of_mut!(l::mpLib_804D64D0) as *mut u8, 4, "mpLib_804D64D0"),
            (0x804D_64D4, core::ptr::addr_of_mut!(l::mpLib_804D64D4) as *mut u8, 4, "mpLib_804D64D4"),
            (0x804D_64D8, core::ptr::addr_of_mut!(l::mpLib_804D64D8) as *mut u8, 4, "mpLib_804D64D8"),
            (0x804D_64DC, core::ptr::addr_of_mut!(l::mpLib_804D64DC) as *mut u8, 4, "mpLib_804D64DC"),
            (0x804D_64E0, core::ptr::addr_of_mut!(l::mpLib_804D64E0) as *mut u8, 4, "mpLib_804D64E0"),
            (0x804D_64E4, core::ptr::addr_of_mut!(l::mpLib_804D64E4) as *mut u8, 4, "mpLib_804D64E4"),
            (0x8045_8868, core::ptr::addr_of_mut!(l::mpLib_80458868) as *mut u8, 0x20, "mpLib_80458868"),
            (0x8045_8888, core::ptr::addr_of_mut!(l::mpLib_80458888) as *mut u8, 0x600, "mpLib_80458888"),
        ];
        for (a, p, n, name) in words {
            sp.add_words(a, p, n);
            s.synced.push((a, n, name));
        }
        // mpColl_804D64A0 / 64A4 / 64A8 (the floor callback, its gobj and the event the air / ground collision
        // entries store before their line walks read them back): guest-only scratch words. Natively they are an
        // fn pointer, a gobj pointer and an fn pointer, so there is nothing to sync; retail writes them before it reads them
        // inside one collision call (mpColl_80043670 .. mpColl_800471F8's callers), so the check does not depend on them.
        sp.add_bytes(0x804D_64A0, vec![0; 12]);
    }
    // the current camera (cobj.c `current`, .sbss 0x804D765C: HSD_CObjGetCurrent; ftDrawCommon_80080E18's offscreen
    // test and the KO checks read it): a read-only word holding the native CObj's handle
    {
        let c = melee_runtime::tu::cobj::current;
        let h = sp.handle(c as usize, Some("HSD_CObj")).unwrap_or(0);
        sp.add_bytes(0x804D_765C, h.to_be_bytes().to_vec());
        s.ro.push((0x804D_765C, 4, "HSD_CObj current"));
    }
    // grDynamicAttr_804D6960 (.sbss, the head of the dynamic surface-attribute list that grDynamicAttr_801CA284 walks
    // from the collision code's floor attribute lookup): a read-only word holding the native head's handle
    {
        let c = melee_world::tu::grdynamicattr::grDynamicAttr_804D6960;
        let h = if c.is_null() { 0 } else { sp.handle(c as usize, Some("grDynamicAttr_UnkStruct")).unwrap_or(0) };
        sp.add_bytes(0x804D_6960, h.to_be_bytes().to_vec());
        s.ro.push((0x804D_6960, 4, "grDynamicAttr_804D6960"));
    }
    // gm's scene state machine (state_machine, .bss 0x80479D30, 0x14 bytes: Slippi's codes in Fighter_procAnim's tree
    // read the current major / minor scene): a read-only copy (routing bytes as they are, get_override by its retail
    // address)
    {
        let m = &*core::ptr::addr_of!(melee_world::gm::state_machine);
        let mut b = vec![0u8; 0x14];
        let r = |x: &melee_world::gm::routingInfo| [x.curr_mode, x.pending_mode, x.prev_mode, x.curr_state_id, x.prev_state_id, x.next_state_id];
        b[0..6].copy_from_slice(&r(&m.routing));
        b[6..12].copy_from_slice(&r(&m.backup_routing));
        b[12] = m.pending_mode_change;
        let f = m.get_override.map_or(0, |f| fn_guest(f as usize).unwrap_or(0));
        b[16..20].copy_from_slice(&f.to_be_bytes());
        sp.add_bytes(0x8047_9D30, b);
        s.ro.push((0x8047_9D30, 0x14, "state_machine"));
    }
    // HSD_AObj's end-callback counters (.sbss 0x804D762C / 0x804D7630: HSD_AObjInitEndCallBack zeroes them,
    // HSD_AObjInterpretAnim counts finished AObjs into the first): native words in place (journaled); the
    // end-callback list head (0x804D7628) read-only
    {
        use melee_runtime::tu::aobj as a;
        sp.add_words(0x804D_762C, core::ptr::addr_of_mut!(a::HSD_AObj_804D762C) as *mut u8, 4);
        sp.add_words(0x804D_7630, core::ptr::addr_of_mut!(a::HSD_AObj_804D7630) as *mut u8, 4);
        s.synced.push((0x804D_762C, 8, "HSD_AObj_804D762C/7630"));
        let h = sp.handle(a::endcallback_list as usize, Some("_HSD_SList")).unwrap_or(0);
        sp.add_bytes(0x804D_7628, h.to_be_bytes().to_vec());
        s.ro.push((0x804D_7628, 4, "endcallback_list"));
    }
    // the RNG: `seed` (0x804D5F90) is the engine's current seed word, HSD_RandSeedPtr (0x804D5F94) points at it
    {
        let p = melee_fighter::rng::HSD_RandSeedPtr() as *mut u8;
        sp.add_words(0x804D_5F90, p, 4);
        s.synced.push((0x804D_5F90, 4, "seed"));
        sp.add_bytes(0x804D_5F94, 0x804D_5F90u32.to_be_bytes().to_vec());
        s.ro.push((0x804D_5F94, 4, "HSD_RandSeedPtr"));
    }
    // the map's collision arrays (groundCollVtx / Line / Joint): one guest span per array, sized by MapCollData's
    // counts. With the default 64-element span, Big Blue's vertex writes past element 64 (mpLib_80055E9C's
    // `vtx->pos`) landed in the line array's guest range: "CollLine+0x0" stores, faulted or off by one.
    {
        use melee_world::tu::mplib as m;
        let d = m::mpLib_804D64B4;
        if !d.is_null() {
            for (p, rec, n) in [
                (m::groundCollVtx as *mut u8, "CollVtx", (*d).vert_count),
                (m::groundCollLine as *mut u8, "CollLine", (*d).line_count),
                (m::groundCollJoint as *mut u8, "CollJoint", (*d).joint_count),
            ] {
                if !p.is_null() && n > 0 {
                    let _ = sp.add_native_array(rec, p, n as u32);
                }
            }
        }
    }
    // (before the pointer words below: jointListEnd is the last joint, and a handle taken for it first wins over its
    // array slot, so retail mpJointListUnlink never matched it; R1)
    // groundCollJoint as an array: every joint at handle(joint 0) + k * its GC size, so retail's `joint -
    // groundCollJoint` (mpCheckFloor & co. filter by joint index; the joints are reached through joint->next) is the
    // index. Registered one at a time, each joint got its own handle and grBigBlue_801EC58C's per-lane floor test
    // (joint_id_only) never matched a line: retail returned -FLT_MAX on every call.
    {
        let (j0, d) = (melee_world::tu::mplib::groundCollJoint, melee_world::tu::mplib::mpLib_804D64B4);
        if !j0.is_null() && !d.is_null() {
            if let (Ok(h), Some(gs)) = (sp.handle(j0 as usize, Some("CollJoint")), sp.layouts.gc_size("CollJoint")) {
                for k in 1..(*d).joint_count.max(0) as usize {
                    let _ = sp.add_native(Some(h + k as u32 * gs), "CollJoint", j0.add(k) as *mut u8);
                }
            }
        }
    }
    // jointListStart / jointListEnd (mpJointListUnlink / mpJointListAdd store them) and lb_00F9's list heads
    // lb_804D63B0 / lb_804D63AC (lb_800115F4 walks the active list, lb_800100B0 moves records between the two; R1, R2):
    // writable native pointer words (a one-field pointer record each, journaled; a stored handle becomes its native
    // record)
    {
        use melee_world::tu::mplib as m;
        use melee_runtime::tu::lb_00F9 as lb;
        let words: [(u32, *mut u8, &'static str, &'static str); 9] = [
            (0x804D_64C4, core::ptr::addr_of_mut!(m::jointListStart) as *mut u8, "ptr->CollJoint", "jointListStart"),
            (0x804D_64C8, core::ptr::addr_of_mut!(m::jointListEnd) as *mut u8, "ptr->CollJoint", "jointListEnd"),
            (0x804D_63B0, core::ptr::addr_of_mut!(lb::lb_804D63B0) as *mut u8, "ptr->lb_80011A50_t", "lb_804D63B0"),
            (0x804D_63AC, core::ptr::addr_of_mut!(lb::lb_804D63AC) as *mut u8, "ptr->lb_80011A50_t", "lb_804D63AC"),
            // the camera's subject lists (cm_804D6458 free list, cm_804D645C the block, cm_804D6460 / 6468 the active
            // list's head and tail: Camera_80029044 / 800290D4 link a subject, Camera_800293E0 / 8002958C walk them) and
            // its second CObj (cm_804D6464, Camera_8002A4AC)
            (0x804D_6458, core::ptr::addr_of_mut!(melee_world::tu::camera::cm_804D6458) as *mut u8, "ptr->CmSubject", "cm_804D6458"),
            (0x804D_645C, core::ptr::addr_of_mut!(melee_world::tu::camera::cm_804D645C) as *mut u8, "ptr->CmSubject", "cm_804D645C"),
            (0x804D_6460, core::ptr::addr_of_mut!(melee_world::tu::camera::cm_804D6460) as *mut u8, "ptr->CmSubject", "cm_804D6460"),
            (0x804D_6464, core::ptr::addr_of_mut!(melee_world::tu::camera::cm_804D6464) as *mut u8, "ptr->HSD_CObj", "cm_804D6464"),
            (0x804D_6468, core::ptr::addr_of_mut!(melee_world::tu::camera::cm_804D6468) as *mut u8, "ptr->CmSubject", "cm_804D6468"),
        ];
        for (a, p, rec, name) in words {
            match sp.add_native(Some(a), rec, p) {
                Ok(_) => s.synced.push((a, 4, name)),
                Err(e) => once(&format!("{name}: {e}")),
            }
        }
    }
    // pointer globals: guest words holding the native record's handle (read-only)
    use melee_world::tu::mplib as l;
    let ptrs: [(u32, usize, &'static str, &'static str); 12] = [
        // the save data (gmMainLib_804D3EE0, .sdata: gmMainLib_GetGamePrefs and the lbLang_* language tests read it)
        (0x804D_3EE0, melee_world::gmmain::gmMainLib_804D3EE0 as usize, "gmm_x0", "gmMainLib_804D3EE0"),
        // gCrowdConfig (crowdsfx: un_803222EC scales ftCo_8008EC90's x18A4 knockback magnitude by it)
        (0x804D_6500, melee_fighter::tu::fighter::gCrowdConfig as usize, "CrowdConfig", "gCrowdConfig"),
        (0x804D_653C, melee_fighter::tu::fighter::Fighter_804D653C as usize, "Fighter_804D653C_t", "Fighter_804D653C"),
        (0x804D_6470, melee_fighter::tu::player::pl_804D6470 as usize, "pl_804D6470_t", "pl_804D6470"),
        (0x804D_6554, melee_runtime::shared::p_ftCommonData as usize, "ftCommonData", "p_ftCommonData"),
        (0x804D_64FC, melee_runtime::shared::Fighter_804D64FC as usize, "Fighter_804D64FC_t", "Fighter_804D64FC"),
        (0x804D_6D28, melee_items::tu::it_3F14::it_804D6D28 as usize, "ItemCommonData", "it_804D6D28"),
        (0x804D_64B4, l::mpLib_804D64B4 as usize, "MapCollData", "mpLib_804D64B4"),
        (0x804D_64B8, l::groundCollVtx as usize, "CollVtx", "groundCollVtx"),
        (0x804D_64BC, l::groundCollLine as usize, "CollLine", "groundCollLine"),
        (0x804D_64C0, l::groundCollJoint as usize, "CollJoint", "groundCollJoint"),
        (0x804D_6544, melee_fighter::hooks::FT_PARTS_TABLE as usize, "", "ftPartsTable"),
    ];
    for (a, p, rec, name) in ptrs {
        let h = if rec.is_empty() {
            // a table of record pointers (ftPartsTable: FighterPartsTable*[kind]): a guest copy of handles
            table_copy(sp, &mut s.copy_next, &mut s.ro, p, "FighterPartsTable", melee_types::Ft_Kind_Max as usize, name)
        } else {
            sp.handle(p, Some(rec)).unwrap_or(0)
        };
        sp.add_bytes(a, h.to_be_bytes().to_vec());
        s.ro.push((a, 4, name));
    }
    // Ground_804D6950 (the per-map "joints off" flags, a 64-byte heap buffer: ground.rs buffer_size): the buffer in
    // place (raw bytes, journaled), the pointer word read-only
    {
        let p = melee_world::tu::ground::Ground_804D6950;
        if !p.is_null() {
            let a = s.copy_next;
            s.copy_next += 0x100;
            sp.add_raw(a, p, 64);
            s.synced.push((a, 64, "Ground_804D6950[]"));
            sp.add_bytes(0x804D_6950, a.to_be_bytes().to_vec());
            s.ro.push((0x804D_6950, 4, "Ground_804D6950"));
        }
        // Peach's Castle's wind statics (grCs_804D45E0 f32 step, grCs_804D45E4 u8 mode, .sdata; Slippi's Reset Castle
        // Wind stores both, code 12): native in place (journaled)
        {
            use melee_world::tu::grcastle as gc;
            sp.add_words(0x804D_45E0, core::ptr::addr_of_mut!(gc::grCs_804D45E0) as *mut u8, 4);
            sp.add_raw(0x804D_45E4, core::ptr::addr_of_mut!(gc::grCs_804D45E4), 1);
            s.synced.push((0x804D_45E0, 5, "grCs_804D45E0/4"));
        }
        // Kongo Jungle's log bridge (grKg_803E188C, .data, 15 x 0x18: s16 joint index, s16, the HSD_JObj* (not mapped:
        // no retail read before the check's boundary), four f32; Slippi's Reset Kongo Log Bridge zeroes +0x10, code 13):
        // halves and words in place (journaled)
        {
            let t = core::ptr::addr_of_mut!(melee_world::tu::grkongo::grKg_803E188C) as *mut melee_world::tu::grkongo::grKg_803E188C_t;
            for i in 0..15usize {
                let e = t.add(i);
                let a = 0x803E_188C + 0x18 * i as u32;
                sp.add_halves(a, e as *mut u8, 4);
                sp.add_words(a + 8, core::ptr::addr_of_mut!((*e).unk8) as *mut u8, 16);
            }
            s.synced.push((0x803E_188C, 15 * 0x18, "grKg_803E188C"));
        }
        // lb_804D63B4 (.sbss, enum_t: the shake state lb_800115F4 reads and stores, lb_80011A50's list sets; grLast_8021AAB0,
        // code 19; T1 in referee_requests.md): a native word in place (journaled)
        sp.add_words(0x804D_63B4, core::ptr::addr_of_mut!(melee_runtime::tu::lb_00F9::lb_804D63B4) as *mut u8, 4);
        s.synced.push((0x804D_63B4, 4, "lb_804D63B4"));
        // the attack-instance counters (staleAttackInstance, .sbss 0x804D6478: plStale_IncrementAttackInstance under
        // Fighter_ChangeMotionState; unk_804D6480, plattack.c): native halfwords in place (journaled)
        {
            use melee_fighter::stale as st;
            sp.add_halves(0x804D_6478, core::ptr::addr_of_mut!(st::STALE_ATTACK_INSTANCE) as *mut u8, 2);
            sp.add_halves(0x804D_6480, core::ptr::addr_of_mut!(st::ATTACK_COUNTER) as *mut u8, 2);
            s.synced.push((0x804D_6478, 2, "staleAttackInstance"));
            s.synced.push((0x804D_6480, 2, "unk_804D6480"));
        }
        // Ground_804D6954 (s16, the map-collision pass counter Ground_UpdateMapColl bumps): the native halfword in
        // place (journaled)
        {
            let p = core::ptr::addr_of_mut!(melee_world::tu::ground::Ground_804D6954) as *mut u8;
            sp.add_halves(0x804D_6954, p, 2);
            s.synced.push((0x804D_6954, 2, "Ground_804D6954"));
        }
        // Big Blue's yakumono_param (grbigblue.rs; .sbss 0x804D69C8)
        // grBb_YakumonoParam is grbigblue.rs's own record (no generated layout, so no handle): every field is a 4-byte
        // scalar, so it maps as native words at a copy-area address; the pointer word read-only
        let y = melee_world::tu::grbigblue::yakumono_param as *mut u8;
        if !y.is_null() {
            let n = core::mem::size_of::<melee_world::tu::grbigblue::grBb_YakumonoParam>() as u32;
            let a = s.copy_next;
            s.copy_next += (n + 0xFF) & !0xFF;
            sp.add_words(a, y, n);
            s.synced.push((a, n, "grBb_YakumonoParam"));
            sp.add_bytes(0x804D_69C8, a.to_be_bytes().to_vec());
            s.ro.push((0x804D_69C8, 4, "grBigBlue yakumono_param"));
        }
        // Big Blue's car manager (map gobj 33, grBigBlue_801E6364 allocates both): car.ranks (u8[30], Ground+0xCC)
        // maps as raw bytes in place (writable: grBigBlue_801ECB50 balances it), car.collision_jobjs
        // (HSD_JObj*[30], Ground+0xC8) as a read-only guest table of the joints' handles, which the Ground field
        // reads through a pointer override
        let g = melee_world::tu::ground::Ground_GetMapGObj(33);
        if melee_world::tu::ground::stage_info.grkind == melee_types::Gr_Kind_BigBlue && !g.is_null() && !(*g).user_data.is_null() {
            let gp = (*g).user_data as *mut melee_types::Ground;
            let car = core::ptr::addr_of_mut!((*gp).u.bigblue.x0_u.car);
            if !(*car).ranks.is_null() {
                let a = s.copy_next;
                s.copy_next += 0x100;
                sp.add_raw(a, (*car).ranks, 30);
                s.synced.push((a, 30, "grBigBlue car.ranks"));
            }
            if !(*car).collision_jobjs.is_null() {
                let mut b = vec![0u8; 4 * 30];
                for i in 0..30 {
                    let j = *(*car).collision_jobjs.add(i);
                    let h = if j.is_null() { 0 } else { sp.handle(j as usize, Some("HSD_JObj")).unwrap_or(0) };
                    b[4 * i..4 * i + 4].copy_from_slice(&h.to_be_bytes());
                }
                let t = s.copy_next;
                s.copy_next += 0x100;
                sp.add_bytes(t, b);
                s.ro.push((t, 4 * 30, "grBigBlue car.collision_jobjs[]"));
                if let Ok(gh) = sp.handle(gp as usize, Some("Ground")) {
                    sp.ptr_override.insert((gh, 0xC8), t);
                }
            }
        }
    }
    // HSD_GObjPLinkHead (0x804D782C): a guest table of the list heads' handles (read-only)
    {
        use melee_runtime::tu::gobj_native as gn;
        if !gn::HSD_GObjPLinkHead.is_null() {
            let n = (gn::HSD_GObjLibInitData.p_link_max as u32 + 1).min(64);
            // the live items' typed special attributes (SPECIAL_ATTRS)
            SPECIAL_ATTRS.with_borrow_mut(|m| {
                m.clear();
                for i in 0..n {
                    let mut g = *gn::HSD_GObjPLinkHead.add(i as usize);
                    let mut guard = 0;
                    while !g.is_null() && guard < 4096 {
                        if (*g).classifier as i32 == melee_types::HSD_GOBJ_CLASS_ITEM && !(*g).user_data.is_null() {
                            let ip = (*g).user_data as *mut melee_types::Item;
                            let a = (*ip).xC4_article_data;
                            // an item still being made (its gobj linked before Item_80267978 fills the record: Link's
                            // boomerang, it_802A013C) holds garbage there; read it only if mapped (notes/referee.md 10.18)
                            let a = if mapped(a as usize, pointee_size(a)) { a } else { core::ptr::null_mut() };
                            if let (false, Some(r)) = (a.is_null(), special_attrs_record((*ip).kind as i32)) {
                                if !(*a).x4_specialAttributes.is_null() {
                                    m.insert((*a).x4_specialAttributes as usize, r);
                                }
                            }
                        }
                        g = (*g).next;
                        guard += 1;
                    }
                }
            });
            let mut b = vec![0u8; 4 * n as usize];
            for i in 0..n {
                let g = *gn::HSD_GObjPLinkHead.add(i as usize);
                let h = sp.handle(g as usize, Some("HSD_GObj")).unwrap_or(0);
                b[4 * i as usize..4 * i as usize + 4].copy_from_slice(&h.to_be_bytes());
            }
            let t = s.copy_next;
            s.copy_next += 0x100;
            sp.add_bytes(t, b);
            s.ro.push((t, 4 * n, "HSD_GObjPLinkHead[]"));
            sp.add_bytes(0x804D_782C, t.to_be_bytes().to_vec());
            s.ro.push((0x804D_782C, 4, "HSD_GObjPLinkHead"));
        }
    }
    // the HSD pad queue the UCF 0.7x/0.8 codes read (HSD_PadLibData 0x804C1F78: qread at +1, queue pointer at +8; the
    // PADStatus queue at 0x8046B108, 5 entries x 4 ports x 12 bytes): built from the engine's raw-stick history of the
    // replay (Replay_RawStickBack: back 0 = this frame), entry (qread - 1 - back) mod 5. Read-only.
    {
        let mut lib = vec![0u8; 0x34];
        lib[0] = 5;
        lib[1] = 1;
        // the queue count as the engine has it (HSD_PadGetRawQueueCount returns it)
        lib[3] = melee_runtime::tu::controller::HSD_PadLibData.qcount;
        // the conversion parameters as the engine has them (HSD_PadADConvertCheck1 reads adc_th / adc_angle, the
        // clamp / scale code the rest): zeros sent retail's analog-to-digital test down another path on every call
        {
            let d = &*core::ptr::addr_of!(melee_runtime::tu::controller::HSD_PadLibData);
            lib[4] = d.qtype;
            lib[0xC..0x10].copy_from_slice(&(d.repeat_start as u32).to_be_bytes());
            lib[0x10..0x14].copy_from_slice(&(d.repeat_interval as u32).to_be_bytes());
            lib[0x14] = d.adc_type as u8;
            lib[0x15] = d.adc_th as u8;
            lib[0x18..0x1C].copy_from_slice(&d.adc_angle.to_bits().to_be_bytes());
            let b = [d.clamp_stickType, d.clamp_stickShift, d.clamp_stickMax as u8, d.clamp_stickMin as u8, d.clamp_analogLRShift, d.clamp_analogLRMax,
                d.clamp_analogLRMin, d.clamp_analogABShift, d.clamp_analogABMax, d.clamp_analogABMin, d.scale_stick as u8, d.scale_analogLR,
                d.scale_analogAB, d.cross_dir, d.reset_switch_status, d.reset_switch];
            lib[0x1C..0x2C].copy_from_slice(&b);
        }
        lib[8..12].copy_from_slice(&0x8046_B108u32.to_be_bytes());
        sp.add_bytes(0x804C_1F78, lib);
        s.ro.push((0x804C_1F78, 0x34, "HSD_PadLibData"));
        let mut q = vec![0u8; 5 * 48];
        for back in 0..5i32 {
            let e = (0 - back).rem_euclid(5) as usize;
            for port in 0..4i32 {
                let o = e * 48 + port as usize * 12;
                for (k, which) in [(2usize, 0i32), (3, 1), (4, 2), (5, 3)] {
                    q[o + k] = melee_fighter::platform::Replay_RawStickBack(port, which, back) as i8 as u8;
                }
            }
        }
        sp.add_bytes(0x8046_B108, q);
        s.ro.push((0x8046_B108, 5 * 48, "HSD_PadLibData.queue"));
    }
    // UCF 0.84's pad buffer, kept by "Pad Buffer + 1.0 Cardinals" in its own inserted block (C2 8006B460, block + 4,
    // 4 ports x 12 bytes: (x, y) pairs of a 4-deep ring, the ring index at +8, the flick counter at +9; the other
    // 0.84 codes find it through the hook's branch word): the engine's ftUcf_Pad. Read-only.
    // The console block is (x, y) byte pairs, idx at +8, counter at +9, a 12-byte stride; the engine's UcfPad is
    // {x[4], y[4], idx, counter}. A translating mapping, byte by byte onto the native fields (writable, journaled: the
    // insert stores its ring there; L5 in referee_requests.md, projects-ff's call: a referee mapping, the engine's
    // layout unchanged). +10 / +11 of each port are guest-only zeros.
    if let Some(b) = s.ucf084_buf {
        let pads = core::ptr::addr_of_mut!(melee_fighter::fighter::UCF_PAD) as *mut melee_fighter::fighter::UcfPad;
        for p in 0..4usize {
            let u = pads.add(p);
            let g = b + 12 * p as u32;
            for i in 0..4usize {
                s.space.add_raw(g + 2 * i as u32, core::ptr::addr_of_mut!((*u).x[i]) as *mut u8, 1);
                s.space.add_raw(g + 2 * i as u32 + 1, core::ptr::addr_of_mut!((*u).y[i]) as *mut u8, 1);
            }
            s.space.add_raw(g + 8, core::ptr::addr_of_mut!((*u).idx), 1);
            s.space.add_raw(g + 9, core::ptr::addr_of_mut!((*u).counter), 1);
            s.space.add_bytes(g + 10, vec![0; 2]);
        }
        s.synced.push((b, 48, "UCF 0.84 pad buffer (translated)"));
    }
}

/// A guest copy of a native table of `n` record pointers: their handles (read-only); returns its guest address.
unsafe fn table_copy(sp: &mut GuestSpace, next: &mut u32, ro: &mut Vec<(u32, u32, &'static str)>, p: usize, rec: &'static str, n: usize, name: &'static str) -> u32 {
    if p == 0 {
        return 0;
    }
    let t = p as *const usize;
    let mut b = vec![0u8; 4 * n];
    for i in 0..n {
        let h = sp.handle(*t.add(i), Some(rec)).unwrap_or(0);
        b[4 * i..4 * i + 4].copy_from_slice(&h.to_be_bytes());
    }
    let a = *next;
    *next += ((4 * n as u32) + 0xFF) & !0xFF;
    sp.add_bytes(a, b);
    ro.push((a, 4 * n as u32, name));
    a
}

fn once(msg: &str) {
    // thread_local, not a static: a log de-dup never belongs in a rollback snapshot (tools/rust-port/rbstatics_lint.py)
    thread_local! {
        static SEEN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    SEEN.with(|v| {
        let mut v = v.borrow_mut();
        if !v.iter().any(|m| m == msg) {
            eprintln!("livereferee: {msg}");
            v.push(msg.to_string());
        }
    });
}

/// .data objects read as constants (filled at build time, never written by the game during a match): the stage
/// collision parameter tables mpLib_800569EC looks up by stage kind.
/// `stage_datas` (the StageData pointer table Ground_UpdateMapColl indexes by map kind) and the per-stage
/// `*_StageData` records it names, and the ftData_ motion tables Fighter_procAnim reads: built at link time
/// (callbacks and flags), never written in a match.
/// Also link-time tables nothing writes in a match: MSL_TrigF_80400774 (acosf's infinity), HSD_GObj_804085F0
/// (GObj_GetFlagFromArray's {1, 4, 2, 0}; L2), ftMapping_list (Player_8003248C's character mapping; L5), stage_id_map
/// (the StKind -> GrKind rows selected_stage points into; L1) and grLast_804D4968 (Final Destination's GrJoint list,
/// read by Ground_UpdateMapColl; L1).
// datfiles / lbl_803E1630: grpstadium.c's transformation file names and the camera path table (read only; Slippi code
// 23's file load, slippi-codes.md 7.7)
const CONST_DATA: [&str; 13] = ["mpLib_803B", "Unit01", "stage_datas", "ftData_", "lbl_803E2DFC", "MSL_TrigF_80400774", "HSD_GObj_804085F0", "ftMapping_list", "stage_id_map", "grLast_804D4968", "grNLa_803E8010", "datfiles", "lbl_803E1630"];

/// The boot initialisers the referee runs once on the image, .data/.bss writable: the static ctors (`_ctors`, MSL's
/// trig tables) and the HSD class infos the retail code calls through (JObjInfoInit -> hsdJObj's methods). Every
/// byte they write is then readable as a constant (`init_written`).
fn boot_init(s: &mut St) {
    let mut entries: Vec<u32> = vec![];
    if let Some(t) = s.syms.iter().find(|x| x.name == "_ctors").map(|x| x.addr) {
        let mut a = t;
        while let Some(f) = img_word(s, a).filter(|&f| f != 0) {
            entries.push(f);
            a += 4;
        }
    }
    for n in ["JObjInfoInit", "ftParts_JObjInfoInit", "ftParts_IntpJObjInfoInit"] {
        if let Some(&a) = s.by_name.get(n) {
            entries.push(a);
        }
    }
    for f in entries {
        let mut mem = InitMem { img: &mut s.img, written: &mut s.init_written, stack: vec![0; STACK_SIZE as usize] };
        let mut cpu = Cpu::default();
        cpu.gpr[1] = STACK_BASE + STACK_SIZE - 0x100;
        cpu.gpr[2] = R2;
        cpu.gpr[13] = R13;
        cpu.pc = f;
        let mut m = Machine::new_gekko(boot_gqr(cpu));
        let mut br = TextOnly(s.text.clone());
        let r = m.run(&mut mem, &mut br, BUDGET as u32);
        if r.is_err() {
            eprintln!("livereferee: boot initialiser {f:08X} did not finish: {r:?}");
        }
    }
    // the native JObj class infos are the retail ones (their methods are the retail functions JObjInfoInit and
    // ftParts' two InfoInits set): hsdJObj, and the fighters' ftJObj / ftIntpJObj
    let classes: [(&str, usize); 3] = unsafe {
        [
            ("hsdJObj", core::ptr::addr_of_mut!(melee_runtime::tu::jobj::hsdJObj) as usize),
            ("ftJObj", core::ptr::addr_of_mut!(melee_fighter::tu::ftparts_render::ftJObj) as usize),
            ("ftIntpJObj", core::ptr::addr_of_mut!(melee_fighter::tu::ftparts_render::ftIntpJObj) as usize),
        ]
    };
    for (n, p) in classes {
        if let Some(a) = s.syms.iter().find(|x| x.name == n).map(|x| x.addr) {
            s.retail_fn.insert(p, a);
        }
    }
    eprintln!("livereferee: boot initialisers wrote {} image bytes", s.init_written.len());
}

struct InitMem<'a> {
    img: &'a mut Vec<Img>,
    written: &'a mut std::collections::HashSet<u32>,
    stack: Vec<u8>,
}

impl InitMem<'_> {
    fn at(&mut self, ea: u32, n: u32) -> Result<(&mut [u8], bool), Fault> {
        if ea >= STACK_BASE && ea + n <= STACK_BASE + STACK_SIZE {
            let o = (ea - STACK_BASE) as usize;
            return Ok((&mut self.stack[o..o + n as usize], true));
        }
        let r = self.img.iter_mut().find(|r| ea >= r.base && ea as u64 + n as u64 <= r.base as u64 + r.bytes.len() as u64).ok_or(Fault::Mem(ea))?;
        let w = matches!(r.kind, IKind::Data | IKind::Bss);
        let o = (ea - r.base) as usize;
        Ok((&mut r.bytes[o..o + n as usize], w))
    }
    fn ld(&mut self, ea: u32, n: u32) -> Result<u64, Fault> {
        let (b, _) = self.at(ea, n)?;
        Ok(b.iter().fold(0u64, |v, x| (v << 8) | *x as u64))
    }
    fn st(&mut self, ea: u32, n: u32, v: u64) -> Result<(), Fault> {
        let stack = ea >= STACK_BASE && ea < STACK_BASE + STACK_SIZE;
        let (b, w) = self.at(ea, n)?;
        if !w {
            return Err(Fault::Mem(ea));
        }
        for k in 0..n as usize {
            b[k] = (v >> (8 * (n as usize - 1 - k))) as u8;
        }
        if !stack {
            for k in 0..n {
                self.written.insert(ea + k);
            }
        }
        Ok(())
    }
}

impl Mem for InitMem<'_> {
    fn ld8(&mut self, ea: u32) -> Result<u8, Fault> {
        self.ld(ea, 1).map(|v| v as u8)
    }
    fn ld16(&mut self, ea: u32) -> Result<u16, Fault> {
        self.ld(ea, 2).map(|v| v as u16)
    }
    fn ld32(&mut self, ea: u32) -> Result<u32, Fault> {
        self.ld(ea, 4).map(|v| v as u32)
    }
    fn ld64(&mut self, ea: u32) -> Result<u64, Fault> {
        self.ld(ea, 8)
    }
    fn st8(&mut self, ea: u32, v: u8) -> Result<(), Fault> {
        self.st(ea, 1, v as u64)
    }
    fn st16(&mut self, ea: u32, v: u16) -> Result<(), Fault> {
        self.st(ea, 2, v as u64)
    }
    fn st32(&mut self, ea: u32, v: u32) -> Result<(), Fault> {
        self.st(ea, 4, v as u64)
    }
    fn st64(&mut self, ea: u32, v: u64) -> Result<(), Fault> {
        self.st(ea, 8, v)
    }
    fn fetch(&mut self, ea: u32) -> Result<u32, Fault> {
        let r = self.img.iter().find(|r| r.kind == IKind::Text && ea >= r.base && ea + 4 <= r.base + r.bytes.len() as u32).ok_or(Fault::Fetch(ea))?;
        let o = (ea - r.base) as usize;
        Ok(u32::from_be_bytes(r.bytes[o..o + 4].try_into().unwrap()))
    }
}

// ---- guest memory ---------------------------------------------------------------------------------------------

struct Live<'a> {
    s: &'a mut St,
    nc: Option<String>,
    data_reads: BTreeSet<String>,
    gecko_reads: BTreeSet<u32>,
}

impl Live<'_> {
    fn img(&self, ea: u32, n: u32) -> Option<&Img> {
        self.s.img.iter().find(|r| ea >= r.base && ea as u64 + n as u64 <= r.base as u64 + r.bytes.len() as u64)
    }
    fn fail(&mut self, why: String) -> Fault {
        self.nc.get_or_insert(why);
        Fault::Mem(0)
    }
    /// An access of `n` > 1 bytes that no single region holds but whose every byte is mapped: a translating byte
    /// mapping (UCF 0.84's pad buffer maps each byte of its (x, y) pairs onto a separate native field, and
    /// "Pad Buffer + 1.0 Cardinals" moves a pair with one `sth` / `lhz`). Big-endian, byte by byte.
    fn split(&self, ea: u32, n: u32) -> bool {
        n > 1 && !self.s.space.covers(ea, n) && (0..n).all(|k| self.s.space.covers(ea + k, 1))
    }
    fn ld(&mut self, ea: u32, n: u32) -> Result<u64, Fault> {
        if (0x8000_0000..LOW_END).contains(&ea) && self.split(ea, n) {
            let mut v = 0u64;
            for k in 0..n {
                v = (v << 8) | self.ld(ea + k, 1)?;
            }
            return Ok(v);
        }
        if (0x8000_0000..LOW_END).contains(&ea) && !self.s.space.covers(ea, n) {
            let Some(r) = self.img(ea, n) else {
                let w = sym_at(self.s, ea);
                return Err(self.fail(format!("read unmapped {ea:08X} ({w})")));
            };
            // an m-ex fighter (kind 33 and up, the replay's m-ex slots): main.dol's per-kind tables (ftdata.c .data:
            // ftData_SpecialN / SpecialAirS / ..., 33 words each) end before its kind, so retail reads the next table
            // (hero Game_20260801T225437, kind 35: ftData_SpecialAirS[35] is ftData_SpecialAirN[2], ftCa_SpecialAirN_Enter,
            // msid 0x15C, where the engine runs the m-ex fighter's own special, 0x165; notes/referee.md 10.16)
            if let Some(k) = self.s.mex_kind {
                if (0x803C_0EC0..0x803C_2800).contains(&ea) {
                    let w = sym_at(self.s, ea);
                    return Err(self.fail(format!("m-ex fighter kind {k}: main.dol per-kind table ({w})")));
                }
            }
            let o = (ea - r.base) as usize;
            let v = r.bytes[o..o + n as usize].iter().fold(0u64, |v, b| (v << 8) | *b as u64);
            match r.kind {
                IKind::Text => {
                    if ea >= self.s.gecko_area.0 && ea < self.s.gecko_area.1 {
                        self.gecko_reads.insert(ea);
                    }
                }
                IKind::Const => {}
                IKind::Data => {
                    // constant-in-practice .data: compiler tables (@NNN: jump tables, literal pools), strings, words
                    // holding code addresses (callback tables); anything else is a mutable global
                    let w = sym_at(self.s, ea);
                    let is_text = n == 4 && self.s.text.iter().any(|&(lo, hi)| (v as u32) >= lo && (v as u32) < hi);
                    let init = (0..n).all(|k| self.s.init_written.contains(&(ea + k)));
                    if w.starts_with('@') || w.contains("assert_msg") || w.contains("...data") || is_text || init || CONST_DATA.iter().any(|c| w.starts_with(c)) || w.split('+').next().is_some_and(|n| n.ends_with("_StageData")) {
                        self.data_reads.insert(w.split('+').next().unwrap_or("").to_string());
                    } else {
                        return Err(self.fail(format!("read .data {ea:08X} ({w})")));
                    }
                }
                IKind::Bss if (0..n).all(|k| self.s.init_written.contains(&(ea + k))) => {}
                IKind::Bss => {
                    let w = sym_at(self.s, ea);
                    return Err(self.fail(format!("read .bss {ea:08X} ({w})")));
                }
            }
            return Ok(v);
        }
        let r = match n {
            1 => self.s.space.ld8(ea).map(|v| v as u64),
            2 => self.s.space.ld16(ea).map(|v| v as u64),
            4 => self.s.space.ld32(ea).map(|v| v as u64),
            _ => self.s.space.ld64(ea),
        };
        r.map_err(|_| {
            let d = self.s.space.describe(ea).map(|(r, o)| format!("{r}+{o:#x}")).unwrap_or_else(|| sym_at(self.s, ea));
            self.fail(format!("read faulted {ea:08X} ({d})"))
        })
    }
    fn st(&mut self, ea: u32, n: u32, v: u64) -> Result<(), Fault> {
        if (0x8000_0000..LOW_END).contains(&ea) {
            if let Some(&(_, _, name)) = self.s.ro.iter().find(|r| ea >= r.0 && ea < r.0 + r.1) {
                return Err(self.fail(format!("store to read-only sync copy {name} {ea:08X}")));
            }
            if self.split(ea, n) {
                for k in 0..n {
                    self.st(ea + k, 1, v >> (8 * (n - 1 - k)))?;
                }
                return Ok(());
            }
            if !self.s.space.covers(ea, n) {
                let k = self.img(ea, n).map(|r| format!("{:?}", r.kind)).unwrap_or("unmapped".into());
                let w = sym_at(self.s, ea);
                return Err(self.fail(format!("store to {k} {ea:08X} ({w})")));
            }
        }
        let r = match n {
            1 => self.s.space.st8(ea, v as u8),
            2 => self.s.space.st16(ea, v as u16),
            4 => self.s.space.st32(ea, v as u32),
            _ => self.s.space.st64(ea, v),
        };
        r.map_err(|_| {
            let d = self.s.space.describe(ea).map(|(r, o)| format!("{r}+{o:#x}")).unwrap_or_else(|| sym_at(self.s, ea));
            self.fail(format!("store faulted {ea:08X} ({d})"))
        })
    }
}

impl Mem for Live<'_> {
    fn ld8(&mut self, ea: u32) -> Result<u8, Fault> {
        self.ld(ea, 1).map(|v| v as u8)
    }
    fn ld16(&mut self, ea: u32) -> Result<u16, Fault> {
        self.ld(ea, 2).map(|v| v as u16)
    }
    fn ld32(&mut self, ea: u32) -> Result<u32, Fault> {
        self.ld(ea, 4).map(|v| v as u32)
    }
    fn ld64(&mut self, ea: u32) -> Result<u64, Fault> {
        self.ld(ea, 8)
    }
    fn st8(&mut self, ea: u32, v: u8) -> Result<(), Fault> {
        self.st(ea, 1, v as u64)
    }
    fn st16(&mut self, ea: u32, v: u16) -> Result<(), Fault> {
        self.st(ea, 2, v as u64)
    }
    fn st32(&mut self, ea: u32, v: u32) -> Result<(), Fault> {
        self.st(ea, 4, v as u64)
    }
    fn st64(&mut self, ea: u32, v: u64) -> Result<(), Fault> {
        self.st(ea, 8, v)
    }
    fn fetch(&mut self, ea: u32) -> Result<u32, Fault> {
        match self.img(ea, 4) {
            Some(r) if r.kind == IKind::Text => {
                let o = (ea - r.base) as usize;
                Ok(u32::from_be_bytes(r.bytes[o..o + 4].try_into().unwrap()))
            }
            _ => Err(self.fail(format!("fetch outside the text {ea:08X}"))),
        }
    }
}

struct TextOnly(Vec<(u32, u32)>);
impl<M: Mem> Bridge<M> for TextOnly {
    fn in_blob(&self, a: u32) -> bool {
        self.0.iter().any(|&(lo, hi)| a >= lo && a < hi)
    }
    fn call(&mut self, _c: &mut Cpu, _m: &mut M, t: u32) -> Result<(), Fault> {
        Err(Fault::Unresolved(t))
    }
}

// ---- the hooks ---------------------------------------------------------------------------------------------------

fn cur_frame() -> i32 {
    melee_core::ct::DBG_FRAME.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether [p, p + n) is mapped memory (mincore on its pages; non-unix hosts: assumed).
/// The size of what a raw pointer points at (no reference made).
fn pointee_size<T>(_: *mut T) -> usize {
    core::mem::size_of::<T>()
}

fn mapped(p: usize, n: usize) -> bool {
    #[cfg(unix)]
    {
        if p == 0 {
            return false;
        }
        let page = 4096usize;
        let lo = p & !(page - 1);
        let hi = (p + n.max(1) + page - 1) & !(page - 1);
        let mut vec = vec![0u8; (hi - lo) / page];
        // SAFETY: mincore only inspects the mapping of the range; ENOMEM means a page is not mapped
        let ok = unsafe { libc::mincore(lo as *mut libc::c_void, hi - lo, vec.as_mut_ptr() as *mut _) == 0 };
        // mapped is not readable: a PROT_NONE page (an allocator's guard or a released arena span) passes mincore, and
        // the snapshot of a record typed bigger than its object faulted on one (ftParts_80074D7C under ftPr_Init_OnLoad,
        // lunar2 6ab9717e). Linux: the kernel copies the range for us and says EFAULT instead of a fault.
        #[cfg(target_os = "linux")]
        let ok = ok && {
            let mut buf = vec![0u8; n.max(1)];
            let local = libc::iovec { iov_base: buf.as_mut_ptr() as *mut libc::c_void, iov_len: buf.len() };
            let remote = libc::iovec { iov_base: p as *mut libc::c_void, iov_len: buf.len() };
            // SAFETY: reads our own memory through the kernel; an unreadable page fails the call, it does not fault
            unsafe { libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) == buf.len() as isize }
        };
        ok
    }
    // Windows: ReadProcessMemory on this process (gxbridge::readable), which fails instead of faulting. Before it
    // answered true and the watched-record snapshot of Jigglypuff's ftParts_800750C8 check (a record typed bigger than
    // its object, as on Linux above) faulted on the first matrix case with a Jigglypuff in the match.
    #[cfg(windows)]
    {
        p != 0 && crate::gxbridge::readable(p, n.max(1))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (p, n);
        true
    }
}

/// The thread the match runs on (set by `init`): the checker's state is single-threaded, and an entry hook can sit in a
/// function the asset worker also runs (grDatFiles / item loading); those calls are never checked.
static MATCH_THREAD: std::sync::OnceLock<std::thread::ThreadId> = std::sync::OnceLock::new();

/// The object kind a joint gobj carries (HSD_GObj.obj_kind), learned from the first fighter gobj (a fighter's
/// hsd_obj is always its root joint): the kind numbers are the game's GObj lib setup, not constants.
static JOINT_KIND: std::sync::OnceLock<u8> = std::sync::OnceLock::new();

/// Whether a gobj's hsd_obj is a joint: its object kind is a fighter's (once one has been seen; before that, yes).
unsafe fn holds_joint(g: *const melee_types::HSD_GObj) -> bool {
    if (*g).classifier as i32 == melee_types::HSD_GOBJ_CLASS_FIGHTER {
        let _ = JOINT_KIND.set((*g).obj_kind);
        return true;
    }
    match JOINT_KIND.get() {
        Some(&k) => k == (*g).obj_kind,
        // no fighter seen yet (a stage proc's check can come first since the codes 11-14 hooks): the object's class
        // decides. Assuming a joint walked the stage light gobj's HSD_LObj as one under Ground_801C461C (SIGSEGV in
        // KeyData::jobj on every replay of the 52)
        None => {
            let o = (*g).hsd_obj as *const melee_types::_HSD_Class;
            !o.is_null() && (*o).class_info as usize == core::ptr::addr_of!(melee_runtime::tu::jobj::hsdJObj) as usize
        }
    }
}

fn off_thread() -> bool {
    MATCH_THREAD.get().is_some_and(|t| *t != std::thread::current().id())
}

/// A native callee (`native_callee`) is running engine code inside a check: its own hooks stay off.
static IN_NATIVE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn wants(name: &'static str) -> bool {
    let _sys = crate::arena::SysScope::enter();
    if IN_NATIVE.load(core::sync::atomic::Ordering::Relaxed) || off_thread() {
        return false;
    }
    let Some(s) = st() else { return false };
    if s.open.is_some() || s.paused {
        return false;
    }
    let f = cur_frame();
    if f < s.from || f > s.to {
        return false;
    }
    if let Some(o) = &s.only {
        // MELEE_REFEREE_FNS may name an ambiguous static by its bare name (all of its TUs) or as name@ADDR
        if !o.iter().any(|n| n == name || name.split_once('@').is_some_and(|(b, _)| b == n)) {
            return false;
        }
    }
    if s.spread == 0 {
        return s.stats.get(name).is_none_or(|x| x.calls < s.max);
    }
    let (max, n) = (s.max, s.spread);
    let e = s.stats.entry(name).or_default();
    if e.calls >= max {
        return false;
    }
    let k = e.seen;
    e.seen += 1;
    // step = 2^floor(log2(k / n)) once k >= n
    let step = if k < n { 1 } else { 1u64 << (63 - (k / n).leading_zeros()) };
    k % step == 0
}

/// Run the retail function on the live records, keep what it wrote, undo it.
fn pre(name: &'static str, args: &[Arg]) -> Option<usize> {
    let _sys = crate::arena::SysScope::enter();
    let s = st()?;
    if s.open.is_some() {
        return None;
    }
    let fr = cur_frame();
    let Some(&addr) = s.by_name.get(name) else {
        let e = s.stats.entry(name).or_default();
        e.calls += 1;
        e.notcheck += 1;
        *e.reasons.entry("no retail symbol".into()).or_insert((0, fr)) = (1, fr);
        return None;
    };
    s.stats.entry(name).or_default().calls += 1;
    // MELEE_REFEREE_STEPLOG=1: each check's entry and sync (a crash inside the checker names its function)
    let steplog = steplog_on();
    if steplog {
        eprintln!("livereferee: pre {name} frame {fr}");
    }
    s.space.clear();
    s.space.fn_guest = Some(fn_guest);
    s.space.fn_native = Some(fn_native);
    s.space.void_pointee = Some(void_pointee);
    // a pointer field the guest loads is registered only if the host can read the object: a stale or mistyped field
    // faults the check, not the process (yoshi up-B egg, it_802742F4 under it_802B2A10, read a garbage pointer
    // through a registered HSD_RObj, notes/referee.md 10.18)
    s.space.readable = Some(mapped);
    s.space.raw_pointee = Some(raw_pointee);
    s.space.add_bytes(STACK_BASE, vec![0; STACK_SIZE as usize]);
    // the sync table calls hooked engine functions (Ground_GetMapGObj for Big Blue's car manager): their hooks stay off
    // while it runs. Before, each such call opened a nested pre (no check is open yet), whose sync called it again, up
    // to MELEE_REFEREE_MAX levels deep: a stack overflow (SIGSEGV) at the first stage proc check of every replay with
    // the rust-port 64f05c600 build
    IN_NATIVE.store(true, core::sync::atomic::Ordering::Relaxed);
    unsafe { sync(s) };
    IN_NATIVE.store(false, core::sync::atomic::Ordering::Relaxed);
    if steplog {
        eprintln!("livereferee: synced {name}");
    }
    s.scratch.clear();
    let site = ALLOC_SITES.contains(&name);
    // STANDINS of this check: entry address -> (callee, what retail gets back)
    let standin_at: HashMap<u32, (&'static str, SRet, bool)> = STANDINS.iter().filter(|x| x.0 == name).filter_map(|x| s.by_name.get(x.1).map(|&a| (a, (x.1, x.2, x.3)))).collect();
    let mut retail_si: Vec<(&'static str, [u32; 8])> = vec![];
    // a stand-in's scratch object stored into a typed pointer field stays the scratch bytes (paired at the compare),
    // not a record the space makes of them
    // the referee-only remap rules (off for m-ex mods): zero bytes into a pointer field, usize-widened u32 fields
    s.space.zero_ptr_bytes = true;
    s.space.layouts.widen_usize = true;
    s.space.no_materialize = if standin_at.is_empty() { vec![] } else { vec![(SCRATCH_BASE, SCRATCH_BASE + 32 * 0x4000)] };
    let extra_b: Option<(u32, &'static str)> = FN_BOUNDARY.iter().find(|b| b.0 == name).and_then(|b| s.by_name.get(b.1).map(|&a| (a, b.1)));
    // Init Player Data reads the Fighter pool's object size (HSD_ObjAllocData.size, .bss 0x80458FD0 + 0x20) to zero the
    // block: the Fighter's GC size, read-only
    if name == "Fighter_Create" {
        let gs = s.space.layouts.gc_size("Fighter").unwrap_or(0x23EC);
        s.space.add_bytes(FT_ALLOC_DATA + 0x20, gs.to_be_bytes().to_vec());
        s.ro.push((FT_ALLOC_DATA + 0x20, 4, "fighter_alloc_data.size"));
    }
    // arguments
    let mut cpu = Cpu::default();
    let (mut gi, mut fi) = (3usize, 1usize);
    let mut bad = None;
    s.mex_kind = None;
    for a in args {
        match *a {
            Arg::I(v) => {
                cpu.gpr[gi] = v;
                gi += 1;
            }
            Arg::F(v) => {
                // a float argument comes out of a single-precision op, which fills both paired-single slots
                // (Dolphin's `Fill`): retail PSMTX* code that reads ps1 of an argument register sees the value too
                cpu.fpr[fi] = (v as f64).to_bits();
                cpu.ps1[fi] = cpu.fpr[fi];
                fi += 1;
            }
            Arg::R(p, rec) => {
                if rec == "HSD_GObj" && !p.is_null() {
                    let g = p as *mut melee_types::HSD_GObj;
                    if unsafe { (*g).classifier } as i32 == melee_types::HSD_GOBJ_CLASS_FIGHTER {
                        let fp = unsafe { (*g).user_data } as *mut melee_types::Fighter;
                        if !fp.is_null() {
                            unsafe { map_common_motion_table(s, (*fp).x1C_actionStateList) };
                            let k = unsafe { (*fp).kind } as i32;
                            if k >= melee_types::Ft_Kind_Mex0 as i32 {
                                s.mex_kind = Some(k);
                            }
                        }
                    }
                }
                match s.space.handle(p as usize, Some(rec)) {
                    Ok(h) => cpu.gpr[gi] = h,
                    Err(_) => bad = Some(format!("argument {rec} has no guest handle")),
                }
                gi += 1;
            }
            // a pointer to native f32 words (Mtx, Vec): mapped in place as native words (journaled like a record)
            Arg::P(p, len) => {
                if p.is_null() {
                    cpu.gpr[gi] = 0;
                } else {
                    let base = 0x8590_0000 + gi as u32 * 0x1000;
                    unsafe { s.space.add_words(base, p as *mut u8, len as u32) };
                    cpu.gpr[gi] = base;
                }
                gi += 1;
            }
        }
    }
    // animation key data: every FObj reachable from a joint / AObj / FObj argument gets its key bytes (ad_head ..
    // ad_head + length, the archive's parsed stream the retail parser reads through fobj->ad) as raw guest bytes,
    // so the FObj's u8* fields have a handle
    {
        let mut kd = KeyData { ranges: vec![], seen: Default::default() };
        for a in args {
            if let Arg::R(p, rec) = *a {
                unsafe {
                    match rec {
                        "HSD_JObj" => kd.jobj(p as *mut melee_types::HSD_JObj, 0),
                        // a fighter / item / stage gobj: its joint tree (hsd_obj), which the gobj's animation callbacks
                        // (Ground_801C1CD0's HSD_JObjAnimAll, an item state's Anim) interpret
                        "HSD_GObj" if !p.is_null() => {
                            let g = p as *mut melee_types::HSD_GObj;
                            let c = (*g).classifier as i32;
                            // only a joint (obj_kind HSD_GObj_JObjKind): a stage light gobj holds an HSD_LObj (Ground_801C461C)
                            if matches!(c, melee_types::HSD_GOBJ_CLASS_FIGHTER | melee_types::HSD_GOBJ_CLASS_ITEM | melee_types::HSD_GOBJ_CLASS_STAGE | melee_types::HSD_GOBJ_CLASS_GROUND)
                                && !(*g).hsd_obj.is_null()
                                && holds_joint(g)
                            {
                                kd.jobj((*g).hsd_obj as *mut melee_types::HSD_JObj, 0);
                            }
                        }
                        "HSD_AObj" => kd.aobj(p as *mut melee_types::HSD_AObj),
                        "HSD_FObj" => kd.fobjs(p as *mut melee_types::HSD_FObj),
                        _ => {}
                    }
                }
            }
        }
        unsafe { kd.map(&mut s.space) };
    }
    cpu.gpr[1] = STACK_BASE + STACK_SIZE - 0x100;
    // ftCo_800ADE48's "level roll" branch reads its caller's r31 (switch_cmd is never assigned there; ftCo_0A01.rs
    // ftCo_800ADE48_r31): every caller but one holds a pointer in r31, and the port takes that case, so the check does too
    // (r31 = fp's handle; with 0 retail took the other branch: 1,464 of 1,815 calls mismatched)
    if name == "ftCo_800ADE48" {
        cpu.gpr[31] = cpu.gpr[3];
    }
    // the EABI's register limits: integer arguments past r10 and float arguments past f8 go to the caller's parameter
    // area (sp + 8, a word each, in argument order; a float as a single). mpRemap2d's px / py are its 9th and 10th
    // float: retail read them from 0x50(r1) / 0x54(r1) after its stwu while the referee had put them in f9 / f10, so
    // every call mismatched.
    {
        let (mut g, mut f, mut k) = (3usize, 1usize, 0u32);
        for a in args {
            let w = match *a {
                Arg::F(v) => {
                    f += 1;
                    (f > 9).then_some(v.to_bits())
                }
                _ => {
                    g += 1;
                    (g > 11).then_some(cpu.gpr[(g - 1).min(31)])
                }
            };
            if let Some(w) = w {
                let _ = s.space.st32(cpu.gpr[1] + 8 + 4 * k, w);
                k += 1;
            }
        }
    }
    cpu.gpr[2] = R2;
    cpu.gpr[13] = R13;
    cpu.lr = 0;
    cpu.pc = addr;
    s.space.journal = Some(vec![]);
    s.ins_run.clear();
    let mut m = Machine::new_gekko(boot_gqr(cpu));
    let mut br = TextOnly(s.text.clone());
    let mut n = 0u64;
    let mut out = None;
    let mut cov: Vec<(u32, bool)> = vec![];
    let (mut data_reads, mut gecko_reads) = (BTreeSet::new(), BTreeSet::new());
    if let Some(b) = bad {
        out = Some(ROut::NotCheckable(b));
    }
    // MELEE_REFEREE_TRACE=<frame>: every retail instruction of the checks on that frame (debugging a mismatch)
    let trace = std::env::var("MELEE_REFEREE_TRACE").ok().and_then(|v| v.parse::<i32>().ok()) == Some(fr);
    let boundary_at = std::mem::take(&mut s.boundary_at);
    let native_at = std::mem::take(&mut s.native_at);
    while out.is_none() {
        if n >= BUDGET {
            out = Some(ROut::NotCheckable("budget".into()));
            break;
        }
        let ip = m.cpu.pc;
        if n > 0 {
            if let Some(b) = boundary_at.get(&ip).copied().or_else(|| extra_b.filter(|e| e.0 == ip).map(|e| e.1)) {
                let c = &m.cpu;
                let mut gpr = [0u32; 8];
                gpr.copy_from_slice(&c.gpr[3..11]);
                let fpr = [c.fpr[1], c.fpr[2], c.fpr[3], c.fpr[4]];
                out = Some(ROut::Boundary { name: b, gpr, fpr });
                break;
            }
            if let Some(stub) = os_stub(s, ip) {
                m.cpu.gpr[3] = stub;
                m.cpu.pc = m.cpu.lr;
                if m.cpu.pc == 0 {
                    out = Some(ROut::Ret { r3: m.cpu.gpr[3], f1: m.cpu.fpr[1] });
                    break;
                }
                n += 1;
                continue;
            }
            let lr = m.cpu.lr;
            if let Some(&(callee, sr, _)) = standin_at.get(&ip).filter(|x| !x.2 || (lr >= s.gecko_area.0 && lr < s.gecko_area.1)) {
                let mut a = [0u32; 8];
                a.copy_from_slice(&m.cpu.gpr[3..11]);
                retail_si.push((callee, a));
                match unsafe { standin_callee(s, callee, sr, &mut m.cpu) } {
                    Err(e) => {
                        out = Some(ROut::NotCheckable(e));
                        break;
                    }
                    Ok(()) => {
                        m.cpu.pc = m.cpu.lr;
                        if m.cpu.pc == 0 {
                            out = Some(ROut::Ret { r3: m.cpu.gpr[3], f1: m.cpu.fpr[1] });
                            break;
                        }
                        n += 1;
                        continue;
                    }
                }
            }
            if site {
                match unsafe { site_callee(s, ip, &mut m.cpu) } {
                    None => {}
                    Some(Err(e)) => {
                        out = Some(ROut::NotCheckable(e));
                        break;
                    }
                    Some(Ok(())) => {
                        m.cpu.pc = m.cpu.lr;
                        if m.cpu.pc == 0 {
                            out = Some(ROut::Ret { r3: m.cpu.gpr[3], f1: m.cpu.fpr[1] });
                            break;
                        }
                        n += 1;
                        continue;
                    }
                }
            }
            if let Some(&nc) = native_at.get(&ip) {
                if let Err(e) = unsafe { native_callee(s, nc, &mut m.cpu) } {
                    out = Some(ROut::NotCheckable(e));
                    break;
                }
                m.cpu.pc = m.cpu.lr;
                if m.cpu.pc == 0 {
                    out = Some(ROut::Ret { r3: m.cpu.gpr[3], f1: m.cpu.fpr[1] });
                    break;
                }
                n += 1;
                continue;
            }
        }
        n += 1;
        if ip >= s.gecko_area.0 && ip < s.gecko_area.1 {
            // the insert block holding ip (blocks sorted by start)
            let k = s.inserts.partition_point(|i| i.1 <= ip);
            if let Some(&(hook, start, words)) = k.checked_sub(1).and_then(|k| s.inserts.get(k)) {
                if ip < start + 4 * words {
                    s.ins_run.insert(hook);
                }
            }
        }
        let mut live = Live { s, nc: None, data_reads: std::mem::take(&mut data_reads), gecko_reads: std::mem::take(&mut gecko_reads) };
        let w = match live.fetch(ip) {
            Ok(w) => w,
            Err(_) => {
                out = Some(ROut::NotCheckable(live.nc.take().unwrap_or_default()));
                data_reads = live.data_reads;
                gecko_reads = live.gecko_reads;
                break;
            }
        };
        let op = decode(w, ip);
        CUR_PC.store(ip, core::sync::atomic::Ordering::Relaxed);
        let r = m.step(&mut live, &mut br);
        if trace {
            let c = &m.cpu;
            eprintln!("rtrace {} {ip:08X} {op:?} r3 {:08X} r4 {:08X} r0 {:08X} f0 {:e} f1 {:e} f2 {:e} cr {:08X}", where_(live.s, ip), c.gpr[3], c.gpr[4], c.gpr[0], f64::from_bits(c.fpr[0]), f64::from_bits(c.fpr[1]), f64::from_bits(c.fpr[2]), c.cr);
        }
        let nc = live.nc.take();
        data_reads = live.data_reads;
        gecko_reads = live.gecko_reads;
        if conditional(&op) && r.is_ok() {
            let taken = match r {
                Ok(Step::Return) => true,
                _ => m.cpu.pc != ip.wrapping_add(4),
            };
            cov.push((ip, taken));
        }
        match r {
            Ok(Step::Continue) => {}
            Ok(Step::Return) => out = Some(ROut::Ret { r3: m.cpu.gpr[3], f1: m.cpu.fpr[1] }),
            Err(e) => {
                let wh = where_(s, ip);
                out = Some(ROut::NotCheckable(match (nc, e) {
                    (Some(why), _) => format!("{why} at {wh}"),
                    (None, Fault::BadOpcode(..)) => format!("unsupported instruction at {wh}"),
                    (None, Fault::Unresolved(t)) => format!("call out of the text {t:08X} at {wh}"),
                    (None, other) => format!("{other:?} at {wh}"),
                }));
            }
        }
    }
    s.boundary_at = boundary_at;
    s.native_at = native_at;
    if steplog {
        eprintln!("livereferee: retail ran {name}: {n} insns");
    }
    let out = out.unwrap();
    // what retail wrote, then undo it (in reverse store order)
    let j = s.space.journal.take().unwrap_or_default();
    // the scratch objects as retail left them (the undo below puts their fill back); their bytes are compared by the
    // pairing at the boundary, not as journaled host bytes
    for sc in s.scratch.iter_mut() {
        sc.retail = sc.buf.to_vec();
    }
    let scratch_spans: Vec<(usize, usize)> = s.scratch.iter().map(|sc| (sc.buf.as_ptr() as usize, sc.buf.as_ptr() as usize + sc.buf.len())).collect();
    let mut wrote: BTreeMap<usize, (u8, u8, u32)> = BTreeMap::new();
    for &(p, old, ea) in &j {
        wrote.entry(p).or_insert((old, 0, ea));
    }
    for (p, e) in wrote.iter_mut() {
        e.1 = unsafe { *(*p as *const u8) };
    }
    for &(p, old, _) in j.iter().rev() {
        unsafe { *(p as *mut u8) = old };
    }
    wrote.retain(|p, _| !scratch_spans.iter().any(|&(a, b)| *p >= a && *p < b));
    let e = s.stats.entry(name).or_default();
    e.insns += n;
    e.pad_stores += s.space.pad_stores as u64;
    e.data_reads.extend(data_reads);
    e.gecko_reads.extend(gecko_reads);
    for h in &s.ins_run {
        e.ins.entry(*h).or_default().0 += 1;
    }
    if let ROut::NotCheckable(why) = &out {
        e.notcheck += 1;
        let k = e.reasons.entry(why.clone()).or_insert((0, fr));
        k.0 += 1;
        return None;
    }
    for (ip, t) in cov {
        let c = s.cov.entry(ip).or_default();
        if t {
            c.0 += 1;
        } else {
            c.1 += 1;
        }
    }
    // the native objects retail reached: watched for Rust-only writes
    let mut watched = vec![];
    for r in &s.space.regions {
        if let mex_import::remap::Backing::Native { rec, ptr, .. } = &r.backing {
            if let Some(ns) = s.space.layouts.native_size(rec) {
                // a record's native size can run past its allocation (a pointer typed as a bigger record than the
                // object it names): only fully mapped memory is watched (a snapshot past the end faulted in
                // ftDrawCommon_80080E18, lunar2 6ab9717e)
                if !mapped(*ptr as usize, ns) {
                    continue;
                }
                if !watched.iter().any(|w: &(usize, usize, &'static str, u32)| w.0 == *ptr as usize && w.2 == *rec) {
                    watched.push((*ptr as usize, ns, *rec, r.base));
                }
            }
        }
    }
    let before = watched.iter().map(|w| unsafe { core::slice::from_raw_parts(w.0 as *const u8, w.1) }.to_vec()).collect();
    let mut boundaries = s.boundary_names.clone();
    if let Some((_, b)) = extra_b {
        boundaries.push(b);
    }
    // a check of a boundary callee itself (Fighter_ChangeMotionState's own entry hook): its `referee_boundary!` at
    // the top of its Rust body is its own entry, not a call, while retail's run counts a boundary only after the first
    // instruction. Counting it ended the Rust run before the body (every compared call mismatched, referee.md 10.17)
    boundaries.retain(|b| *b != name);
    s.open = Some(Open {
        name,
        frame: fr,
        out,
        wrote,
        watched,
        before,
        rust_b: None,
        boundaries,
        rust_allocs: vec![],
        pairs: vec![],
        alloc_mism: vec![],
        retail_si,
        rust_si: vec![],
        si_open: None,
        si_over: BTreeMap::new(),
        si_excl: BTreeSet::new(),
    });
    Some(1)
}

/// Guest addresses for FObj key data (raw byte regions), below GuestSpace's auto-registered records (0x90000000).
const KEYDATA_BASE: u32 = 0x8600_0000;
const KEYDATA_END: u32 = 0x8F00_0000;

/// The FObj key streams of a joint tree, mapped as raw bytes (`pre`).
struct KeyData {
    /// native byte ranges [start, end) of the key streams; merged where they overlap before mapping, so a pointer
    /// into two FObjs' streams (adjacent in the archive) has one guest address and pointer compares stay right
    ranges: Vec<(usize, usize)>,
    seen: std::collections::HashSet<usize>,
}

impl KeyData {
    unsafe fn jobj(&mut self, j: *mut melee_types::HSD_JObj, depth: u32) {
        let mut j = j;
        while !j.is_null() && depth < 64 && self.seen.insert(j as usize) {
            self.aobj((*j).aobj);
            let mut r = (*j).robj;
            while !r.is_null() && self.seen.insert(r as usize) {
                self.aobj((*r).aobj);
                r = (*r).next;
            }
            // the joint's DObjs (u is a DObj list unless the joint holds particles or a spline), their MObj / TObj AObjs
            if (*j).flags & ((1 << 5) | (1 << 14)) == 0 {
                let mut d = (*j).u.dobj;
                while !d.is_null() && self.seen.insert(d as usize) {
                    self.aobj((*d).aobj);
                    let m = (*d).mobj;
                    if !m.is_null() {
                        self.aobj((*m).aobj);
                        let mut t = (*m).tobj;
                        while !t.is_null() && self.seen.insert(t as usize) {
                            self.aobj((*t).aobj);
                            t = (*t).next;
                        }
                    }
                    d = (*d).next;
                }
            }
            self.jobj((*j).child, depth + 1);
            j = (*j).next;
        }
    }
    unsafe fn aobj(&mut self, a: *mut melee_types::HSD_AObj) {
        if !a.is_null() {
            self.fobjs((*a).fobj);
        }
    }
    unsafe fn fobjs(&mut self, f: *mut melee_types::HSD_FObj) {
        let mut f = f;
        while !f.is_null() && self.seen.insert(f as usize) {
            let (h, n) = ((*f).ad_head, (*f).length);
            if !h.is_null() && n > 0 && n < 0x10_0000 && self.seen.insert(h as usize) {
                // slack past `length`: the parser reads a key's bytes before checking the end, and `ad` may stop at the end
                self.ranges.push((h as usize, h as usize + n as usize + 0x40));
            }
            f = (*f).next;
        }
    }
    unsafe fn map(&mut self, sp: &mut GuestSpace) {
        self.ranges.sort();
        let mut merged: Vec<(usize, usize)> = vec![];
        for &(a, b) in &self.ranges {
            match merged.last_mut() {
                Some(l) if a <= l.1 => l.1 = l.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        let mut next = KEYDATA_BASE;
        for (a, b) in merged {
            let len = ((b - a) as u32 + 3) & !3;
            if next as u64 + len as u64 >= KEYDATA_END as u64 {
                break;
            }
            sp.add_raw(next, a as *mut u8, len);
            next = (next + len + 0xF) & !0xF;
        }
    }
}

/// OS interrupt masking (supervisor SPRs the interpreter does not run; no game state): OSDisableInterrupts returns
/// "were enabled" (1), OSRestoreInterrupts / OSEnableInterrupts the same; the caller's state is untouched.
fn os_stub(s: &St, ip: u32) -> Option<u32> {
    let f = func_at(s, ip)?;
    if f.addr != ip {
        return None;
    }
    matches!(f.name.as_str(), "OSDisableInterrupts" | "OSRestoreInterrupts" | "OSEnableInterrupts").then_some(1)
}

/// A native callee: the engine's function on the registers, its sync-table effects journaled.
unsafe fn native_callee(s: &mut St, name: &str, cpu: &mut Cpu) -> Result<(), String> {
    let seed = melee_fighter::rng::HSD_RandSeedPtr() as *mut u8;
    let old: Vec<u8> = (0..4).map(|k| *seed.add(k)).collect();
    match name {
        "HSD_Randi" => cpu.gpr[3] = melee_fighter::rng::HSD_Randi(cpu.gpr[3] as i32) as u32,
        "HSD_Randf" => cpu.fpr[1] = (melee_fighter::rng::HSD_Randf() as f64).to_bits(),
        // sound: no sim state; callers in the checked trees use no return value but a voice id (0: none)
        "grAnime_801C8318" => {
            let g = s.space.native(cpu.gpr[3]).ok_or("grAnime_801C8318: gobj has no native object")?;
            IN_NATIVE.store(true, core::sync::atomic::Ordering::Relaxed);
            let a = melee_world::tu::granime::grAnime_801C8318(g as *mut melee_types::HSD_GObj, cpu.gpr[4] as i32, cpu.gpr[5]);
            IN_NATIVE.store(false, core::sync::atomic::Ordering::Relaxed);
            cpu.gpr[3] = if a.is_null() { 0 } else { s.space.handle(a as usize, Some("HSD_AObj")).map_err(|_| "grAnime_801C8318: AObj has no handle")? };
            return Ok(());
        }
        "grAnime_801C83D0" => {
            let g = s.space.native(cpu.gpr[3]).ok_or("grAnime_801C83D0: gobj has no native object")?;
            IN_NATIVE.store(true, core::sync::atomic::Ordering::Relaxed);
            let r = melee_world::tu::granime::grAnime_801C83D0(g as *mut melee_types::HSD_GObj, cpu.gpr[4] as i32, cpu.gpr[5]);
            IN_NATIVE.store(false, core::sync::atomic::Ordering::Relaxed);
            cpu.gpr[3] = r as u32;
            return Ok(());
        }
        "HSD_ObjAlloc" | "HSD_ObjFree" => return pool_callee(s, name, cpu),
        "ifMagnify_802FC998" => {
            cpu.gpr[3] = melee_world::tu::ifmagnify::ifMagnify_802FC998(cpu.gpr[3] as i32) as u32;
            return Ok(());
        }
        "memset" => {
            let (d, c, n) = (cpu.gpr[3], cpu.gpr[4] & 0xFF, cpu.gpr[5]);
            if n > 0x1_0000 {
                return Err(format!("memset: {n:#x} bytes"));
            }
            let w = c * 0x0101_0101;
            let mut live = Live { s, nc: None, data_reads: BTreeSet::new(), gecko_reads: BTreeSet::new() };
            let mut k = 0;
            while k < n {
                let a = d.wrapping_add(k);
                let r = if a % 4 == 0 && k + 4 <= n { live.st(a, 4, w as u64).map(|_| 4) } else { live.st(a, 1, c as u64).map(|_| 1) };
                match r {
                    Ok(m) => k += m,
                    Err(_) => return Err(live.nc.take().unwrap_or_else(|| format!("memset: store faulted {a:08X}"))),
                }
            }
            return Ok(());
        }
        "audio no-op" | "rumble no-op" | "slippi: not recording" => {
            cpu.gpr[3] = 0;
            return Ok(());
        }
        _ => return Err(format!("native callee {name} not in the registry")),
    }
    if let Some(j) = &mut s.space.journal {
        for (k, &o) in old.iter().enumerate() {
            j.push((seed as usize + k, o, 0x804D_5F90 + k as u32));
        }
    }
    Ok(())
}

/// The native pool for a retail HSD_ObjAllocData (.bss, symbols.txt) and the record its objects are: the pools whose
/// .bss made the HSD animation / object paths not checkable (HSD_AObjAlloc, HSD_FObjFree, HSD_RObjAlloc under
/// ftAnim_*, lb_8000C1C0, grAnime_801C7C1C; notes/referee.md 10.16).
unsafe fn pool_of(a: u32) -> Option<(*mut melee_types::HSD_ObjAllocData, &'static str)> {
    use core::ptr::addr_of_mut;
    use melee_runtime::tu as rt;
    Some(match a {
        0x804C_0880 => (addr_of_mut!(rt::aobj::aobj_alloc_data), "HSD_AObj"),
        0x804C_08D8 => (rt::fobj::fobj_alloc_data.as_mut_ptr(), "HSD_FObj"),
        0x804C_2368 => (addr_of_mut!(rt::robj::robj_alloc_data), "HSD_RObj"),
        0x804C_2394 => (addr_of_mut!(rt::robj::rvalue_alloc_data), "HSD_Rvalue"),
        0x8045_9028 => (addr_of_mut!(melee_fighter::tu::fighter::fighter_parts_alloc_data), "FighterBone"),
        0x804A_0C0C => (addr_of_mut!(melee_items::tu::item::item_dynamic_bones_alloc_data), "DynamicBoneTable"),
        _ => return None,
    })
}

/// HSD_ObjAlloc (r3 = the pool) / HSD_ObjFree (r3 = the pool, r4 = the object) on the native pool, as objalloc.c does
/// it on a warm pool: pop / push the free list, used / free / peak. Every byte it changes (the pool record, a freed
/// object's link word) goes into the undo journal, so the Rust run starts from the same pool and takes the same object.
/// An empty pool is topped up natively first (as objalloc.c does); a limit flag set is not checkable.
/// Objects an empty pool is topped up by in a check (pool_callee).
const POOL_TOPUP: u32 = 256;

unsafe fn pool_callee(s: &mut St, name: &str, cpu: &mut Cpu) -> Result<(), String> {
    use core::ptr::{read_unaligned, write_unaligned};
    let (d, rec) = pool_of(cpu.gpr[3]).ok_or_else(|| format!("{name}: pool {:08X} has no native pool", cpu.gpr[3]))?;
    if (*d).num_limit_flag() != 0 || (*d).heap_limit_flag() != 0 {
        return Err(format!("{name}: pool {:08X} has a limit", cpu.gpr[3]));
    }
    // an empty pool: objalloc.c's own top-up (HSD_ObjAllocAddFree) runs natively first and stays (not journaled), for a
    // batch of POOL_TOPUP objects: every pop of the check then comes off one free list, which the undo restores whole, and
    // the Rust run takes the same objects in the same order (one AddFree(1) per empty pop: the undo kept only the first
    // block, and the Rust run's own top-ups carved others). The native pool keeps the spare entries (objalloc.rs
    // HSD_ObjAllocTopUp does the same for the render pools). Without it the stage inits (grAnime_801C7C1C's AObjs at
    // frame -1) were not checkable ("pool is empty")
    if name == "HSD_ObjAlloc" && ((*d).free == 0 || (*d).freehead.is_null()) {
        melee_runtime::tu::objalloc::HSD_ObjAllocAddFree(d, POOL_TOPUP);
    }
    let n = core::mem::size_of::<melee_types::HSD_ObjAllocData>();
    let mut old: Vec<(usize, u8, u32)> = (0..n).map(|k| (d as usize + k, *(d as *const u8).add(k), cpu.gpr[3] + k as u32)).collect();
    if name == "HSD_ObjAlloc" {
        let cur = (*d).freehead;
        if (*d).free == 0 || cur.is_null() {
            return Err(format!("HSD_ObjAlloc: pool {:08X} is empty", cpu.gpr[3]));
        }
        (*d).freehead = read_unaligned(cur as *const *mut melee_types::HSD_ObjAllocLink);
        (*d).used = (*d).used.wrapping_add(1);
        (*d).free = (*d).free.wrapping_sub(1);
        if (*d).used > (*d).peak {
            (*d).peak = (*d).used;
        }
        cpu.gpr[3] = s.space.handle(cur as usize, Some(rec)).map_err(|_| format!("HSD_ObjAlloc: no {rec} handle"))?;
    } else {
        let o = match s.space.native(cpu.gpr[4]) {
            Some(o) if o != 0 => o,
            _ => return Err(format!("HSD_ObjFree: object {:08X} has no native object", cpu.gpr[4])),
        };
        let w = core::mem::size_of::<usize>();
        old.extend((0..w).map(|k| (o + k, *(o as *const u8).add(k), cpu.gpr[4] + k as u32)));
        write_unaligned(o as *mut *mut melee_types::HSD_ObjAllocLink, (*d).freehead);
        (*d).freehead = o as *mut melee_types::HSD_ObjAllocLink;
        (*d).free = (*d).free.wrapping_add(1);
        (*d).used = (*d).used.wrapping_sub(1);
    }
    if let Some(j) = &mut s.space.journal {
        j.extend(old);
    }
    Ok(())
}

fn snap(o: &Open) -> (Vec<u8>, Vec<Vec<u8>>) {
    let a = o.wrote.keys().map(|p| unsafe { *(*p as *const u8) }).collect();
    let w = o.watched.iter().map(|w| unsafe { core::slice::from_raw_parts(w.0 as *const u8, w.1) }.to_vec()).collect();
    (a, w)
}

fn boundary(name: &'static str, args: &[Arg]) {
    let _sys = crate::arena::SysScope::enter();
    if off_thread() {
        return;
    }
    let Some(s) = st() else { return };
    let Some(o) = s.open.as_mut() else { return };
    // inside an engine stand-in call (STANDINS: fighter creation calls Fighter_ChangeMotionState) no boundary counts
    if o.rust_b.is_some() || o.si_open.is_some() || !o.boundaries.contains(&name) {
        return;
    }
    let (a, w) = snap(o);
    o.rust_b = Some((name, args.to_vec(), a, w));
    if ALLOC_SITES.contains(&o.name) {
        let mut o = s.open.take().unwrap();
        unsafe { pair_compare(s, &mut o) };
        s.open = Some(o);
    }
}

/// An engine allocation (`referee_alloc!`) in the Rust run of an open ALLOC_SITES check, before its boundary.
fn alloc(kind: &'static str, key: usize, p: usize) {
    if IN_NATIVE.load(core::sync::atomic::Ordering::Relaxed) || off_thread() {
        return;
    }
    let _sys = crate::arena::SysScope::enter();
    let Some(s) = st() else { return };
    let Some(o) = s.open.as_mut() else { return };
    if ALLOC_SITES.contains(&o.name) && o.rust_b.is_none() && o.si_open.is_none() {
        o.rust_allocs.push((kind, key, p));
    }
}

/// Retail's allocators inside an ALLOC_SITES check: a scratch object per call (`Scratch`), GObj_SetupGXLink a no-op.
/// None: `ip` is none of them.
unsafe fn site_callee(s: &mut St, ip: u32, cpu: &mut Cpu) -> Option<Result<(), String>> {
    let at = |n: &str| s.by_name.get(n).copied();
    let kind: &'static str = if Some(ip) == at("GObj_Create") {
        "GObj_Create"
    } else if Some(ip) == at("HSD_MemAlloc") {
        "HSD_MemAlloc"
    } else if Some(ip) == at("HSD_ObjAlloc") {
        "HSD_ObjAlloc"
    } else if Some(ip) == at("GObj_SetupGXLink") {
        return Some(Ok(()));
    } else {
        return None;
    };
    let lay = &s.space.layouts;
    let (key, rec, len): (usize, Option<&'static str>, u32) = match kind {
        "GObj_Create" => (0, None, 0x40),
        "HSD_MemAlloc" => match (lay.gc_size("Ground"), lay.native_size("Ground")) {
            (Some(g), Some(n)) if g == cpu.gpr[3] => (n, Some("Ground"), g),
            _ => return Some(Err(format!("HSD_MemAlloc({:#x}): no pairing for that size", cpu.gpr[3]))),
        },
        _ => match cpu.gpr[3] {
            FT_ALLOC_DATA => (core::ptr::addr_of_mut!(melee_fighter::tu::fighter::fighter_alloc_data) as usize, Some("Fighter"), lay.gc_size("Fighter").unwrap_or(0x23EC)),
            FT_ATTRS_ALLOC_DATA => (core::ptr::addr_of_mut!(melee_fighter::tu::fighter::fighter_dat_attrs_alloc_data) as usize, None, 0x10),
            d => return Some(Err(format!("HSD_ObjAlloc({d:08X}): no pairing for that pool"))),
        },
    };
    let guest = SCRATCH_BASE + s.scratch.len() as u32 * 0x4000;
    let mut buf = vec![if rec.is_some() { 0xA5u8 } else { 0 }; len as usize].into_boxed_slice();
    s.space.add_raw(guest, buf.as_mut_ptr(), len);
    s.scratch.push(Scratch { kind, key, rec, guest, buf, retail: vec![] });
    cpu.gpr[3] = guest;
    Some(Ok(()))
}

/// A NUL-terminated guest string (at most 255 bytes) through the check's memory view.
fn guest_cstr(s: &mut St, ea: u32) -> Option<Vec<u8>> {
    let mut live = Live { s, nc: None, data_reads: BTreeSet::new(), gecko_reads: BTreeSet::new() };
    let mut v = vec![];
    for k in 0..256u32 {
        match live.ld8(ea.wrapping_add(k)) {
            Ok(0) => return Some(v),
            Ok(b) => v.push(b),
            Err(_) => return None,
        }
    }
    None
}

/// Retail's call of a stood-in callee (STANDINS): its result, without running it.
unsafe fn standin_callee(s: &mut St, callee: &'static str, sr: SRet, cpu: &mut Cpu) -> Result<(), String> {
    match sr {
        SRet::Void => cpu.gpr[3] = 0,
        SRet::Passthrough => {}
        SRet::FileSize => {
            let mut name = guest_cstr(s, cpu.gpr[3]).ok_or_else(|| format!("{callee}: path {:08X} not readable", cpu.gpr[3]))?;
            name.push(0);
            IN_NATIVE.store(true, core::sync::atomic::Ordering::Relaxed);
            let n = melee_runtime::tu::lbfile::lbFileGetSize(name.as_ptr() as *const core::ffi::c_char);
            IN_NATIVE.store(false, core::sync::atomic::Ordering::Relaxed);
            cpu.gpr[3] = n as u32;
        }
        SRet::JointPos => {
            let j = s.space.native(cpu.gpr[3]).ok_or_else(|| format!("{callee}: joint {:08X} has no native object", cpu.gpr[3]))?;
            let mut live = Live { s, nc: None, data_reads: BTreeSet::new(), gecko_reads: BTreeSet::new() };
            let mut off = melee_types::Vec { x: 0.0, y: 0.0, z: 0.0 };
            if cpu.gpr[4] != 0 {
                let r = |l: &mut Live, k: u32| l.ld32(cpu.gpr[4] + k).map(f32::from_bits).map_err(|_| format!("{callee}: offset not readable"));
                off = melee_types::Vec { x: r(&mut live, 0)?, y: r(&mut live, 4)?, z: r(&mut live, 8)? };
            }
            let mut out = melee_types::Vec { x: 0.0, y: 0.0, z: 0.0 };
            IN_NATIVE.store(true, core::sync::atomic::Ordering::Relaxed);
            melee_runtime::tu::lb_00B0::lb_8000B1CC(j as *mut melee_types::HSD_JObj, if cpu.gpr[4] != 0 { &mut off } else { core::ptr::null_mut() }, &mut out);
            IN_NATIVE.store(false, core::sync::atomic::Ordering::Relaxed);
            for (k, v) in [out.x, out.y, out.z].into_iter().enumerate() {
                live.st32(cpu.gpr[5] + 4 * k as u32, v.to_bits()).map_err(|_| format!("{callee}: result not writable"))?;
            }
            cpu.gpr[3] = 0;
        }
        SRet::Scratch(_) | SRet::Rec(_) if s.scratch.len() >= 32 => return Err(format!("{callee}: too many scratch objects")),
        SRet::Scratch(_) | SRet::Rec(_) => {
            let (rec, len, fill, key) = match sr {
                SRet::Rec(r) => (Some(r), s.space.layouts.gc_size(r).ok_or_else(|| format!("{callee}: no GC layout for {r}"))?, 0xA5u8, 0),
                SRet::Scratch(n) => (None, n, 0, 0),
                _ => unreachable!(),
            };
            let guest = SCRATCH_BASE + s.scratch.len() as u32 * 0x4000;
            let mut buf = vec![fill; len as usize].into_boxed_slice();
            s.space.add_raw(guest, buf.as_mut_ptr(), len);
            s.scratch.push(Scratch { kind: callee, key, rec, guest, buf, retail: vec![] });
            cpu.gpr[3] = guest;
        }
    }
    Ok(())
}

/// The engine's call of a stand-in callee (`referee_standin!`): `end` None at its entry (true: taken; a check is
/// open whose retail run stood `name` in, and no stand-in call is open), Some(return bits) at its exit.
fn standin(name: &'static str, args: &[Arg], end: Option<usize>) -> bool {
    if IN_NATIVE.load(core::sync::atomic::Ordering::Relaxed) || off_thread() {
        return false;
    }
    let _sys = crate::arena::SysScope::enter();
    let Some(s) = st() else { return false };
    let Some(o) = s.open.as_mut() else { return false };
    match end {
        None => {
            if o.rust_b.is_some() || o.si_open.is_some() || !STANDINS.iter().any(|x| x.0 == o.name && x.1 == name) {
                return false;
            }
            o.si_open = Some(snap(o));
            o.rust_si.push((name, args.to_vec(), 0));
            true
        }
        Some(ret) => {
            let Some((a0, w0)) = o.si_open.take() else { return false };
            let (a1, w1) = snap(o);
            for (i, (&x, &y)) in a0.iter().zip(a1.iter()).enumerate() {
                if x != y {
                    o.si_over.entry(i).or_insert((x, y)).1 = y;
                }
            }
            for (wi, (b, a)) in w0.iter().zip(w1.iter()).enumerate() {
                for (k, (x, y)) in b.iter().zip(a.iter()).enumerate() {
                    if x != y {
                        o.si_excl.insert((wi, k));
                    }
                }
            }
            if let Some(l) = o.rust_si.last_mut() {
                l.2 = ret;
            }
            // a pointer the retail stand-in answered with a scratch object: paired with it in call order
            if STANDINS.iter().any(|x| x.0 == o.name && x.1 == name && matches!(x.2, SRet::Scratch(_) | SRet::Rec(_))) {
                o.rust_allocs.push((name, 0, ret));
            }
            true
        }
    }
}

/// The stand-in call lists of a check (STANDINS): retail's (less STANDIN_OMIT) against the engine's, callee by callee,
/// with their arguments. A record argument names the same object (a scratch one through its pairing), a string one the
/// same bytes.
fn standin_compare(s: &mut St, o: &Open, mism: &mut Vec<String>) {
    let r: Vec<&(&'static str, [u32; 8])> = o.retail_si.iter().filter(|c| !STANDIN_OMIT.contains(&c.0)).collect();
    if r.len() != o.rust_si.len() || r.iter().zip(&o.rust_si).any(|(a, b)| a.0 != b.0) {
        let rn: Vec<&str> = r.iter().map(|c| c.0).collect();
        let un: Vec<&str> = o.rust_si.iter().map(|c| c.0).collect();
        mism.push(format!("stand-in calls: retail {rn:?} rust {un:?}"));
        return;
    }
    for (k, (rc, uc)) in r.iter().zip(&o.rust_si).enumerate() {
        let (mut gi, mut fi) = (0usize, 0usize);
        for (j, a) in uc.1.iter().enumerate() {
            let g = rc.1.get(gi).copied().unwrap_or(0);
            match *a {
                Arg::I(v) => {
                    if v != g {
                        mism.push(format!("stand-in {k} {} arg{j}: rust {v:08X} retail {g:08X}", rc.0));
                    }
                    gi += 1;
                }
                Arg::R(p, "cstr") => {
                    let rs = guest_cstr(s, g);
                    let us = if p.is_null() { None } else { Some(unsafe { std::ffi::CStr::from_ptr(p as *const core::ffi::c_char) }.to_bytes().to_vec()) };
                    if rs != us {
                        mism.push(format!("stand-in {k} {} arg{j}: rust {:?} retail {:?}", rc.0, us.map(|v| String::from_utf8_lossy(&v).into_owned()), rs.map(|v| String::from_utf8_lossy(&v).into_owned())));
                    }
                    gi += 1;
                }
                Arg::R(p, _) => {
                    let h = if g == 0 { 0 } else { s.space.native(g).or_else(|| s.space.interior(g)).unwrap_or(usize::MAX) };
                    let h = o.pairs.iter().find(|x| x.0 == h).map_or(h, |x| x.1);
                    if h != p as usize {
                        mism.push(format!("stand-in {k} {} arg{j}: rust {:x} retail {g:08X} -> {h:x}", rc.0, p as usize));
                    }
                    gi += 1;
                }
                Arg::F(_) => fi += 1,
                Arg::P(..) => gi += 1,
            }
        }
        let _ = fi;
    }
}

/// At the boundary of an ALLOC_SITES check: pair each scratch object with the engine's allocation of the same
/// allocator and key (in call order), then compare every GC field of the record retail wrote (its scratch bytes)
/// with the engine's object, read through the layout tables. A pointer field matches when both are null or the
/// engine's points to the object paired with the scratch retail stored.
unsafe fn pair_compare(s: &mut St, o: &mut Open) {
    let mut used = vec![false; o.rust_allocs.len()];
    let mut pairs: Vec<(usize, usize, u32)> = vec![];
    for sc in &s.scratch {
        match (0..o.rust_allocs.len()).find(|&i| !used[i] && o.rust_allocs[i].0 == sc.kind && o.rust_allocs[i].1 == sc.key) {
            Some(i) => {
                used[i] = true;
                pairs.push((sc.buf.as_ptr() as usize, o.rust_allocs[i].2, sc.guest));
            }
            None => o.alloc_mism.push(format!("retail allocates with {} (key {:#x}), rust does not", sc.kind, sc.key)),
        }
    }
    let (mut npair, mut cmp, mut skip) = (pairs.len() as u64, 0u64, 0u64);
    for sc in &s.scratch {
        let Some(rec) = sc.rec else { continue };
        let Some(&(_, rp, _)) = pairs.iter().find(|x| x.0 == sc.buf.as_ptr() as usize) else { continue };
        let (Some(gs), Some(ns)) = (s.space.layouts.gc_size(rec), s.space.layouts.native_size(rec)) else { continue };
        if rp == 0 || !mapped(rp, ns) {
            o.alloc_mism.push(format!("{rec}: the engine's object {rp:#x} is not readable"));
            npair -= 1;
            continue;
        }
        let r = &sc.retail;
        // an object retail did not write before the boundary while the engine's is all zero: the Ground block of a
        // Ground_GetStageGObj (boundary GObj_InitUserData) under a vanilla guest. The engine clears it as Slippi's
        // Init Stage Data code does (alloc_user_data_ground); vanilla retail leaves it to the caller, so its scratch
        // keeps the 0xA5 fill. Replays ran the guest with the Slippi codes, the move matrix without (Dream Land's
        // mid-match stage objects, notes/referee.md 10.18): nothing written on either side, nothing to compare
        if r.iter().all(|&b| b == 0xA5) && (0..ns).all(|k| *((rp + k) as *const u8) == 0) {
            skip += gs as u64;
            continue;
        }
        let mut diffs: Vec<String> = vec![];
        let mut k = 0u32;
        while k < gs {
            let rb = r[k as usize];
            match s.space.layouts.locate_at(rec, k, Some(rp as *const u8)) {
                Loc::Ptr(nat, 0, _) if k + 4 <= gs => {
                    let w = u32::from_be_bytes(r[k as usize..k as usize + 4].try_into().unwrap());
                    let np = ((rp + nat) as *const usize).read_unaligned();
                    let want = if w == 0 { Some(0) } else { pairs.iter().find(|x| x.2 == w).map(|x| x.1) };
                    cmp += 4;
                    if want != Some(np) {
                        diffs.push(format!("{rec}+{k:#x}: retail ptr {w:08X} rust {np:#x}"));
                    }
                    k += 4;
                    continue;
                }
                Loc::Byte(b) => {
                    cmp += 1;
                    let u = *((rp + b) as *const u8);
                    if u != rb {
                        diffs.push(format!("{rec}+{k:#x}: retail {rb:02X} rust {u:02X}"));
                    }
                }
                Loc::Bool(b) => {
                    cmp += 1;
                    let u = *((rp + b) as *const u8);
                    if (u != 0) != (rb != 0) {
                        diffs.push(format!("{rec}+{k:#x}: retail {rb:02X} rust bool {u}"));
                    }
                }
                _ => skip += 1,
            }
            k += 1;
        }
        let nd = diffs.len();
        o.alloc_mism.extend(diffs.into_iter().take(12));
        if nd > 12 {
            o.alloc_mism.push(format!("... {} more {rec} bytes differ", nd - 12));
        }
    }
    o.pairs = pairs.iter().map(|x| (x.0, x.1)).collect();
    let e = s.stats.entry(o.name).or_default();
    e.alloc.0 += npair;
    e.alloc.1 += cmp;
    e.alloc.2 += skip;
}

/// GC offset of native byte `nat` of `rec` (inverse of the layout tables), cached per record.
fn gc_of(s: &mut St, rec: &'static str, nat: usize) -> Option<u32> {
    if !s.inv.contains_key(rec) {
        let ns = s.space.layouts.native_size(rec).unwrap_or(0);
        let gs = s.space.layouts.gc_size(rec).unwrap_or(0);
        let mut v = vec![None; ns];
        for g in 0..gs {
            match s.space.layouts.locate(rec, g) {
                Loc::Byte(b) | Loc::Bool(b) if b < ns => v[b] = v[b].or(Some(g)),
                Loc::Ptr(b, 0, _) => {
                    for k in 0..core::mem::size_of::<usize>() {
                        if b + k < ns {
                            v[b + k] = v[b + k].or(Some(g));
                        }
                    }
                }
                _ => {}
            }
        }
        s.inv.insert(rec, v);
    }
    s.inv[rec].get(nat).copied().flatten()
}

/// The retail function a native code pointer stands for: the bridge's callback entry, or the Rust fn of that name
/// (its symbol's last path segment; the TU ports carry the retail names).
fn code_name(s: &St, p: usize) -> Option<String> {
    if p == 0 {
        return None;
    }
    if let Some(n) = crate::mex_bridge::gobj_fn_name(p) {
        return Some(n.to_string());
    }
    // a retail code address with no bridge entry (a TU-local callback, ftCo_80092E50) is stored as the native address
    // of its bytes in the guest image: back to the guest address, then to the retail function that starts there
    for r in &s.space.regions {
        let (a, n) = match &r.backing {
            mex_import::remap::Backing::Bytes(b) => (b.as_ptr() as usize, b.len()),
            mex_import::remap::Backing::Raw { ptr } => (*ptr as usize, r.size as usize),
            _ => continue,
        };
        if p >= a && p < a + n {
            let g = r.base + (p - a) as u32;
            return func_at(s, g).filter(|f| f.addr == g).map(|f| f.name.clone());
        }
    }
    for r in &s.img {
        let a = r.bytes.as_ptr() as usize;
        if p >= a && p < a + r.bytes.len() {
            let g = r.base + (p - a) as u32;
            return func_at(s, g).filter(|f| f.addr == g).map(|f| f.name.clone());
        }
    }
    // the symbol table names the fn the pointer starts (no debuginfo in the referee builds: a symtab hit has no
    // address to compare); only a name equal to the retail side's counts, so a data pointer never passes
    let mut out = None;
    backtrace::resolve(sym_probe(p), |sym| {
        if out.is_none() {
            if let Some(n) = sym.name() {
                // a C-ABI callback shim is named after the retail function it runs (ftCo_Thrown.rs `fn_800DE798_cb`, stored
                // in fp->x21EC by ftCo_800DE7C0)
                let n = sym_last(&format!("{n:#}"));
                out = Some(n.strip_suffix("_cb").unwrap_or(&n).to_string());
            }
        }
    });
    out
}

fn post(_t: usize, ret: Ret) {
    let _sys = crate::arena::SysScope::enter();
    let Some(s) = st() else { return };
    let Some(mut o) = s.open.take() else { return };
    if steplog_on() {
        eprintln!("livereferee: rust ran {}", o.name);
    }
    // MELEE_REFEREE_NEGCTL=1: flip one bit of the first byte retail wrote (a negative control: must be a mismatch)
    if std::env::var_os("MELEE_REFEREE_NEGCTL").is_some() {
        if let Some(e) = o.wrote.values_mut().next() {
            e.1 ^= 1;
        }
    }
    let mut mism: Vec<String> = vec![];
    // Rust's state: at its first boundary call, else now
    let (mut rust_bytes, rust_watched) = match &o.rust_b {
        Some((_, _, a, w)) => (a.clone(), w.clone()),
        None => snap(&o),
    };
    // STANDINS: a byte the engine's stand-in call changed is compared at its value before that call (unless the
    // engine's own code changed it again after), and the scratch objects retail's stand-ins handed out are paired
    for (&i, &(pre, after)) in &o.si_over {
        if rust_bytes.get(i) == Some(&after) {
            rust_bytes[i] = pre;
        }
    }
    if !ALLOC_SITES.contains(&o.name) && !s.scratch.is_empty() {
        unsafe { pair_compare(s, &mut o) };
    }
    if !o.retail_si.is_empty() || !o.rust_si.is_empty() {
        standin_compare(s, &o, &mut mism);
    }
    match (&o.out, &o.rust_b) {
        (ROut::Ret { r3, f1 }, None) => match ret {
            Ret::Void => {}
            Ret::I(v) => {
                if v != *r3 {
                    mism.push(format!("return r3: rust {v:08X} retail {r3:08X}"));
                }
            }
            Ret::F(v) => {
                let r = (f64::from_bits(*f1) as f32).to_bits();
                if r != v.to_bits() {
                    mism.push(format!("return f1: rust {:08X} ({v}) retail {r:08X} ({})", v.to_bits(), f32::from_bits(r)));
                }
            }
            Ret::P(p) => {
                // the object retail's handle names: a region's start, a field inside a registered record (a pointer
                // into _StaticPlayer / Ground: Player_GetActionStats, Ground_801C0690), or a registration of the
                // same native object under its handle (a record reached as an array element)
                let h = s.space.native(*r3).unwrap_or(usize::MAX);
                let same = h == p as usize
                    || s.space.interior(*r3) == Some(p as usize)
                    || s.space.regions.iter().any(|r| r.base == *r3 && matches!(&r.backing, mex_import::remap::Backing::Native { ptr, .. } if *ptr as usize == p as usize))
                    // element k of an array whose element 0 is registered (ftData_80085FD4: &fp->x24[msid])
                    || s.space.regions.iter().any(|r| match &r.backing {
                        mex_import::remap::Backing::Native { rec, ptr, .. } if *r3 > r.base => {
                            let (gs, ns) = (s.space.layouts.gc_size(rec).unwrap_or(0), s.space.layouts.native_size(rec).unwrap_or(0));
                            gs > 0 && (*r3 - r.base) % gs == 0 && *ptr as usize + ((*r3 - r.base) / gs) as usize * ns == p as usize
                        }
                        _ => false,
                    });
                if !same {
                    mism.push(format!("return pointer: rust {:x} retail handle {r3:08X} -> {h:x}", p as usize));
                }
            }
        },
        (ROut::Ret { .. }, Some((b, ..))) => mism.push(format!("rust calls {b}, retail returns without it")),
        (ROut::Boundary { name, .. }, None) => mism.push(format!("retail calls {name}, rust returns without it")),
        (ROut::Boundary { name, gpr, fpr }, Some((b, args, ..))) => {
            if name != b {
                mism.push(format!("boundary: retail calls {name}, rust {b}"));
            } else {
                let (mut gi, mut fi) = (0usize, 0usize);
                for (k, a) in args.iter().enumerate() {
                    match *a {
                        Arg::I(v) => {
                            if gi < 8 && gpr[gi] != v {
                                mism.push(format!("{name} arg{k}: rust {v:08X} retail {:08X}", gpr[gi]));
                            }
                            gi += 1;
                        }
                        // the remove callback of GObj_InitUserData: a guest code address against a native fn (not compared)
                        Arg::R(_, "skip") => gi += 1,
                        Arg::R(p, _) => {
                            let h = if gi < 8 { s.space.native(gpr[gi]).unwrap_or(usize::MAX) } else { usize::MAX };
                            // a scratch object retail allocated stands for the engine's object paired with it
                            let h = o.pairs.iter().find(|x| x.0 == h).map_or(h, |x| x.1);
                            if h != p as usize {
                                mism.push(format!("{name} arg{k}: rust {:x} retail handle -> {h:x}", p as usize));
                            }
                            gi += 1;
                        }
                        Arg::F(v) => {
                            let r = if fi < 4 { (f64::from_bits(fpr[fi]) as f32).to_bits() } else { 0 };
                            if r != v.to_bits() {
                                mism.push(format!("{name} arg{k}: rust {:08X} ({v}) retail {r:08X} ({})", v.to_bits(), f32::from_bits(r)));
                            }
                            fi += 1;
                        }
                        Arg::P(..) => {}
                    }
                }
            }
        }
        (ROut::NotCheckable(_), _) => {}
    }
    mism.append(&mut o.alloc_mism);
    // MELEE_REFEREE_WROTE=1: every byte retail wrote in an FN_BOUNDARY check, with the value it had before and Rust's
    // (whether a Slippi reset changed anything: the second game in one process)
    if std::env::var_os("MELEE_REFEREE_WROTE").is_some() && FN_BOUNDARY.iter().any(|b| b.0 == o.name) {
        for (i, (_, (old, rv, ea))) in o.wrote.iter().enumerate() {
            eprintln!("livereferee: wrote {} frame {} {ea:08X} ({}): before {old:02X} retail {rv:02X} rust {:02X}", o.name, o.frame, sym_at(s, *ea), rust_bytes[i]);
        }
    }
    // callback words: a retail store of a code address maps through fn_native to the bridge's entry for that
    // function (mex_bridge GOBJ_FN), while Rust stores its own TU's fn. Both naming the same retail function is a
    // match (notes/referee.md 10.6: GuardSetOff_Anim's shield_hit_cb = ftCo_80092E50, Dash / Walk_IASA, Zelda SpecialN)
    let keys: Vec<usize> = o.wrote.keys().copied().collect();
    let mut same_fn: BTreeSet<usize> = BTreeSet::new();
    let mut i = 0;
    while i < keys.len() {
        let p8 = keys[i] & !7;
        let n = keys[i..].iter().take_while(|&&k| k & !7 == p8).count();
        let (mut rv, mut ru) = ([0u8; 8], [0u8; 8]);
        for k in 0..8 {
            let p = p8 + k;
            // SAFETY: p is inside the 8-byte aligned word of a native byte retail wrote (a live object)
            let cur = unsafe { *(p as *const u8) };
            match keys[i..i + n].iter().position(|&q| q == p) {
                Some(j) => (rv[k], ru[k]) = (o.wrote[&p].1, rust_bytes[i + j]),
                None => (rv[k], ru[k]) = (cur, cur),
            }
        }
        // a pointer to a scratch object a stand-in handed retail: the engine's paired object (STANDINS)
        let scratch_pair = o.pairs.iter().any(|x| x.0 == usize::from_le_bytes(rv) && x.1 == usize::from_le_bytes(ru));
        if rv != ru && scratch_pair {
            same_fn.extend(i..i + n);
        } else if rv != ru {
            let (a, b) = (code_name(s, usize::from_le_bytes(rv)), code_name(s, usize::from_le_bytes(ru)));
            if a.is_some() && a == b {
                same_fn.extend(i..i + n);
            } else if std::env::var_os("MELEE_REFEREE_FNLOG").is_some() {
                eprintln!("livereferee: word {p8:#x}: retail {:#x} {a:?} rust {:#x} {b:?}", usize::from_le_bytes(rv), usize::from_le_bytes(ru));
            }
        }
        i += n;
    }
    // every byte retail wrote: grouped per (guest field word)
    let mut by_field: BTreeMap<u32, (Vec<u8>, Vec<u8>)> = BTreeMap::new();
    for (i, (p, (_old, rv, ea))) in o.wrote.iter().enumerate() {
        let ru = rust_bytes[i];
        // rotate.w of an Euler joint (no JOBJ_USE_QUATERNION): unused by the matrix code. lb_020A's IK
        // (fn_8002113C, lbBgFlash_80021410) passes a Vec3 rotation through a Quaternion*, so retail copies whatever
        // its stack holds there (the C's uninitialised .w); not game state
        let unused_w = matches!(s.space.describe(*ea), Some(("HSD_JObj", 0x28..=0x2B))) && {
            let j = ((*p & !3) - (core::mem::offset_of!(melee_types::HSD_JObj, rotate) + 12)) as *const melee_types::HSD_JObj;
            mapped(j as usize, core::mem::size_of::<melee_types::HSD_JObj>()) && unsafe { (*j).flags } & melee_types::JOBJ_USE_QUATERNION as u32 == 0
        };
        if ru != *rv && !same_fn.contains(&i) && !unused_w {
            let e = by_field.entry(ea & !3).or_default();
            e.0.push(*rv);
            e.1.push(ru);
        }
    }
    for (ea, _) in by_field.iter().take(12) {
        let d = s.space.describe(*ea).map(|(r, off)| format!("{r}+{off:#x}")).unwrap_or_else(|| sym_at(s, *ea));
        let words: Vec<(u32, u8, u8)> = o.wrote.iter().enumerate().filter(|(_, (_, (_, _, e)))| e & !3 == *ea).map(|(i, (_, (_, rv, e)))| (*e, *rv, rust_bytes[i])).collect();
        let (mut rt, mut ru) = (String::new(), String::new());
        for (e, rv, uv) in &words {
            rt += &format!("{:x}:{rv:02X} ", e & 3);
            ru += &format!("{:x}:{uv:02X} ", e & 3);
        }
        mism.push(format!("{d}: retail [{}] rust [{}]", rt.trim(), ru.trim()));
    }
    if by_field.len() > 12 {
        mism.push(format!("... {} more fields", by_field.len() - 12));
    }
    // Rust-only writes in the watched objects
    let written: BTreeSet<usize> = o.wrote.keys().copied().collect();
    let mut only: BTreeMap<String, u32> = BTreeMap::new();
    // the engine's object a record stand-in's scratch is paired with (STANDINS, SRet::Rec): its fields are compared with
    // the scratch bytes by `pair_compare`, so its writes are not Rust-only (StadiumFileLoad's archive slot)
    let rec_paired: Vec<usize> = s.scratch.iter().filter(|sc| sc.rec.is_some()).filter_map(|sc| o.pairs.iter().find(|x| x.0 == sc.buf.as_ptr() as usize).map(|x| x.1)).collect();
    for (wi, w) in o.watched.iter().enumerate() {
        if rec_paired.contains(&w.0) {
            continue;
        }
        let (b, a) = (&o.before[wi], &rust_watched[wi]);
        for k in 0..w.1 {
            if b[k] != a[k] && !written.contains(&(w.0 + k)) && !o.si_excl.contains(&(wi, k)) {
                match gc_of(s, w.2, k) {
                    // an ALLOC_SITES check: retail's GObj_Create / GObj_SetupGXLink are the referee's stand-ins (a scratch
                    // gobj, linked nowhere), so the engine's own calls relinking a neighbour gobj (next, prev, next_gx,
                    // prev_gx: GC 0x8..0x18) have no retail counterpart in this run
                    Some(g) if w.2 == "HSD_GObj" && (0x8..0x18).contains(&g) && ALLOC_SITES.contains(&o.name) => {}
                    Some(g) => *only.entry(format!("{}+{:#x}", w.2, g & !3)).or_default() += 1,
                    None => {}
                }
            }
        }
    }
    for (f, _) in only.iter().take(12) {
        mism.push(format!("rust wrote {f}, retail did not"));
    }
    if only.len() > 12 {
        mism.push(format!("... {} more rust-only fields", only.len() - 12));
    }
    if std::env::var_os("MELEE_REFEREE_LOG").is_some() {
        let k = match &o.out {
            ROut::Ret { r3, f1 } => format!("ret r3 {r3:08X} f1 {}", f64::from_bits(*f1) as f32),
            ROut::Boundary { name, gpr, .. } => format!("{name}({:#x})", gpr[1]),
            ROut::NotCheckable(w) => w.clone(),
        };
        eprintln!("livereferee: {} frame {} {k} {}", o.name, o.frame, if mism.is_empty() { "match".into() } else { mism.join(" | ") });
    }
    let e = s.stats.entry(o.name).or_default();
    e.compared += 1;
    for h in &s.ins_run {
        let c = e.ins.entry(*h).or_default();
        c.1 += 1;
        c.2 += mism.is_empty() as u64;
    }
    if let ROut::Boundary { name, .. } = &o.out {
        *e.boundary.entry(name.to_string()).or_default() += 1;
    }
    if mism.is_empty() {
        e.matched += 1;
    } else {
        e.mismatched += 1;
        if e.mismatches.len() < 40 {
            e.mismatches.push(format!("frame {}: {}", o.frame, mism.join(" | ")));
        }
        if s.case_log.len() < 200 {
            s.case_log.push(format!("M	{}	frame {}: {}", o.name, o.frame, mism.join(" | ")));
        }
    }
}

static STEPLOG: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// MELEE_REFEREE_STEPLOG=1, or `set_steplog(true)` (the matrix harness's MELEE_MATRIX_STEPLOG_CASE): a line per
/// check step (entry, sync, retail ran, rust ran), so a crash inside the checker names its function.
fn steplog_on() -> bool {
    STEPLOG.load(core::sync::atomic::Ordering::Relaxed) || std::env::var_os("MELEE_REFEREE_STEPLOG").is_some()
}

pub fn set_steplog(on: bool) {
    STEPLOG.store(on, core::sync::atomic::Ordering::Relaxed);
}

/// Whether the native-records mode is on (MELEE_REFEREE_NATIVE was set and `init` ran).
pub fn active() -> bool {
    st().is_some()
}

/// Stop (true) or resume (false) starting checks: the move-matrix harness (melee/src/matrix.rs) pauses the referee
/// while it boots, places the fighters and settles them, so only the cases' own frames are checked.
pub fn pause(on: bool) {
    if let Some(s) = st() {
        s.paused = on;
    }
}

/// The mismatch lines (`M	<function>	frame N: ...`) since the previous call; the matrix harness keeps a case's.
pub fn take_case_log() -> Vec<String> {
    let _sys = crate::arena::SysScope::enter();
    st().map(|s| std::mem::take(&mut s.case_log)).unwrap_or_default()
}

/// Per function: (compared, mismatched) so far (the matrix harness's per-case new-coverage count).
pub fn compared_counts() -> Vec<(&'static str, u64, u64)> {
    let _sys = crate::arena::SysScope::enter();
    st().map(|s| s.stats.iter().map(|(n, e)| (*n, e.compared, e.mismatched)).collect()).unwrap_or_default()
}

/// Write the report (called at the end of the run).
pub fn report() {
    let _sys = crate::arena::SysScope::enter();
    let Some(s) = st() else { return };
    let mut out = String::new();
    out += &format!("# livereferee {}\n", s.gecko_desc);
    let names: Vec<&'static str> = s.stats.keys().copied().collect();
    for name in names {
        let (own_hit, own_tot) = match s.by_name.get(name).and_then(|&a| func_at(s, a).cloned()) {
            Some(f) => {
                let mut hit = 0;
                let mut tot = 0;
                for a in (f.addr..f.addr + f.size).step_by(4) {
                    let Some(w) = img_word(s, a) else { continue };
                    if conditional(&decode(w, a)) {
                        tot += 2;
                        if let Some(c) = s.cov.get(&a) {
                            hit += (c.0 > 0) as u32 + (c.1 > 0) as u32;
                        }
                    }
                }
                (hit, tot)
            }
            None => (0, 0),
        };
        let e = &s.stats[name];
        out += &format!(
            "S\t{name}\tcalls {}\tcompared {}\tmatch {}\tmismatch {}\tnotcheck {}\town_cov {}/{}\tinsns {}\tpad_stores {}\n",
            e.calls, e.compared, e.matched, e.mismatched, e.notcheck, own_hit, own_tot, e.insns, e.pad_stores
        );
        for (b, n) in &e.boundary {
            out += &format!("B\t{name}\t{b}\t{n}\n");
        }
        for (r, (n, f)) in &e.reasons {
            out += &format!("N\t{name}\t{n}\tfirst frame {f}\t{r}\n");
        }
        for m in &e.mismatches {
            out += &format!("M\t{name}\t{m}\n");
        }
        if !e.data_reads.is_empty() {
            out += &format!("D\t{name}\t.data read as constant: {}\n", e.data_reads.iter().cloned().collect::<Vec<_>>().join(","));
        }
        if !e.gecko_reads.is_empty() {
            let v: Vec<String> = e.gecko_reads.iter().take(16).map(|a| format!("{a:08X}")).collect();
            out += &format!("G\t{name}\tgecko-area loads: {}\n", v.join(","));
        }
        // A: allocation pairing (ALLOC_SITES): objects paired, GC bytes compared, GC bytes skipped (no native field)
        if e.alloc != (0, 0, 0) {
            out += &format!("A\t{name}\tpaired {}\tgc bytes compared {}\tskipped {}\n", e.alloc.0, e.alloc.1, e.alloc.2);
        }
        // X: a Gecko insert whose block retail ran inside this function's checks (the evidence that a code was run)
        for (h, (c, k, m)) in &e.ins {
            out += &format!("X\t{name}\tinsert C2 {h:08X}\tcalls {c}\tcompared {k}\tmatch {m}\n");
        }
    }
    for (a, (t, n)) in &s.cov {
        out += &format!("C\t{a:08X}\t{t}\t{n}\n");
    }
    match std::fs::File::create(&s.out) {
        Ok(mut f) => {
            let _ = f.write_all(out.as_bytes());
        }
        Err(e) => eprintln!("livereferee: report: {e}"),
    }
    let _ = (&s.native_callees, &s.synced);
}

#[allow(dead_code)]
fn unused(_: Op) {}
