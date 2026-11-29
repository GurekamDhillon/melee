//! Diagnostics: `MELEE_HEAP24=<log file>` checks every game-heap allocation against the heap and arena sizes of a
//! real 24 MB GameCube (retail NTSC 1.02) and logs each one that would have failed there (notes/heap24.md).
//!
//! This module is only the event seam: the allocators (`melee_runtime`'s lbMemory, the engine's OSAlloc seams) call
//! [`ev`], which costs one relaxed load when the check is off and does nothing else. The model (retail capacities,
//! shadow allocators, the log) lives in `melee_engine::heap24`, which installs [`HOOK`]. It only observes: no
//! allocation, pointer or game value changes, so no hash moves. Host-only state, never snapshotted: use it with
//! goldens and replays, not with rollback (a rolled-back frame would count its allocations twice).
use core::sync::atomic::{AtomicU32, AtomicU8, Ordering::Relaxed};

static STATE: AtomicU8 = AtomicU8::new(0); // 0 unknown, 1 off, 2 on

/// One allocator event. Pointers are the port's (native) addresses; sizes are the bytes the port asked for.
#[derive(Clone, Copy, Debug)]
pub enum Ev {
    /// `OSCreateHeap(lo, hi) = id`.
    OsCreate { id: i32, lo: usize, hi: usize },
    /// `OSDestroyHeap(id)`.
    OsDestroy { id: i32 },
    /// `OSAllocFromHeap(id, n) = p` (p == 0: the port's allocation failed too).
    OsAlloc { id: i32, p: usize, n: u32 },
    /// `OSFreeToHeap(id, p)`.
    OsFree { id: i32, p: usize },
    /// `lbMemory_80014E24(lo, hi) = h` (an lbHeap handle heap: ARAM, Seq, Stay, AllM, AllA, Scene).
    LbCreate { h: usize, lo: usize, hi: usize },
    /// `lbMemory_80014EEC(h)` / `lbMemory_800155A4` (the handle and all its blocks are released).
    LbDestroy { h: usize },
    /// `lbMemory_80014FC8(h, size) = entry` (`size` already rounded to 32 bytes).
    LbAlloc { h: usize, entry: usize, size: u32 },
    /// `lbMemFreeToHeap(h, addr)`: the block entry released.
    LbFree { h: usize, entry: usize },
    /// `lbMemory_8001529C(h)`: the compaction that slides every block of `h` down.
    LbCompact { h: usize },
    /// The SFX bank ARAM budget `HSD_SynthInit` took (`lbl_804D3870`, the sum of the three banks).
    AramBanks { bytes: u32 },
    /// The disc is an m-ex disc (MxDt.dat loaded): m-ex's heap definition applies.
    Mex,
}

/// Set by `melee_engine::heap24::install`.
pub static mut HOOK: Option<fn(Ev)> = None;

/// Allocations made while a [`FileScope`] is open hold file bytes (an archive's raw image, a DAT read):
/// their size is the file's size on the disc, so exactly the GameCube's.
pub static FILE_DEPTH: AtomicU32 = AtomicU32::new(0);

#[inline]
pub fn on() -> bool {
    match STATE.load(Relaxed) {
        2 => true,
        1 => false,
        _ => {
            let v = std::env::var_os("MELEE_HEAP24").is_some_and(|v| !v.is_empty());
            STATE.store(if v { 2 } else { 1 }, Relaxed);
            v
        }
    }
}

#[inline]
pub fn ev(e: Ev) {
    if on() {
        if let Some(f) = unsafe { HOOK } {
            f(e)
        }
    }
}

/// Marks the allocations inside it as file data (see [`FILE_DEPTH`]).
pub struct FileScope(bool);
impl FileScope {
    #[inline]
    pub fn enter() -> FileScope {
        let on = on();
        if on {
            FILE_DEPTH.fetch_add(1, Relaxed);
        }
        FileScope(on)
    }
}
impl Drop for FileScope {
    #[inline]
    fn drop(&mut self) {
        if self.0 {
            FILE_DEPTH.fetch_sub(1, Relaxed);
        }
    }
}

#[inline]
pub fn in_file_scope() -> bool {
    FILE_DEPTH.load(Relaxed) != 0
}

/// Set by the engine: writes the final per-heap summary (called once at process end).
pub static mut FINISH: Option<fn()> = None;

pub fn finish() {
    if on() {
        if let Some(f) = unsafe { FINISH } {
            f()
        }
    }
}

static HINT_NATIVE: AtomicU32 = AtomicU32::new(0);
static HINT_GC: AtomicU32 = AtomicU32::new(0);

/// While open, an allocation of exactly `native` bytes is a struct whose GameCube `sizeof` is `gc`
/// (`GcLayout::GC_SIZE`): the check accounts it at that size.
pub struct GcSize(bool, u32, u32);
impl GcSize {
    #[inline]
    pub fn enter(native: usize, gc: u32) -> GcSize {
        if !on() {
            return GcSize(false, 0, 0);
        }
        GcSize(true, HINT_NATIVE.swap(native as u32, Relaxed), HINT_GC.swap(gc, Relaxed))
    }
}
impl Drop for GcSize {
    #[inline]
    fn drop(&mut self) {
        if self.0 {
            HINT_NATIVE.store(self.1, Relaxed);
            HINT_GC.store(self.2, Relaxed);
        }
    }
}

/// The GameCube size of an allocation of `n` port bytes, when a [`GcSize`] scope names it.
#[inline]
pub fn gc_size_of(n: u32) -> Option<u32> {
    let h = HINT_NATIVE.load(Relaxed);
    (h != 0 && h == n).then(|| HINT_GC.load(Relaxed))
}
