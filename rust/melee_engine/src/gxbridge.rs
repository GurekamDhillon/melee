//! The GX the engine's render pass calls (`GXSetTevOrder`, `GXLoadTexObj`, `GXCallDisplayList`, ...) on melee_gx's
//! `GxShim`: pc/platform/shim_gx.c for the native engine. Seams only; every function converts the C call shape
//! (guest-style pointers into the OS-heap block, `GXTexObj` records the game owns) into the shim's own types and
//! forwards. The install table is generated (`gxbridge_gen.rs`, tools/rust-port/engine/gen_gx_bridge.py) from the
//! signatures below.
//!
//! Game memory is big-endian image data (textures, vertex arrays, display lists) read by the GPU path as it is;
//! matrices and floats the game computed are native. Texture / TLUT / light objects the C keeps inside game
//! structs are kept in side tables here, keyed by the address of the game's record (the game never reads them).
#![allow(non_snake_case, clippy::missing_safety_doc, static_mut_refs)]

use core::ffi::c_void;
use melee_gx::api::{GxColor, GxColorS10, GxLightObj};
use melee_gx::draw::DrawCmd;
use melee_gx::shim::{get_tex_buffer_size, GxShim};
use melee_gx::state::{TexObj, TlutObj};
use melee_gx::GxData;
use melee_types::{_GXColor, _GXColorS10};
// Pointer-keyed tables looked up per GX call on the game thread: Fx hashing (one multiply) instead of std's SipHash
// (about 3% of a rendered replay's game thread). Nothing here depends on iteration order.
type HashMap<K, V> = std::collections::HashMap<K, V, rustc_hash::FxBuildHasher>;
type HashSet<K> = std::collections::HashSet<K, rustc_hash::FxBuildHasher>;
use crate::arena::{SysScope, SysStatic};

#[derive(Default)]
struct Objs {
    tex: HashMap<usize, TexObj>,
    tlut: HashMap<usize, TlutObj>,
    light: HashMap<usize, GxLightObj>,
    /// Copies of game memory by (address, length), with the use stamp of their last lookup.
    data: HashMap<(usize, usize), (GxData, u64)>,
    /// Bytes held by `data`.
    data_bytes: usize,
    /// One copy per archive image / host range a vertex array lives in, keyed by the block's (base, length); arrays
    /// are handed to the renderer as (block copy, offset). Before, every array got its own copy of the rest of its
    /// file, which overflowed the cap in busy scenes and re-copied megabytes on every GXSetArray (~35 ms a tick).
    blocks: HashMap<(usize, usize), (GxData, u64)>,
    blocks_bytes: usize,
    /// Lookup counter (the LRU clock).
    clock: u64,
    /// Diagnostics: entries evicted, bytes copied.
    evictions: u64,
    copied: u64,
    /// Frames finished (`finish_frame`), and the copies made in the last [`RECENT`] of them: (frame, key, is a block).
    epoch: u64,
    recent: Vec<(u64, (usize, usize), bool)>,
    /// Copies a rollback load put in doubt (they were among `recent`): each is compared with the live memory at its
    /// next lookup and kept when equal, re-made when not (`check_suspect`). Keys of `data` / `blocks`.
    suspect: HashSet<((usize, usize), bool)>,
    /// Diagnostics: suspect copies kept after the compare, and re-made.
    kept: u64,
    remade: u64,
}

/// How many frames back a rollback load can go (the deepest rollback is 7-8 frames; margin).
const RECENT: u64 = 32;

/// `data` and `blocks` each evict their least recently used entries when they would hold more than this (keys are
/// guest addresses that later loads reuse; evicted copies are re-made on the next draw).
const DATA_CAP: usize = 48 << 20;
const BLOCK_CAP: usize = 192 << 20;

/// Drop least recently used entries of `m` until `*bytes + add <= cap` (keeps at least the newest quarter of the cap).
fn evict_lru<K: Copy + Eq + std::hash::Hash>(m: &mut HashMap<K, (GxData, u64)>, bytes: &mut usize, add: usize, cap: usize, evictions: &mut u64) {
    if *bytes + add <= cap {
        return;
    }
    let mut v: Vec<(u64, K, usize)> = m.iter().map(|(k, (d, t))| (*t, *k, d.len())).collect();
    v.sort_unstable_by_key(|x| x.0);
    let target = cap - cap / 4;
    for (_, k, n) in v {
        if *bytes + add <= target {
            break;
        }
        m.remove(&k);
        *bytes -= n;
        *evictions += 1;
    }
}

/// The shim and the side tables live in a render-only host block, outside the snapshot: these two pointers are set
/// once (before the first snapshot) and never change, so a rollback load rewrites them with the same value, and
/// everything they own is on the system heap (every bridge entry runs in a [`SysScope`]). The game never reads this
/// state; before, its per-frame buffers sat in the arena and a rendered netplay peer copied 2-7 k dirty pages per
/// snapshot (10-28 MB a frame) against ~300 for a headless one.
static mut SHIM: *mut GxShim = core::ptr::null_mut();
static mut OBJS: *mut Objs = core::ptr::null_mut();

unsafe fn shim_ptr() -> *mut GxShim {
    if SHIM.is_null() {
        let _s = SysScope::enter();
        SHIM = Box::into_raw(Box::new(GxShim::new()));
    }
    SHIM
}
unsafe fn objs_ptr() -> *mut Objs {
    if OBJS.is_null() {
        let _s = SysScope::enter();
        OBJS = Box::into_raw(Box::new(Objs::default()));
    }
    OBJS
}

/// A snapshot was loaded (rollback): game memory went back, so a copy made since (in the discarded frames) may not
/// match what is at its address now. The copies of the last [`RECENT`] frames are put in doubt: the next lookup of
/// each compares it with the live bytes and keeps it when they are equal (almost always: archive images and vertex
/// arrays the game does not rewrite), else re-makes it. Older copies are of data that was already there before the
/// loaded state. The GX state itself is re-set by the frames that follow, as on any frame.
/// Before, the recent copies were dropped outright: every rollback re-copied the archive-image blocks first drawn in
/// the last 32 frames (megabytes early in a match) on its first resimulated frame, and each re-copy was recent again,
/// so the drop repeated at every rollback (resimcost: 2-4 ms first resim frames, fight ticks over 16 ms at 45 ms lag).
pub fn on_state_load() {
    let _s = SysScope::enter();
    unsafe {
        if let Some(o) = OBJS.as_mut() {
            for (_, k, block) in std::mem::take(&mut o.recent) {
                o.suspect.insert((k, block));
            }
        }
    }
}

/// The load is done: `changed` (sorted page addresses, `page` bytes each) lists every page it rewrote. A doubted copy
/// that overlaps none of them holds the same bytes as before the load, so it is taken out of doubt here without the
/// byte compare (`check_suspect` compared whole archive-image blocks at every rollback: ~8% of a rolling-back peer's
/// game thread). Copies that overlap a rewritten page stay in doubt and are compared at their next lookup, as before.
pub fn on_state_loaded(changed: &[usize], page: usize) {
    let _s = SysScope::enter();
    unsafe {
        let Some(o) = OBJS.as_mut() else { return };
        if o.suspect.is_empty() {
            return;
        }
        let touched = |a: usize, n: usize| {
            // the first rewritten page that ends after `a`
            let i = changed.partition_point(|&p| p + page <= a);
            i < changed.len() && changed[i] < a + n
        };
        let epoch = o.epoch;
        let (blocks, data, recent) = (&o.blocks, &o.data, &mut o.recent);
        o.suspect.retain(|&(key, block)| {
            let m = if block { blocks } else { data };
            match m.get(&key) {
                Some((d, _)) if !touched(key.0, d.len()) => {
                    recent.push((epoch, key, block));
                    false
                }
                _ => true,
            }
        });
    }
}

/// A cached copy found by a lookup: when a load put it in doubt, compare it with the live bytes at its address (`len`
/// of them, the copy's length). True = use it (it matched, and is recent again: a later load may go back past this
/// check); false = it was removed, make a new one.
unsafe fn check_suspect(o: &mut Objs, key: (usize, usize), block: bool) -> bool {
    if o.suspect.is_empty() || !o.suspect.remove(&(key, block)) {
        return true;
    }
    let (m, bytes) = if block { (&mut o.blocks, &mut o.blocks_bytes) } else { (&mut o.data, &mut o.data_bytes) };
    let Some((d, _)) = m.get(&key) else { return false };
    if &d[..] == core::slice::from_raw_parts(key.0 as *const u8, d.len()) {
        o.kept += 1;
        o.recent.push((o.epoch, key, block));
        return true;
    }
    if let Some((d, _)) = m.remove(&key) {
        *bytes -= d.len();
    }
    o.remade += 1;
    false
}

/// A GXBegin is open (the game's GXEnd is a macro that vanished in the port: the bridge ends the primitive itself).
static mut OPEN: bool = false;

/// The shim every state call lands in (created on first use; `GxShim::new` is `GXInit`). Ends an open primitive first.
pub fn shim() -> &'static mut GxShim { let _sys = SysScope::enter();
    unsafe {
        let s = &mut *shim_ptr();
        if OPEN {
            OPEN = false;
            s.end();
        }
        s
    }
}
/// The shim for immediate-mode vertex data (does not end the primitive).
fn vtx() -> &'static mut GxShim {
    unsafe { &mut *shim_ptr() }
}
fn objs() -> &'static mut Objs {
    unsafe { &mut *objs_ptr() }
}

/// GX decode on its own thread (render-only), safe in a run that snapshots: the thread's jobs see only the shim's
/// system-heap copies of game memory, its allocations go to the system heap, and each job waits out snapshot capture,
/// save and load (`arena::bg_job_begin`), which rewrite the statics the job writes. The channels are made here, on the
/// system heap.
pub fn enable_async() { let _sys = SysScope::enter();
    shim().gx.enable_async_gated(crate::arena::mark_foreign_thread, crate::arena::bg_job_begin, crate::arena::bg_job_end);
    // MELEE_GX_CHUNK_KB=<n>: hand the thread the FIFO every n KB at display-list boundaries while a frame is written
    // (0: only at GXDrawDone); a rollback run's decode then overlaps its tick
    let kb = std::env::var("MELEE_GX_CHUNK_KB").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(if crate::arena::trim() { 0 } else { ASYNC_CHUNK_KB });
    CHUNK.store(kb << 10, core::sync::atomic::Ordering::Relaxed);
    apply_chunk();
}

/// The chunk size `enable_async` chose (on the system heap side: a plain atomic the snapshots never hold a pointer into).
static CHUNK: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Mid-frame chunks are off while render interpolation's pose capture runs: in a rollback run with both on, the decode
/// thread lost its place in the FIFO within the first frames of the match (a vertex-count overrun, then an indexed draw
/// past its array) where whole-frame jobs (and chunks with interpolation off, and chunks outside rollback) decode
/// cleanly. Cause not found (rv26 gate step `interp_rollback_check.sh`); whole-frame jobs keep it correct. Not the
/// rewound capture flag either: with pose_capture::ON host state (rv29 H1) and chunks on, the synctest with async GX
/// still lost its place (a netplay pair passed). Since rollback_gx_mode keeps every rollback run with interpolation in the
/// tick (and a live switch to it is refused on the thread), a rollback run never has both; this stays for the runs
/// outside rollback that ask for chunks (MELEE_GX_CHUNK_KB) with interpolation on.
pub fn apply_chunk() { let _sys = SysScope::enter();
    let on = !melee_runtime::pose_capture::on();
    shim().gx.chunk = if on { CHUNK.load(core::sync::atomic::Ordering::Relaxed) } else { 0 };
}
/// The rollback default of `MELEE_GX_CHUNK_KB`. Every snapshot save and load waits for the thread's current job
/// (`arena::BgPause`): a whole frame's FIFO as one job (~4.5 ms on Fountain of Dreams) stalled the rollback tick behind
/// it. Slippi wire 60 ms / 1 % FoD, in-fight ticks over 16 ms (host/guest): one job per frame 884/813, 64 KB 125/95,
/// 16 KB 29/58 (sync decode 128/139).
const ASYNC_CHUNK_KB: usize = 16;

/// The finished frame (`GXCopyDisp` ends it), for the presenter.
pub fn take_frame() -> Option<Vec<DrawCmd>> { let _sys = SysScope::enter();
    shim().take_frame()
}

/// The pose record of the frame being closed, as a copy on the system heap. `pose_capture` builds it in the game
/// scope (its Vecs are arena blocks a rollback load rewinds); the frame carries it to the decode thread and may be dropped
/// after a load (a superseded frame), which would free arena blocks the load had handed out again (rv25 H1). Only with
/// render interpolation on.
/// The GX entry points run in a [`SysScope`] (FOREIGN set: allocations go to the system heap), but `pose_capture::take`
/// leaves the next frame's Vecs in its builder, a static a load rewinds, and the original's are the game's: both the take
/// and the original's drop run with FOREIGN cleared (game memory, as the capture itself), only the copy is made on the
/// system heap (rv26 H1: a system-heap Vec in the builder was freed and a load put its pointer back).
fn take_pose() -> Option<std::sync::Arc<melee_core::pose::PoseFrame>> {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::arena::set_foreign(self.0);
        }
    }
    let _game = Restore(crate::arena::set_foreign(false));
    let f = melee_runtime::pose_capture::take()?;
    let c = { let _s = SysScope::enter(); std::sync::Arc::new(f.clone()) };
    drop(f);
    Some(c)
}

/// Async decode: the ticket of the newest frame closed so far (0 when decoding in the tick; see `Gx::last_ticket`).
pub fn last_ticket() -> u64 { let _sys = SysScope::enter();
    shim().gx.last_ticket()
}

/// Async decode: exactly the frame of `ticket` (waiting for it when `wait`), the ticket and tag it carries; frames closed
/// before it are dropped unseen (`Gx::take_async_frame_ticket`).
pub fn take_frame_ticket(ticket: u64, wait: bool) -> Option<(Vec<DrawCmd>, u64, u64)> { let _sys = SysScope::enter();
    let s = shim();
    s.gx.take_async_frame_ticket(ticket, wait).map(|f| (f, s.gx.taken_ticket, s.gx.taken_tag))
}

fn col(c: _GXColor) -> GxColor {
    GxColor::new(c.r, c.g, c.b, c.a)
}

/// How many bytes of game memory at `p` the GPU path may read: to the end of the archive image or heap block holding it.
/// Host-owned data the draw callbacks hand to GX outside the archives and the arena (the main.dol SIS font atlas, the
/// files of part looks).
static HOST_RANGES: SysStatic<Vec<(usize, usize)>> = SysStatic::new(Vec::new);

/// Let `GXInitTexObj` and friends read `len` bytes at `p`, until [`unregister_host_range`].
pub fn register_host_range(p: *const u8, len: usize) {
    HOST_RANGES.with(|r| r.push((p as usize, len)));
}
/// Undo one [`register_host_range`], and drop the copies made of that memory. On the game thread, before it is freed.
pub fn unregister_host_range(p: *const u8, len: usize) {
    let range = (p as usize, len);
    HOST_RANGES.with(|r| r.iter().position(|&x| x == range).map(|i| r.swap_remove(i)));
    forget_range(range.0, range.0 + len);
}
fn host_range(p: usize) -> Option<(usize, usize)> {
    HOST_RANGES.with(|r| r.iter().copied().find(|&(b, n)| p >= b && p < b + n))
}

unsafe fn extent(p: usize, cap: usize) -> usize {
    if let Some((b, n)) = host_range(p) {
        return (b + n - p).min(cap);
    }
    let h = crate::host::Host::get();
    for im in h.archives.values().chain(h.retired.iter()) {
        if p >= im.raw && p < im.raw + im.raw_len {
            return (im.raw + im.raw_len - p).min(cap);
        }
    }
    let m = h.os.mem;
    let (b, e) = (m.base as usize, m.base as usize + m.len);
    if p >= b && p < e {
        return (e - p).min(cap.min(256 << 10));
    }
    0
}

/// Drop the cached copies of game memory starting in `[lo, hi)` (an archive image whose bytes were freed or overwritten:
/// its copies are stale, and nothing else ever removed them).
pub fn forget_range(lo: usize, hi: usize) { let _sys = SysScope::enter();
    unsafe {
        if let Some(o) = OBJS.as_mut() {
            o.data.retain(|&(p, _), _| p < lo || p >= hi);
            o.data_bytes = o.data.values().map(|d| d.0.len()).sum();
            // a block copy overlapping the range is stale too
            o.blocks.retain(|&(b, n), _| b + n <= lo || b >= hi);
            o.blocks_bytes = o.blocks.values().map(|d| d.0.len()).sum();
        }
    }
}

/// Diagnostics: (entries, bytes) of the copied game-memory cache.
pub fn data_cache_stats() -> (usize, usize) { let _sys = SysScope::enter();
    let o = objs();
    (o.data.len() + o.blocks.len(), o.data_bytes + o.blocks_bytes)
}

/// Diagnostics: (per-pointer copies, their bytes, block copies, their bytes, evictions, bytes copied so far).
pub fn data_cache_detail() -> (usize, usize, usize, usize, u64, u64) { let _sys = SysScope::enter();
    let o = objs();
    (o.data.len(), o.data_bytes, o.blocks.len(), o.blocks_bytes, o.evictions, o.copied)
}

/// The bytes at `p` as the shared data the shim hands to the renderer (cached by address and length).
unsafe fn data_at(p: *const c_void, want: usize) -> Option<GxData> {
    data_at_ex(p, want, false)
}

/// [`data_at`] for a texture image: memory outside the archive images and the heap (a native copy of DAT data,
/// such as an SIS font's glyph textures) is read for the texture's own size, which the game vouches for.
unsafe fn tex_data_at(p: *const c_void, want: usize) -> Option<GxData> {
    data_at_ex(p, want, true)
}

unsafe fn data_at_ex(p: *const c_void, want: usize, trust: bool) -> Option<GxData> {
    if p.is_null() {
        return None;
    }
    let mut n = extent(p as usize, want);
    // a texture outside the known ranges already copied whole: that copy, without probing the memory again (the copy
    // the check below would return; zero-hitch, see `readable`)
    if n < want && trust {
        let o = objs();
        let k = (p as usize, want);
        if let Some((d, t)) = o.data.get_mut(&k).filter(|_| !o.suspect.contains(&(k, false))) {
            o.clock += 1;
            *t = o.clock;
            return Some(d.clone());
        }
    }
    // a texture larger than the heap cap (the 640x480 I8 movie luma plane, 300 KB) is read whole, not cut at it
    if n < want && trust && readable(p as usize, want) {
        n = want;
    }
    if n == 0 {
        return None;
    }
    let key = (p as usize, n);
    let o = objs();
    o.clock += 1;
    let now = o.clock;
    if o.data.contains_key(&key) && check_suspect(o, key, false) {
        let (d, t) = o.data.get_mut(&key).unwrap();
        *t = now;
        return Some(d.clone());
    }
    let d: GxData = core::slice::from_raw_parts(p as *const u8, n).into();
    evict_lru(&mut o.data, &mut o.data_bytes, n, DATA_CAP, &mut o.evictions);
    o.data_bytes += n;
    o.copied += n as u64;
    o.suspect.remove(&(key, false));
    o.data.insert(key, (d.clone(), now));
    o.recent.push((o.epoch, key, false));
    Some(d)
}

/// The archive image or host range holding `p`: `(base, len)` (heap memory: None, it is copied per pointer).
unsafe fn block_of(p: usize) -> Option<(usize, usize)> {
    if let Some(r) = host_range(p) {
        return Some(r);
    }
    let h = crate::host::Host::get();
    for im in h.archives.values().chain(h.retired.iter()) {
        if p >= im.raw && p < im.raw + im.raw_len {
            return Some((im.raw, im.raw_len));
        }
    }
    None
}

/// The shared copy of the block holding `p` and `p`'s offset in it.
unsafe fn block_data_at(p: usize) -> Option<(GxData, u32)> {
    let (b, n) = block_of(p)?;
    let off = u32::try_from(p - b).ok()?;
    let o = objs();
    o.clock += 1;
    let now = o.clock;
    if o.blocks.contains_key(&(b, n)) && check_suspect(o, (b, n), true) {
        let (d, t) = o.blocks.get_mut(&(b, n)).unwrap();
        *t = now;
        return Some((d.clone(), off));
    }
    let d: GxData = core::slice::from_raw_parts(b as *const u8, n).into();
    evict_lru(&mut o.blocks, &mut o.blocks_bytes, n, BLOCK_CAP, &mut o.evictions);
    o.blocks_bytes += n;
    o.copied += n as u64;
    o.suspect.remove(&((b, n), true));
    o.blocks.insert((b, n), (d.clone(), now));
    o.recent.push((o.epoch, (b, n), true));
    Some((d, off))
}

unsafe fn mtx34<'a>(p: *mut c_void) -> &'a [[f32; 4]; 3] {
    &*(p as *const [[f32; 4]; 3])
}
unsafe fn mtx44<'a>(p: *mut c_void) -> &'a [[f32; 4]; 4] {
    &*(p as *const [[f32; 4]; 4])
}

// ---- vertex description and immediate geometry
pub fn GXBegin(prim: u32, fmt: u32, n: u16) { let _sys = SysScope::enter();
    let s = shim();
    unsafe { OPEN = true };
    s.begin(prim, fmt, n)
}
pub fn GXClearVtxDesc() { let _sys = SysScope::enter();  shim().clear_vtx_desc() }
pub fn GXInvalidateVtxCache() { let _sys = SysScope::enter();  shim().invalidate_vtx_cache() }
pub fn GXSetVtxDesc(attr: u32, ty: u32) { let _sys = SysScope::enter();  shim().set_vtx_desc(attr, ty) }
pub fn GXSetVtxAttrFmt(fmt: u32, attr: u32, cnt: u32, ty: u32, frac: u8) { let _sys = SysScope::enter();  shim().set_vtx_attr_fmt(fmt, attr, cnt, ty, frac) }
pub unsafe fn GXSetArray(attr: u32, base: *mut c_void, stride: u8) { let _sys = SysScope::enter();
    if !base.is_null() {
        if let Some((d, off)) = block_data_at(base as usize) {
            return shim().set_array_at(attr, Some(&d), off, stride);
        }
    }
    let mut d = data_at(base, usize::MAX);
    if d.is_none() && !base.is_null() {
        // An array in native static memory (psdisp's HSD_PSDisp_8040C340 texcoord table): neither archive nor
        // heap, so read a bounded window that VirtualQuery says is mapped.
        d = [4096usize, 1024, 256].into_iter().find_map(|n| tex_data_at(base, n));
    }
    shim().set_array(attr, d.as_ref(), stride)
}
pub unsafe fn GXCallDisplayList(list: *mut c_void, nbytes: u32) { let _sys = SysScope::enter();
    if list.is_null() || nbytes == 0 {
        return;
    }
    shim().call_display_list(core::slice::from_raw_parts(list as *const u8, nbytes as usize))
}
pub fn GXPosition3f32(x: f32, y: f32, z: f32) { let _sys = SysScope::enter();  vtx().gx.position3f32(x, y, z) }
pub fn GXPosition2f32(x: f32, y: f32) { let _sys = SysScope::enter();  vtx().gx.position2f32(x, y) }
pub fn GXNormal3f32(x: f32, y: f32, z: f32) { let _sys = SysScope::enter();  vtx().gx.normal3f32(x, y, z) }
pub fn GXColor4u8(r: u8, g: u8, b: u8, a: u8) { let _sys = SysScope::enter();  vtx().gx.color4u8(r, g, b, a) }
pub fn GXColor3u8(r: u8, g: u8, b: u8) { let _sys = SysScope::enter();  let g8 = &mut vtx().gx; g8.cmd1u8(r); g8.cmd1u8(g); g8.cmd1u8(b) } // 3 bytes (GX_RGB8), as the SDK and Aurora write it
pub fn GXColor1x8(i: u8) { let _sys = SysScope::enter();  vtx().gx.color1x8(i) }
pub fn GXColor1x16(i: u16) { let _sys = SysScope::enter();  vtx().gx.cmd1u16(i) }
pub fn GXColor1u16(c: u16) { let _sys = SysScope::enter();  vtx().gx.cmd1u16(c) }
pub fn GXTexCoord2f32(s: f32, t: f32) { let _sys = SysScope::enter();  vtx().gx.tex_coord2f32(s, t) }
pub fn GXTexCoord2u8(s: u8, t: u8) { let _sys = SysScope::enter();  vtx().gx.cmd1u8(s); vtx().gx.cmd1u8(t) }
pub fn GXTexCoord1x8(i: u8) { let _sys = SysScope::enter();  vtx().gx.tex_coord1x8(i) }
pub fn GXTexCoord1u8(i: u8) { let _sys = SysScope::enter();  vtx().gx.cmd1u8(i) }
pub fn GXTexCoord1x16(i: u16) { let _sys = SysScope::enter();  vtx().gx.cmd1u16(i) }

// ---- transform
pub unsafe fn GXSetProjection(m: *mut c_void, ty: u32) { let _sys = SysScope::enter();  shim().set_projection(mtx44(m), ty) }
pub unsafe fn GXLoadPosMtxImm(m: *mut c_void, id: u32) { let _sys = SysScope::enter();  shim().load_pos_mtx_imm(mtx34(m), id) }
pub unsafe fn GXLoadNrmMtxImm(m: *mut c_void, id: u32) { let _sys = SysScope::enter();  shim().load_nrm_mtx_imm(mtx34(m), id) }
pub unsafe fn GXLoadTexMtxImm(m: *mut c_void, id: u32, ty: u32) { let _sys = SysScope::enter();  shim().load_tex_mtx_imm(mtx34(m), id, ty) }
pub fn GXSetCurrentMtx(id: u32) { let _sys = SysScope::enter();  shim().set_current_mtx(id) }
/// `GXAuroraLoadPalette(n, key, data)`: pobj.c's PC matrix palette (native floats, 24 a slot).
pub unsafe fn GXAuroraLoadPalette(n: u32, key: u32, data: *const f32) { let _sys = SysScope::enter();
    if data.is_null() || n == 0 || n > 64 {
        return;
    }
    shim().load_palette(n, key, core::slice::from_raw_parts(data, n as usize * 24))
}
pub fn GXAuroraEndPalette() { let _sys = SysScope::enter();  shim().end_palette() }
pub fn GXSetViewport(l: f32, t: f32, w: f32, h: f32, nz: f32, fz: f32) { let _sys = SysScope::enter();  shim().set_viewport(l, t, w, h, nz, fz) }
pub fn GXSetViewportJitter(l: f32, t: f32, w: f32, h: f32, nz: f32, fz: f32, field: u32) { let _sys = SysScope::enter();  shim().set_viewport_jitter(l, t, w, h, nz, fz, field) }
pub fn GXSetScissor(l: u32, t: u32, w: u32, h: u32) { let _sys = SysScope::enter();  shim().set_scissor(l, t, w, h) }
pub unsafe fn GXGetProjectionv(out: *mut f32) { let _sys = SysScope::enter();
    let v = shim().get_projectionv();
    core::ptr::copy_nonoverlapping(v.as_ptr(), out, 7);
}
pub unsafe fn GXGetViewportv(out: *mut f32) { let _sys = SysScope::enter();
    let v = shim().get_viewportv();
    core::ptr::copy_nonoverlapping(v.as_ptr(), out, 6);
}
pub fn GXSetCullMode(m: u32) { let _sys = SysScope::enter();  shim().set_cull_mode(m) }
pub fn GXSetLineWidth(w: u8, offs: u32) { let _sys = SysScope::enter();  shim().set_line_width(w, offs) }
pub fn GXSetPointSize(s: u8, offs: u32) { let _sys = SysScope::enter();  shim().set_point_size(s, offs) }
pub fn GXEnableTexOffsets(coord: u32, line: u8, point: u8) { let _sys = SysScope::enter();  shim().enable_tex_offsets(coord, line != 0, point != 0) }

// ---- pixel state
pub fn GXSetBlendMode(ty: u32, src: u32, dst: u32, op: u32) { let _sys = SysScope::enter();  shim().set_blend_mode(ty, src, dst, op) }
pub fn GXSetZMode(enable: u8, func: u32, update: u8) { let _sys = SysScope::enter();  shim().set_z_mode(enable != 0, func, update != 0) }
pub fn GXSetZCompLoc(before: u8) { let _sys = SysScope::enter();  shim().set_z_comp_loc(before != 0) }
pub fn GXSetColorUpdate(on: u8) { let _sys = SysScope::enter();  shim().set_color_update(on != 0) }
pub fn GXSetAlphaUpdate(on: u8) { let _sys = SysScope::enter();  shim().set_alpha_update(on != 0) }
pub fn GXSetDither(on: u8) { let _sys = SysScope::enter();  shim().set_dither(on != 0) }
pub fn GXSetDstAlpha(enable: u8, a: u8) { let _sys = SysScope::enter();  shim().set_dst_alpha(enable != 0, a) }
pub fn GXSetAlphaCompare(c0: u32, r0: u8, op: u32, c1: u32, r1: u8) { let _sys = SysScope::enter();  shim().set_alpha_compare(c0, r0, op, c1, r1) }
pub fn GXSetPixelFmt(pix: u32, z: u32) { let _sys = SysScope::enter();  shim().set_pixel_fmt(pix, z) }
pub fn GXSetFieldMode(field: u8, half: u8) { let _sys = SysScope::enter();  shim().set_field_mode(field != 0, half != 0) }
pub fn GXSetZTexture(op: u32, fmt: u32, bias: u32) { let _sys = SysScope::enter();
    // MELEE_GX_ZTEX_LOG=1: every Z-texture state change on stderr (the endings' depth-replace SObjs, task #33)
    if std::env::var_os("MELEE_GX_ZTEX_LOG").is_some() {
        eprintln!("gx: GXSetZTexture op {op} fmt {fmt} bias {bias}");
    }
    shim().set_z_texture(op, fmt, bias)
}
pub fn GXSetFog(ty: u32, start: f32, end: f32, near: f32, far: f32, c: _GXColor) { let _sys = SysScope::enter();  shim().set_fog(ty, start, end, near, far, col(c)) }
pub unsafe fn GXInitFogAdjTable(table: *mut c_void, width: u16, m: *mut c_void) { let _sys = SysScope::enter();
    let t = melee_gx::shim::init_fog_adj_table(width, mtx44(m));
    core::ptr::copy_nonoverlapping(t.as_ptr(), table as *mut u16, 10);
}
pub unsafe fn GXSetFogRangeAdj(enable: u8, center: u16, table: *mut c_void) { let _sys = SysScope::enter();
    let t = if table.is_null() { None } else { Some(&*(table as *const [u16; 10])) };
    shim().set_fog_range_adj(enable != 0, center, t)
}

// ---- channels, lights
pub fn GXSetNumChans(n: u8) { let _sys = SysScope::enter();  shim().set_num_chans(n) }
pub fn GXSetChanAmbColor(id: u32, c: _GXColor) { let _sys = SysScope::enter();  shim().set_chan_amb_color(id, col(c)) }
pub fn GXSetChanMatColor(id: u32, c: _GXColor) { let _sys = SysScope::enter();  shim().set_chan_mat_color(id, col(c)) }
pub fn GXSetChanCtrl(chan: u32, enable: u8, amb: u32, mat: u32, lights: u32, diff: u32, attn: u32) { let _sys = SysScope::enter();  shim().set_chan_ctrl(chan, enable != 0, amb, mat, lights, diff, attn) }
fn light<'a>(o: *mut c_void) -> &'a mut GxLightObj { objs().light.entry(o as usize).or_default() }
pub unsafe fn GXInitLightAttn(o: *mut c_void, a0: f32, a1: f32, a2: f32, k0: f32, k1: f32, k2: f32) { let _sys = SysScope::enter();  GxShim::init_light_attn(light(o), a0, a1, a2, k0, k1, k2) }
pub unsafe fn GXInitLightColor(o: *mut c_void, c: _GXColor) { let _sys = SysScope::enter();  GxShim::init_light_color(light(o), col(c)) }
pub unsafe fn GXInitLightDir(o: *mut c_void, x: f32, y: f32, z: f32) { let _sys = SysScope::enter();  GxShim::init_light_dir(light(o), x, y, z) }
pub unsafe fn GXInitLightPos(o: *mut c_void, x: f32, y: f32, z: f32) { let _sys = SysScope::enter();  GxShim::init_light_pos(light(o), x, y, z) }
pub unsafe fn GXInitLightDistAttn(o: *mut c_void, ref_dist: f32, ref_br: f32, func: i32) { let _sys = SysScope::enter();  melee_gx::shim::init_light_dist_attn(light(o), ref_dist, ref_br, func as u32) }
pub unsafe fn GXInitLightSpot(o: *mut c_void, cutoff: f32, func: i32) { let _sys = SysScope::enter();  melee_gx::shim::init_light_spot(light(o), cutoff, func as u32) }
pub unsafe fn GXLoadLightObjImm(o: *mut c_void, id: u32) { let _sys = SysScope::enter();
    let l = light(o).clone();
    shim().load_light_obj_imm(&l, id)
}

// ---- texgen and TEV
pub fn GXSetNumTexGens(n: u8) { let _sys = SysScope::enter();  shim().set_num_tex_gens(n) }
pub fn GXSetTexCoordGen2(dst: u32, func: u32, src: u32, mtx: u32, normalize: u8, pt: u32) { let _sys = SysScope::enter();  shim().set_tex_coord_gen2(dst, func, src, mtx, normalize != 0, pt) }
pub fn GXSetNumTevStages(n: u8) { let _sys = SysScope::enter();  shim().set_num_tev_stages(n) }
pub fn GXSetTevOrder(stage: u32, coord: u32, map: u32, color: u32) { let _sys = SysScope::enter();  shim().set_tev_order(stage, coord, map, color) }
pub fn GXSetTevOp(stage: u32, mode: u32) { let _sys = SysScope::enter();  shim().set_tev_op(stage, mode) }
pub fn GXSetTevColorIn(s: u32, a: u32, b: u32, c: u32, d: u32) { let _sys = SysScope::enter();  shim().set_tev_color_in(s, a, b, c, d) }
pub fn GXSetTevAlphaIn(s: u32, a: u32, b: u32, c: u32, d: u32) { let _sys = SysScope::enter();  shim().set_tev_alpha_in(s, a, b, c, d) }
pub fn GXSetTevColorOp(s: u32, op: u32, bias: u32, scale: u32, clamp: u8, out: u32) { let _sys = SysScope::enter();  shim().set_tev_color_op(s, op, bias, scale, clamp != 0, out) }
pub fn GXSetTevAlphaOp(s: u32, op: u32, bias: u32, scale: u32, clamp: u8, out: u32) { let _sys = SysScope::enter();  shim().set_tev_alpha_op(s, op, bias, scale, clamp != 0, out) }
pub fn GXSetTevColor(id: u32, c: _GXColor) { let _sys = SysScope::enter();  shim().set_tev_color(id, col(c)) }
pub fn GXSetTevColorS10(id: u32, c: _GXColorS10) { let _sys = SysScope::enter(); shim().set_tev_color_s10(id, GxColorS10 { r: c.r, g: c.g, b: c.b, a: c.a }) }
pub fn GXSetTevKColor(id: u32, c: _GXColor) { let _sys = SysScope::enter();  shim().set_tev_kcolor(id, col(c)) }
pub fn GXSetTevKColorSel(id: u32, sel: u32) { let _sys = SysScope::enter();  shim().set_tev_kcolor_sel(id, sel) }
pub fn GXSetTevKAlphaSel(id: u32, sel: u32) { let _sys = SysScope::enter();  shim().set_tev_kalpha_sel(id, sel) }
pub fn GXSetTevSwapMode(stage: u32, ras: u32, tex: u32) { let _sys = SysScope::enter();  shim().set_tev_swap_mode(stage, ras, tex) }
pub fn GXSetTevSwapModeTable(id: u32, r: u32, g: u32, b: u32, a: u32) { let _sys = SysScope::enter();  shim().set_tev_swap_mode_table(id, r, g, b, a) }
pub fn GXSetTevClampMode(stage: i32, mode: i32) { let _sys = SysScope::enter();  shim().set_tev_clamp_mode(stage as u32, mode as u32) }
pub fn GXSetTevDirect(stage: u32) { let _sys = SysScope::enter();  shim().set_tev_direct(stage) }
pub fn GXSetNumIndStages(n: u8) { let _sys = SysScope::enter();  shim().set_num_ind_stages(n) }
pub fn GXSetIndTexOrder(stage: u32, coord: u32, map: u32) { let _sys = SysScope::enter();  shim().set_ind_tex_order(stage, coord, map) }
pub fn GXSetIndTexCoordScale(stage: u32, s: u32, t: u32) { let _sys = SysScope::enter();  shim().set_ind_tex_coord_scale(stage, s, t) }
pub unsafe fn GXSetIndTexMtx(id: u32, m: *mut c_void, scale_exp: i8) { let _sys = SysScope::enter();  shim().set_ind_tex_mtx(id, &*(m as *const [[f32; 3]; 2]), scale_exp) }
pub fn GXSetTevIndirect(stage: u32, ind_stage: u32, fmt: u32, bias: u32, mtx: u32, wrap_s: u32, wrap_t: u32, add_prev: u8, utc_lod: u8, alpha: u32) { let _sys = SysScope::enter();
    shim().set_tev_indirect(stage, ind_stage, fmt, bias, mtx, wrap_s, wrap_t, add_prev != 0, utc_lod != 0, alpha)
}

// ---- textures
/// GX textures are at most 1024 x 1024 (the hardware keeps `width - 1` / `height - 1` in 10 bits). A texture
/// descriptor from a file with a larger size (an `HSD_ImageDesc` u16 up to 65535) gets no image data: it used to size a
/// conversion buffer of up to 65535 x 65535 x 4 bytes (16 GiB). The first 16 are logged.
fn tex_dims_ok(w: u16, h: u16) -> bool {
    if w <= 1024 && h <= 1024 {
        return true;
    }
    // a counter, not a list (no heap-owning static a rollback load could rewind): the first 16 are logged
    static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if SAID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 16 {
        eprintln!("gx: a {w}x{h} texture is past the 1024x1024 GX limit: drawn without its image");
    }
    false
}

pub unsafe fn GXInitTexObj(o: *mut c_void, image: *mut c_void, w: u16, h: u16, fmt: u32, ws: u32, wt: u32, mip: u8) { let _sys = SysScope::enter();
    let want = get_tex_buffer_size(w, h, fmt, mip != 0, if mip != 0 { 11 } else { 0 }) as usize;
    let d = if tex_dims_ok(w, h) { tex_data_at(image, want.max(32)) } else { None };
    let t = objs().tex.entry(o as usize).or_default();
    shim().init_tex_obj(t, d, w, h, fmt, ws, wt, mip != 0);
    t.guest = image as usize as u64;
}
/// Queue a texture for upload before its first draw (`melee_gx::render::preload`), made exactly as a draw's
/// `GXInitTexObj(image, w, h, fmt, .., levels > 1)` + `GXInitTexObjLOD(.., 0, levels - 1, ..)` makes it, so the
/// renderer's key is the one that draw will compute. Presentation only (the GX objects table is not touched).
pub unsafe fn preload_tex(image: *const u8, w: u16, h: u16, fmt: u32, levels: u32) { let _sys = SysScope::enter();
    let mip = levels > 1;
    if !tex_dims_ok(w, h) {
        return;
    }
    let want = get_tex_buffer_size(w, h, fmt, mip, if mip { 11 } else { 0 }) as usize;
    let Some(d) = tex_data_at(image as *const c_void, want.max(32)) else { return };
    let mut t = TexObj::default();
    shim().init_tex_obj(&mut t, Some(d), w, h, fmt, 0, 0, mip);
    let min = if mip { melee_types::GX_LIN_MIP_LIN } else { melee_types::GX_LINEAR } as u32;
    GxShim::init_tex_obj_lod(&mut t, min, melee_types::GX_LINEAR as u32, 0.0, levels.max(1) as f32 - 1.0, 0.0, false, false, melee_types::GX_ANISO_1 as u32);
    melee_gx::render::preload::push(t);
}

pub unsafe fn GXInitTexObjCI(o: *mut c_void, image: *mut c_void, w: u16, h: u16, fmt: u32, ws: u32, wt: u32, mip: u8, tlut: u32) { let _sys = SysScope::enter();
    let want = get_tex_buffer_size(w, h, fmt, mip != 0, if mip != 0 { 11 } else { 0 }) as usize;
    let d = if tex_dims_ok(w, h) { tex_data_at(image, want.max(32)) } else { None };
    let t = objs().tex.entry(o as usize).or_default();
    shim().init_tex_obj_ci(t, d, w, h, fmt, ws, wt, mip != 0, tlut);
    t.guest = image as usize as u64;
}
pub unsafe fn GXInitTexObjLOD(o: *mut c_void, min_f: u32, mag_f: u32, min_lod: f32, max_lod: f32, bias: f32, bias_clamp: u8, edge: u8, aniso: u32) { let _sys = SysScope::enter();
    let t = objs().tex.entry(o as usize).or_default();
    GxShim::init_tex_obj_lod(t, min_f, mag_f, min_lod, max_lod, bias, bias_clamp != 0, edge != 0, aniso);
}
pub unsafe fn GXInitTlutObj(o: *mut c_void, lut: *mut c_void, fmt: u32, n: u16) { let _sys = SysScope::enter();
    let d = data_at(lut, n as usize * 2);
    let t = objs().tlut.entry(o as usize).or_default();
    shim().init_tlut_obj(t, d, fmt, n);
}
pub unsafe fn GXLoadTexObj(o: *mut c_void, id: u32) { let _sys = SysScope::enter();
    let t = objs().tex.entry(o as usize).or_default();
    shim().load_tex_obj(t, id)
}
pub unsafe fn GXLoadTlut(o: *mut c_void, name: u32) { let _sys = SysScope::enter();
    if let Some(t) = objs().tlut.get(&(o as usize)) {
        shim().load_tlut(t, name)
    }
}
pub fn GXInvalidateTexAll() { let _sys = SysScope::enter();  shim().invalidate_tex_all() }
pub unsafe fn GXGetTexObjFmt(o: *const c_void) -> u32 { let _sys = SysScope::enter();  objs().tex.get(&(o as usize)).map_or(0, GxShim::get_tex_obj_fmt) }
pub unsafe fn GXGetTexObjWidth(o: *const c_void) -> u16 { let _sys = SysScope::enter();  objs().tex.get(&(o as usize)).map_or(0, GxShim::get_tex_obj_width) }
pub unsafe fn GXGetTexObjHeight(o: *const c_void) -> u16 { let _sys = SysScope::enter();  objs().tex.get(&(o as usize)).map_or(0, GxShim::get_tex_obj_height) }

// ---- copies and the frame
pub fn GXPixModeSync() { let _sys = SysScope::enter();  shim().pix_mode_sync() }
pub fn GXCopyDisp(_dest: *mut c_void, clear: u8) { let _sys = SysScope::enter();
    shim().gx.frame_pose = take_pose();
    shim().copy_disp(clear != 0)
}
pub fn GXCopyTex(dest: *mut c_void, clear: u8) { let _sys = SysScope::enter();  shim().copy_tex(dest as usize as u64, clear != 0) }
pub fn GXSetCopyClear(c: _GXColor, depth: u32) { let _sys = SysScope::enter();  shim().set_copy_clear(col(c), depth) }
pub fn GXSetCopyClamp(c: u32) { let _sys = SysScope::enter();  shim().set_copy_clamp(c) }
pub fn GXSetDispCopySrc(l: u16, t: u16, w: u16, h: u16) { let _sys = SysScope::enter();  shim().set_disp_copy_src(l, t, w, h) }
pub fn GXSetDispCopyDst(w: u16, h: u16) { let _sys = SysScope::enter();  shim().set_disp_copy_dst(w, h) }
pub fn GXSetDispCopyGamma(g: u32) { let _sys = SysScope::enter();  shim().set_disp_copy_gamma(g) }
pub fn GXSetDispCopyYScale(v: f32) -> u32 { let _sys = SysScope::enter();  shim().set_disp_copy_y_scale(v) }
pub fn GXSetTexCopySrc(l: u16, t: u16, w: u16, h: u16) { let _sys = SysScope::enter();  shim().set_tex_copy_src(l, t, w, h) }
pub fn GXSetTexCopyDst(w: u16, h: u16, fmt: u32, mip: u8) { let _sys = SysScope::enter();  shim().set_tex_copy_dst(w, h, fmt, mip != 0) }

/// End the frame the way `HSD_VICopyXFBAsync` would (`GXCopyDisp`): the engine's VI state has no XFB buffers, so that
/// function returns before copying; the engine calls this after each scene tick instead.
pub fn finish_frame() { let _sys = SysScope::enter();
    {
        let o = objs();
        o.epoch += 1;
        let e = o.epoch;
        o.recent.retain(|r| e - r.0 <= RECENT);
    }
    // video.c HSD_VICopyEFB2XFBPtr: GXSetCopyClear(vi->clear_clr, vi->clear_z) before the copy (initialize.c
    // HSD_InitComponent sets them to black / GX_MAX_Z24; a VI status the engine never initialised is zero, also black)
    unsafe {
        let vi = melee_runtime::tu::video::HSD_VIGetVIStatus();
        let z = if (*vi).clear_z == 0 { 0x00FF_FFFF } else { (*vi).clear_z };
        GXSetCopyClear((*vi).clear_clr, z);
    }
    shim().gx.frame_pose = take_pose();
    shim().copy_disp(true)
}

/// `[p, p + n)` is committed, readable memory of this process. A texture image pointer the game got from an
/// unrelocated DAT offset (for example 0x1D200) is not, and reading it would fault. Checked by reading it with
/// `ReadProcessMemory` on this process (it fails instead of faulting), not by walking `VirtualQuery`: a query inside
/// the snapshots' write-watched arena costs ~1 ms (the kernel sizes the whole region), and Pokemon Stadium's first
/// frame asks for dozens of textures (zero-hitch: ~9 ms of a netplay match-start tick).
#[cfg(windows)]
pub(crate) fn readable(p: usize, n: usize) -> bool {
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn ReadProcessMemory(h: *mut c_void, base: *const c_void, buf: *mut c_void, n: usize, read: *mut usize) -> i32;
    }
    if p < 0x1_0000 || p.checked_add(n).is_none() {
        return false;
    }
    thread_local! { static BUF: core::cell::RefCell<Vec<u8>> = const { core::cell::RefCell::new(Vec::new()) }; }
    BUF.with(|b| {
        let mut b = b.borrow_mut();
        if b.len() < n {
            // the buffer outlives the tick, and a thread_local is not in a snapshot: grow it on the system heap, not in
            // the game arena (this runs in the render pass, inside the tick's GameScope), or a rollback load rewinds
            // its block to free under it (tools/rust-port/rbstatics_lint.py, thread_local)
            let _s = crate::arena::SysScope::enter();
            b.resize(n, 0);
        }
        let mut got = 0usize;
        let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), p as *const c_void, b.as_mut_ptr() as *mut c_void, n, &mut got) };
        ok != 0 && got == n
    })
}
/// Linux: the same check with `process_vm_readv` on this process (it fails with EFAULT instead of faulting). It
/// answered false before, so every array or texture outside the archive images and the heap was dropped: psdisp's
/// texcoord table (`HSD_PSDisp_8040C340`, native static memory, `GXSetArray` above) among them, and every textured
/// particle quad drew nothing (Battlefield's background sparkles, in a relaunched match as in the one-window one).
#[cfg(not(windows))]
fn readable(p: usize, n: usize) -> bool {
    if p < 0x1_0000 || p.checked_add(n).is_none() {
        return false;
    }
    thread_local! { static BUF: core::cell::RefCell<Vec<u8>> = const { core::cell::RefCell::new(Vec::new()) }; }
    BUF.with(|b| {
        let mut b = b.borrow_mut();
        if b.len() < n {
            // the buffer outlives the tick, and a thread_local is not in a snapshot: grow it on the system heap, not in
            // the game arena (this runs in the render pass, inside the tick's GameScope), or a rollback load rewinds
            // its block to free under it (tools/rust-port/rbstatics_lint.py, thread_local)
            let _s = crate::arena::SysScope::enter();
            b.resize(n, 0);
        }
        let local = libc::iovec { iov_base: b.as_mut_ptr() as *mut libc::c_void, iov_len: n };
        let remote = libc::iovec { iov_base: p as *mut libc::c_void, iov_len: n };
        let got = unsafe { libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) };
        got >= 0 && got as usize == n
    })
}
