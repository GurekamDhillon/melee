//! `MELEE_HEAP24=<log file>`: would this allocation have failed on a real 24 MB GameCube? (notes/heap24.md)
//!
//! The port gives the game 64 MiB of MEM1 (`Os::new(64 << 20)`), 32 MiB of ARAM and a TARGET_PC heap table
//! (`lbHeap_803BA380`: Stay +8 MiB, AllM +16 MiB, AllA +16 MiB, m-ex's Scene heap). This module rebuilds the
//! retail layout of every game heap and runs a shadow allocator per heap at the retail capacity, fed with the same
//! allocation / free sequence the port makes ([`melee_core::heap24::Ev`]). A shadow allocation that finds no room
//! is logged as `FAIL` (the console's allocator would have returned NULL or asserted there); a heap whose live bytes
//! pass its retail capacity is logged once per heap instance as `OVER`. Each line carries the heap, the size, the
//! frame, the scene (major.minor), the caller (the ported retail function names off the stack) and the heap's use.
//!
//! The retail layout (cited functions are retail main.dol's):
//! - `OSInit`: ArenaLo = round32(`_db_stack_end`) = 0x804EEC00 (BootInfo->arenaLo is 0 and bi2's debug flag is
//!   < 2 on a retail boot; `__ArenaLo` = 0x804F0C00 otherwise); ArenaHi = BootInfo->arenaHi, which the apploader
//!   sets to the FST's load address, 0x81800000 - round32(FST size), on a 24 MB (0x01800000) console.
//! - `main` -> `HSD_AllocateXFB(2, GXNtsc480IntDf)`, `HSD_AllocateFifo(0x40000)`, then `HSD_OSInit`:
//!   `OSInitAlloc(.., 4 heaps)`, the synth (audio) heap of `iparam_audio_heap_size` = 0x80000 and the HSD heap over
//!   the rest. The port draws the XFBs and the FIFO on the host (its engine never calls the two allocators), so they
//!   are added here: 2 x 0x96000 (fbWidth 640 rounded to 16 x xfbHeight 480 x 2) + 0x40000. The heap table and the
//!   audio heap come off ArenaLo in the same sizes in the port, so the retail HSD arena is
//!   [0x804EEC00 + 0x16C000 + (the port's offset of that heap from its MEM1 base), ArenaHi) = [0x806DAC40, ArenaHi).
//! - `lbHeap_80015F3C` lays `lbHeap_803BA380` (read from the disc's main.dol at boot) over that arena: Seq and Stay
//!   from the bottom, AllM from the top, AllA in ARAM; `lbHeap_80015900` gives the HSD main heap (heap 0,
//!   `HSD_CreateMainHeap`) what the non-transient ones leave. m-ex discs: m-ex's "Relocate Heap Def" (Stay
//!   0x4FA690, Scene heap 0x20 after Stay).
//! - ARAM (`lbMemory_8001564C`): [ARAlloc(0x20) after the audio's ARAllocs, min(ARGetSize, 16 MB)); the audio takes
//!   `ARInit`'s 0x4000, `HSD_SynthInit`'s ARAlloc(0x500) + ARAlloc(bank_size) + ARAlloc(0x30000).
//!
//! Sizes: lbMemory heaps hold files (GC bytes exactly) and are accounted at the port's request. OS-heap cells cost
//! round32(n + 0x20) like `OSAllocFromHeap`; n is the port's request, which for native structs (HSD objects, 8-byte
//! pointers) is larger than the GameCube's. Allocations known to be file data are tallied separately (`file`), and
//! a `HSD_Archive` record is counted at its GC size (`GcLayout`). So the HSD heap's figure is an upper bound.
use crate::os::OsHeap;
use melee_core::heap24::{self as h24, Ev};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::sync::Mutex;

const ARENA_LO: u64 = 0x804E_EC00;
/// HSD_AllocateXFB(2, &GXNtsc480IntDf) + HSD_AllocateFifo(0x40000) (main), not taken from the port's arena.
const XFB_FIFO: u64 = 2 * 0x9_6000 + 0x4_0000;
const MEM1_TOP: u64 = 0x8180_0000;
const ARAM_CAP: u64 = 0x0100_0000;
const AR_RESERVED: u64 = 0x4000;
const SYNTH_AR_FIXED: u64 = 0x500 + 0x30000;
const SHADOW_BASE: usize = 0x1000_0000;
const MAX_LINES_PER_HEAP: u32 = 40;

const VANILLA_TABLE: [(u32, u32, u32, u32); 4] = [(2, 1, 6, 0x800), (3, 1, 2, 0x4F_8800), (4, 2, 6, 0x64_B400), (5, 4, 6, 0x96_C800)];
const NAMES: [&str; 7] = ["Hsd", "ARAM", "Seq", "Stay", "AllM", "AllA", "Scene"];

enum Shadow {
    Os(OsHeap),
    /// offset -> (size, block key)
    Lb(BTreeMap<u64, (u64, usize)>),
}

struct Blk {
    /// shadow address (OS) or offset (lb); None: did not fit in the shadow (logged FAIL)
    at: Option<u64>,
    cost: u64,
    file: bool,
}

struct Heap {
    name: String,
    resolved: bool,
    cap: u64,
    port_cap: u64,
    sh: Shadow,
    blocks: HashMap<usize, Blk>,
    used: u64,
    used_file: u64,
    peak: u64,
    peak_file: u64,
    peak_where: String,
    over: bool,
    lines: u32,
}

#[derive(Default)]
struct Sum {
    instances: u32,
    cap_min: u64,
    cap_max: u64,
    port_cap: u64,
    peak: u64,
    peak_file: u64,
    peak_cap: u64,
    peak_where: String,
    worst_headroom: i64,
    allocs: u64,
    fails: u64,
    fail_bytes: u64,
    overs: u64,
}

struct St {
    log: std::fs::File,
    os: HashMap<i32, Heap>,
    lb: HashMap<usize, Heap>,
    os_creates: u32,
    port_base: u64,
    arena_hi: u64,
    table: Vec<(u32, u32, u32, u32)>,
    mex: bool,
    banks: u64,
    hsd_arena: u64,
    sum: BTreeMap<String, Sum>,
    total_fails: u64,
}

static ST: Mutex<Option<St>> = Mutex::new(None);

fn where_now() -> String {
    let f = melee_core::ct::DBG_FRAME.load(core::sync::atomic::Ordering::Relaxed);
    let r = unsafe { &(*(&raw const melee_world::gm::state_machine)).routing };
    format!("frame={f}\tscene={}.{}", r.curr_mode, r.curr_state_id)
}

/// The game functions on the stack (the ported TUs keep the retail names), allocator plumbing dropped.
fn caller() -> String {
    let bt = std::backtrace::Backtrace::force_capture();
    let s = format!("{bt}");
    let mut out: Vec<String> = Vec::new();
    for l in s.lines() {
        let l = l.trim();
        let Some((_, name)) = l.split_once(": ") else { continue };
        if l.starts_with("at ") {
            continue;
        }
        let skip = ["std::", "core::", "alloc::", "backtrace", "heap24", "install::alloc_from", "install::free_to", "melee_engine::os::",
            "lbMemory_80014FC8", "lbHeap_80015BD0", "HSD_MemAlloc", "hookmac", "__rust", "_start", "main"];
        if skip.iter().any(|k| name.contains(k)) && !name.contains("::main_") {
            continue;
        }
        let name = name.split("::h").next().unwrap_or(name);
        let short = name.rsplit("::").take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("::");
        if out.last() != Some(&short) {
            out.push(short);
        }
        if out.len() == 6 {
            break;
        }
    }
    if out.is_empty() { "?".into() } else { out.join(" < ") }
}

fn lb_state() -> &'static melee_types::lbHeap_HeapState {
    unsafe { &*(&raw const melee_runtime::tu::lbheap::lbHeap_80431FA0) }
}

impl St {
    fn line(&mut self, s: &str) {
        let _ = writeln!(self.log, "{s}");
    }

    /// The retail extents the non-transient lbHeap heaps take: (bottom of the HSD arena, top of it, bottom of ARAM).
    fn extents(&self) -> (u64, u64, u64) {
        let st = lb_state();
        let mut start: HashMap<u32, (u64, u64)> = HashMap::new(); // idx -> (offset from its end, size)
        let (mut lo, mut hi, mut ar) = (0u64, 0u64, 0u64);
        for &(idx, ty, prev, size) in &self.table {
            let size = size as u64;
            // offset of the heap from its end of the arena (type 2 counts from the top), after its predecessor
            let base = if prev == 6 { 0 } else { start.get(&prev).map_or(0, |&(o, s)| o + s) };
            start.insert(idx, (base, size));
            let transient = st.heap_array.get(idx as usize).map_or(1, |h| h.transient);
            if transient != 0 {
                continue;
            }
            match ty {
                1 => lo = lo.max(base + size),
                2 => hi = hi.max(base + size),
                4 => ar = ar.max(base + size),
                _ => {}
            }
        }
        (lo, hi, ar)
    }

    fn lb_retail_cap(&mut self, idx: i32) -> u64 {
        if idx == 1 {
            if self.banks == 0 {
                // headless runs boot no audio: lbAudioAx_8002838C's sum over the same bank table
                self.banks = melee_audio::lbaudio::boot_bank_sizes().iter().map(|&b| b as u64).sum();
                let b = self.banks;
                self.line(&format!("# lbAudioAx_8002838C bank_size {b:#x} (computed): retail ARAM heap from {:#x}", AR_RESERVED + SYNTH_AR_FIXED + b));
            }
            let (_, _, ar) = self.extents();
            return ARAM_CAP.saturating_sub(AR_RESERVED + SYNTH_AR_FIXED + self.banks + ar);
        }
        self.table.iter().find(|r| r.0 as i32 == idx).map_or(0, |r| r.3 as u64)
    }

    fn new_heap(name: String, cap: u64, port_cap: u64, os: bool) -> Heap {
        let sh = if os { Shadow::Os(OsHeap::new(SHADOW_BASE, SHADOW_BASE + cap as usize)) } else { Shadow::Lb(BTreeMap::new()) };
        Heap { name, resolved: true, cap, port_cap, sh, blocks: HashMap::new(), used: 0, used_file: 0, peak: 0, peak_file: 0, peak_where: String::new(), over: false, lines: 0 }
    }

    fn retire(&mut self, h: Heap) {
        let s = self.sum.entry(h.name.clone()).or_default();
        s.instances += 1;
        s.cap_min = if s.instances == 1 { h.cap } else { s.cap_min.min(h.cap) };
        s.cap_max = s.cap_max.max(h.cap);
        s.port_cap = s.port_cap.max(h.port_cap);
        let head = h.cap as i64 - h.peak as i64;
        if s.instances == 1 || head < s.worst_headroom {
            s.worst_headroom = head;
        }
        if h.peak > s.peak {
            s.peak = h.peak;
            s.peak_file = h.peak_file;
            s.peak_cap = h.cap;
            s.peak_where = h.peak_where.clone();
        }
    }

    fn os_create(&mut self, id: i32, lo: usize, hi: usize) {
        let port = (hi - lo) as u64;
        let n = self.os_creates;
        self.os_creates += 1;
        let (name, cap) = if n == 0 {
            ("Audio".to_string(), port) // HSD_OSInit's synth heap: iparam_audio_heap_size, the same on both
        } else if lb_state().arena_hi.is_null() {
            // HSD_OSInit's first HSD heap: everything below it came off ArenaLo in the same sizes
            let lo_r = ARENA_LO + XFB_FIFO + (lo as u64 - self.port_base);
            let cap = (self.arena_hi & !31).saturating_sub(lo_r);
            self.hsd_arena = cap;
            self.line(&format!("# HSD_OSInit heap: port {port:#x} at MEM1+{:#x}; retail [{lo_r:#x}, {:#x}) = {cap:#x}", lo as u64 - self.port_base, self.arena_hi & !31));
            ("Hsd(boot)".to_string(), cap)
        } else {
            // lbHeap_80015900 -> HSD_CreateMainHeap: the arena the non-transient lbHeap heaps leave
            let (elo, ehi, _) = self.extents();
            ("Hsd".to_string(), self.hsd_arena.saturating_sub(elo + ehi))
        };
        if let Some(old) = self.os.remove(&id) {
            self.retire(old);
        }
        self.os.insert(id, Self::new_heap(name, cap, port, true));
    }

    fn lb_resolve(&mut self, h: usize) {
        let Some(heap) = self.lb.get(&h) else { return };
        if heap.resolved {
            return;
        }
        let mut name = [0 as core::ffi::c_char; 16];
        let idx = unsafe { melee_runtime::tu::lbheap::lbHeap_IdOfHandle(h as *mut core::ffi::c_void, name.as_mut_ptr(), 16) };
        let aram = unsafe { melee_runtime::tu::lbmemory::lbMemory_804318B0.aram_heap } as usize == h;
        let idx = if idx < 0 && aram { 1 } else { idx };
        let cap = if idx < 0 { 0 } else { self.lb_retail_cap(idx) };
        let nm = if idx >= 0 { NAMES[idx as usize].to_string() } else { "lb?".to_string() };
        let heap = self.lb.get_mut(&h).unwrap();
        heap.name = nm;
        heap.cap = cap;
        heap.resolved = true;
    }

    fn note_peak(heap: &mut Heap) {
        if heap.used > heap.peak {
            heap.peak = heap.used;
            heap.peak_file = heap.used_file;
            heap.peak_where = where_now();
        }
    }

    fn report(&mut self, kind: &str, heap_is_os: bool, key: i64, size_port: u64, cost: u64, gc: bool, extra: &str) {
        let (name, used, cap, lines) = {
            let heap = if heap_is_os { self.os.get_mut(&(key as i32)) } else { self.lb.get_mut(&(key as usize)) };
            let Some(heap) = heap else { return };
            heap.lines += 1;
            (heap.name.clone(), heap.used, heap.cap, heap.lines)
        };
        if kind == "FAIL" {
            self.total_fails += 1;
            let s = self.sum.entry(name.clone()).or_default();
            s.fails += 1;
            s.fail_bytes += cost;
        } else {
            self.sum.entry(name.clone()).or_default().overs += 1;
        }
        if lines > MAX_LINES_PER_HEAP {
            if lines == MAX_LINES_PER_HEAP + 1 {
                self.line(&format!("# {name}: more than {MAX_LINES_PER_HEAP} lines for this heap instance; counting only"));
            }
            return;
        }
        let w = where_now();
        let c = caller();
        let sz = if gc { "gc" } else { "port" };
        self.line(&format!("{kind}\theap={name}\tsize={size_port:#x}\tcost={cost:#x}({sz})\t{w}\tused={used:#x}\tcap={cap:#x}{extra}\tcaller={c}"));
    }

    fn os_alloc(&mut self, id: i32, p: usize, n: u32) {
        if p == 0 {
            return; // the port's own failure (install.rs logs it)
        }
        let gcn = h24::gc_size_of(n);
        let file = h24::in_file_scope();
        let nn = gcn.unwrap_or(n) as usize;
        let cost = ((nn + 0x20 + 31) & !31) as u64;
        let Some(heap) = self.os.get_mut(&id) else { return };
        let Shadow::Os(sh) = &mut heap.sh else { return };
        let at = sh.alloc(nn);
        let largest = sh.largest_free();
        let at = (!at.is_null()).then_some(at as u64);
        heap.blocks.insert(p, Blk { at, cost, file });
        heap.used += cost;
        if file {
            heap.used_file += cost;
        }
        Self::note_peak(heap);
        self.sum.entry(heap.name.clone()).or_default().allocs += 1;
        let over = heap.used > heap.cap && !heap.over;
        if over {
            heap.over = true;
        }
        let gc = gcn.is_some() || file;
        if at.is_none() {
            self.report("FAIL", true, id as i64, n as u64, cost, gc, &format!("\tlargest={largest:#x}\tfile={}", file as u8));
        } else if over {
            self.report("OVER", true, id as i64, n as u64, cost, gc, &format!("\tfile={}", file as u8));
        }
    }

    fn os_free(&mut self, id: i32, p: usize) {
        let Some(heap) = self.os.get_mut(&id) else { return };
        let Some(b) = heap.blocks.remove(&p) else { return };
        heap.used -= b.cost;
        if b.file {
            heap.used_file -= b.cost;
        }
        if heap.used <= heap.cap {
            heap.over = false;
        }
        if let (Some(at), Shadow::Os(sh)) = (b.at, &mut heap.sh) {
            sh.free(at as usize);
        }
    }

    fn lb_alloc(&mut self, h: usize, entry: usize, size: u32) {
        self.lb_resolve(h);
        let gcn = h24::gc_size_of(size).map(|g| (g as u64 + 31) & !31);
        let file = h24::in_file_scope();
        let cost = gcn.unwrap_or(size as u64);
        let Some(heap) = self.lb.get_mut(&h) else { return };
        let Shadow::Lb(map) = &mut heap.sh else { return };
        // lbMemory_80014FC8's best fit: the gap with the least leftover, the later one on a tie
        let (mut best, mut least, mut start) = (None, 0x4000_0000u64, 0u64);
        let mut largest = 0u64;
        for (&off, &(sz, _)) in map.iter() {
            let gap = off.saturating_sub(start);
            largest = largest.max(gap);
            if gap >= cost && gap - cost <= least {
                least = gap - cost;
                best = Some(start);
            }
            start = off + sz;
        }
        let gap = heap.cap.saturating_sub(start);
        largest = largest.max(gap);
        if gap >= cost && gap - cost <= least {
            best = Some(start);
        }
        if let Some(o) = best {
            map.insert(o, (cost, entry));
        }
        heap.blocks.insert(entry, Blk { at: best, cost, file });
        heap.used += cost;
        if file {
            heap.used_file += cost;
        }
        Self::note_peak(heap);
        self.sum.entry(heap.name.clone()).or_default().allocs += 1;
        let over = heap.used > heap.cap && !heap.over;
        if over {
            heap.over = true;
        }
        let gc = gcn.is_some() || file;
        if best.is_none() {
            self.report("FAIL", false, h as i64, size as u64, cost, gc, &format!("\tlargest={largest:#x}\tfile={}", file as u8));
        } else if over {
            self.report("OVER", false, h as i64, size as u64, cost, gc, &format!("\tfile={}", file as u8));
        }
    }

    fn lb_free(&mut self, h: usize, entry: usize) {
        let Some(heap) = self.lb.get_mut(&h) else { return };
        let Some(b) = heap.blocks.remove(&entry) else { return };
        heap.used -= b.cost;
        if b.file {
            heap.used_file -= b.cost;
        }
        if heap.used <= heap.cap {
            heap.over = false;
        }
        if let (Some(at), Shadow::Lb(map)) = (b.at, &mut heap.sh) {
            map.remove(&at);
        }
    }

    /// lbMemory_8001529C slides every block down in address order: do the same in the shadow.
    fn lb_compact(&mut self, h: usize) {
        let Some(heap) = self.lb.get_mut(&h) else { return };
        let Shadow::Lb(map) = &mut heap.sh else { return };
        let old = std::mem::take(map);
        let mut at = 0u64;
        for (_, (sz, key)) in old {
            map.insert(at, (sz, key));
            if let Some(b) = heap.blocks.get_mut(&key) {
                b.at = Some(at);
            }
            at += sz;
        }
    }

    fn summary(&mut self) {
        let keys: Vec<usize> = self.lb.keys().copied().collect();
        for k in keys {
            self.lb_resolve(k);
        }
        let live: Vec<Heap> = self.os.drain().map(|(_, h)| h).chain(self.lb.drain().map(|(_, h)| h)).collect();
        for h in live {
            self.retire(h);
        }
        let mut out = String::from("# summary: heap\tretail_cap(min..max)\tport_cap\tpeak_used\tpeak_file\tcap_at_peak\tworst_headroom\tallocs\tFAIL\tFAIL_bytes\tOVER\tpeak_at\n");
        for (name, s) in &self.sum {
            out += &format!(
                "SUMMARY\t{name}\t{:#x}..{:#x}\t{:#x}\t{:#x}\t{:#x}\t{:#x}\t{}\t{}\t{}\t{:#x}\t{}\t{}\n",
                s.cap_min, s.cap_max, s.port_cap, s.peak, s.peak_file, s.peak_cap, s.worst_headroom, s.allocs, s.fails, s.fail_bytes, s.overs, s.peak_where
            );
        }
        out += &format!("# total FAIL {}\n", self.total_fails);
        let _ = self.log.write_all(out.as_bytes());
        let _ = self.log.flush();
    }
}

fn hook(e: Ev) {
    let _sys = crate::arena::SysScope::enter(); // the model's own maps stay off the game arena
    let mut g = ST.lock().unwrap_or_else(|p| p.into_inner());
    let Some(st) = g.as_mut() else { return };
    match e {
        Ev::OsCreate { id, lo, hi } => st.os_create(id, lo, hi),
        Ev::OsDestroy { id } => {
            if let Some(h) = st.os.remove(&id) {
                st.retire(h);
            }
        }
        Ev::OsAlloc { id, p, n } => st.os_alloc(id, p, n),
        Ev::OsFree { id, p } => st.os_free(id, p),
        Ev::LbCreate { h, lo, hi } => {
            if let Some(old) = st.lb.remove(&h) {
                if old.resolved {
                    st.retire(old);
                }
            }
            let mut heap = St::new_heap(String::new(), 0, (hi - lo) as u64, false);
            heap.resolved = false;
            st.lb.insert(h, heap);
        }
        Ev::LbDestroy { h } => {
            st.lb_resolve(h); // lbHeap still lists the handle while lbMemory_80014EEC releases it
            if let Some(old) = st.lb.remove(&h) {
                st.retire(old);
            }
        }
        Ev::LbAlloc { h, entry, size } => st.lb_alloc(h, entry, size),
        Ev::LbFree { h, entry } => st.lb_free(h, entry),
        Ev::LbCompact { h } => st.lb_compact(h),
        Ev::AramBanks { bytes } => {
            st.banks = bytes as u64;
            st.line(&format!("# HSD_SynthInit bank_size {bytes:#x}: retail ARAM heap from {:#x}", AR_RESERVED + SYNTH_AR_FIXED + bytes as u64));
        }
        Ev::Mex => {
            if !st.mex {
                st.mex = true;
                // m-ex "Persistent Heap Expansion / Relocate Heap Def.asm": Stay 0x4F8800 -> 0x4FA690, Scene heap 0x20
                for r in st.table.iter_mut() {
                    if r.0 == 3 {
                        r.3 = 0x4F_A690;
                    }
                }
                st.table.push((6, 1, 3, 0x20));
                st.line("# m-ex disc: m-ex heap definition (Stay 0x4FA690, Scene 0x20)");
            }
        }
    }
}

fn finish() {
    let _sys = crate::arena::SysScope::enter();
    let mut g = ST.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(st) = g.as_mut() {
        st.summary();
    }
    *g = None;
}

/// Set up the check (after `Host::boot`, before the game's `main` runs). Off unless `MELEE_HEAP24` names a file.
pub fn install() {
    if !h24::on() {
        return;
    }
    let mut path = std::env::var("MELEE_HEAP24").unwrap_or_default();
    // a directory: one log per process (<dir>/heap24-<pid>.log), for sweeps that run many replays under one env
    if std::path::Path::new(&path).is_dir() {
        path = format!("{}/heap24-{}.log", path.trim_end_matches(['/', '\\']), std::process::id());
    }
    let host = crate::host::Host::get();
    let fst = host.disc.fst_len() as u64;
    let arena_hi = MEM1_TOP - ((fst + 31) & !31);
    // lbHeap_803BA380 from the disc's main.dol (rows until the LbHeapKind_Count terminator)
    let mut table = Vec::new();
    if let Ok(b) = host.disc.dol_bytes(0x803B_A380, 0x50) {
        let be = |o: usize| u32::from_be_bytes(b[o..o + 4].try_into().unwrap());
        for r in 0..5 {
            let row = (be(r * 16), be(r * 16 + 4), be(r * 16 + 8), be(r * 16 + 12));
            if row.0 >= 6 {
                break;
            }
            table.push(row);
        }
    }
    let from_dol = !table.is_empty();
    if !from_dol {
        table = VANILLA_TABLE.to_vec();
    }
    // a process can boot the engine more than once (the retail flow, netmatch): the first boot truncates the log,
    // a later one writes the earlier engine's summary and appends
    static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    if ST.lock().unwrap_or_else(|p| p.into_inner()).is_some() {
        finish();
    }
    let first = FIRST.swap(false, std::sync::atomic::Ordering::Relaxed);
    let log = std::fs::OpenOptions::new().create(true).write(true).append(!first).truncate(first).open(&path);
    let Ok(log) = log else {
        eprintln!("heap24: cannot create the log file");
        return;
    };
    let mut st = St {
        log,
        os: HashMap::new(),
        lb: HashMap::new(),
        os_creates: 0,
        port_base: host.os.mem.base as u64,
        arena_hi,
        table,
        mex: false,
        banks: 0,
        hsd_arena: 0,
        sum: BTreeMap::new(),
        total_fails: 0,
    };
    st.line("# heap24: retail NTSC 1.02 on a 24 MB GameCube (MEM1 0x01800000, ARAM 16 MB); notes/heap24.md");
    let args: Vec<String> = std::env::args().skip(1).map(|a| a.rsplit(['/', '\\']).next().unwrap_or("").to_string())
        .map(|a| if [".iso", ".gcm", ".ciso", ".rvz", ".gcz", ".nkit"].iter().any(|e| a.to_ascii_lowercase().ends_with(e)) { "<disc>".into() } else { a })
        .collect();
    st.line(&format!("# args (file names only): {}", args.join(" ")));
    st.line(&format!("# OSInit arena [{ARENA_LO:#x}, {arena_hi:#x}) = {:#x} (FST {fst:#x}); port MEM1 {:#x}", arena_hi - ARENA_LO, host.os.mem.len));
    let t: Vec<String> = st.table.iter().map(|r| format!("{}:{}/{}/{:#x}", NAMES[r.0 as usize], r.1, r.2, r.3)).collect();
    st.line(&format!("# lbHeap_803BA380 ({}): {}", if from_dol { "main.dol" } else { "built-in vanilla" }, t.join(" ")));
    st.line("# kind\theap\tsize(port request)\tcost(retail bytes; gc = GC size known, port = native request)\tframe\tscene(major.minor)\tused\tcap\t...\tcaller");
    *ST.lock().unwrap_or_else(|p| p.into_inner()) = Some(st);
    unsafe {
        h24::HOOK = Some(hook);
        h24::FINISH = Some(finish);
    }
    eprintln!("heap24: logging retail-capacity checks");
}
