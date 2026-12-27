//! The asset service's recording heap (notes/asset-service-design.md, "decode plan").
//!
//! While a thread records ([`begin_recording`] .. [`end_recording`]), the process allocator (the binary's `#[global_allocator]`) serves
//! that thread's allocations from one *slot* of a reserved address range instead of the game arena or the system heap:
//! a bump allocator that never reuses memory, so every block starts zeroed and the bytes a decode leaves are a pure
//! function of its input. A free only marks the block dead. The asset service then copies the blocks that are
//! reachable from the decode's result into the game arena at the apply tick and rewrites the pointers between them
//! (asset.rs), so the arena sees the same allocations whichever thread decoded and whenever it did.
//!
//! The range is reserved once at boot ([`init`]) and its bookkeeping lives in a heap cell whose address the static
//! holds (statics are snapshot state; the cell is not, and a rollback load must not rewind which slots are in use).
//! A free of an address in the range by a thread that is not recording it is a no-op (the slot owns the memory).

use core::alloc::Layout;
use core::cell::Cell;
use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering::*};

/// Bytes per slot (reserved; committed on demand).
pub const SLOT: usize = 1 << 30;
/// Slots in the range (one per prepared file kept; at most 64, the mask width).
pub const NSLOT: usize = 64;
/// The slot's tail holds the block records (not recorded allocations).
const META: usize = 64 << 20;
/// Commit granularity of the block area. Windows charges committed pages to the process's private bytes whether or not
/// they are ever touched, and every slot a kept plan holds keeps its commit: a coarse step left ~0.5 MB per slot unused.
const STEP: usize = 256 << 10;
/// Commit granularity of the block records and the event log (most recordings write a few KB of each; a 1 MB step
/// left ~2 MB committed and untouched per slot, ~85 MB over the 40-odd slots a match keeps).
const META_STEP: usize = 64 << 10;

struct State {
    base: usize,
    used: AtomicU64,
    /// MELEE_ASSET_TRAP, read at init (a lazy static here was host state the snapshot check saw change).
    trap: usize,
    /// Per slot: bytes from its start that the last user committed (and wrote). A released slot keeps its pages
    /// (a fresh page costs a fault per 4 KB on first touch, which made a prepare ~1.8x the old decode); the next
    /// taker zeroes this much instead, and pages past [`KEEP_COMMITTED`] are given back.
    dirty: [core::sync::atomic::AtomicUsize; NSLOT],
}
const KEEP_COMMITTED: usize = 256 << 20;
static STATE: AtomicPtr<State> = AtomicPtr::new(core::ptr::null_mut());

/// One recorded allocation.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Blk {
    pub at: usize,
    pub size: usize,
    pub align: usize,
    pub live: usize,
}

/// A thread's recording into one slot.
pub struct Rec {
    pub slot: usize,
    pub lo: usize,
    /// First byte of the block area (after the raw image).
    pub data_lo: usize,
    pub bump: usize,
    committed: usize,
    meta: *mut Blk,
    pub n: usize,
    meta_committed: usize,
    /// The allocation events in order ([`Ev`]), in the slot's last [`META`] / 2 bytes.
    ev: *mut u64,
    pub nev: usize,
    ev_committed: usize,
}

/// One recorded allocator call: `kind << 62 | a << 31 | b` (block indices).
pub mod ev {
    pub const ALLOC: u64 = 0;
    pub const FREE: u64 = 1;
    pub const REALLOC: u64 = 2;
    pub fn pack(kind: u64, a: usize, b: usize) -> u64 {
        kind << 62 | (a as u64) << 31 | b as u64
    }
    pub fn unpack(e: u64) -> (u64, usize, usize) {
        (e >> 62, ((e >> 31) & 0x7FFF_FFFF) as usize, (e & 0x7FFF_FFFF) as usize)
    }
}

thread_local! {
    static CUR: Cell<*mut Rec> = const { Cell::new(core::ptr::null_mut()) };
}

#[cfg(windows)]
mod sys {
    extern "system" {
        pub fn VirtualAlloc(addr: *mut core::ffi::c_void, size: usize, ty: u32, prot: u32) -> *mut core::ffi::c_void;
        pub fn VirtualFree(addr: *mut core::ffi::c_void, size: usize, ty: u32) -> i32;
    }
    pub unsafe fn reserve(n: usize) -> usize {
        VirtualAlloc(core::ptr::null_mut(), n, 0x2000, 0x04) as usize
    }
    pub unsafe fn reserve_at(at: usize, n: usize) -> usize {
        VirtualAlloc(at as *mut _, n, 0x2000 | 0x200000, 0x04) as usize
    }
    extern "system" {
        fn GetWriteWatch(flags: u32, base: *mut core::ffi::c_void, size: usize, addrs: *mut *mut core::ffi::c_void, count: *mut usize, gran: *mut u32) -> u32;
    }
    /// Pages of `[a, a + n)` written since the last reset (and reset them): page addresses, ascending. None: unknown.
    pub unsafe fn written(a: usize, n: usize) -> Option<Vec<usize>> {
        let mut out = Vec::new();
        let mut buf = vec![core::ptr::null_mut::<core::ffi::c_void>(); 1 << 16];
        let mut at = a;
        while at < a + n {
            let mut count = buf.len();
            let mut gran = 0u32;
            if GetWriteWatch(1, at as *mut _, a + n - at, buf.as_mut_ptr(), &mut count, &mut gran) != 0 {
                return None;
            }
            out.extend(buf[..count].iter().map(|&p| p as usize));
            if count < buf.len() {
                break;
            }
            at = out.last().unwrap() + 4096;
        }
        Some(out)
    }
    pub unsafe fn commit(at: usize, n: usize) -> bool {
        !VirtualAlloc(at as *mut _, n, 0x1000, 0x04).is_null()
    }
    pub unsafe fn decommit(at: usize, n: usize) {
        VirtualFree(at as *mut _, n, 0x4000);
    }
    /// Zero `[at, at + n)` of a committed slot (its taker's fresh start; the write watch is reset after).
    pub unsafe fn zero_slot_range(at: usize, n: usize) {
        core::ptr::write_bytes(at as *mut u8, 0, n);
    }
}
/// Linux: the range is a PROT_NONE, MAP_NORESERVE mapping (as the arena's reserve); a commit makes pages read-write
/// (zero-filled on first touch), a decommit drops them and makes them inaccessible again, as Windows' MEM_DECOMMIT.
/// The write watch is the page table: a page of a slot is reported written when it is present (or swapped out) in
/// `/proc/self/pagemap`. A page only read maps the shared zero page and counts as written too, which is conservative
/// (the plan builder then scans / copies its zeros); a page never touched since the slot's pages were dropped is
/// absent and still zero, the same guarantee `GetWriteWatch` gives. A taken slot's pages up to its last user's dirty
/// mark are zeroed by dropping them ([`zero_slot_range`]): absent again, as a reset watch would report them.
#[cfg(target_os = "linux")]
mod sys {
    pub unsafe fn reserve_at(at: usize, n: usize) -> usize {
        let fixed = if at != 0 { libc::MAP_FIXED_NOREPLACE } else { 0 };
        let p = libc::mmap(at as *mut _, n, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | fixed, -1, 0);
        if p == libc::MAP_FAILED {
            return 0;
        }
        if at != 0 && p as usize != at {
            // a kernel without MAP_FIXED_NOREPLACE took the address as a hint only
            libc::munmap(p, n);
            return 0;
        }
        p as usize
    }
    /// Pages of `[a, a + n)` present or swapped (see the module note), ascending. Nothing is reset: the caller's
    /// reset point is the slot's decommit at release (its pages are absent again).
    pub unsafe fn written(a: usize, n: usize) -> Option<Vec<usize>> {
        use std::io::{Read, Seek, SeekFrom};
        // opened per call (a prepare or a slot take, off the game thread): no handle in a static a rollback load rewinds
        let mut f = std::fs::File::open("/proc/self/pagemap").ok()?;
        let pages = n / 4096;
        let mut out = Vec::new();
        let mut buf = vec![0u8; 8 * 4096];
        let mut k = 0;
        while k < pages {
            let m = (pages - k).min(4096);
            f.seek(SeekFrom::Start(((a / 4096 + k) * 8) as u64)).ok()?;
            f.read_exact(&mut buf[..m * 8]).ok()?;
            for i in 0..m {
                let e = u64::from_le_bytes(buf[i * 8..i * 8 + 8].try_into().unwrap());
                if e & (3 << 62) != 0 {
                    out.push(a + (k + i) * 4096);
                }
            }
            k += m;
        }
        Some(out)
    }
    pub unsafe fn commit(at: usize, n: usize) -> bool {
        libc::mprotect(at as *mut _, n, libc::PROT_READ | libc::PROT_WRITE) == 0
    }
    pub unsafe fn decommit(at: usize, n: usize) {
        libc::madvise(at as *mut _, n, libc::MADV_DONTNEED);
        libc::mprotect(at as *mut _, n, libc::PROT_NONE);
    }
    /// Zero `[at, at + n)` of a committed slot by dropping its pages (whole pages; a partial last page is written):
    /// they read zero and are absent again, so the write watch above does not count them. During a fight
    /// ([`super::set_in_fight`]) the pages are written with zeros instead and stay resident: no page is given back
    /// mid-match (the plan cache cap's rule, perf.md); they then count as written (more scanning, same plan).
    pub unsafe fn zero_slot_range(at: usize, n: usize) {
        if super::in_fight() {
            core::ptr::write_bytes(at as *mut u8, 0, n);
            return;
        }
        let a = at & !0xFFF;
        let full = (at + n) & !0xFFF;
        if full > a {
            libc::madvise(a as *mut _, full - a, libc::MADV_DONTNEED);
        }
        if at + n > full.max(at) {
            core::ptr::write_bytes(full.max(at) as *mut u8, 0, at + n - full.max(at));
        }
    }
}
#[cfg(not(any(windows, target_os = "linux")))]
mod sys {
    pub unsafe fn reserve(_n: usize) -> usize {
        0
    }
    pub unsafe fn reserve_at(_at: usize, _n: usize) -> usize {
        0
    }
    pub unsafe fn written(_a: usize, _n: usize) -> Option<Vec<usize>> {
        None
    }
    pub unsafe fn commit(_at: usize, _n: usize) -> bool {
        false
    }
    pub unsafe fn decommit(_at: usize, _n: usize) {}
    pub unsafe fn zero_slot_range(at: usize, n: usize) {
        core::ptr::write_bytes(at as *mut u8, 0, n);
    }
}

/// Reserve the range (once, at boot, before any snapshot). False: not supported here (the service stays off).
pub fn init() -> bool {
    POISON_ON.store(std::env::var_os("MELEE_ASSET_POISON").is_some(), core::sync::atomic::Ordering::Relaxed);
    if !STATE.load(Acquire).is_null() {
        return true;
    }
    // a fixed, odd-looking base first: the plan builder takes any word inside the range for a pointer, so the range
    // should be one that plain data (big-endian words, floats, text) is unlikely to spell
    // (with write watch: the plan builder reads only the pages a decode wrote; see [`written_pages`])
    let mut base = unsafe { sys::reserve_at(0x5C7A_0000_0000, SLOT * NSLOT + SLOT) };
    if base == 0 {
        base = unsafe { sys::reserve_at(0, SLOT * NSLOT + SLOT) };
    }
    if base == 0 {
        return false;
    }
    let base = (base + SLOT - 1) & !(SLOT - 1);
    let st = unsafe { std::alloc::GlobalAlloc::alloc(&std::alloc::System, Layout::new::<State>()) } as *mut State;
    unsafe { st.write(State { base, used: AtomicU64::new(0), trap: std::env::var("MELEE_ASSET_TRAP").ok().and_then(|v| v.parse().ok()).unwrap_or(0), dirty: [const { core::sync::atomic::AtomicUsize::new(0) }; NSLOT] }) };
    STATE.store(st, Release);
    true
}

fn state() -> Option<&'static State> {
    let p = STATE.load(Acquire);
    (!p.is_null()).then(|| unsafe { &*p })
}

/// True when `p` lies in the recording range (any slot).
#[inline]
pub fn in_range(p: *const u8) -> bool {
    let p = p as usize;
    match state() {
        Some(s) => p >= s.base && p < s.base + SLOT * NSLOT,
        None => false,
    }
}

/// True while this thread records.
#[inline]
pub fn active() -> bool {
    CUR.with(|c| !c.get().is_null())
}

/// The slots whose addresses `data` can spell, as a mask. The plan builder (asset.rs `prepare`) knows a pointer only by
/// its value, and the top half of a slot's addresses is a small integer (0x5C7A..=0x5C89): a file with that integer as
/// data gives a native record with a word that reads as a pointer (Peach's and Roy's ledge attack clips are 0x5C7A
/// bytes long: the apply wrote a pointer over their motion row). Read as one 32-bit field, two 16-bit ones, or bytes.
/// Left open: a number the decode computes, or widens from 16 bits, is not in the file as such. No file of the vanilla
/// disc has one (every file in every slot equals its in-place decode); a mod's could.
fn spelled_slots(base: usize, data: &[u8]) -> u64 {
    let top = |slot: usize| ((base + slot * SLOT) >> 32) as u32;
    let first = top(0);
    let mut tops = 0u32;
    for w in data.chunks_exact(4) {
        let v = u32::from_be_bytes(w.try_into().unwrap());
        for t in [v, v.rotate_left(16), v.swap_bytes()] {
            let k = t.wrapping_sub(first);
            if k < u32::BITS {
                tops |= 1 << k;
            }
        }
    }
    (0..NSLOT).filter(|&i| tops >> (top(i) - first) & 1 != 0).fold(0, |m, i| m | 1 << i)
}

/// Claim a free slot for a file whose data block is `data`: one whose addresses it does not spell
/// ([`spelled_slots`]). None when there is none.
pub fn take_slot(data: &[u8]) -> Option<usize> {
    let s = state()?;
    let spelled = spelled_slots(s.base, data);
    loop {
        let m = s.used.load(Acquire);
        let free = (!(m | spelled)).trailing_zeros() as usize;
        if free >= NSLOT {
            return None;
        }
        if s.used.compare_exchange(m, m | (1 << free), AcqRel, Acquire).is_ok() {
            let d = s.dirty[free].swap(0, AcqRel);
            if d > 0 {
                let t0 = std::time::Instant::now();
                // Commit before zeroing: `dirty` is a high-water mark, not a page map, and a page under it can be
                // uncommitted (the page between a prepare's raw image and its first block when the image's commit
                // ended on the 256 KB step just below it: the zeroing wrote into it and faulted, Nov 27 crash at slot
                // +0x80000). Committing pages that already are is a no-op; a newly committed one reads zero.
                if !unsafe { sys::commit(s.base + free * SLOT, d) } {
                    s.dirty[free].fetch_max(d, AcqRel);
                    s.used.fetch_and(!(1u64 << free), AcqRel);
                    return None;
                }
                unsafe { sys::zero_slot_range(s.base + free * SLOT, d) };
                if crate::arena::rb_diag() {
                    crate::arena::rb_diag_log("recheap take_slot zero (KB)", d >> 10, t0.elapsed().as_micros() as u64);
                }
            }
            // the zeroing (and the last user's writes) are not this user's writes
            let _ = unsafe { sys::written(s.base + free * SLOT, SLOT - META) };
            return Some(free);
        }
    }
}

/// Committed pages kept over all FREE slots (a reuse skips the 4 KB first-touch faults). Past it a released slot is
/// decommitted whole, block records and event log included: before, every slot a plan had ever used kept up to
/// [`KEEP_COMMITTED`] of pages after the plan went, so evicting plans freed nothing (perf.md "Plan cache cap").
const KEEP_FREE_COMMITTED: usize = 64 << 20;

/// (slots in use, their dirty bytes, dirty bytes kept committed in free slots) for the memory report.
pub fn stats() -> (usize, usize, usize) {
    let Some(s) = state() else { return (0, 0, 0) };
    let used = s.used.load(Acquire);
    let (mut n, mut u, mut k) = (0, 0, 0);
    for i in 0..NSLOT {
        let d = s.dirty[i].load(Acquire);
        if used & (1 << i) != 0 {
            n += 1;
            u += d;
        } else {
            k += d;
        }
    }
    (n, u, k)
}

/// Give a slot back: its pages are dropped (they read zero when committed again).
pub fn release_slot(slot: usize) {
    let Some(s) = state() else { return };
    let d = s.dirty[slot].load(Acquire);
    let used = s.used.load(Acquire);
    let kept_free: usize = (0..NSLOT).filter(|&i| i != slot && used & (1 << i) == 0).map(|i| s.dirty[i].load(Acquire)).sum();
    if kept_free + d.min(KEEP_COMMITTED) > KEEP_FREE_COMMITTED {
        // Decommitting resident pages costs ms per 100 MB: never on the thread that dropped the plan (often the
        // game's). The slot stays taken until the asset worker has given its pages back ([`drain_decommits`]).
        if DRAINER.load(Acquire) {
            DECOMMIT.fetch_or(1 << slot, AcqRel);
            return;
        }
        unsafe { sys::decommit(s.base + slot * SLOT, SLOT) };
        s.dirty[slot].store(0, Release);
    } else if d > KEEP_COMMITTED {
        let t0 = std::time::Instant::now();
        let _z = melee_core::frameprof::Span::new(melee_core::frameprof::Kind::Note, || melee_core::frameprof::Text::new().s("recheap release decommit"));
        unsafe { sys::decommit(s.base + slot * SLOT + KEEP_COMMITTED, SLOT - META - KEEP_COMMITTED) };
        s.dirty[slot].store(KEEP_COMMITTED, Release);
        if crate::arena::rb_diag() {
            crate::arena::rb_diag_log("recheap release_slot decommit (dirty KB)", d >> 10, t0.elapsed().as_micros() as u64);
        }
    } else if crate::arena::rb_diag() {
        crate::arena::rb_diag_log("recheap release_slot (dirty KB, no decommit)", d >> 10, 0);
    }
    s.used.fetch_and(!(1u64 << slot), AcqRel);
}

/// An asset worker calls [`drain_decommits`] (set by it at start); without one a release decommits in place.
pub static DRAINER: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Released slots waiting for [`drain_decommits`] (still marked used meanwhile).
static DECOMMIT: AtomicU64 = AtomicU64::new(0);

/// Whether released slots wait for their pages to be given back.
pub fn decommits_pending() -> bool {
    DECOMMIT.load(Acquire) != 0
}

/// Give back the pages of the slots [`release_slot`] queued, then free the slots. The asset worker's thread only.
pub fn drain_decommits() {
    let Some(s) = state() else { return };
    let m = DECOMMIT.swap(0, AcqRel);
    for slot in (0..NSLOT).filter(|&i| m & (1 << i) != 0) {
        unsafe { sys::decommit(s.base + slot * SLOT, SLOT) };
        s.dirty[slot].store(0, Release);
        s.used.fetch_and(!(1u64 << slot), AcqRel);
    }
}

/// A fight scene is on (VS / sudden death; set by the asset service's `scene_prefetch` at each scene change). While
/// it is, the host's background memory work holds off so that nothing competes with the fight's ticks: the asset
/// worker starts no job, a hint evicts no plan (a plan's drop decommits its slot on the thread that drops it, the
/// game's: 20-80 ms ticks on Windows), the snapshot page reaper waits, and Linux slot zeroing writes instead of
/// dropping pages. Host state off the snapshot (`arena::SysStatic`): a plain static was rewound by a rollback load
/// to its value at the session's base, which can predate the fight.
static IN_FIGHT: crate::arena::SysStatic<bool> = crate::arena::SysStatic::new(|| false);
pub fn set_in_fight(on: bool) {
    IN_FIGHT.with(|f| *f = on);
}
pub fn in_fight() -> bool {
    IN_FIGHT.with(|f| *f)
}

/// Note how far slot `slot` was written (its taker zeroes that much on reuse).
pub fn note_dirty(slot: usize, upto: usize) {
    if let Some(s) = state() {
        s.dirty[slot].fetch_max(upto, AcqRel);
    }
}

/// Start of slot `slot`.
pub fn slot_base(slot: usize) -> usize {
    state().map_or(0, |s| s.base + slot * SLOT)
}

/// Commit `[at, at + n)` inside a slot (for the raw image the caller places before the blocks).
pub fn commit(at: usize, n: usize) -> bool {
    let a = at & !(STEP - 1);
    let b = (at + n + STEP - 1) & !(STEP - 1);
    unsafe { sys::commit(a, b - a) }
}

/// Place a raw file image of `len` bytes in `slot`: commits the slot from its start up to the first block byte and
/// returns (image start, first block byte) for [`Rec::new`]. Every page below the second value is committed, so the
/// recording's dirty mark ([`end_recording`]) never covers an uncommitted page. Before, the image's commit ended at the
/// 256 KB step after the image while the blocks began one page past the image: for an image ending within 4 KB below
/// a step, the page at the step was never committed, and the slot's next taker faulted zeroing it ([`take_slot`]).
pub fn place_image(slot: usize, len: usize) -> Option<(usize, usize)> {
    let lo = slot_base(slot);
    if lo == 0 {
        return None;
    }
    let raw = lo + 0x1000;
    let data_lo = Rec::data_start(raw + len + 0x1000);
    if data_lo > lo + SLOT - META || !commit(lo, data_lo - lo) {
        return None;
    }
    Some((raw, data_lo))
}

impl Rec {
    /// A recording into `slot` whose blocks start at `data_lo` (inside the slot, already past whatever the caller put there).
    /// The page-aligned first block byte [`Rec::new`] makes of `data_lo`.
    pub fn data_start(data_lo: usize) -> usize {
        (data_lo + 0xFFF) & !0xFFF
    }
    /// The recording's dirty mark starts at `data_lo`: the caller has committed every page of the slot below it
    /// ([`place_image`]).
    pub fn new(slot: usize, data_lo: usize) -> Rec {
        let lo = slot_base(slot);
        let data_lo = Rec::data_start(data_lo);
        let ev = lo + SLOT - META / 2;
        Rec { slot, lo, data_lo, bump: data_lo, committed: data_lo, meta: (lo + SLOT - META) as *mut Blk, n: 0, meta_committed: lo + SLOT - META, ev: ev as *mut u64, nev: 0, ev_committed: ev }
    }
    /// The block records, in allocation (= address) order.
    pub fn events(&self) -> &[u64] {
        unsafe { core::slice::from_raw_parts(self.ev, self.nev) }
    }
    /// Forget the events so far (the probe allocation before a decode).
    pub fn clear_events(&mut self) {
        self.nev = 0;
    }
    unsafe fn push_ev(&mut self, e: u64) -> bool {
        let end = self.ev as usize + (self.nev + 1) * 8;
        if end > self.lo + SLOT {
            return false;
        }
        if end > self.ev_committed {
            if !sys::commit(self.ev_committed, META_STEP) {
                return false;
            }
            self.ev_committed += META_STEP;
        }
        self.ev.add(self.nev).write(e);
        self.nev += 1;
        true
    }
    /// Give back the pages of the block records and the event log (the recording is over and its plan holds copies):
    /// they read zero when a later recording into this slot commits them again. The recording is empty after.
    pub fn drop_records(&mut self) {
        let meta0 = self.lo + SLOT - META;
        let ev0 = self.lo + SLOT - META / 2;
        unsafe {
            if self.meta_committed > meta0 {
                sys::decommit(meta0, self.meta_committed - meta0);
            }
            if self.ev_committed > ev0 {
                sys::decommit(ev0, self.ev_committed - ev0);
            }
        }
        self.meta_committed = meta0;
        self.ev_committed = ev0;
        self.n = 0;
        self.nev = 0;
    }
    pub fn blocks(&self) -> &[Blk] {
        unsafe { core::slice::from_raw_parts(self.meta, self.n) }
    }
    /// The index of the block that contains `p` (its one-past-end address included), live or dead.
    pub fn find(&self, p: usize) -> Option<usize> {
        let b = self.blocks();
        let i = b.partition_point(|x| x.at <= p);
        if i == 0 {
            return None;
        }
        let x = &b[i - 1];
        (p <= x.at + x.size).then_some(i - 1)
    }
}

/// Make `r` this thread's recording.
///
/// # Safety
/// `r` stays alive and in place until [`end_recording`].
pub unsafe fn begin_recording(r: *mut Rec) {
    CUR.with(|c| c.set(r));
}

pub fn end_recording() {
    let r = CUR.with(|c| c.replace(core::ptr::null_mut()));
    if !r.is_null() {
        let r = unsafe { &*r };
        note_dirty(r.slot, r.committed - r.lo);
    }
}

/// Serve `l` from this thread's recording (null when the slot is full).
///
/// # Safety
/// Called by the process allocator while [`active`].
pub unsafe fn alloc(l: Layout) -> *mut u8 {
    trap(l.size());
    let p = alloc_block(l);
    if !p.is_null() {
        let r = &mut *CUR.with(|c| c.get());
        if !r.push_ev(ev::pack(ev::ALLOC, r.n - 1, 0)) {
            return core::ptr::null_mut();
        }
    }
    p
}

/// A recorded `realloc` of the block at `p` (`old` bytes) to `n` bytes: always a new block (memory is never reused),
/// recorded as one REALLOC event so a replay makes the same `realloc` call (which the arena may do in place).
///
/// # Safety
/// `p` is a live block of this thread's recording.
pub unsafe fn realloc(p: *mut u8, old: Layout, n: usize) -> *mut u8 {
    let r = &mut *CUR.with(|c| c.get());
    let Some(i) = r.find(p as usize).filter(|&i| r.blocks()[i].at == p as usize) else { return core::ptr::null_mut() };
    let q = alloc_block(Layout::from_size_align_unchecked(n, old.align()));
    if q.is_null() {
        return q;
    }
    core::ptr::copy_nonoverlapping(p, q, old.size().min(n));
    (*r.meta.add(i)).live = 0;
    poison(p, old.size());
    if !r.push_ev(ev::pack(ev::REALLOC, i, r.n - 1)) {
        return core::ptr::null_mut();
    }
    q
}

unsafe fn alloc_block(l: Layout) -> *mut u8 {
    let r = &mut *CUR.with(|c| c.get());
    let al = l.align().max(16);
    let p = (r.bump + al - 1) & !(al - 1);
    // a 16-byte gap after each block keeps one-past-end pointers unambiguous
    let end = p + l.size().max(1) + 16;
    if end > r.lo + SLOT - META {
        return core::ptr::null_mut();
    }
    if end > r.committed {
        let to = (end + STEP - 1) & !(STEP - 1);
        if !sys::commit(r.committed, to - r.committed) {
            return core::ptr::null_mut();
        }
        r.committed = to;
    }
    let mend = r.meta as usize + (r.n + 1) * core::mem::size_of::<Blk>();
    if mend > r.meta_committed {
        if mend > r.lo + SLOT - META / 2 {
            return core::ptr::null_mut();
        }
        if !sys::commit(r.meta_committed, META_STEP) {
            return core::ptr::null_mut();
        }
        r.meta_committed += META_STEP;
    }
    r.meta.add(r.n).write(Blk { at: p, size: l.size(), align: l.align(), live: 1 });
    r.n += 1;
    r.bump = end;
    p as *mut u8
}

/// A free of a recorded address: marks the block dead when this thread records its slot, else nothing (the slot owns it).
///
/// # Safety
/// Called by the process allocator for an address [`in_range`].
pub unsafe fn free(p: *mut u8) {
    let r = CUR.with(|c| c.get());
    if r.is_null() {
        return;
    }
    let r = &mut *r;
    if (p as usize) < r.data_lo || (p as usize) >= r.bump {
        return;
    }
    if let Some(i) = r.find(p as usize) {
        if r.blocks()[i].at == p as usize && (*r.meta.add(i)).live == 1 {
            (*r.meta.add(i)).live = 0;
            poison(p, r.blocks()[i].size);
            r.push_ev(ev::pack(ev::FREE, i, 0));
        }
    }
}

/// The pages of `[a, a + n)` (inside a slot) written since the slot was taken, ascending; None: not known (treat all
/// as written).
pub fn written_pages(a: usize, n: usize) -> Option<Vec<usize>> {
    unsafe { sys::written(a & !0xFFF, ((a + n + 0xFFF) & !0xFFF) - (a & !0xFFF)) }
}

/// `MELEE_ASSET_TRAP=<size>` (debug): print a backtrace for every recorded allocation of exactly that size.
fn trap(n: usize) {
    let st = STATE.load(Acquire);
    let t = if st.is_null() { 0 } else { unsafe { (*st).trap } };
    if t == 0 || n != t {
        return;
    }
    let r = CUR.with(|c| c.replace(core::ptr::null_mut()));
    {
        eprintln!("asset trap: recorded alloc of {n}:
{}", std::backtrace::Backtrace::force_capture());
    }
    CUR.with(|c| c.set(r));
}

/// Run `f` with this thread's recording paused (its allocations go wherever they would outside one).
pub fn paused<R>(f: impl FnOnce() -> R) -> R {
    let r = CUR.with(|c| c.replace(core::ptr::null_mut()));
    let o = f();
    CUR.with(|c| c.set(r));
    o
}

/// `MELEE_ASSET_POISON=1` (debug): freed recorded blocks are filled with [`POISON`]; [`poisoned_writes`] then finds
/// writes made into a block after its free (a use after free in the decode: in the game arena such a write lands in
/// whatever block took the address since).
pub const POISON: u8 = 0xDB;
static POISON_ON: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Read once by [`init`] (never from inside the allocator: an env read allocates).
pub fn poison_on() -> bool {
    POISON_ON.load(core::sync::atomic::Ordering::Relaxed)
}
unsafe fn poison(p: *mut u8, n: usize) {
    if poison_on() {
        core::ptr::write_bytes(p, POISON, n);
    }
}
/// (block, offset, 8 bytes there) of every dead block word that is no longer all poison (debug, see [`poison_on`]).
pub fn poisoned_writes(r: &Rec) -> Vec<(usize, usize, usize, [u8; 8])> {
    let mut v = Vec::new();
    // writes past a block's end land in the 16-byte gap after it (never handed out: still zero); in the game arena the
    // same write lands in the next block of the size class
    let bl = r.blocks();
    for (i, b) in bl.iter().enumerate() {
        let end = b.at + b.size.max(1);
        let lim = bl.get(i + 1).map_or(end + 16, |n| n.at).min(end + 16);
        let g = unsafe { core::slice::from_raw_parts(end as *const u8, lim.saturating_sub(end)) };
        if let Some(k) = g.iter().position(|&c| c != 0) {
            let mut x = [0u8; 8];
            for (j, c) in g.iter().skip(k).take(8).enumerate() { x[j] = *c; }
            v.push((i, b.size, b.size + k + (1 << 40), x)); // offset past the end (flag bit 40)
        }
    }
    for (i, b) in r.blocks().iter().enumerate() {
        if b.live == 1 {
            continue;
        }
        let m = unsafe { core::slice::from_raw_parts(b.at as *const u8, b.size) };
        let mut off = 0;
        while off < b.size {
            if m[off] != POISON {
                let w = off & !7;
                let mut x = [0u8; 8];
                for k in 0..8 { if w + k < b.size { x[k] = m[w + k]; } }
                v.push((i, b.size, w, x));
                off = w + 8;
                continue;
            }
            off += 1;
        }
    }
    v
}

/// The slot and offset of `p` when it lies in the recording range (crash reports).
pub fn locate(p: usize) -> Option<(usize, usize)> {
    let s = state()?;
    (p >= s.base && p < s.base + SLOT * NSLOT).then(|| ((p - s.base) / SLOT, (p - s.base) % SLOT))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The Nov 27 crash. The old prepare layout (image commit rounded to 256 KB, blocks from one page past the image)
    /// left the page at the step uncommitted under the dirty mark when the image ended within 4 KB below a step; the
    /// next `take_slot` of that slot zeroed it and faulted (write to slot +0x80000 for a 0x7E001..=0x7F000 byte image).
    #[test]
    fn slot_reuse_after_an_image_ending_below_a_commit_step() {
        let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        assert!(init());
        for len in [0x7E001usize, 0x7E800, 0x7F000, 0x3E400, 0x40000, 0x1234] {
            // the old layout on purpose: take_slot must survive the dirty mark it leaves
            let slot = take_slot(&[]).expect("slot");
            let lo = slot_base(slot);
            let raw = lo + 0x1000;
            assert!(commit(raw, len));
            unsafe { core::ptr::write_bytes(raw as *mut u8, 0xA5, len) };
            let mut rec = Box::new(Rec::new(slot, raw + len + 0x1000));
            unsafe { begin_recording(&mut *rec) };
            let p = unsafe { alloc(Layout::from_size_align(64, 8).unwrap()) };
            assert!(!p.is_null());
            unsafe { p.write_bytes(0x5A, 64) };
            end_recording();
            let end = rec.committed;
            release_slot(slot);
            // lowest free slot first: the same one, its dirty range zeroed (gap page included)
            let again = take_slot(&[]).expect("slot");
            assert_eq!(again, slot, "len {len:#x}");
            let z = unsafe { core::slice::from_raw_parts(lo as *const u8, end - lo) };
            assert!(z.iter().all(|&b| b == 0), "len {len:#x}: slot not zero after reuse");
            release_slot(again);
        }
    }

    /// [`place_image`] commits every byte below the first block byte.
    #[test]
    fn place_image_commits_through_the_first_block() {
        let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        assert!(init());
        for len in [0x7E001usize, 0x7F000, 0x3EFFF, 0x3F000, 0x40000, 1] {
            let slot = take_slot(&[]).expect("slot");
            let lo = slot_base(slot);
            let (raw, data_lo) = place_image(slot, len).expect("place");
            assert_eq!(raw, lo + 0x1000);
            assert!(data_lo >= raw + len + 0x1000 && data_lo & 0xFFF == 0);
            // faults on an uncommitted page
            unsafe { core::ptr::write_bytes(lo as *mut u8, 0x11, data_lo - lo) };
            let mut rec = Box::new(Rec::new(slot, data_lo));
            assert_eq!(rec.data_lo, data_lo);
            unsafe { begin_recording(&mut *rec) };
            end_recording();
            release_slot(slot);
            let again = take_slot(&[]).expect("slot");
            release_slot(again);
        }
        let b = slot_base(3);
        assert_eq!(locate(b + 0x80000), Some((3, 0x80000)));
        assert_eq!(locate(0x1000), None);
    }
}
