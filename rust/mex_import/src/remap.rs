//! Field-access rewriting: guest (GameCube) loads/stores -> native little-endian Rust structs.
//!
//! Mod code addresses a `Fighter` as `lfs f1, 0x84(r31)`. The native port keeps a `Fighter` as
//! an ordinary Rust struct (8-byte pointers, little-endian, other offsets). [`GuestSpace`] gives
//! such a struct a guest address range of the record's GC size and implements the interpreter's
//! [`Mem`] by rewriting every access through the generated tables (build.rs `native.rs`: each
//! field's GC offset, native `offset_of!`, and native type):
//!
//!   * a scalar byte at GC offset `o` (big-endian byte `k` of a `w`-byte field) is native byte
//!     `w - 1 - k` of that field, so any access width, aligned or straddling fields, comes out as
//!     the big-endian value the GameCube would have read;
//!   * `bool` reads 0/1 and stores `v != 0` (never an invalid bool);
//!   * byte arrays (bitfield storage units `bf_*`, `u8[N]`) map byte for byte (their native
//!     storage keeps GameCube byte order, as melee_types documents);
//!   * a pointer field is accessed only as its whole 4-byte word: a load hands the guest a
//!     handle (the guest address of a region registered for that native pointer, registering one
//!     for a pointer to a known record on the way; a native pointer into a bytes region is the
//!     matching guest address there), a store maps a handle (or an address inside a bytes
//!     region) back to the native pointer; a partial pointer access or a store of anything else
//!     faults;
//!   * padding and fields without a native counterpart (GC 4-byte `size_t` vs native 8) live in a
//!     per-region shadow of GC bytes (padding) or fault (mismatched widths).
//!
//! Plain guest memory (the blob, its stack, mod-private data) is [`Backing::Bytes`].

use crate::ppc::{Fault, Mem};
use std::collections::HashMap;

pub struct Ty {
    pub gc: u32,
    pub nat: usize,
    pub kind: Kind,
}

pub enum Kind {
    Scalar,
    Bool,
    Ptr,
    /// Pointer to a record (GC name).
    PtrTo(&'static str),
    /// Nested record (GC name).
    Rec(&'static str),
    Arr(&'static Ty, usize),
}

pub struct NField {
    pub gc: u32,
    pub nat: usize,
    pub ty: &'static Ty,
}

mod gen {
    use super::{Kind, NField, Ty};
    include!(concat!(env!("OUT_DIR"), "/native.rs"));
}

/// Unions of per-owner variables kept as native 32-bit words (see [`Layouts::locate`]).
/// Unions accessed natively through a GC-byte-order bitfield member (see [`Layouts::locate`]).
/// Struct2074_x10 (Fighter.x2074.x10, the attack's flag bytes x2084 / x2085, copied as the u32 `x2084` into
/// Item.xC88 / xDA4_word and as the ft_800898B4_t record into dmg.x18d8): the engine sets the bits through the
/// bitfield bytes and copies the word raw, so byte k is native byte k (notes/referee.md 10.19).
const BYTE_UNIONS: [&str; 2] = ["Fighter_x2210", "Struct2074_x10"];
/// Native offsets of the first CommandInfo slot (`event_return[0]`) in CommandInfo and in a ColorOverlay (x10_ptr2):
/// the slots are u32 words from there (lbcommand.rs `er`; see [`Layouts::locate_at`]).
const CI_SLOT0: usize = core::mem::offset_of!(melee_types::CommandInfo, event_return);
const CO_SLOT0: usize = core::mem::offset_of!(melee_types::ColorOverlay, x10_ptr2);
const _: () = assert!(CI_SLOT0 == CO_SLOT0 && CI_SLOT0 + 5 * 4 <= core::mem::size_of::<melee_types::CommandInfo>());
const _: () = assert!(CO_SLOT0 + 6 * 4 <= core::mem::offset_of!(melee_types::ColorOverlay, x28_colanim));
const WORD_UNIONS: [&str; 3] = ["Fighter_MotionVars", "Fighter_FighterVars", "Item_ItemVars"];

/// Unions whose member is named by a tag in their owner: (union record, native bytes from the tag to the union,
/// member record for a tag value, None for the default member). `ECBSource.x4` holds the joints of an
/// `ECBSource_JObj` source (x0, pointers: the default) or the fixed box of an `ECBSource_Fixed` one (x0_1, floats;
/// mpColl_80042374 sets it, the items' thrown-state collision reads it); `kind` is ECBSource's first word.
pub const TAGGED_UNIONS: [(&str, usize, fn(i32) -> Option<&'static str>); 1] = [(
    "ECBSource_x4",
    core::mem::offset_of!(melee_types::ECBSource, x4) - core::mem::offset_of!(melee_types::ECBSource, kind),
    |k| (k == melee_types::ECBSource_Fixed as i32).then_some("ECBSource_x4_x0_1"),
)];

/// Native layout tables by GC record name.
pub struct Layouts {
    by_name: HashMap<&'static str, (usize, &'static [NField])>,
    gc_size: HashMap<&'static str, u32>,
    /// The host's answer for a union's member: (union record, GC offset in it, the union's native address) -> the
    /// member's record name (a per-stage / per-kind union whose tag the host knows, e.g. Ground.u by the stage).
    /// Asked by [`Layouts::locate_at`] before [`TAGGED_UNIONS`].
    pub union_pick: Option<fn(&str, u32, *const u8) -> Option<&'static str>>,
    /// The size of the guest access being located (1, 2 or 4; 0: unknown), set by the space's load / store when a
    /// host names a word union's member (`union_pick`): a byte or halfword access to a per-state union is a u8 / u16
    /// field at its natural native offset, not a slice of a little-endian word.
    pub access: core::cell::Cell<u32>,
    /// The host's list of scalar fields kept natively in GC byte order (record, the field's GC offset): byte k maps
    /// to native byte k. The DOL referee: Item.xC74, a punned Struct2070 word (ftColl_80077464 copies x2070_int there).
    pub raw_field: Option<fn(&str, u32) -> bool>,
    /// The DOL referee only (off for m-ex mods, `mex_guest`): a GC 32-bit scalar the port widened to 64 bits maps to
    /// the native low word while the high word is zero, instead of not rewritable (see `ty_locate`).
    pub widen_usize: bool,
    /// The host's list of byte-array fields the native code uses as little-endian 32-bit words (record, the field's GC
    /// offset, the accessed GC offset): GC byte k maps to the native byte of its word. The DOL referee: _StaticPlayer.xDB0 (u8[0xE0]), the
    /// stats block pl_8003FAA8 and the bonus code keep as u32 / f32 words.
    pub word_field: Option<fn(&str, u32, u32) -> bool>,
    /// Whether a pointer-table field (`Kind::PtrTo("T*")`: a `T**` the native decoder builds as a null-terminated table,
    /// build.rs's ptr_table forms) maps as a pointer: a load hands the guest a table of the entries' handles
    /// ([`GuestSpace`]'s `tables`). Off (the default, the m-ex guest): the field is padding, as before it was in the
    /// layout. The DOL referee turns it on (UnkStageDat_x8_t.anims, which retail grAnime_801C7C1C read as NULL).
    pub ptr_tables: bool,
    /// The host's records kept natively as little-endian 32-bit words at their GC offsets when no member is picked
    /// (`union_pick`): GC byte k maps to the native byte of its word. The DOL referee: ItemSpecialAttributes, an
    /// article's special attributes, which the engine copies from the image with each word swapped (dat_custom.rs
    /// fix_articles); its first member (ItCapsuleAttr) covers 8 bytes, so retail read everything past +8 as padding.
    pub word_record: Option<fn(&str) -> bool>,
}

/// Where one GameCube byte of a record lives natively.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loc {
    /// Native byte offset.
    Byte(usize),
    Bool(usize),
    /// Byte `k` of a pointer word whose native pointer is at this offset (+ pointee record).
    Ptr(usize, u32, Option<&'static str>),
    /// Padding: no field.
    Pad,
    /// A field whose native width differs from the GC one (not a pointer): not rewritable.
    Mismatch,
}

impl Default for Layouts {
    fn default() -> Self {
        Self::new()
    }
}

impl Layouts {
    pub fn new() -> Layouts {
        let mut by_name = HashMap::new();
        for &(n, sz, f) in gen::NATIVE {
            by_name.entry(n).or_insert((sz, f));
        }
        let gc_size = melee_types::GC_RECORDS.iter().map(|r| (r.0, r.1)).collect();
        Layouts { by_name, gc_size, union_pick: None, access: core::cell::Cell::new(0), raw_field: None, word_field: None, widen_usize: false, ptr_tables: false, word_record: None }
    }
    /// Register a record the generated tables do not have (a TU-local struct with its own `gc_layout!`, such as
    /// grpstadium.rs's TextWrapper): its GC size, native size and fields. An existing record is kept.
    pub fn add_record(&mut self, name: &'static str, gc_size: u32, native_size: usize, fields: &'static [NField]) {
        self.by_name.entry(name).or_insert((native_size, fields));
        self.gc_size.entry(name).or_insert(gc_size);
    }
    pub fn records(&self) -> usize {
        self.by_name.len()
    }
    pub fn has(&self, rec: &str) -> bool {
        self.by_name.contains_key(rec)
    }
    pub fn gc_size(&self, rec: &str) -> Option<u32> {
        self.gc_size.get(rec).copied()
    }
    pub fn native_size(&self, rec: &str) -> Option<usize> {
        self.by_name.get(rec).map(|r| r.0)
    }

    /// Native byte offset of the field (or nested field, or array element) that STARTS at GC offset `off` of `rec`:
    /// where a guest pointer to the interior of a native record points natively (`&fp->coll_data`).
    pub fn field_start(&self, rec: &str, off: u32) -> Option<usize> {
        if off == 0 {
            return Some(0);
        }
        if WORD_UNIONS.contains(&rec) {
            return (off % 4 == 0).then_some(off as usize);
        }
        let &(_, fields) = self.by_name.get(rec)?;
        let f = fields.iter().find(|f| off >= f.gc && off < f.gc + f.ty.gc.max(1))?;
        self.ty_start(f.ty, off - f.gc).map(|n| f.nat + n)
    }

    fn ty_start(&self, ty: &'static Ty, rel: u32) -> Option<usize> {
        if rel == 0 {
            return Some(0);
        }
        match ty.kind {
            Kind::Rec(r) => self.field_start(r, rel),
            Kind::Arr(e, _) => {
                let g = e.gc.max(1);
                self.ty_start(e, rel % g).map(|n| (rel / g) as usize * e.nat + n)
            }
            _ => None,
        }
    }

    /// Native location of GC byte `off` of record `rec`.
    pub fn locate(&self, rec: &str, off: u32) -> Loc {
        self.locate_at(rec, off, None)
    }

    /// As [`Layouts::locate`], with the native object at `obj` (its first byte) when the caller has one: a tagged
    /// union inside it (see [`TAGGED_UNIONS`]) then resolves to the member its owner's tag names, instead of the
    /// first member.
    pub fn locate_at(&self, rec: &str, off: u32, obj: Option<*const u8>) -> Loc {
        let Some(&(nsz, fields)) = self.by_name.get(rec) else { return Loc::Mismatch };
        if let Some(wf) = self.word_field {
            if let Some(f) = fields.iter().find(|f| off >= f.gc && off < f.gc + f.ty.gc && matches!(f.ty.kind, Kind::Arr(..))) {
                if wf(rec, f.gc, off) {
                    let o = (off - f.gc) as usize;
                    return Loc::Byte(f.nat + (o & !3) + 3 - (o & 3));
                }
            }
        }
        if let Some(rf) = self.raw_field {
            if let Some(f) = fields.iter().find(|f| off >= f.gc && off < f.gc + f.ty.gc && matches!(f.ty.kind, Kind::Scalar)) {
                if rf(rec, f.gc) {
                    return Loc::Byte(f.nat + (off - f.gc) as usize);
                }
            }
        }
        // The per-character variable unions: their meaning is the owner's (an m-ex fighter's own layout), so they
        // are kept as native little-endian 32-bit words. A guest float or int there reads back as stored, and a native
        // function the guest hands a pointer into one (a Vec3 velocity in fp->mv) sees native floats.
        // The host may name the member (the DOL referee: the fighter's own kind's FighterVars, the common or the kind's
        // MotionVars by the current motion state): where that member has a pointer, it maps as a pointer (Samus's
        // x223C). Every other byte stays on the word mapping: a state union's default member lays out other fields
        // (a byte where the live state keeps a float), and the scalar words read back right either way.
        if WORD_UNIONS.contains(&rec) {
            if let Some(m) = obj.and_then(|o| self.union_pick.and_then(|f| f(rec, off, o))) {
                if let Some(f) = fields.iter().find(|f| off >= f.gc && off < f.gc + f.ty.gc.max(1) && matches!(f.ty.kind, Kind::Rec(r) if r == m)) {
                    let l = self.ty_locate(f.ty, off - f.gc, f.nat, obj);
                    // a kind's own vars lay out natively after their pointers (8 bytes each), so every field goes
                    // through the member (Popo's mv: retail stored at mv+0x14 what the word mapping put at +0x18)
                    // ftCommon's members too when the host names the member as well (the DOL referee: the member
                    // the running function's accesses name, referee_mv_views.rs); its default member is not the
                    // live state's, so without a name the scalar words stay on the word mapping
                    // SAFETY: `obj` is the union's native address (locate_at's contract); f.nat is inside it.
                    let named = obj.is_some_and(|o| self.union_pick.and_then(|p| p(m, off - f.gc, unsafe { o.add(f.nat) })).is_some_and(|m2| self.covers(m, off - f.gc, m2)));
                    if matches!(l, Loc::Ptr(..)) || ((m != "ftCommon_MotionVars" || named) && matches!(l, Loc::Byte(_) | Loc::Bool(_))) {
                        return l;
                    }
                }
                // ftCommon_MotionVars_damage.x18..x1B (u8s), stored by ftCo_8008EC90's tree: the access size names the
                // field (a u8 at GC byte k is native byte k; a u16's GC bytes swap)
                match self.access.get() {
                    1 => return if (off as usize) < nsz { Loc::Byte(off as usize) } else { Loc::Pad },
                    2 => {
                        let b = (off & !1) as usize + 1 - (off & 1) as usize;
                        return if b < nsz { Loc::Byte(b) } else { Loc::Pad };
                    }
                    _ => {}
                }
            }
            let w = (off & !3) as usize + 3 - (off & 3) as usize;
            return if w < nsz { Loc::Byte(w) } else { Loc::Pad };
        }
        // Unions whose native code works through a bitfield-byte member (kept in GC byte order) while the generated
        // layout lists only the scalar member (native little-endian): byte k is native byte k. Fighter_x2210:
        // ftAction_80071974 sets x0.throw_flags_b0 (native byte 0), and through the u32 a guest read of GC byte 0 hit
        // native byte 3, so Liu Kang's SpecialN accessory callback never saw the flag and spawned no item.
        // The CommandInfo loop / subroutine stack `event_return[k]` (lbcommand.rs `er`): GC slot k at 0x10 + 4k is
        // native u32 word k from `event_return`, through loop_count_dup / unk_x18 (5 slots in the record). A
        // ColorOverlay runs as a CommandInfo (lb_80014258 -> Command_Execute), so its words 0x10..0x27 (x10_ptr2,
        // x14, x18_alloc, x1c, x20, x24: slots 0..5) are slots too. A slot holds a 32-bit cursor or count, so the
        // guest's word maps as a little-endian word (a cursor is a raw archive address: raw_pointee).
        let slots = match rec {
            "CommandInfo" => Some((CI_SLOT0, 0x24)),
            "ColorOverlay" => Some((CO_SLOT0, 0x28)),
            _ => None,
        };
        if let Some((base, end)) = slots {
            if (0x10..end).contains(&off) {
                let w = base + (off as usize - 0x10) / 4 * 4 + 3 - (off & 3) as usize;
                return if w < nsz { Loc::Byte(w) } else { Loc::Pad };
            }
        }
        if BYTE_UNIONS.contains(&rec) {
            return if (off as usize) < nsz { Loc::Byte(off as usize) } else { Loc::Pad };
        }
        if self.word_record.is_some_and(|f| f(rec)) && obj.and_then(|o| self.union_pick.and_then(|f| f(rec, off, o))).is_none() {
            let w = (off & !3) as usize + 3 - (off & 3) as usize;
            return if w < nsz { Loc::Byte(w) } else { Loc::Pad };
        }
        // a tagged union: the member the owner's tag names (`obj` is the union's own native address here; the tag
        // sits in the owner record, `tag_back` bytes before it natively)
        let mut pick = 0usize;
        if let Some(o) = obj {
            let m = self.union_pick.and_then(|f| f(rec, off, o)).or_else(|| {
                let t = TAGGED_UNIONS.iter().find(|t| t.0 == rec)?;
                // SAFETY: `obj` points at a live native `rec` inside its owner (locate_at's contract).
                (t.2)(unsafe { (o.sub(t.1) as *const i32).read_unaligned() })
            });
            // a named member that does not reach `off` (ftCommon_MotionVars_damage is 0x1C bytes) names nothing here
            // (a pointer member is named by its pointee: HSD_RObj_u's jobj as "HSD_JObj")
            let named = m.and_then(|m| fields.iter().filter(|f| off >= f.gc && off < f.gc + f.ty.gc.max(1)).position(|f| matches!(f.ty.kind, Kind::Rec(r) | Kind::PtrTo(r) if r == m)));
            if let Some(i) = named {
                pick = i;
            } else if self.union_pick.is_some() {
                // A union the host cannot name (a kind's per-state MotionVars, ftCaptain_MotionVars: specials.grav,
                // a float, then specialhi.x0 / bitfield byte x2): the first member whose leaf at `off` is as wide as
                // the guest's access. The native code accesses the field with the same width, so a byte store maps
                // to the byte member (ftCa_SpecialHi's x2_b1 = GC 0x40 of byte 2), not to a slice of the first
                // member's little-endian float (notes/referee.md 10.6). Only for a host with a pick (the DOL
                // referee); the m-ex guest keeps the first member.
                let n = self.access.get();
                if n != 0 {
                    if let Some(i) = fields.iter().filter(|f| off >= f.gc && off < f.gc + f.ty.gc.max(1)).position(|f| self.leaf_gc(f.ty, off - f.gc) == Some(n)) {
                        pick = i;
                    }
                }
            }
        }
        match fields.iter().filter(|f| off >= f.gc && off < f.gc + f.ty.gc.max(1)).nth(pick) {
            Some(f) => self.ty_locate(f.ty, off - f.gc, f.nat, obj),
            None => Loc::Pad,
        }
    }

    /// Whether union `rec`'s member of record `member` covers GC byte `off`.
    fn covers(&self, rec: &str, off: u32, member: &str) -> bool {
        self.by_name.get(rec).is_some_and(|&(_, fields)| fields.iter().any(|f| off >= f.gc && off < f.gc + f.ty.gc.max(1) && matches!(f.ty.kind, Kind::Rec(r) if r == member)))
    }

    /// GC width of the scalar leaf at GC byte `rel` of `ty` (the first member of a nested union).
    fn leaf_gc(&self, ty: &'static Ty, rel: u32) -> Option<u32> {
        match ty.kind {
            Kind::Scalar | Kind::Bool | Kind::Ptr | Kind::PtrTo(_) => Some(ty.gc),
            Kind::Arr(e, _) => self.leaf_gc(e, rel % e.gc.max(1)),
            Kind::Rec(r) => {
                let &(_, fields) = self.by_name.get(r)?;
                let f = fields.iter().find(|f| rel >= f.gc && rel < f.gc + f.ty.gc.max(1))?;
                self.leaf_gc(f.ty, rel - f.gc)
            }
        }
    }

    fn ty_locate(&self, ty: &'static Ty, rel: u32, nat: usize, obj: Option<*const u8>) -> Loc {
        match ty.kind {
            Kind::Scalar if ty.gc as usize == ty.nat => Loc::Byte(nat + (ty.nat - 1 - rel as usize)),
            // a GC 32-bit integer the port widened to 64 bits (size_t -> usize: Pokemon Stadium's file size xC8, which
            // Slippi's StadiumFileLoad stores; notes/slippi-codes.md 7.7): the native low word, while the high word is
            // zero (a value that fits the GC field); otherwise not rewritable
            // SAFETY: `nat` is inside the native object `obj` starts (locate_at's contract).
            Kind::Scalar if self.widen_usize && ty.gc == 4 && ty.nat == 8 && obj.is_some_and(|o| unsafe { (o.add(nat + 4) as *const u32).read_unaligned() } == 0) => Loc::Byte(nat + 3 - rel as usize),
            Kind::Scalar => Loc::Mismatch,
            Kind::Bool => Loc::Bool(nat),
            Kind::Ptr => Loc::Ptr(nat, rel, None),
            Kind::PtrTo(r) if r.ends_with('*') && !self.ptr_tables => Loc::Pad,
            Kind::PtrTo(r) => Loc::Ptr(nat, rel, Some(r)),
            // SAFETY: `nat` is inside the native object `obj` starts (locate_at's contract).
            Kind::Rec(r) => match self.locate_at(r, rel, obj.map(|o| unsafe { o.add(nat) })) {
                Loc::Byte(b) => Loc::Byte(nat + b),
                Loc::Bool(b) => Loc::Bool(nat + b),
                Loc::Ptr(b, k, p) => Loc::Ptr(nat + b, k, p),
                l => l,
            },
            Kind::Arr(e, _) => {
                let i = (rel / e.gc.max(1)) as usize;
                self.ty_locate(e, rel % e.gc.max(1), nat + i * e.nat, obj)
            }
        }
    }
}

pub enum Backing {
    /// Plain guest bytes (big-endian values).
    Bytes(Vec<u8>),
    /// A native struct of GC record `rec`; `shadow` holds the GC bytes of its padding.
    Native { rec: &'static str, ptr: *mut u8, shadow: Vec<u8> },
    /// Plain guest bytes (big-endian values) the host owns at `ptr` (a buffer of the game heap the
    /// guest keeps its own data in, e.g. Fighter.dat_attrs_backup, so a rollback restores it).
    Raw { ptr: *mut u8 },
    /// As `Raw`, but the host keeps the bytes as native (little-endian) 32-bit words: guest byte `o` is native byte
    /// `o ^ 3`. A buffer both the guest and native code read as words of attributes (Fighter.dat_attrs_backup: an
    /// m-ex onLoad copies its attributes in big-endian, and the clone base's native specials read them as f32).
    Words { ptr: *mut u8 },
    /// As `Words`, for native (little-endian) 16-bit words: guest byte `o` is native byte `o ^ 1` (an `s16` static).
    Halves { ptr: *mut u8 },
}

pub struct Region {
    pub base: u32,
    pub size: u32,
    pub backing: Backing,
}

/// One rewritten access, for traces and tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rewrite {
    pub rec: &'static str,
    pub gc_off: u32,
    pub size: u32,
    pub store: bool,
    pub ea: u32,
}

/// Where auto-registered native objects get their guest addresses.
const AUTO_BASE: u32 = 0x9000_0000;
/// Elements of an auto-registered object's array the guest may reach.
const ARRAY_REACH: u32 = 64;
/// Most entries a native pointer table is read for (they end with a null entry).
const MAX_PTR_TABLE: usize = 1024;

/// Records a Gecko list allocates bigger than the GC struct: (record, allocated size). The bytes past the struct are
/// plain guest scratch (zero at each check, not compared: no native counterpart). Slippi's Recording/ExtendPlayerBlock
/// allocates the Fighter as PlayerBlockSize 0x2600 (Recording.s) and keeps LCancelStatus at +0x25FF:
/// ResetLCancelStatus (C2 8006C324, in Fighter_procMap) and GetLCancelStatus store it, SendGamePostFrame reads it.
/// Without the tail, fp+0x25FF fell in "element 1" of the Fighter's guest array span (base + 0x23EC + 0x213), so the
/// store registered native memory past the Fighter as a second Fighter and wrote its co_attrs byte 0x213
/// (Fighter_procMap "Fighter+0x210: retail [3:00]", notes/referee.md 10.11).
const GUEST_TAILS: &[(&str, u32)] = &[("Fighter", 0x2600)];

/// The guest address span an auto-registered object of GC size `size` reserves for its array: ARRAY_REACH elements,
/// and at least 0x4000 bytes (Dedede's fp->parts has more than 64 FighterBones: bone 65 read the next object's
/// region, a JObj's class_info, and lb_8000B1CC faulted on it; Diddy's Fighter_TaroStateChange reads row 275 of
/// fp->x1C's common MotionState table, 0x2260 bytes in).
/// Guest addresses a raw_pointee buffer may map at (its own address): above MEM1, below the auto-registered objects
/// and the DOL referee's key-data window (0x8600_0000).
pub const RAW_IDENTITY: (u32, u32) = (0x8180_0000, 0x8600_0000);
/// The lower identity window: inside MEM1's guest range, above the DOL image (it ends below 0x8050_0000) and below the
/// Gecko code area (gecko.rs AREA_BASE 0x8160_0000) and the DOL referee's stack (0x8170_0000). The host's low arena
/// starts at 0x8100_0000 (lowmem.rs), so the archives loaded first (the fighters' Pl*.dat: their action scripts, which
/// ftAction_* / Command_* walk through CommandInfo.u) sit here; without it those cursors had no guest address.
pub const RAW_IDENTITY_LOW: (u32, u32) = (0x8100_0000, 0x8160_0000);

/// Scalar pointees the native layouts type (build.rs `SCALAR_POINTEES`): a byte / word pointer field is
/// `Kind::PtrTo("u8")` etc., not `Kind::Ptr`, so a host can tell it from a pointer table. Without a layout it behaves
/// as an untyped pointer everywhere (handle_for, store), except that the host's raw_pointee is asked.
pub const SCALAR_POINTEES: [&str; 6] = ["u8", "i8", "s8", "c_char", "u32", "i32"];

/// Whether [b, e) fits one identity window.
fn raw_identity_ok(b: u64, e: u64) -> bool {
    [RAW_IDENTITY, RAW_IDENTITY_LOW].iter().any(|w| b >= w.0 as u64 && e <= w.1 as u64)
}

fn reach(size: u32) -> u32 {
    (size.max(0x10) * ARRAY_REACH).max(0x4000)
}

pub struct GuestSpace {
    pub layouts: Layouts,
    pub regions: Vec<Region>,
    /// Next guest address handed to an auto-registered native object.
    next: u32,
    pub trace: Option<Vec<Rewrite>>,
    /// Guest-only values of native pointer fields, by (region base, GC offset): what the guest
    /// reads there instead of a handle for the native pointer, which stays as it is. For an
    /// object the host keeps outside the native struct (the native match leaves `Fighter.ft_data`
    /// null and reads the fighter's ftData from its DAT bytes, so the guest gets those bytes'
    /// guest address). A guest store to the field drops the override.
    pub ptr_override: HashMap<(u32, u32), u32>,
    /// Guest code addresses as native function pointers (an executing host's trampolines): a
    /// guest store of a code address into a pointer field stores what this gives, and a load of
    /// such a native pointer gives the guest address back (`fn_guest`).
    pub fn_native: Option<fn(u32) -> Option<usize>>,
    /// The record an untyped (`void*`) pointer field holds, when the host can tell (`HSD_GObj.user_data` by the
    /// gobj's class, `HSD_GObj.hsd_obj` a joint): (owner record, GC offset, owner object, the pointer).
    pub void_pointee: Option<fn(&'static str, u32, *mut u8, usize) -> Option<&'static str>>,
    pub fn_guest: Option<fn(usize) -> Option<u32>>,
    /// Can the host read `len` bytes at a native pointer? Checked before a pointer loaded from a native field is
    /// registered as an object (`handle_for`): a stale or wrongly typed field (a union member read under the wrong
    /// tag) then faults the guest instead of the host. None: every such pointer is trusted.
    pub readable: Option<fn(usize, usize) -> bool>,
    /// A guest address stored into a typed pointer field that names no native object of that record (inside another
    /// object: Tails' `gen->userfunc = &fp->fv + 0x64`, guest hook words a `_PSUserFunc` is made of): the native object
    /// the host stands in for it, as (space, guest address, pointee record).
    pub ptr_native: Option<fn(&GuestSpace, u32, &'static str) -> Option<usize>>,
    /// Pointees the host keeps as GC-order bytes in a low (32-bit) buffer, not as a native record (the DOL referee:
    /// a colour-overlay script, `ColorOverlay_x8_t`, inside its archive image): (pointee record, native pointer) ->
    /// the buffer's (start, length). The buffer maps as raw bytes at its own address, so a script cursor the guest
    /// advances is the native pointer it stands for.
    pub raw_pointee: Option<fn(&str, usize) -> Option<(usize, usize)>>,
    /// Guest spans of native arrays registered with [`Self::add_native_array`] (by base), in place of the
    /// ARRAY_REACH default: groundCollVtx has more than 64 vertices.
    spans: HashMap<u32, u32>,
    /// Native objects the space made itself (`materialize`).
    owned: Vec<Box<[u64]>>,
    /// Undo journal (the DOL referee's native-records mode): every host byte a store changes, (native address, the
    /// byte before, guest address), in store order. None (the default): stores are not journaled.
    pub journal: Option<Vec<(usize, u8, u32)>>,
    /// Stores that landed in a native region's padding shadow (no native byte): counted, not journaled.
    pub pad_stores: u32,
    /// Guest tables made for native pointer tables (`Kind::PtrTo("T*")`, Layouts::ptr_tables): native table -> its
    /// guest copy's base (big-endian words, each the handle of the native entry, then the null word).
    tables: HashMap<usize, u32>,
    /// Zero bytes stored into a pointer field one at a time (memzero's `stb` loop over a record: CustomZeroBuffer's
    /// Zero_AreaLength, notes/slippi-codes.md 7.7), by (region base, the field's GC offset): the bytes zeroed so far.
    /// When all four are, the native pointer becomes null; a non-zero sub-word store still faults.
    /// Only with `zero_ptr_bytes` (the DOL referee; off for m-ex mods, `mex_guest`).
    ptr_zero: HashMap<(u32, u32), u8>,
    /// The DOL referee only: accept zero bytes stored one at a time into a pointer field (`ptr_zero`). Off, such a
    /// store faults as before.
    pub zero_ptr_bytes: bool,
    /// Guest ranges whose bytes are never made into a native record (`materialize`): a pointer stored from there into
    /// a typed field names the bytes themselves (the DOL referee's stand-in scratch objects, paired with the engine's
    /// objects by the checker; notes/slippi-codes.md 7.7).
    pub no_materialize: Vec<(u32, u32)>,
}

impl GuestSpace {
    pub fn new() -> GuestSpace {
        GuestSpace { layouts: Layouts::new(), regions: vec![], next: AUTO_BASE, trace: None, ptr_override: HashMap::new(), fn_native: None, fn_guest: None, readable: None, void_pointee: None, ptr_native: None, raw_pointee: None, spans: HashMap::new(), owned: Vec::new(), journal: None, pad_stores: 0, ptr_zero: HashMap::new(), zero_ptr_bytes: false, no_materialize: Vec::new(), tables: HashMap::new() }
    }

    /// Drop every region and override (the hooks and the layouts stay): a fresh space for the next run.
    pub fn clear(&mut self) {
        self.regions.clear();
        self.ptr_override.clear();
        self.ptr_zero.clear();
        self.spans.clear();
        self.next = AUTO_BASE;
        self.owned.clear();
        self.journal = None;
        self.pad_stores = 0;
        self.tables.clear();
    }

    /// Is `ea..ea+n` inside a registered region (no auto-registration)?
    pub fn covers(&self, ea: u32, n: u32) -> bool {
        self.find(ea, n).is_ok()
    }

    /// Journal `n` host bytes at `p` (guest address `ea`) before a store changes them.
    fn note(&mut self, p: *const u8, n: usize, ea: u32) {
        if let Some(j) = &mut self.journal {
            for k in 0..n {
                // SAFETY: the caller is about to write these bytes (a live host object or buffer).
                j.push((p as usize + k, unsafe { *p.add(k) }, ea.wrapping_add(k as u32)));
            }
        }
    }

    /// Plain guest memory at `base` (code, stack, mod data).
    pub fn add_bytes(&mut self, base: u32, bytes: Vec<u8>) {
        let size = bytes.len() as u32;
        self.regions.push(Region { base, size, backing: Backing::Bytes(bytes) });
    }

    /// Give the native object at `ptr` (a `rec` as melee_types defines it) the guest address
    /// `base`, or a fresh one when `base` is None. Returns the guest address.
    ///
    /// # Safety
    /// `ptr` must point to a live, writable native `rec` for as long as the space is used, and
    /// every pointer field reachable from it that the guest follows must be valid or null.
    pub unsafe fn add_native(&mut self, base: Option<u32>, rec: &'static str, ptr: *mut u8) -> Result<u32, String> {
        let size = self.layouts.gc_size(rec).ok_or_else(|| format!("no GC record {rec}"))?;
        if !self.layouts.has(rec) {
            return Err(format!("no native layout for {rec}"));
        }
        let base = base.unwrap_or_else(|| {
            let b = self.next;
            // room for ARRAY_REACH elements: a pointer the guest indexes (fp->x5E8 parts, hurtboxes) reaches the
            // next ones through `extend`
            self.next = self.next.wrapping_add((reach(size) + 0x1F) & !0xF);
            b
        });
        self.regions.push(Region { base, size, backing: Backing::Native { rec, ptr, shadow: vec![0; size as usize] } });
        if let Some(&(_, end)) = GUEST_TAILS.iter().find(|t| t.0 == rec) {
            if end > size {
                self.regions.push(Region { base: base + size, size: end - size, backing: Backing::Bytes(vec![0; (end - size) as usize]) });
            }
        }
        Ok(base)
    }

    /// A native array of `count` `rec`s at `ptr`: element 0 registered, the guest span sized for all of them (the
    /// others register as the guest reaches them, at base + k * GC size).
    ///
    /// # Safety
    /// As `add_native`, for every element.
    pub unsafe fn add_native_array(&mut self, rec: &'static str, ptr: *mut u8, count: u32) -> Result<u32, String> {
        let size = self.layouts.gc_size(rec).ok_or_else(|| format!("no GC record {rec}"))?;
        let span = reach(size).max(size.saturating_mul(count));
        let b = self.next;
        self.next = self.next.wrapping_add((span + 0x1F) & !0xF);
        self.spans.insert(b, span);
        self.add_native(Some(b), rec, ptr)
    }

    /// Plain guest bytes the host owns: `len` bytes at native `ptr`, at guest address `base`.
    ///
    /// # Safety
    /// `ptr..ptr+len` must stay valid and writable for as long as the space is used.
    pub unsafe fn add_raw(&mut self, base: u32, ptr: *mut u8, len: u32) {
        self.regions.push(Region { base, size: len, backing: Backing::Raw { ptr } });
    }

    /// As [`add_raw`](Self::add_raw), the bytes kept as native 32-bit words (`Backing::Words`).
    ///
    /// # Safety
    /// As `add_raw`; `len` a multiple of 4.
    pub unsafe fn add_words(&mut self, base: u32, ptr: *mut u8, len: u32) {
        self.regions.push(Region { base, size: len, backing: Backing::Words { ptr } });
    }

    /// As [`GuestSpace::add_words`], for native 16-bit words (`len` bytes, even).
    ///
    /// # Safety
    /// As add_words.
    pub unsafe fn add_halves(&mut self, base: u32, ptr: *mut u8, len: u32) {
        self.regions.push(Region { base, size: len, backing: Backing::Halves { ptr } });
    }

    /// Drop every region registered for the native object at `ptr` (it is about to be freed).
    pub fn forget_native(&mut self, ptr: *mut u8) {
        let gone: Vec<u32> = self.regions.iter().filter(|r| matches!(r.backing, Backing::Native { ptr: q, .. } if q == ptr)).map(|r| r.base).collect();
        self.regions.retain(|r| !matches!(r.backing, Backing::Native { ptr: q, .. } if q == ptr));
        self.ptr_override.retain(|k, _| !gone.contains(&k.0));
        self.ptr_zero.retain(|k, _| !gone.contains(&k.0));
    }

    /// For diagnostics: the record and GC offset of guest address `h` inside a registered native object.
    pub fn describe(&self, h: u32) -> Option<(&'static str, u32)> {
        let r = self.regions.iter().rev().filter(|r| h >= r.base && h < r.base + reach(r.size)).max_by_key(|r| r.base)?;
        match &r.backing {
            Backing::Native { rec, .. } => Some((rec, h - r.base)),
            _ => None,
        }
    }

    /// For diagnostics: every registered native object whose reserved span holds `h` (base, GC size, record).
    pub fn regions_at(&self, h: u32) -> Vec<(u32, u32, &'static str)> {
        self.regions
            .iter()
            .filter_map(|r| match &r.backing {
                Backing::Native { rec, .. } if h >= r.base && h < r.base + reach(r.size) => Some((r.base, r.size, *rec)),
                _ => None,
            })
            .collect()
    }

    /// The guest address of a registered native object (None: not registered).
    pub fn handle_of(&self, ptr: *mut u8) -> Option<u32> {
        self.regions.iter().find(|r| matches!(r.backing, Backing::Native { ptr: q, .. } if q == ptr)).map(|r| r.base)
    }

    /// The guest handle for native pointer `p` (registering a region for a pointer to a known
    /// record `pointee` on the way); see [`Self::native`] for the inverse.
    pub fn handle(&mut self, p: usize, pointee: Option<&'static str>) -> Result<u32, Fault> {
        self.handle_for(p, pointee)
    }

    /// The native address guest address `h` stands for: a registered object's pointer, or the
    /// host byte inside a bytes region.
    pub fn native(&self, h: u32) -> Option<usize> {
        self.native_of(h)
    }

    /// The native address of guest address `h` inside a registered native object (a field or element that starts
    /// there), None when `h` is not inside one or not at a field start.
    pub fn interior(&self, h: u32) -> Option<usize> {
        let r = self.regions.iter().find(|r| h >= r.base && h < r.base + r.size)?;
        match &r.backing {
            Backing::Native { rec, ptr, .. } => self.layouts.field_start(rec, h - r.base).map(|n| *ptr as usize + n),
            _ => None,
        }
    }

    pub fn bytes(&self, base: u32) -> Option<&[u8]> {
        self.regions.iter().find(|r| r.base == base).and_then(|r| match &r.backing {
            Backing::Bytes(b) => Some(&b[..]),
            _ => None,
        })
    }

    /// `find`, registering the element of an auto-registered native object's array that `ea` falls in (the guest
    /// indexes past the first element of what a pointer field points to).
    fn find_mut(&mut self, ea: u32, n: u32) -> Result<usize, Fault> {
        if let Ok(i) = self.find(ea, n) {
            return Ok(i);
        }
        // the object whose span holds `ea` nearest below it: an element region the guest reached earlier reserves a
        // span too, which can run over the next object (Tails' costume list element 39 over the costume array)
        let hit = self
            .regions
            .iter()
            .filter_map(|r| match &r.backing {
                Backing::Native { rec, ptr, .. } if r.base >= AUTO_BASE && ea >= r.base && ea < r.base + self.spans.get(&r.base).copied().unwrap_or_else(|| reach(r.size)) => Some((r.base, r.size, *rec, *ptr)),
                _ => None,
            })
            .max_by_key(|h| h.0);
        let Some((base, gs, rec, ptr)) = hit else { return Err(Fault::Mem(ea)) };
        let k = (ea - base) / gs.max(1);
        let ns = self.layouts.native_size(rec).ok_or(Fault::Mem(ea))?;
        // SAFETY: add_native's contract, extended to the array the guest walks (as the C would read it).
        unsafe { self.add_native(Some(base + k * gs), rec, ptr.add(k as usize * ns)) }.map_err(|_| Fault::Mem(ea))?;
        self.find(ea, n)
    }

    fn find(&self, ea: u32, n: u32) -> Result<usize, Fault> {
        self.regions
            .iter()
            .position(|r| ea >= r.base && ea as u64 + n as u64 <= r.base as u64 + r.size as u64)
            .ok_or(Fault::Mem(ea))
    }

    /// The guest handle for a native pointer read out of a field (null -> 0).
    fn handle_for(&mut self, p: usize, pointee: Option<&'static str>) -> Result<u32, Fault> {
        if p == 0 {
            return Ok(0);
        }
        if let Some(g) = self.fn_guest.and_then(|f| f(p)) {
            return Ok(g);
        }
        if let Some((s, l)) = pointee.zip(self.raw_pointee).and_then(|(r, f)| f(r, p)) {
            let (b, e) = (s as u64, s as u64 + l as u64);
            if raw_identity_ok(b, e) {
                // a raw mapping already at this base that ends before the buffer (an earlier, shorter image at the same
                // address: a re-parsed archive keeps its old image alive) grows to the buffer, unless that would run
                // into another region; otherwise a pointer past its end had no guest bytes (`fobj->ad + 1` faulted in
                // HSD_FObjInterpretAnim under Fighter_procAnim)
                let short = self.regions.iter().position(|r| r.base == s as u32 && matches!(r.backing, Backing::Raw { ptr } if ptr as usize == s) && (r.size as u64) < l as u64);
                if let Some(i) = short {
                    let old_end = self.regions[i].base as u64 + self.regions[i].size as u64;
                    if !self.regions.iter().enumerate().any(|(k, r)| k != i && (r.base as u64) < e && r.base as u64 + r.size as u64 > old_end) {
                        self.regions[i].size = l as u32;
                    }
                }
                if !self.regions.iter().any(|r| r.base == s as u32) {
                    if self.regions.iter().any(|r| (r.base as u64) < e && r.base as u64 + r.size as u64 > b) {
                        return Err(Fault::Mem(0));
                    }
                    // SAFETY: the host's raw_pointee contract: [s, s + l) is a live buffer of GC-order bytes.
                    unsafe { self.add_raw(s as u32, s as *mut u8, l as u32) };
                }
                return Ok(p as u32);
            }
        }
        // a native object registered as the record the caller names: the same address can stand for another record
        // (a freed object's memory reused for another type, a record at offset 0 of another), whose layout would
        // translate the guest's field offsets wrongly
        if let Some(want) = pointee.filter(|r| self.layouts.has(r)) {
            if let Some(r) = self.regions.iter().find(|r| matches!(&r.backing, Backing::Native { ptr, rec, .. } if *ptr as usize == p && *rec == want)) {
                return Ok(r.base);
            }
            if self.regions.iter().any(|r| matches!(&r.backing, Backing::Native { ptr, .. } if *ptr as usize == p)) {
                if !self.native_readable(want, p) {
                    return Err(Fault::Mem(0));
                }
                // SAFETY: GuestSpace::add_native's contract: pointers reachable from a registered object are valid.
                return unsafe { self.add_native(None, want, p as *mut u8) }.map_err(|_| Fault::Mem(0));
            }
        }
        // a pointer table (`T**`, null-terminated natively: GcDecoder::ptr_table / ptr_table_arrays): a guest table of
        // the entries' handles, made once per space. Each entry registers as a T (an array of T for ptr_table_arrays:
        // the guest indexes past element 0 through find_mut's span)
        if let Some(elem) = pointee.and_then(|r| r.strip_suffix('*')).filter(|e| self.layouts.ptr_tables && self.layouts.has(e)) {
            if let Some(&b) = self.tables.get(&p) {
                return Ok(b);
            }
            let mut words = vec![];
            for k in 0..MAX_PTR_TABLE {
                // SAFETY: add_native's contract: a pointer field reachable from a registered object is valid; the
                // decoder's table ends with a null entry
                let e = unsafe { (p as *const usize).add(k).read_unaligned() };
                if e == 0 {
                    break;
                }
                words.push(self.handle_for(e, Some(elem))?);
            }
            words.push(0);
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
            let b = self.next;
            self.next = self.next.wrapping_add((bytes.len() as u32 + 0x1F) & !0xF);
            self.add_bytes(b, bytes);
            self.tables.insert(p, b);
            return Ok(b);
        }
        for r in &self.regions {
            match &r.backing {
                Backing::Native { ptr, .. } if *ptr as usize == p => return Ok(r.base),
                // A native pointer into a bytes region (a buffer the host handed a void* field,
                // e.g. Fighter.dat_attrs_backup) is that region's guest address.
                Backing::Bytes(b) if p >= b.as_ptr() as usize && p < b.as_ptr() as usize + b.len() => {
                    return Ok(r.base + (p - b.as_ptr() as usize) as u32);
                }
                Backing::Raw { ptr } | Backing::Words { ptr } | Backing::Halves { ptr } if p >= *ptr as usize && p < *ptr as usize + r.size as usize => {
                    return Ok(r.base + (p - *ptr as usize) as u32);
                }
                _ => {}
            }
        }
        // a byte pointer into a registered native object (the CPU's command cursor `fp->cpu.csP`, an s8* into
        // `fp->cpu.buffer`, which ACE's MexCPU_Process reads): the guest address of the GC offset that starts there
        if pointee.is_none_or(|r| r == "char" || SCALAR_POINTEES.contains(&r)) {
            for r in &self.regions {
                if let Backing::Native { rec, ptr, .. } = &r.backing {
                    let n = self.layouts.native_size(rec).unwrap_or(0);
                    if p > *ptr as usize && p < *ptr as usize + n {
                        let want = p - *ptr as usize;
                        if let Some(g) = (1..r.size).find(|&g| self.layouts.field_start(rec, g) == Some(want)) {
                            return Ok(r.base + g);
                        }
                    }
                }
            }
        }
        match pointee {
            // SAFETY: GuestSpace::add_native's contract: pointers reachable from a registered
            // object are valid.
            Some(rec) if self.layouts.has(rec) && self.native_readable(rec, p) => unsafe { self.add_native(None, rec, p as *mut u8) }.map_err(|_| Fault::Mem(0)),
            _ => Err(Fault::Mem(0)),
        }
    }

    /// The host's `readable` answer for a native `rec` at `p` (true without a host check).
    fn native_readable(&self, rec: &str, p: usize) -> bool {
        self.readable.is_none_or(|f| f(p, self.layouts.native_size(rec).unwrap_or(1).max(1)))
    }

    fn native_of(&self, h: u32) -> Option<usize> {
        if h == 0 {
            return Some(0);
        }
        if let Some(r) = self.regions.iter().find(|r| r.base == h) {
            if let Backing::Native { ptr, .. } = r.backing {
                return Some(ptr as usize);
            }
        }
        // a guest pointer table stands for its native table (a guest store of the handle back into a field)
        if let Some((&p, _)) = self.tables.iter().find(|(_, &b)| b == h) {
            return Some(p);
        }
        // A guest address inside a bytes region -> the native address of that byte (the Vec's
        // heap buffer; regions never resize).
        self.regions.iter().find(|r| h >= r.base && h < r.base + r.size).and_then(|r| match &r.backing {
            Backing::Bytes(b) => Some(b.as_ptr() as usize + (h - r.base) as usize),
            Backing::Raw { ptr } | Backing::Words { ptr } | Backing::Halves { ptr } => Some(*ptr as usize + (h - r.base) as usize),
            _ => None,
        })
    }

    fn load(&mut self, ea: u32, n: u32) -> Result<u64, Fault> {
        self.layouts.access.set(n);
        let i = self.find_mut(ea, n)?;
        let r = &self.regions[i];
        let o = ea - r.base;
        match &r.backing {
            Backing::Bytes(b) => Ok(b[o as usize..(o + n) as usize].iter().fold(0u64, |v, &x| v << 8 | x as u64)),
            // SAFETY: add_raw's contract.
            Backing::Raw { ptr } => Ok((0..n).fold(0u64, |v, k| v << 8 | unsafe { *ptr.add((o + k) as usize) } as u64)),
            // SAFETY: add_words' contract.
            Backing::Words { ptr } => Ok((0..n).fold(0u64, |v, k| v << 8 | unsafe { *ptr.add(((o + k) ^ 3) as usize) } as u64)),
            // SAFETY: add_halves' contract.
            Backing::Halves { ptr } => Ok((0..n).fold(0u64, |v, k| v << 8 | unsafe { *ptr.add(((o + k) ^ 1) as usize) } as u64)),
            Backing::Native { rec, ptr, shadow } => {
                let (rec, ptr) = (*rec, *ptr);
                if let Some(t) = &mut self.trace {
                    t.push(Rewrite { rec, gc_off: o, size: n, store: false, ea });
                }
                if let Loc::Ptr(nat, 0, pointee) = self.layouts.locate_at(rec, o, Some(ptr)) {
                    if n != 4 {
                        return Err(Fault::Mem(ea));
                    }
                    if let Some(&h) = self.ptr_override.get(&(r.base, o)) {
                        return Ok(h as u64);
                    }
                    // SAFETY: add_native's contract; nat is inside the native object.
                    let p = unsafe { (ptr.add(nat) as *const usize).read_unaligned() };
                    // the host's answer first: a void* field's pointee, or a union's member by its owner's tag
                    let pointee = self.void_pointee.and_then(|f| f(rec, o, ptr, p)).or(pointee);
                    return self.handle_for(p, pointee).map(|h| h as u64).map_err(|_| Fault::Mem(ea));
                }
                let mut v = 0u64;
                for k in 0..n {
                    let byte = match self.layouts.locate_at(rec, o + k, Some(ptr)) {
                        // SAFETY: as above.
                        Loc::Byte(b) => unsafe { *ptr.add(b) },
                        Loc::Bool(b) => unsafe { (*ptr.add(b) != 0) as u8 },
                        Loc::Pad => shadow[(o + k) as usize],
                        Loc::Ptr(..) | Loc::Mismatch => return Err(Fault::Mem(ea)),
                    };
                    v = v << 8 | byte as u64;
                }
                Ok(v)
            }
        }
    }

    /// Is guest address `h` plain guest bytes (no object registered there) that a typed pointer field can only hold
    /// as a native `rec`?
    fn materialize_ok(&self, h: u32, rec: &str) -> bool {
        if h == 0 || !self.layouts.has(rec) || self.layouts.gc_size(rec).is_none() || self.no_materialize.iter().any(|&(a, b)| h >= a && h < b) {
            return false;
        }
        // a raw_pointee buffer mapped at its own address: the guest address is the native pointer (native_of)
        if ((RAW_IDENTITY.0..RAW_IDENTITY.1).contains(&h) || (RAW_IDENTITY_LOW.0..RAW_IDENTITY_LOW.1).contains(&h)) && self.raw_pointee.and_then(|f| f(rec, h as usize)).is_some() {
            return false;
        }
        match self.find(h, 1) {
            Ok(i) => matches!(self.regions[i].backing, Backing::Bytes(_) | Backing::Raw { .. } | Backing::Words { .. } | Backing::Halves { .. }),
            Err(_) => false,
        }
    }

    /// A native `rec` made from the guest bytes at `h` (a record of the mod's own data, e.g. its ftData's attribute
    /// block, stored into a typed pointer field the native code follows): decoded through the layout tables, pointer
    /// words translated, and registered at `h` in front of the bytes, so the guest's later accesses there reach the
    /// same native object. The object lives as long as the space (`owned`).
    fn materialize(&mut self, h: u32, rec: &'static str) -> Option<usize> {
        let gs = self.layouts.gc_size(rec)?;
        let ns = self.layouts.native_size(rec)?;
        // a MotionState pointer names a table (the native code indexes rows by state): every whole row the guest
        // block holds. Meta Knight's onLoad copies the common table (341 rows) into its heap and installs the copy;
        // one decoded row left the native reading the rest as raw big-endian bytes (a jump through a flags word)
        let rows = if rec == "MotionState" {
            match self.find(h, 1) {
                Ok(i) => ((self.regions[i].base + self.regions[i].size - h) / gs).clamp(1, 4096),
                Err(_) => 1,
            }
        } else {
            1
        };
        let nsa = ns;
        let bytes: Vec<Option<u8>> = (0..gs * rows).map(|k| self.load(h + k, 1).ok().map(|v| v as u8)).collect();
        let mut buf = vec![0u64; (nsa * rows as usize).div_ceil(8).max(1)].into_boxed_slice();
        let ptr = buf.as_mut_ptr() as *mut u8;
        self.owned.push(buf);
        for r in (0..rows).rev() {
            // SAFETY: inside buf (rows * nsa bytes)
            let rp = unsafe { ptr.add(r as usize * nsa) };
            self.regions.insert(0, Region { base: h + r * gs, size: gs, backing: Backing::Native { rec, ptr: rp, shadow: vec![0; gs as usize] } });
        }
        for r in 0..rows {
            let hb = h + r * gs;
            let bo = (r * gs) as usize;
            let mut k = 0;
            while k < gs {
                match self.layouts.locate(rec, k) {
                    Loc::Ptr(_, 0, _) if k + 4 <= gs => {
                        let w = (0..4).fold(0u32, |a, j| a << 8 | bytes[bo + (k + j) as usize].unwrap_or(0) as u32);
                        let _ = self.store(hb + k, 4, w as u64);
                        k += 4;
                    }
                    _ => {
                        if let Some(b) = bytes[bo + k as usize] {
                            let _ = self.store(hb + k, 1, b as u64);
                        }
                        k += 1;
                    }
                }
            }
        }
        Some(ptr as usize)
    }

    fn store(&mut self, ea: u32, n: u32, v: u64) -> Result<(), Fault> {
        self.layouts.access.set(n);
        let i = self.find_mut(ea, n)?;
        let o = ea - self.regions[i].base;
        let halves = matches!(self.regions[i].backing, Backing::Halves { .. });
        let (rec, ptr) = match &mut self.regions[i].backing {
            Backing::Bytes(b) => {
                for k in 0..n {
                    b[(o + k) as usize] = (v >> (8 * (n - 1 - k))) as u8;
                }
                return Ok(());
            }
            Backing::Words { ptr } | Backing::Halves { ptr } => {
                let x = if halves { 1 } else { 3 };
                let ptr = *ptr;
                for k in 0..n {
                    let q = unsafe { ptr.add(((o + k) ^ x) as usize) };
                    self.note(q, 1, ea + k);
                    // SAFETY: add_words' contract.
                    unsafe { *q = (v >> (8 * (n - 1 - k))) as u8 };
                }
                return Ok(());
            }
            Backing::Raw { ptr } => {
                let ptr = *ptr;
                self.note(unsafe { ptr.add(o as usize) }, n as usize, ea);
                for k in 0..n {
                    // SAFETY: add_raw's contract.
                    unsafe { *ptr.add((o + k) as usize) = (v >> (8 * (n - 1 - k))) as u8 };
                }
                return Ok(());
            }
            Backing::Native { rec, ptr, .. } => (*rec, *ptr),
        };
        if let Some(t) = &mut self.trace {
            t.push(Rewrite { rec, gc_off: o, size: n, store: true, ea });
        }
        // zero bytes into one pointer field (memzero's byte loop): the field is null once all four are zero. Only in a
        // record the host registered at a fixed guest address (a sync region: the stage archive slots), never in an
        // auto-registered one: a memzero over a file buffer typed as a record (Stadium's xCC, an "HSD_MObj") would walk
        // array elements far past the native object
        if self.zero_ptr_bytes && v == 0 && n < 4 && self.regions[i].base < AUTO_BASE {
            if let Loc::Ptr(nat, k0, _) = self.layouts.locate_at(rec, o, Some(ptr)) {
                if k0 + n <= 4 && (1..n).all(|k| matches!(self.layouts.locate_at(rec, o + k, Some(ptr)), Loc::Ptr(b, _, _) if b == nat)) {
                    let base = self.regions[i].base;
                    let fo = o - k0;
                    let m = self.ptr_zero.entry((base, fo)).or_insert(0);
                    for k in k0..k0 + n {
                        *m |= 1 << k;
                    }
                    if *m == 0xF {
                        self.ptr_zero.remove(&(base, fo));
                        self.ptr_override.remove(&(base, fo));
                        self.note(unsafe { ptr.add(nat) }, core::mem::size_of::<usize>(), ea);
                        // SAFETY: add_native's contract.
                        unsafe { (ptr.add(nat) as *mut usize).write_unaligned(0) };
                    }
                    return Ok(());
                }
            }
        }
        if let Loc::Ptr(nat, 0, pointee) = self.layouts.locate_at(rec, o, Some(ptr)) {
            if n != 4 {
                return Err(Fault::Mem(ea));
            }
            // a MotionState / ItemStateTable the host owns (an m-ex fighter's MoveLogic rows or an article's state rows in its code blob) before the code
            // pointer path, which would make a call trampoline of a table address
            let host = match pointee {
                Some(r @ ("MotionState" | "ItemStateTable")) => self.ptr_native.and_then(|f| f(self, v as u32, r)),
                _ => None,
            };
            let p = match host.or_else(|| self.fn_native.and_then(|f| f(v as u32))) {
                Some(p) => p,
                None => match pointee {
                    Some(r) if self.materialize_ok(v as u32, r) => self.materialize(v as u32, r).ok_or(Fault::Mem(ea))?,
                    Some(r) => match self.native_of(v as u32) {
                        Some(p) => p,
                        // a byte pointer into a registered native object, as handle_for hands it out (the CPU's
                        // command cursors `fp->cpu.write_pos` / `csP`, s8* into `fp->cpu.buffer`: ftCo_800B463C
                        // stores write_pos + 1)
                        // (a word pointer typed by its scalar, as an untyped one: interior too)
                        None if r == "char" || SCALAR_POINTEES.contains(&r) => self.interior(v as u32).ok_or(Fault::Mem(ea))?,
                        None => self.ptr_native.and_then(|f| f(self, v as u32, r)).ok_or(Fault::Mem(ea))?,
                    },
                    None => self.native_of(v as u32).or_else(|| self.interior(v as u32)).ok_or(Fault::Mem(ea))?,
                },
            };
            let base = self.regions[i].base;
            self.ptr_override.remove(&(base, o));
            self.ptr_zero.remove(&(base, o));
            self.note(unsafe { ptr.add(nat) }, core::mem::size_of::<usize>(), ea);
            // SAFETY: add_native's contract.
            unsafe { (ptr.add(nat) as *mut usize).write_unaligned(p) };
            return Ok(());
        }
        // Check every byte first so a faulting store writes nothing.
        let locs: Vec<Loc> = (0..n).map(|k| self.layouts.locate_at(rec, o + k, Some(ptr))).collect();
        if locs.iter().any(|l| matches!(l, Loc::Ptr(..) | Loc::Mismatch)) {
            return Err(Fault::Mem(ea));
        }
        for (k, l) in locs.into_iter().enumerate() {
            let byte = (v >> (8 * (n as usize - 1 - k))) as u8;
            match l {
                // SAFETY: add_native's contract.
                Loc::Byte(b) => {
                    self.note(unsafe { ptr.add(b) }, 1, ea + k as u32);
                    unsafe { *ptr.add(b) = byte }
                }
                Loc::Bool(b) => {
                    self.note(unsafe { ptr.add(b) }, 1, ea + k as u32);
                    unsafe { *ptr.add(b) = (byte != 0) as u8 }
                }
                Loc::Pad => {
                    self.pad_stores += 1;
                    if let Backing::Native { shadow, .. } = &mut self.regions[i].backing {
                        shadow[o as usize + k] = byte;
                    }
                }
                _ => unreachable!(),
            }
        }
        Ok(())
    }
}

impl Default for GuestSpace {
    fn default() -> Self {
        Self::new()
    }
}

impl Mem for GuestSpace {
    fn ld8(&mut self, ea: u32) -> Result<u8, Fault> {
        self.load(ea, 1).map(|v| v as u8)
    }
    fn ld16(&mut self, ea: u32) -> Result<u16, Fault> {
        self.load(ea, 2).map(|v| v as u16)
    }
    fn ld32(&mut self, ea: u32) -> Result<u32, Fault> {
        self.load(ea, 4).map(|v| v as u32)
    }
    fn ld64(&mut self, ea: u32) -> Result<u64, Fault> {
        self.load(ea, 8)
    }
    fn st8(&mut self, ea: u32, v: u8) -> Result<(), Fault> {
        self.store(ea, 1, v as u64)
    }
    fn st16(&mut self, ea: u32, v: u16) -> Result<(), Fault> {
        self.store(ea, 2, v as u64)
    }
    fn st32(&mut self, ea: u32, v: u32) -> Result<(), Fault> {
        self.store(ea, 4, v as u64)
    }
    fn st64(&mut self, ea: u32, v: u64) -> Result<(), Fault> {
        self.store(ea, 8, v)
    }
}
