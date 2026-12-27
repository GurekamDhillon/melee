//! Decode GameCube (big-endian, 4-byte-pointer) bytes into native structs, driven by the same
//! generated layout tables as [`crate::gc::GcLayout`].
//!
//! Every generated record in `melee_types` implements [`GcDecode`] (field by field at its GC
//! offset: scalars byte-swapped, bitfield runs copied verbatim because the native storage keeps
//! GameCube byte order, nested records recursively) and [`GcPointee`] (how a relocated pointer
//! to it becomes a native pointer). The archive reader (`melee_runtime::dat`) owns the bytes and
//! the relocation set; this module is the type-directed half.
//!
//! Pointers: a GC pointer word is followed only if its offset is in the relocation set (that is
//! what makes it a pointer in an HSD archive). The target is decoded once per (offset, type) and
//! shared, so cycles and DAGs come out as the same native graph. Objects are filled from a work
//! queue, not by recursion, so long `next` chains do not grow the stack.
//!
//! Not decodable from the bytes alone, and so left zero and listed in the issues: `void*`
//! targets (no type), function pointers (always zero in data files), pointers that are non-zero
//! but not relocated. A union decodes as its first pointer member when its first word is in
//! the relocation table, else as its first pointer-free member (byte order is the same for any
//! same-size scalar member; a union whose live member differs in element size from the chosen
//! one may come out wrong). A pointer to the first element of an array decodes one element;
//! use [`GcDecoder::array`] when the count is known. `char*` targets decode as C strings.

use core::any::TypeId;
use core::ffi::c_void;
use std::collections::{HashMap, HashSet};

/// FxHash (rustc's multiply-rotate hash): the decoder's maps are keyed by small integers, and SipHash was a fifth of an
/// archive parse. Lookups only (no map is iterated for its order), so the hasher changes nothing decoded.
#[derive(Default, Clone, Copy)]
pub struct FxHasher(u64);
impl core::hash::Hasher for FxHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for c in bytes.chunks(8) {
            let mut w = [0u8; 8];
            w[..c.len()].copy_from_slice(c);
            self.write_u64(u64::from_le_bytes(w));
        }
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.write_u64(i as u64)
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.write_u64(i as u64)
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}
pub type FxBuild = core::hash::BuildHasherDefault<FxHasher>;
pub type FxMap<K, V> = HashMap<K, V, FxBuild>;
/// The relocation set a decoder checks pointer words against.
pub type RelocSet = HashSet<u32, FxBuild>;

/// A value that can be decoded from GameCube bytes.
pub trait GcDecode: Sized + 'static {
    /// Bytes this type occupies on the GameCube (its `sizeof` there).
    const GC_BYTES: u32;
    /// The all-zero value (null pointers, `None` function pointers).
    fn gc_zeroed() -> Self;
    /// Decode the value whose GameCube bytes start at data offset `at`.
    fn gc_decode(d: &mut GcDecoder<'_>, at: u32) -> Self;
}

/// What a relocated pointer to `Self` at data offset `target` decodes to.
pub trait GcPointee: 'static {
    fn gc_pointee(d: &mut GcDecoder<'_>, target: u32) -> *mut Self;
}

struct Pending {
    target: u32,
    dst: *mut u8,
    fill: unsafe fn(&mut GcDecoder<'_>, u32, *mut u8),
}

struct Owned {
    ptr: *mut u8,
    len: usize,
    free: unsafe fn(*mut u8, usize),
    ty: &'static str,
    bytes: usize,
}

/// The native objects decoded from one archive. Pointers inside them point into this arena, so
/// they are valid exactly as long as it lives.
pub struct GcArena {
    owned: Vec<Owned>,
}

impl GcArena {
    /// Diagnostics: native bytes by element type, largest first.
    pub fn bytes_by_type(&self) -> Vec<(&'static str, usize, usize)> {
        let mut m: HashMap<&'static str, (usize, usize)> = HashMap::new();
        for o in &self.owned {
            let e = m.entry(o.ty).or_default();
            e.0 += 1;
            e.1 += o.bytes;
        }
        let mut v: Vec<_> = m.into_iter().map(|(k, (n, b))| (k, n, b)).collect();
        v.sort_unstable_by(|a, b| b.2.cmp(&a.2));
        v
    }
    /// Number of separate allocations (objects, arrays, strings).
    /// The element type of the allocation at `p` (diagnostics).
    pub fn type_at(&self, p: usize) -> Option<&'static str> {
        self.owned.iter().find(|o| o.ptr as usize == p).map(|o| o.ty)
    }
    pub fn len(&self) -> usize {
        self.owned.len()
    }
    pub fn is_empty(&self) -> bool {
        self.owned.is_empty()
    }
    /// Test knob support (`MELEE_RECLAIM_POISON`): fill every object with `byte` and leak it, so a later read through a
    /// stale pointer into this image finds the pattern (a pointer field reads as a non-canonical address and faults at
    /// once, naming the holder) instead of memory the allocator has handed to someone else.
    pub fn poison_and_leak(mut self, byte: u8) -> Vec<(usize, usize, &'static str)> {
        let mut v = Vec::with_capacity(self.owned.len());
        for o in self.owned.drain(..) {
            // SAFETY: `bytes` is the size of the block `ptr` owns (see `object` / the slice decoders).
            unsafe { core::ptr::write_bytes(o.ptr, byte, o.bytes) };
            v.push((o.ptr as usize, o.bytes, o.ty));
        }
        v
    }
}

impl Drop for GcArena {
    fn drop(&mut self) {
        for o in self.owned.drain(..) {
            // SAFETY: each entry was produced by Box::into_raw with the matching `free`.
            unsafe { (o.free)(o.ptr, o.len) }
        }
    }
}

unsafe fn free_box<T>(p: *mut u8, _: usize) {
    // SAFETY: p came from Box::<T>::into_raw (see `object`).
    drop(unsafe { Box::from_raw(p as *mut T) });
}
unsafe fn free_slice<T>(p: *mut u8, n: usize) {
    // SAFETY: p came from Box::<[T]>::into_raw with length n.
    drop(unsafe { Box::from_raw(core::ptr::slice_from_raw_parts_mut(p as *mut T, n)) });
}
unsafe fn fill<T: GcDecode>(d: &mut GcDecoder<'_>, target: u32, dst: *mut u8) {
    d.cur = (core::any::type_name::<T>(), target);
    let v = T::gc_decode(d, target);
    // SAFETY: dst is the Box<T> that `object` allocated for this (target, T).
    unsafe { (dst as *mut T).write(v) }
}

/// Type-directed decoder over one archive's data block.
/// Records decoded per entry of a `T**` table of arrays whose length is not in the data.
/// (Target Test Ice Climbers' grAnime_801C7FF8(gobj, 69, ...) indexes joint 69 of a stage anim table: 64 cut it short.)
pub const MAX_TABLE_ARRAY: usize = 256;

/// Arrays of at least this many records go through [`GcDecoder::shared_array`] (counts read from the data: some are
/// garbage, e.g. `_HSD_TexAnim.n_tluttbl` ~ 47000 in itCo / GrGr, once 128 MB of overlapping copies per file).
const SHARED_MIN: usize = 1024;
/// Elements past the end of the data a shared array still covers (records past the end decode as zero, like a separate array's).
const SHARED_SLACK: usize = 65536;

/// Issues a decoder keeps (see [`GcDecoder::issue`]).
pub const MAX_ISSUES: usize = 256;

/// The allocation caps of one decode (hardening: a count read from a file, e.g. a `u32` record count set to
/// 0xFFFFFFFF, asked for 2 GB and 64 GB arrays). Counts the bytes do not bound are still honoured for retail garbage
/// (a spline's `numcv` read as ~95k records past the data, `n_tluttbl` ~47000): an array may run past the data block, but
/// no single array may take more than [`ARRAY_CAP_MIN`] + [`CAP_PER_DATA_BYTE`] x the data block's size in native bytes,
/// and all of one decode's arrays no more than [`TOTAL_CAP_MIN`] + [`CAP_PER_DATA_BYTE`] x that. Past a cap the decode
/// is marked failed ([`GcDecoder::failure`]; the archive host refuses the file): it follows no more pointers, and the
/// array is one record.
pub const ARRAY_CAP_MIN: usize = 32 << 20;
/// See [`ARRAY_CAP_MIN`].
pub const TOTAL_CAP_MIN: usize = 256 << 20;
/// See [`ARRAY_CAP_MIN`].
pub const CAP_PER_DATA_BYTE: usize = 32;
/// After a failure, arrays up to this many native bytes are still allocated whole (a custom decoder's fixed-size
/// tables, read right away); longer ones are one record.
const FAILED_ARRAY_MAX: usize = 2048;

/// [`GcDecoder::array`] takes [`GcDecoder::array_zero_tail`] for arrays this long (shorter ones: the plain loop).
const ZERO_TAIL_MIN: usize = 4096;
/// The zero-tail path on (default). Set once before any decode (an env read allocates: the asset service's init reads
/// `MELEE_DECODE_ZERO_TAIL` and stores it here).
pub static ZERO_TAIL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

fn reloc_bits(r: &RelocSet) -> Vec<u64> {
    let Some(&max) = r.iter().max() else { return Vec::new() };
    let mut v = vec![0u64; (max as usize >> 6) + 1];
    for &o in r {
        v[(o >> 6) as usize] |= 1 << (o & 63);
    }
    v
}

pub struct GcDecoder<'a> {
    /// Issues past [`MAX_ISSUES`] (counted, not kept).
    pub dropped_issues: u64,
    /// [`GcDecoder::shared_array`] storage per (phase, T): the array and which elements are decoded.
    shared: FxMap<(u32, TypeId), (*mut u8, Box<[bool]>)>,
    data: &'a [u8],
    relocs: &'a RelocSet,
    /// `relocs` as one bit per data offset (a hash lookup per pointer word was a large part of a big file's decode).
    rbits: Vec<u64>,
    /// [`GcDecoder::ptr_array_until_word`] scans per (phase, word, T): (first record, terminator record) offsets.
    scans: FxMap<(u32, u32, TypeId), Vec<(u32, u32)>>,
    memo: FxMap<(u32, TypeId), *mut u8>,
    /// [`GcDecoder::ptr_array`] results per (target, T, length): two records may name one array with different counts.
    arr_memo: FxMap<(u32, TypeId, usize), *mut u8>,
    queue: Vec<Pending>,
    arena: GcArena,
    issues: Vec<String>,
    /// Object being filled (type, offset), for issue messages.
    cur: (&'static str, u32),
    /// Raw-pointer mode (memory images, see [`GcDecoder::new_raw`]): a pointer word is not followed
    /// but stored as its guest address (`addr as *mut T`; never dereferenced).
    raw: bool,
    /// Sorted data offsets where some object starts (every relocation target, every public, the data end): lets a
    /// pointer to an array of records whose length the bytes do not state run to the next boundary. Empty = unknown.
    bounds: Vec<u32>,
    /// Data offsets of the archive's publics (roots).
    roots: Vec<u32>,
    /// Address of the archive's RAW data block (the big-endian file bytes the C reads through pointers). When set,
    /// byte-blob pointers (`char*`, `u8*`, `void*`: names, display lists, vertex arrays, image data, animation
    /// streams) point into it instead of being copied or read as null.
    raw_base: usize,
    /// Native bytes of every array allocated so far (see [`ARRAY_CAP_MIN`]).
    array_bytes: usize,
    /// The largest single array so far: (native bytes, records, element type). Diagnostics for the caps.
    largest: (usize, usize, &'static str),
    /// Why the decode failed (an allocation cap was hit, or [`GcDecoder::refuse`]): the archive host refuses the file.
    failed: Option<String>,
}

impl<'a> GcDecoder<'a> {
    /// `data` is the archive's data block (pointer values are offsets into it); `relocs` holds the
    /// data offset of every pointer word.
    pub fn new(data: &'a [u8], relocs: &'a RelocSet) -> Self {
        Self { dropped_issues: 0, shared: FxMap::default(), data, relocs, rbits: reloc_bits(relocs), scans: FxMap::default(), memo: FxMap::default(), arr_memo: FxMap::default(), queue: Vec::new(), arena: GcArena { owned: Vec::new() },
               issues: Vec::new(), cur: ("(root)", 0), raw: false, bounds: Vec::new(), roots: Vec::new(), raw_base: 0,
               array_bytes: 0, largest: (0, 0, ""), failed: None }
    }

    /// Decoder over a MEMORY IMAGE (a savestate's bytes, not a relocated archive): `data` holds
    /// the object's GameCube bytes, `at` offsets index it. Pointers are never followed; each
    /// decodes to its guest address stored in the native pointer (`addr as usize as *mut T`),
    /// for the caller to look up in the image itself. Function pointers decode to `None`.
    pub fn new_raw(data: &'a [u8], relocs: &'a RelocSet) -> Self {
        let mut d = Self::new(data, relocs);
        d.raw = true;
        d
    }

    /// Point blob pointers (`char*`, `u8*`, `void*`) at the raw archive image: `base` is the address of its data block.
    pub fn set_raw_base(&mut self, base: usize) {
        self.raw_base = base;
    }

    /// The raw-image address of data offset `t`, when a raw image is attached.
    pub fn raw_addr(&self, t: u32) -> Option<*mut u8> {
        (self.raw_base != 0).then(|| (self.raw_base + t as usize) as *mut u8)
    }

    /// Give the decoder the object boundaries of the archive (see the `bounds` field).
    pub fn set_bounds(&mut self, mut b: Vec<u32>) {
        b.sort_unstable();
        b.dedup();
        self.bounds = b;
    }

    /// Bytes from data offset `off` to the next boundary above it (at least 1; 1 when no bounds are set).
    pub fn extent(&self, off: u32) -> u32 {
        match self.bounds.binary_search(&off) {
            Ok(i) => self.bounds.get(i + 1).map_or(1, |n| n - off),
            Err(i) => self.bounds.get(i).map_or(1, |n| n - off),
        }
        .max(1)
    }

    /// Like [`GcDecoder::ptr_table`], but each non-null entry is an ARRAY of `T` (a `T**` whose entries the C indexes:
    /// `table[set][part]`, with the part count nowhere in the data). Too short an array is a crash on the first
    /// index past it, too long only decodes a few more records, so each array is `MAX_TABLE_ARRAY` records, cut at the
    /// next public / the end of the data (`set_roots`).
    pub fn ptr_table_arrays<T: GcDecode>(&mut self, at: u32) -> *mut *mut T {
        if self.raw {
            return self.u32_at(at) as usize as *mut *mut T;
        }
        let Some(t) = self.target(at) else { return core::ptr::null_mut() };
        struct TableArraysKey<T>(core::marker::PhantomData<T>);
        let key = (t, TypeId::of::<TableArraysKey<T>>());
        if let Some(&p) = self.memo.get(&key) {
            return p as *mut *mut T;
        }
        let mut n = 0u32;
        while self.has_reloc(t + 4 * n) {
            n += 1;
        }
        let v: Vec<*mut T> = (0..=n)
            .map(|i| match self.target(t + 4 * i) {
                Some(e) => {
                    let room = self.root_room(e) / T::GC_BYTES;
                    let cnt = (room as usize).clamp(1, MAX_TABLE_ARRAY);
                    self.array_memo::<T>(e, cnt)
                }
                None => core::ptr::null_mut(),
            })
            .collect();
        let len = v.len();
        let p = Box::into_raw(v.into_boxed_slice()) as *mut *mut T as *mut u8;
        self.arena.owned.push(Owned { ptr: p, len, free: free_slice::<*mut T>, ty: core::any::type_name::<*mut T>(), bytes: core::mem::size_of::<*mut T>() * len });
        self.memo.insert(key, p);
        p as *mut *mut T
    }

    /// Give the decoder the data offsets of the archive's publics (roots); see [`GcDecoder::ptr_table_arrays`].
    pub fn set_roots(&mut self, mut r: Vec<u32>) {
        r.sort_unstable();
        r.dedup();
        self.roots = r;
    }

    /// Bytes from `off` to the next root above it, or to the end of the data block.
    fn root_room(&self, off: u32) -> u32 {
        let end = self.data.len() as u32;
        let next = match self.roots.binary_search(&off) {
            Ok(i) => self.roots.get(i + 1).copied(),
            Err(i) => self.roots.get(i).copied(),
        };
        next.unwrap_or(end).min(end).saturating_sub(off).max(1)
    }

    /// Like [`GcDecoder::ptr_table`], but each non-null entry is an ARRAY of exactly `n` `T` (the length is a sibling
    /// field of the record holding the table pointer).
    pub fn ptr_table_arrays_n<T: GcDecode>(&mut self, at: u32, n: usize) -> *mut *mut T {
        if self.raw {
            return self.u32_at(at) as usize as *mut *mut T;
        }
        let Some(t) = self.target(at) else { return core::ptr::null_mut() };
        struct TableArraysNKey<T>(core::marker::PhantomData<T>);
        let key = (t, TypeId::of::<TableArraysNKey<T>>());
        if let Some(&p) = self.memo.get(&key) {
            return p as *mut *mut T;
        }
        let mut k = 0u32;
        while self.has_reloc(t + 4 * k) {
            k += 1;
        }
        let v: Vec<*mut T> = (0..=k)
            .map(|i| match self.target(t + 4 * i) {
                Some(e) => self.array_memo::<T>(e, n.max(1)),
                None => core::ptr::null_mut(),
            })
            .collect();
        let len = v.len();
        let p = Box::into_raw(v.into_boxed_slice()) as *mut *mut T as *mut u8;
        self.arena.owned.push(Owned { ptr: p, len, free: free_slice::<*mut T>, ty: core::any::type_name::<*mut T>(), bytes: core::mem::size_of::<*mut T>() * len });
        self.memo.insert(key, p);
        p as *mut *mut T
    }

    /// The pointer word at `at` read as an array of `T` that ends with the first element whose FIRST word equals
    /// `word` (that element is included): `HSD_VtxDescList[]` ends with `attr == GX_VA_NULL`.
    pub fn ptr_array_until_word<T: GcDecode>(&mut self, at: u32, word: u32) -> *mut T {
        if self.raw {
            return self.u32_at(at) as usize as *mut T;
        }
        let Some(t) = self.target(at) else { return core::ptr::null_mut() };
        struct UntilKey<T>(core::marker::PhantomData<T>);
        let key = (t, TypeId::of::<UntilKey<T>>());
        if let Some(&p) = self.memo.get(&key) {
            return p as *mut T;
        }
        // overlapping lists of one phase end at the same terminator: an earlier scan [start, end] holding `t` answers it
        let stride = T::GC_BYTES.max(1);
        let skey = (t % stride, word, TypeId::of::<UntilKey<T>>());
        let known = self.scans.get(&skey).and_then(|v| v.iter().find(|&&(a, e)| a <= t && t <= e).map(|&(_, e)| e));
        let n = match known {
            Some(e) => (e - t) / stride,
            None => {
                let mut n = 0u32;
                while t + n * T::GC_BYTES + 4 <= self.data.len() as u32 && self.u32_at(t + n * T::GC_BYTES) != word {
                    n += 1;
                }
                if n >= 64 {
                    self.scans.entry(skey).or_default().push((t, t + n * stride));
                }
                n
            }
        };
        if n as usize + 1 >= SHARED_MIN {
            // a list with no terminator for thousands of records (PObj `verts` of records the item file's tables reach
            // with another type: 93 lists, 711k records per VS load): overlapping windows share one decode of the
            // bytes, as in the C, where they are the same file bytes (nothing writes vertex lists)
            if let Some(q) = self.shared_array_slack::<T>(t, n as usize + 1, 2) {
                self.memo.insert(key, q as *mut u8);
                return q;
            }
        }
        let p = self.array::<T>(t, n as usize + 1) as *mut u8;
        self.memo.insert(key, p);
        p as *mut T
    }

    /// An array of `T` ending with the first element whose FIRST word is not a pointer (null); that element is
    /// included. `HSD_EnvelopeDesc[]` ends with `joint == NULL`.
    pub fn array_until_null<T: GcDecode>(&mut self, target: u32) -> *mut T {
        struct UntilNullKey<T>(core::marker::PhantomData<T>);
        let key = (target, TypeId::of::<UntilNullKey<T>>());
        if let Some(&p) = self.memo.get(&key) {
            return p as *mut T;
        }
        let mut n = 0u32;
        while self.has_reloc(target + n * T::GC_BYTES) {
            n += 1;
        }
        let p = self.array::<T>(target, n as usize + 1) as *mut u8;
        self.memo.insert(key, p);
        p as *mut T
    }

    /// The pointer word at `at` read as a NULL-terminated table of pointers to arrays that each end with a
    /// null-first-word element (`HSD_EnvelopeDesc**`).
    pub fn ptr_table_null_arrays<T: GcDecode>(&mut self, at: u32) -> *mut *mut T {
        if self.raw {
            return self.u32_at(at) as usize as *mut *mut T;
        }
        let Some(t) = self.target(at) else { return core::ptr::null_mut() };
        struct TableNullKey<T>(core::marker::PhantomData<T>);
        let key = (t, TypeId::of::<TableNullKey<T>>());
        if let Some(&p) = self.memo.get(&key) {
            return p as *mut *mut T;
        }
        let mut k = 0u32;
        while self.has_reloc(t + 4 * k) {
            k += 1;
        }
        let v: Vec<*mut T> = (0..=k)
            .map(|i| match self.target(t + 4 * i) {
                Some(e) => self.array_until_null::<T>(e),
                None => core::ptr::null_mut(),
            })
            .collect();
        let len = v.len();
        let p = Box::into_raw(v.into_boxed_slice()) as *mut *mut T as *mut u8;
        self.arena.owned.push(Owned { ptr: p, len, free: free_slice::<*mut T>, ty: core::any::type_name::<*mut T>(), bytes: core::mem::size_of::<*mut T>() * len });
        self.memo.insert(key, p);
        p as *mut *mut T
    }

    /// The pointer word at `at` read as an array of `T` that runs to the next object boundary (`set_bounds`): for
    /// arrays nothing else points into and whose length is only implied by the layout of the file.
    pub fn ptr_array_extent<T: GcDecode>(&mut self, at: u32) -> *mut T {
        if self.raw {
            return self.u32_at(at) as usize as *mut T;
        }
        let Some(t) = self.target(at) else { return core::ptr::null_mut() };
        let n = (self.extent(t) / T::GC_BYTES).max(1) as usize;
        self.array_memo::<T>(t, n)
    }

    /// A table of pointers that runs to the next object boundary (null entries allowed), each non-null entry an
    /// array of exactly `n` `T`: `ftData_x8_x8.xC`, one `u16[x8]` row per costume visibility row.
    pub fn ptr_table_extent_arrays_n<T: GcDecode>(&mut self, at: u32, n: usize) -> *mut *mut T {
        if self.raw {
            return self.u32_at(at) as usize as *mut *mut T;
        }
        let Some(t) = self.target(at) else { return core::ptr::null_mut() };
        struct TabExtKey<T>(core::marker::PhantomData<T>);
        let key = (t, TypeId::of::<TabExtKey<T>>());
        if let Some(&p) = self.memo.get(&key) {
            return p as *mut *mut T;
        }
        let rows = (self.extent(t) / 4).max(1);
        let v: Vec<*mut T> = (0..rows)
            .map(|i| match self.target(t + 4 * i) {
                Some(e) => self.array_memo::<T>(e, n.max(1)),
                None => core::ptr::null_mut(),
            })
            .collect();
        let len = v.len();
        let p = Box::into_raw(v.into_boxed_slice()) as *mut *mut T as *mut u8;
        self.arena.owned.push(Owned { ptr: p, len, free: free_slice::<*mut T>, ty: core::any::type_name::<*mut T>(), bytes: core::mem::size_of::<*mut T>() * len });
        self.memo.insert(key, p);
        p as *mut *mut T
    }

    /// `n` consecutive `T`s at `target`, shared per (target, T).
    fn array_memo<T: GcDecode>(&mut self, target: u32, n: usize) -> *mut T {
        struct ArrKey<T>(core::marker::PhantomData<T>);
        let key = (target, TypeId::of::<ArrKey<T>>());
        if let Some(&p) = self.memo.get(&key) {
            return p as *mut T;
        }
        let p = self.array::<T>(target, n) as *mut u8;
        self.memo.insert(key, p);
        p as *mut T
    }

    /// Whether another issue would still be kept (callers skip formatting the message when not).
    pub fn wants_issue(&mut self) -> bool {
        if self.issues.len() < MAX_ISSUES {
            return true;
        }
        self.dropped_issues += 1;
        false
    }

    /// Record something the bytes could not say (the first [`MAX_ISSUES`] are kept; the rest only counted:
    /// one bad table once produced tens of millions of them, gigabytes of strings).
    pub fn issue(&mut self, s: String) {
        if self.issues.len() >= MAX_ISSUES {
            self.dropped_issues += 1;
            return;
        }
        let (ty, at) = self.cur;
        let ty = ty.rsplit("::").next().unwrap_or(ty);
        self.issues.push(format!("{s} (in {ty} @ {at:#x})"));
        let h = ISSUE_HOOK.load(core::sync::atomic::Ordering::Relaxed);
        if h != 0 {
            let last = self.issues.last().unwrap();
            unsafe { core::mem::transmute::<usize, fn(*const u8, usize)>(h)(last.as_ptr(), last.len()) };
        }
    }

    fn bytes<const N: usize>(&mut self, at: u32) -> [u8; N] {
        let a = at as usize;
        match self.data.get(a..a + N) {
            Some(b) => b.try_into().unwrap(),
            None => {
                if self.wants_issue() { self.issue(format!("read of {N} bytes at {at:#x} past the data block")); }
                [0; N]
            }
        }
    }
    pub fn u8_at(&mut self, at: u32) -> u8 {
        self.bytes::<1>(at)[0]
    }
    pub fn u16_at(&mut self, at: u32) -> u16 {
        u16::from_be_bytes(self.bytes(at))
    }
    pub fn u32_at(&mut self, at: u32) -> u32 {
        u32::from_be_bytes(self.bytes(at))
    }
    pub fn u64_at(&mut self, at: u32) -> u64 {
        u64::from_be_bytes(self.bytes(at))
    }

    /// Bytes in the data block.
    pub fn data_len(&self) -> usize {
        self.data.len()
    }

    #[inline]
    fn has_reloc(&self, at: u32) -> bool {
        self.rbits.get((at >> 6) as usize).is_some_and(|w| w >> (at & 63) & 1 != 0)
    }

    /// Is the word at data offset `at` a pointer (listed in the relocation table)?
    pub fn is_reloc(&self, at: u32) -> bool {
        self.has_reloc(at)
    }

    /// The relocated target of the pointer word at `at`; None for null or not relocated.
    pub fn target(&mut self, at: u32) -> Option<u32> {
        if self.failed.is_some() {
            return None; // the file is refused: decode nothing more
        }
        let v = self.u32_at(at);
        if !self.has_reloc(at) {
            if v != 0 {
                if self.wants_issue() { self.issue(format!("non-zero word {v:#x} at {at:#x} is not relocated; read as null")); }
            }
            return None;
        }
        if v as usize >= self.data.len() {
            if self.wants_issue() { self.issue(format!("pointer at {at:#x} targets {v:#x}, past the data block")); }
            return None;
        }
        Some(v)
    }

    /// Decode the pointer word at `at` into a native pointer (null if not relocated).
    pub fn ptr<T: GcPointee>(&mut self, at: u32) -> *mut T {
        if self.raw {
            return self.u32_at(at) as usize as *mut T;
        }
        match self.target(at) {
            Some(t) => T::gc_pointee(self, t),
            None => core::ptr::null_mut(),
        }
    }

    /// One `T` at data offset `target`, decoded once and shared: the default pointee rule.
    pub fn object<T: GcDecode>(&mut self, target: u32) -> *mut T {
        let key = (target, TypeId::of::<T>());
        if let Some(&p) = self.memo.get(&key) {
            return p as *mut T;
        }
        let p = Box::into_raw(Box::new(T::gc_zeroed())) as *mut u8;
        self.arena.owned.push(Owned { ptr: p, len: 1, free: free_box::<T>, ty: core::any::type_name::<T>(), bytes: core::mem::size_of::<T>() * 1 });
        self.memo.insert(key, p);
        self.queue.push(Pending { target, dst: p, fill: fill::<T> });
        p as *mut T
    }

    /// `n` `T`s at `target` as a window of one native array per (T, `target % T::GC_BYTES`) spanning the whole data
    /// block: element `i` of every window is the decode of the same GC bytes, so overlapping windows share storage
    /// instead of each holding its own copy. Only the elements some window covers are decoded (the same set as
    /// separate arrays would decode). None when the window runs past the shared array.
    fn shared_array<T: GcDecode>(&mut self, target: u32, n: usize) -> Option<*mut T> {
        self.shared_array_slack::<T>(target, n, SHARED_SLACK)
    }

    /// [`GcDecoder::shared_array`] with `slack` elements past the end of the data (a window that never runs past the
    /// data, as a terminated list's, needs 2).
    fn shared_array_slack<T: GcDecode>(&mut self, target: u32, n: usize, slack: usize) -> Option<*mut T> {
        struct SharedKey<T>(core::marker::PhantomData<T>);
        let stride = T::GC_BYTES.max(1);
        let key = (target % stride, TypeId::of::<SharedKey<T>>());
        let first = (target / stride) as usize;
        if !self.shared.contains_key(&key) {
            let len = self.data.len() / stride as usize + slack;
            if !self.charge::<T>(target, len) {
                return None;
            }
            // every `gc_zeroed` is the all-zero bit pattern (null pointers, 0, 0.0, false, None): one zeroed
            // allocation (the arena hands out untouched zero pages for it in play) instead of writing `len` values
            let v: Vec<T> = unsafe {
                let lay = std::alloc::Layout::array::<T>(len).unwrap();
                let q = if lay.size() == 0 { core::ptr::NonNull::<T>::dangling().as_ptr() } else { std::alloc::alloc_zeroed(lay) as *mut T };
                if q.is_null() {
                    std::alloc::handle_alloc_error(lay);
                }
                Vec::from_raw_parts(q, len, len)
            };
            let p = Box::into_raw(v.into_boxed_slice()) as *mut T as *mut u8;
            self.arena.owned.push(Owned { ptr: p, len, free: free_slice::<T>, ty: core::any::type_name::<T>(), bytes: core::mem::size_of::<T>() * len });
            self.shared.insert(key, (p, vec![false; len].into_boxed_slice()));
        }
        // the flags live in a Box the map never moves or frees while decoding (entries are only added)
        let (base, len, done) = {
            let e = self.shared.get_mut(&key).unwrap();
            (e.0 as *mut T, e.1.len(), e.1.as_mut_ptr())
        };
        if first + n > len {
            return None;
        }
        let phase = target % stride;
        let tprof = PROF.load(core::sync::atomic::Ordering::Relaxed).then(std::time::Instant::now);
        let mut decoded = 0usize;
        let end = first + n;
        let mut i = first;
        while i < end {
            // SAFETY: i < end <= len (checked above); `done` points into the entry's boxed flags.
            if unsafe { *done.add(i) } {
                // a run of decoded elements is skipped 8 flags at a time (overlapping windows rescanned millions of
                // flags, most of a big file's decode). The same elements are decoded, in the same order.
                i += 1;
                while i + 8 <= end && unsafe { (done.add(i) as *const u64).read_unaligned() } == 0x0101_0101_0101_0101 {
                    i += 8;
                }
                continue;
            }
            unsafe { *done.add(i) = true };
            decoded += 1;
            let v = T::gc_decode(self, phase + i as u32 * stride);
            // SAFETY: i < len, the shared allocation holds len initialised T.
            unsafe { *base.add(i) = v };
            i += 1;
        }
        if let Some(t0) = tprof {
            prof_note(core::any::type_name::<T>(), "shared", decoded, t0);
        }
        // SAFETY: first + n <= len.
        Some(unsafe { base.add(first) })
    }

    /// The caps of one decode ([`ARRAY_CAP_MIN`]): (largest single array, all arrays) in native bytes.
    pub fn caps(&self) -> (usize, usize) {
        let per = self.data.len().saturating_mul(CAP_PER_DATA_BYTE);
        (ARRAY_CAP_MIN.saturating_add(per), TOTAL_CAP_MIN.saturating_add(per))
    }

    /// Account an array of `n` `T`s at `target` against the caps. False: it does not fit (or the decode has already
    /// failed and it is not small); the decode is then marked failed, follows no more pointers, and the caller
    /// allocates one record instead.
    fn charge<T>(&mut self, target: u32, n: usize) -> bool {
        let bytes = n.saturating_mul(core::mem::size_of::<T>().max(1));
        if bytes > self.largest.0 {
            self.largest = (bytes, n, core::any::type_name::<T>());
        }
        if self.failed.is_some() {
            // a failed decode follows no more pointers ([`GcDecoder::target`]): what still asks for an array is the
            // custom decoders' own small tables, which they read at once
            return bytes <= FAILED_ARRAY_MAX;
        }
        let (one, all) = self.caps();
        let total = self.array_bytes.saturating_add(bytes);
        if bytes <= one && total <= all {
            self.array_bytes = total;
            return true;
        }
        let ty = core::any::type_name::<T>();
        let ty = ty.rsplit("::").next().unwrap_or(ty);
        let (ct, cat) = self.cur;
        let ct = ct.rsplit("::").next().unwrap_or(ct);
        self.failed = Some(if bytes > one {
            format!("{n} x {ty} at {target:#x} ({bytes} bytes, in {ct} @ {cat:#x}) is over the {one}-byte array cap of a {}-byte data block", self.data.len())
        } else {
            format!("{n} x {ty} at {target:#x} ({bytes} bytes, in {ct} @ {cat:#x}) takes the decode past its {all}-byte cap")
        });
        n <= 1
    }

    /// Account `bytes` a custom decoder allocates itself for the data at `target` (a native image of a bank) against the
    /// same caps as the arrays ([`ARRAY_CAP_MIN`]). False: over a cap (or after a failure, unless small); the decode is
    /// failed and the caller must not allocate it.
    pub fn reserve(&mut self, target: u32, bytes: usize) -> bool {
        self.charge::<u8>(target, bytes)
    }

    /// A custom decoder found data that the game cannot load: the decode is failed.
    pub fn refuse(&mut self, why: String) {
        self.failed.get_or_insert(why);
    }

    /// Why the decode failed, if it did: an array over an allocation cap ([`ARRAY_CAP_MIN`]), or [`GcDecoder::refuse`].
    pub fn failure(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// Diagnostics: the largest single array of the decode so far (native bytes, records, element type), and the
    /// native bytes of all its arrays.
    pub fn largest_array(&self) -> ((usize, usize, &'static str), usize) {
        (self.largest, self.array_bytes)
    }

    /// `n` consecutive `T`s at `target` (GC stride `T::GC_BYTES`) as one native array. Past an allocation cap
    /// ([`ARRAY_CAP_MIN`]) the decode fails and the array is one record.
    pub fn array<T: GcDecode>(&mut self, target: u32, n: usize) -> *mut T {
        let n = if self.charge::<T>(target, n) { n } else { n.min(1) };
        let tprof = (n >= 64 && PROF.load(core::sync::atomic::Ordering::Relaxed)).then(std::time::Instant::now);
        let v: Vec<T> = if n >= ZERO_TAIL_MIN && ZERO_TAIL.load(core::sync::atomic::Ordering::Relaxed) {
            self.array_zero_tail::<T>(target, n)
        } else {
            (0..n).map(|i| T::gc_decode(self, target + i as u32 * T::GC_BYTES)).collect()
        };
        let p = Box::into_raw(v.into_boxed_slice()) as *mut T as *mut u8;
        self.arena.owned.push(Owned { ptr: p, len: n, free: free_slice::<T>, ty: core::any::type_name::<T>(), bytes: core::mem::size_of::<T>() * n });
        if let Some(t0) = tprof {
            prof_note(core::any::type_name::<T>(), "array", n, t0);
        }
        p as *mut T
    }

    /// [`GcDecoder::array`]'s values for a long array, the same ones its plain loop gives, quicker where the array runs
    /// past the end of the data block. There every read is zero and, once the issue list is full ([`MAX_ISSUES`]),
    /// only counts a dropped issue, so every element there decodes to the same value. Garbage counts make such
    /// arrays big: a spline's `cv` (`numcv` read as ~30k) is 80-95k `Vec` records past the data, 1M per Kirby copy
    /// hat (Mewtwo's: 15-30 ms of the title demo's preload tick on a laptop, nearly all of it these reads).
    /// The first two elements past the end are decoded as before and must be byte-identical, add the same count of
    /// dropped issues and touch nothing else (no allocation, memo entry or queued object); then the rest are copies of
    /// the first and the dropped count grows by the same per-element number. Otherwise the plain loop goes on. One
    /// `Vec` of `n` either way: the allocation sequence is the plain loop's. `MELEE_DECODE_ZERO_TAIL=off` (read at
    /// the asset service's start, [`ZERO_TAIL`]) keeps the plain loop for an A/B.
    fn array_zero_tail<T: GcDecode>(&mut self, target: u32, n: usize) -> Vec<T> {
        let stride = T::GC_BYTES;
        let size = core::mem::size_of::<T>();
        let mut v: Vec<T> = Vec::with_capacity(n);
        let bytes = |x: &T| unsafe { core::slice::from_raw_parts(x as *const T as *const u8, size) };
        // the plain loop's offsets are u32 sums: a range that wraps is left to it
        let fits = (target as u64) + (n as u64) * (stride as u64) <= u32::MAX as u64;
        let can = fits && !self.raw && stride > 0 && size > 0 && !core::mem::needs_drop::<T>();
        let mut i = 0usize;
        while i < n {
            let at = target + i as u32 * stride;
            if can && at as usize >= self.data.len() && i + 2 < n && self.issues.len() >= MAX_ISSUES {
                let before = (self.arena.owned.len(), self.memo.len(), self.arr_memo.len(), self.queue.len(), self.shared.len(), self.scans.len());
                let d0 = self.dropped_issues;
                let e0 = T::gc_decode(self, at);
                let d1 = self.dropped_issues;
                let e1 = T::gc_decode(self, at + stride);
                let d2 = self.dropped_issues;
                let after = (self.arena.owned.len(), self.memo.len(), self.arr_memo.len(), self.queue.len(), self.shared.len(), self.scans.len());
                let same = before == after && d1 - d0 == d2 - d1 && self.issues.len() >= MAX_ISSUES && bytes(&e0) == bytes(&e1);
                v.push(e0);
                v.push(e1);
                if same {
                    let rest = n - i - 2;
                    // elements i.. are all element i's bytes: copy the run in doubling steps
                    let total = n - i;
                    let mut have = 2usize;
                    // SAFETY: T needs no drop (checked), so a bitwise copy is a value of its own; every copy stays
                    // inside the capacity of n reserved above (nothing reallocates), and n elements are written
                    // before the length is set
                    unsafe {
                        let run = v.as_mut_ptr().add(i);
                        while have < total {
                            let c = have.min(total - have);
                            core::ptr::copy_nonoverlapping(run, run.add(have), c);
                            have += c;
                        }
                        v.set_len(n);
                    }
                    self.dropped_issues += (d1 - d0) * rest as u64;
                    return v;
                }
                i += 2;
                continue;
            }
            v.push(T::gc_decode(self, at));
            i += 1;
        }
        v
    }

    /// The pointer word at `at` read as a pointer to an ARRAY of `n` `T`s (the length is another field of the
    /// record; the generated `GcDecode` of a field listed in `melee_types/gen/arrays.tsv` calls this). Shared per
    /// (target, T, n). `n` = 0 still yields a pointer to a one-element allocation so the pointer stays non-null
    /// like the C's. In raw mode the word is returned as the guest address.
    pub fn ptr_array<T: GcDecode>(&mut self, at: u32, n: usize) -> *mut T {
        if self.raw {
            return self.u32_at(at) as usize as *mut T;
        }
        let Some(t) = self.target(at) else { return core::ptr::null_mut() };
        struct ArrayKey<T>(core::marker::PhantomData<T>);
        let key = (t, TypeId::of::<ArrayKey<T>>(), n.max(1));
        if let Some(&p) = self.arr_memo.get(&key) {
            return p as *mut T;
        }
        if n >= SHARED_MIN && core::mem::size_of::<T>() <= 16 {
            if let Some(p) = self.shared_array::<T>(t, n) {
                self.arr_memo.insert(key, p as *mut u8);
                return p;
            }
        }
        let p = self.array::<T>(t, n.max(1)) as *mut u8;
        self.arr_memo.insert(key, p);
        p as *mut T
    }

    /// The pointer word at `at` read as a pointer to a NULL-TERMINATED table of `T*` (a `T**` the C walks until it
    /// finds NULL, or indexes within a count the bytes do not state): consecutive relocated words are followed, the first
    /// word that is not relocated ends the table and is kept as the terminating NULL. Shared per target.
    pub fn ptr_table<T: GcPointee>(&mut self, at: u32) -> *mut *mut T {
        if self.raw {
            return self.u32_at(at) as usize as *mut *mut T;
        }
        let Some(t) = self.target(at) else { return core::ptr::null_mut() };
        struct TableKey<T>(core::marker::PhantomData<T>);
        let key = (t, TypeId::of::<TableKey<T>>());
        if let Some(&p) = self.memo.get(&key) {
            return p as *mut *mut T;
        }
        let mut n = 0u32;
        while self.has_reloc(t + 4 * n) {
            n += 1;
        }
        let v: Vec<*mut T> = (0..=n).map(|i| self.ptr::<T>(t + 4 * i)).collect();
        let len = v.len();
        let p = Box::into_raw(v.into_boxed_slice()) as *mut *mut T as *mut u8;
        self.arena.owned.push(Owned { ptr: p, len, free: free_slice::<*mut T>, ty: core::any::type_name::<*mut T>(), bytes: core::mem::size_of::<*mut T>() * len });
        self.memo.insert(key, p);
        p as *mut *mut T
    }

    /// The NUL-terminated string at `target`, copied (with its NUL) into the arena; shared.
    pub fn c_string(&mut self, target: u32) -> *mut u8 {
        let key = (target, TypeId::of::<CStr>());
        if let Some(&p) = self.memo.get(&key) {
            return p;
        }
        let rest = &self.data[target as usize..];
        let mut v = match rest.iter().position(|&c| c == 0) {
            Some(i) => rest[..=i].to_vec(),
            None => {
                let v = rest.to_vec();
                if self.wants_issue() { self.issue(format!("string at {target:#x} has no NUL before the end of data")); }
                v
            }
        };
        if v.last() != Some(&0) {
            v.push(0);
        }
        let len = v.len();
        let p = Box::into_raw(v.into_boxed_slice()) as *mut u8;
        self.arena.owned.push(Owned { ptr: p, len, free: free_slice::<u8>, ty: core::any::type_name::<u8>(), bytes: core::mem::size_of::<u8>() * len });
        self.memo.insert(key, p);
        p
    }

    /// Fill every object reached so far, and everything they reach.
    pub fn run(&mut self) {
        while let Some(job) = self.queue.pop() {
            // SAFETY: job.dst is the allocation `object` made for exactly this fill fn's type.
            unsafe { (job.fill)(self, job.target, job.dst) }
        }
    }

    /// Diagnostics (`MELEE_DECODE_PROF`): (allocations owned, their bytes, shared arrays, their bytes, memo entries).
    pub fn prof_summary(&self) -> (usize, usize, usize, usize, usize) {
        let bytes = self.arena.owned.iter().map(|o| o.bytes).sum();
        let sb = self.shared.values().map(|v| v.1.len()).sum::<usize>();
        (self.arena.owned.len(), bytes, self.shared.len(), sb, self.memo.len() + self.arr_memo.len())
    }

    /// Finish decoding: the arena owning every object, and the issues found.
    pub fn finish(self) -> (GcArena, Vec<String>) {
        let (a, i, _) = self.finish_checked();
        (a, i)
    }

    /// [`GcDecoder::finish`], plus why the decode failed (an allocation cap, [`ARRAY_CAP_MIN`]), if it did.
    pub fn finish_checked(mut self) -> (GcArena, Vec<String>, Option<String>) {
        self.run();
        let arena = core::mem::replace(&mut self.arena, GcArena { owned: Vec::new() });
        if self.dropped_issues > 0 {
            let n = self.dropped_issues;
            self.issues.push(format!("... and {n} more issues (not kept)"));
        }
        (arena, core::mem::take(&mut self.issues), self.failed.take())
    }
}

/// Diagnostics (`MELEE_DECODE_PROF`): time and count the element loops of big arrays per type (nested decodes count
/// in both their own and the enclosing loop).
pub static PROF: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
thread_local! {
    /// (type, how) -> (elements, ns), reset by [`prof_take`]. Kept in a fixed array: no allocation on the decode path.
    static PROF_TAB: core::cell::RefCell<[(&'static str, &'static str, usize, u64); 32]> = const { core::cell::RefCell::new([("", "", 0, 0); 32]) };
}
fn prof_note(ty: &'static str, how: &'static str, n: usize, t0: std::time::Instant) {
    let ns = t0.elapsed().as_nanos() as u64;
    PROF_TAB.with_borrow_mut(|t| {
        for e in t.iter_mut() {
            if e.0.is_empty() || (core::ptr::eq(e.0, ty) && core::ptr::eq(e.1, how)) {
                *e = (ty, how, e.2 + n, e.3 + ns);
                return;
            }
        }
    });
}
/// The table since the last take, largest time first.
pub fn prof_take() -> Vec<(&'static str, &'static str, usize, u64)> {
    let mut v: Vec<_> = PROF_TAB.with_borrow_mut(|t| core::mem::replace(t, [("", "", 0, 0); 32])).into_iter().filter(|e| !e.0.is_empty()).collect();
    v.sort_by(|a, b| b.3.cmp(&a.3));
    v
}

/// Memo key for C strings (distinct from any decoded `u8`/`i8` object at the same offset).
struct CStr;

macro_rules! scalar {
    ($($t:ty: $n:literal $rd:ident $conv:expr),* $(,)?) => {$(
        impl GcDecode for $t {
            const GC_BYTES: u32 = $n;
            #[inline] fn gc_zeroed() -> Self { 0 as $t }
            #[inline] fn gc_decode(d: &mut GcDecoder<'_>, at: u32) -> Self { let r = d.$rd(at); $conv(r) }
        }
    )*};
}
scalar!(
    u8: 1 u8_at |r| r, u16: 2 u16_at |r| r, u32: 4 u32_at |r| r, u64: 8 u64_at |r| r,
    i16: 2 u16_at |r: u16| r as i16, i32: 4 u32_at |r: u32| r as i32, i64: 8 u64_at |r: u64| r as i64,
    f32: 4 u32_at f32::from_bits, f64: 8 u64_at f64::from_bits,
    // size_t / ptrdiff_t are 4 bytes on the GameCube.
    usize: 4 u32_at |r: u32| r as usize, isize: 4 u32_at |r: u32| r as i32 as isize,
);
impl GcDecode for i8 {
    const GC_BYTES: u32 = 1;
    fn gc_zeroed() -> Self { 0 }
    fn gc_decode(d: &mut GcDecoder<'_>, at: u32) -> Self { d.u8_at(at) as i8 }
}
impl GcDecode for bool {
    const GC_BYTES: u32 = 1;
    fn gc_zeroed() -> Self { false }
    fn gc_decode(d: &mut GcDecoder<'_>, at: u32) -> Self { d.u8_at(at) != 0 }
}
macro_rules! object_pointee {
    ($($t:ty),*) => {$(
        impl GcPointee for $t {
            fn gc_pointee(d: &mut GcDecoder<'_>, t: u32) -> *mut Self { d.object::<$t>(t) }
        }
    )*};
}
object_pointee!(u16, u32, u64, i16, i32, i64, f32, f64, usize, isize, bool);
/// `char*` / `u8*` in a data file are strings (names, symbols).
impl GcPointee for i8 {
    fn gc_pointee(d: &mut GcDecoder<'_>, t: u32) -> *mut Self {
        match d.raw_addr(t) { Some(p) => p as *mut i8, None => d.c_string(t) as *mut i8 }
    }
}
impl GcPointee for u8 {
    fn gc_pointee(d: &mut GcDecoder<'_>, t: u32) -> *mut Self {
        match d.raw_addr(t) { Some(p) => p, None => d.c_string(t) }
    }
}
/// `void*`: the bytes do not say what is there.
impl GcPointee for c_void {
    fn gc_pointee(d: &mut GcDecoder<'_>, t: u32) -> *mut Self {
        if let Some(p) = d.raw_addr(t) {
            return p as *mut c_void;
        }
        d.issue(format!("void* to {t:#x}: untyped, read as null"));
        core::ptr::null_mut()
    }
}

impl<T: GcPointee> GcDecode for *mut T {
    const GC_BYTES: u32 = 4;
    fn gc_zeroed() -> Self { core::ptr::null_mut() }
    fn gc_decode(d: &mut GcDecoder<'_>, at: u32) -> Self { d.ptr::<T>(at) }
}
impl<T: GcPointee> GcDecode for *const T {
    const GC_BYTES: u32 = 4;
    fn gc_zeroed() -> Self { core::ptr::null() }
    fn gc_decode(d: &mut GcDecoder<'_>, at: u32) -> Self { d.ptr::<T>(at) as *const T }
}
impl<T: GcPointee> GcPointee for *mut T {
    fn gc_pointee(d: &mut GcDecoder<'_>, t: u32) -> *mut Self { d.object::<*mut T>(t) }
}
impl<T: GcPointee> GcPointee for *const T {
    fn gc_pointee(d: &mut GcDecoder<'_>, t: u32) -> *mut Self { d.object::<*const T>(t) }
}
/// Generated code spells C function pointers `Option<unsafe extern "C" fn(..)>` (often through a
/// typedef). A data file never holds a meaningful one: decode as None, flag a non-zero word.
impl<F: 'static> GcDecode for Option<F> {
    const GC_BYTES: u32 = 4;
    fn gc_zeroed() -> Self { None }
    fn gc_decode(d: &mut GcDecoder<'_>, at: u32) -> Self {
        let w = d.u32_at(at);
        if w != 0 {
            d.issue(format!("function pointer word {w:#x} at {at:#x}: read as None"));
        }
        None
    }
}
impl<F: 'static> GcPointee for Option<F> {
    fn gc_pointee(d: &mut GcDecoder<'_>, t: u32) -> *mut Self { d.object::<Option<F>>(t) }
}
impl<T: GcDecode, const N: usize> GcDecode for [T; N] {
    const GC_BYTES: u32 = T::GC_BYTES * N as u32;
    fn gc_zeroed() -> Self { core::array::from_fn(|_| T::gc_zeroed()) }
    fn gc_decode(d: &mut GcDecoder<'_>, at: u32) -> Self {
        core::array::from_fn(|i| T::gc_decode(d, at + i as u32 * T::GC_BYTES))
    }
}
impl<T: GcDecode, const N: usize> GcPointee for [T; N] {
    fn gc_pointee(d: &mut GcDecoder<'_>, t: u32) -> *mut Self { d.object::<[T; N]>(t) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[repr(C)]
    struct Node {
        v: f32,
        next: *mut Node,
        name: *mut i8,
    }
    impl GcDecode for Node {
        const GC_BYTES: u32 = 12;
        fn gc_zeroed() -> Self { Node { v: 0.0, next: core::ptr::null_mut(), name: core::ptr::null_mut() } }
        fn gc_decode(d: &mut GcDecoder<'_>, at: u32) -> Self {
            Node { v: f32::gc_decode(d, at), next: <*mut Node>::gc_decode(d, at + 4),
                   name: <*mut i8>::gc_decode(d, at + 8) }
        }
    }
    impl GcPointee for Node {
        fn gc_pointee(d: &mut GcDecoder<'_>, t: u32) -> *mut Self { d.object::<Node>(t) }
    }

    #[test]
    fn cycle_shares_objects_and_strings() {
        // node A @0 -> B @12 -> A; both named "hi" @24.
        let mut data = Vec::new();
        for (v, next) in [(1.5f32, 12u32), (-2.0, 0)] {
            data.extend(v.to_be_bytes());
            data.extend(next.to_be_bytes());
            data.extend(24u32.to_be_bytes());
        }
        data.extend(b"hi\0\0");
        let relocs: RelocSet = [4, 8, 16, 20].into_iter().collect();
        let mut d = GcDecoder::new(&data, &relocs);
        let a = d.object::<Node>(0);
        let (arena, issues) = d.finish();
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(arena.len(), 3);
        unsafe {
            let b = (*a).next;
            assert_eq!((*a).v, 1.5);
            assert_eq!((*b).v, -2.0);
            assert_eq!((*b).next, a);
            assert_eq!((*a).name, (*b).name);
            assert_eq!(core::ffi::CStr::from_ptr((*a).name).to_bytes(), b"hi");
        }
    }

    #[test]
    fn unrelocated_word_is_null_with_issue() {
        let data = 0x1234u32.to_be_bytes();
        let relocs = RelocSet::default();
        let mut d = GcDecoder::new(&data, &relocs);
        let p = <*mut u32>::gc_decode(&mut d, 0);
        assert!(p.is_null());
        assert_eq!(d.finish().1.len(), 1);
    }

    /// A 64-byte record `{ u32* arr; u32 count; Node* next }` with `count` from the file.
    fn counted(count: u32) -> (Vec<u8>, RelocSet) {
        let mut data = vec![0u8; 64];
        data[0..4].copy_from_slice(&16u32.to_be_bytes());
        data[4..8].copy_from_slice(&count.to_be_bytes());
        data[8..12].copy_from_slice(&32u32.to_be_bytes());
        (data, [0u32, 8].into_iter().collect())
    }

    /// Hardening regression: a `u32` count of 0xFFFFFFFF sized a 32 GiB (`u64`) / 16 GiB (`u32`, through the shared
    /// window's fallback) array. Now the decode fails, the array is one record, and no pointer is followed after.
    #[test]
    fn count_past_the_cap_fails_without_allocating() {
        for count in [u32::MAX, 0x7FFF_FFFF, 0x1000_0000] {
            let (data, relocs) = counted(count);
            let mut d = GcDecoder::new(&data, &relocs);
            let n = d.u32_at(4) as usize;
            let a = d.ptr_array::<u64>(0, n);
            assert!(!a.is_null());
            assert!(d.failure().is_some(), "count {count:#x}");
            // the shared-window path (u32 <= 16 bytes) on a fresh decoder
            let mut e = GcDecoder::new(&data, &relocs);
            assert!(!e.ptr_array::<u32>(0, count as usize).is_null());
            assert!(e.failure().is_some() && e.largest_array().1 < 1 << 20);
            // once failed, the decode follows no pointer: the next array is not reached at all
            assert!(d.ptr_array::<u32>(0, count as usize).is_null());
            assert!(d.largest_array().1 < 1 << 20, "count {count:#x}: {} bytes charged", d.largest_array().1);
            assert!(d.target(8).is_none(), "a failed decode follows no pointer");
            let (_, _, f) = d.finish_checked();
            assert!(f.unwrap().contains("cap"));
        }
    }

    /// Retail garbage counts stay legal: a spline's `numcv` read as ~95k records past a small data block.
    #[test]
    fn garbage_counts_under_the_cap_still_decode() {
        let (data, relocs) = counted(95_000);
        let mut d = GcDecoder::new(&data, &relocs);
        let p = d.ptr_array::<[f32; 3]>(0, 95_000 * 3 + 4);
        assert!(!p.is_null());
        assert!(d.failure().is_none());
        assert_eq!(unsafe { (*p.add(95_000 * 3 + 3))[2] }, 0.0);
    }

    /// The decode's total cap: many arrays each under the single-array cap.
    #[test]
    fn total_cap() {
        let data = vec![0u8; 64];
        let relocs = RelocSet::default();
        let mut d = GcDecoder::new(&data, &relocs);
        let (one, all) = d.caps();
        let n = one - 1024;
        let mut k = 0;
        while d.failure().is_none() {
            d.array::<u8>(4 * k as u32, n);
            k += 1;
            assert!(k * n <= all + n, "past the total cap without failing");
        }
        assert!(d.failure().unwrap().contains("past its"));
        // after the failure: a small table still comes back whole, a big one as one record
        assert!(d.reserve(0, 64));
        assert!(!d.reserve(0, 1 << 20));
    }
}

/// Debug: called with each kept issue string's bytes (`melee_engine::hwwatch`), 0 = none.
pub static ISSUE_HOOK: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
