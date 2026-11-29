//! Efficiency counters (`--features effprof`, `MELEE_EFFPROF=<report.txt>`; docs/rust-port/notes/efficiency.md).
//!
//! What one sim tick costs in hardware counters (Linux `perf_event_open`, user space only: instructions, cycles,
//! branches, branch misses, last-level cache misses, L1D read misses), split by the retail step slot (the GObj proc
//! priority `HSD_GObj_RunProcs` walks, plus the gobj class), by the tick's parts (proc walk, render-pass callback walk,
//! `Script_FramePost`, the rest), by proc callback, and the number of heap allocations made inside a tick.
//!
//! Off by default and absent when the feature is off: every entry point is an empty `#[inline(always)]` function.
//! With the feature on but `MELEE_EFFPROF` unset, every point is one relaxed load and a branch.
//!
//! Simulation safety (net.md's statics rule, the same as frameprof): the statics only hold a flag and a pointer set once
//! at start-up, before any game scope or snapshot base exists. The accumulators live behind the pointer on the system
//! heap, allocated before the game arena is active and never resized, so the game thread allocates nothing here. The
//! counters only read; they never write game memory. A hash or golden row cannot change.

#[cfg(all(feature = "effprof", target_os = "linux"))]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering::Relaxed};

    pub const NEV: usize = 6;
    pub const EV_NAMES: [&str; NEV] = ["instructions", "cycles", "branches", "branch_misses", "llc_misses", "l1d_read_misses"];
    const SLOTS: usize = 32;
    const CLASSES: usize = 64;
    const CBS: usize = 2048;
    /// Tick parts: 0 proc walk, 1 render-pass walk, 2 Script_FramePost (NHV1 row, harness), 3 the whole tick.
    pub const NREG: usize = 4;
    pub const REG_NAMES: [&str; NREG] = ["procs", "render", "frame_post", "tick"];
    const MAX_TICKS: usize = 1 << 17;

    pub static ON: AtomicBool = AtomicBool::new(false);
    thread_local! {
        /// True on the thread the counters opened on (const init: no allocation, no lazy registration).
        static OWNER: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    }
    static STATE: AtomicPtr<State> = AtomicPtr::new(core::ptr::null_mut());

    #[derive(Clone, Copy)]
    struct Cb {
        addr: usize,
        slot: u8,
        class: u8,
        calls: u64,
        ev: [u64; NEV],
    }

    struct State {
        fd: i32,
        /// hybrid PMU type << 32 (read at init: the file read allocates)
        ext: u64,
        /// the thread the counters were opened on (the first one to tick); other threads' ticks are not counted
        owner: i64,
        out: String,
        skip: u64,
        ticks_seen: u64,
        in_tick: bool,
        counting: bool,
        tick_start: [u64; NEV],
        reg_start: [[u64; NEV]; NREG],
        reg: [[u64; NEV]; NREG],
        slot: Vec<[u64; NEV]>,      // SLOTS * CLASSES
        slot_calls: Vec<u64>,       // SLOTS * CLASSES
        cbs: Vec<Cb>,               // open addressing, CBS entries
        cb_overflow: u64,
        tick_instr: Vec<u64>,       // per measured tick, capacity MAX_TICKS (never grows)
        tick_allocs: Vec<u32>,      // same
        cur_allocs_arena: u32,
        cur_allocs_sys: u32,
        allocs_arena: u64,
        allocs_sys: u64,
        multiplexed: u64,
        foreign: u64,
        ticks: u64,
        /// `MELEE_EFFPROF_ALLOCSITES=1`: arena allocations counted by call stack (open addressing, SITES entries,
        /// allocated at init; empty when off)
        sites: Vec<Site>,
        site_overflow: u64,
        /// presents on the owner thread after the skipped ticks ([`present_begin`] / [`present_end`])
        present_start: [u64; NEV],
        present_on: bool,
        present_sum: [u64; NEV],
        present_instr: Vec<u64>, // capacity MAX_TICKS (never grows)
    }

    /// Raw return addresses kept per allocation stack (the allocator's own frames included; allocsites.py drops them).
    const SITE_DEPTH: usize = 24;
    const SITES: usize = 1 << 16;
    #[derive(Clone, Copy)]
    struct Site {
        n: u64,
        ips: [usize; SITE_DEPTH],
    }

    unsafe extern "C" {
        /// glibc `backtrace` (execinfo.h): the return addresses of the calling thread, unwound from .eh_frame.
        fn backtrace(buf: *mut *mut core::ffi::c_void, n: i32) -> i32;
        fn syscall(n: i64, ...) -> i64;
        fn read(fd: i32, buf: *mut core::ffi::c_void, n: usize) -> isize;
    }

    fn pmu_type() -> u64 {
        // hybrid Intel (P + E cores): the counters are opened on the P-core PMU; run pinned to a P-core
        std::fs::read_to_string("/sys/bus/event_source/devices/cpu_core/type").ok().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0)
    }

    fn open(kind: u32, config: u64, group: i32) -> i32 {
        // perf_event_attr (136 bytes, PERF_ATTR_SIZE_VER8) as u64 words, little-endian
        let mut a = [0u64; 17];
        a[0] = kind as u64 | (136u64 << 32); // type, size
        a[1] = config;
        a[4] = 8 | 1 | 2; // read_format: GROUP | TOTAL_TIME_ENABLED | TOTAL_TIME_RUNNING
        // flags: exclude_kernel(5), exclude_hv(6); the leader also disabled(0) and pinned(2)
        let mut fl: u64 = (1 << 5) | (1 << 6);
        if group < 0 {
            fl |= (1 << 0) | (1 << 2);
        }
        a[5] = fl;
        // perf_event_open(attr, pid 0 = this thread, cpu -1, group_fd, PERF_FLAG_FD_CLOEXEC)
        unsafe { syscall(298, a.as_mut_ptr(), 0i64, -1i64, group as i64, 8u64) as i32 }
    }

    /// Opens the counter group on the calling thread (perf counters are per thread). Syscalls only, no allocation.
    fn open_group(ext: u64) -> i32 {
        let evs: [(u32, u64); NEV] = [
            (0, 1),       // PERF_COUNT_HW_INSTRUCTIONS (leader)
            (0, 0),       // CPU_CYCLES
            (0, 4),       // BRANCH_INSTRUCTIONS
            (0, 5),       // BRANCH_MISSES
            (0, 3),       // CACHE_MISSES (last level)
            (3, 0x10000), // HW_CACHE L1D | OP_READ | RESULT_MISS
        ];
        let lead = open(evs[0].0, evs[0].1 | ext, -1);
        if lead < 0 {
            return -1;
        }
        for &(k, c) in &evs[1..] {
            if open(k, c | ext, lead) < 0 {
                return -1;
            }
        }
        unsafe extern "C" {
            fn ioctl(fd: i32, req: u64, ...) -> i32;
        }
        unsafe { ioctl(lead, 0x2400, 1u64) }; // PERF_EVENT_IOC_ENABLE
        lead
    }

    fn tid() -> i64 {
        unsafe { syscall(186) } // gettid
    }

    /// Sets up the (system-heap) state. Called once from `main`, before the game arena exists. The counters open on
    /// the first thread that runs a tick (`golden` ticks on the main thread, `synctest` on a worker).
    pub fn init() {
        let Ok(out) = std::env::var("MELEE_EFFPROF") else { return };
        if !STATE.load(Relaxed).is_null() {
            return;
        }
        let ext = pmu_type() << 32;
        let skip = std::env::var("MELEE_EFFPROF_SKIP").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let s = Box::new(State {
            fd: -1,
            ext,
            owner: 0,
            out,
            skip,
            ticks_seen: 0,
            in_tick: false,
            counting: false,
            tick_start: [0; NEV],
            reg_start: [[0; NEV]; NREG],
            reg: [[0; NEV]; NREG],
            slot: vec![[0; NEV]; SLOTS * CLASSES],
            slot_calls: vec![0; SLOTS * CLASSES],
            cbs: vec![Cb { addr: 0, slot: 0, class: 0, calls: 0, ev: [0; NEV] }; CBS],
            cb_overflow: 0,
            tick_instr: Vec::with_capacity(MAX_TICKS),
            tick_allocs: Vec::with_capacity(MAX_TICKS),
            cur_allocs_arena: 0,
            cur_allocs_sys: 0,
            allocs_arena: 0,
            allocs_sys: 0,
            multiplexed: 0,
            foreign: 0,
            ticks: 0,
            sites: if std::env::var_os("MELEE_EFFPROF_ALLOCSITES").is_some() { vec![Site { n: 0, ips: [0; SITE_DEPTH] }; SITES] } else { Vec::new() },
            site_overflow: 0,
            present_start: [0; NEV],
            present_on: false,
            present_sum: [0; NEV],
            present_instr: Vec::with_capacity(MAX_TICKS),
        });
        if !s.sites.is_empty() {
            // glibc's first backtrace() loads libgcc_s (malloc, dlopen): do it here, not inside the allocator
            let mut b = [core::ptr::null_mut(); 4];
            unsafe { backtrace(b.as_mut_ptr(), 4) };
        }
        STATE.store(Box::into_raw(s), Relaxed);
        ON.store(true, Relaxed);
    }

    #[inline(always)]
    fn st() -> Option<&'static mut State> {
        if !ON.load(Relaxed) {
            return None;
        }
        unsafe { STATE.load(Relaxed).as_mut() }
    }

    #[inline(always)]
    fn sample(s: &mut State) -> [u64; NEV] {
        let mut b = [0u64; 3 + NEV];
        let n = unsafe { read(s.fd, b.as_mut_ptr() as *mut core::ffi::c_void, core::mem::size_of_val(&b)) };
        if n <= 0 || b[1] != b[2] {
            s.multiplexed += 1;
        }
        let mut v = [0u64; NEV];
        v.copy_from_slice(&b[3..3 + NEV]);
        v
    }

    #[inline(always)]
    fn add(dst: &mut [u64; NEV], a: &[u64; NEV], b: &[u64; NEV]) {
        for i in 0..NEV {
            dst[i] += b[i].wrapping_sub(a[i]);
        }
    }

    pub fn tick_begin() {
        let Some(s) = st() else { return };
        if s.owner == 0 {
            s.owner = tid();
            OWNER.with(|o| o.set(true));
            s.fd = open_group(s.ext);
            if s.fd < 0 {
                eprintln!("effprof: perf_event_open failed (perf_event_paranoid? hybrid PMU?): counters off");
                ON.store(false, Relaxed);
                return;
            }
        } else if !OWNER.with(|o| o.get()) {
            s.foreign += 1;
            return;
        }
        s.ticks_seen += 1;
        s.counting = s.ticks_seen > s.skip && s.tick_instr.len() < MAX_TICKS;
        s.in_tick = true;
        s.cur_allocs_arena = 0;
        s.cur_allocs_sys = 0;
        if s.counting {
            s.tick_start = sample(s);
        }
    }

    pub fn tick_end() {
        let Some(s) = st() else { return };
        s.in_tick = false;
        if !s.counting {
            return;
        }
        let now = sample(s);
        let t0 = s.tick_start;
        let mut r = s.reg[3];
        add(&mut r, &t0, &now);
        s.reg[3] = r;
        s.tick_instr.push(now[0].wrapping_sub(t0[0]));
        s.tick_allocs.push(s.cur_allocs_arena + s.cur_allocs_sys);
        s.allocs_arena += s.cur_allocs_arena as u64;
        s.allocs_sys += s.cur_allocs_sys as u64;
        s.ticks += 1;
        s.counting = false;
    }

    /// A present (the window loop's prepare + draw + acquire + present) on the ticking thread, after the skipped
    /// ticks: counted apart from the ticks (`[present_instructions]`).
    pub fn present_begin() {
        let Some(s) = st() else { return };
        if s.fd < 0 || s.ticks_seen <= s.skip || s.present_instr.len() >= MAX_TICKS || !OWNER.with(|o| o.get()) {
            return;
        }
        s.present_on = true;
        s.present_start = sample(s);
    }

    pub fn present_end() {
        let Some(s) = st() else { return };
        if !s.present_on {
            return;
        }
        s.present_on = false;
        let now = sample(s);
        let a = s.present_start;
        let mut d = s.present_sum;
        add(&mut d, &a, &now);
        s.present_sum = d;
        s.present_instr.push(now[0].wrapping_sub(a[0]));
    }

    pub fn region_begin(r: usize) {
        let Some(s) = st() else { return };
        if s.counting {
            s.reg_start[r] = sample(s);
        }
    }

    pub fn region_end(r: usize) {
        let Some(s) = st() else { return };
        if s.counting {
            let now = sample(s);
            let a = s.reg_start[r];
            let mut d = s.reg[r];
            add(&mut d, &a, &now);
            s.reg[r] = d;
        }
    }

    pub fn proc_begin() -> [u64; NEV] {
        match st() {
            Some(s) if s.counting => sample(s),
            _ => [0; NEV],
        }
    }

    pub fn proc_end(t0: [u64; NEV], slot: i32, class: u32, cb: usize) {
        let Some(s) = st() else { return };
        if !s.counting {
            return;
        }
        let now = sample(s);
        let sl = (slot.clamp(0, SLOTS as i32 - 1) as usize) * CLASSES + (class as usize).min(CLASSES - 1);
        let mut d = s.slot[sl];
        add(&mut d, &t0, &now);
        s.slot[sl] = d;
        s.slot_calls[sl] += 1;
        let mut h = (cb >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15) % CBS;
        for _ in 0..CBS {
            let e = &mut s.cbs[h];
            if e.addr == 0 {
                e.addr = cb;
                e.slot = slot.clamp(0, 255) as u8;
                e.class = class.min(255) as u8;
            }
            if e.addr == cb {
                e.calls += 1;
                let mut d = e.ev;
                add(&mut d, &t0, &now);
                e.ev = d;
                return;
            }
            h = (h + 1) % CBS;
        }
        s.cb_overflow += 1;
    }

    /// A heap allocation (the global allocator: alloc, alloc_zeroed, realloc) on the ticking thread, counted while a tick runs. `arena`: true when
    /// the game arena serves it (evaluated only when counting).
    #[inline(always)]
    pub fn alloc(arena: fn() -> bool) {
        let Some(s) = st() else { return };
        if s.in_tick && OWNER.try_with(|o| o.get()).unwrap_or(false) {
            if arena() {
                s.cur_allocs_arena += 1;
                if !s.sites.is_empty() && s.counting {
                    site(s);
                }
            } else {
                s.cur_allocs_sys += 1;
            }
        }
    }

    /// Counts this allocation under its call stack (no allocation: the table is fixed).
    #[cold]
    #[inline(never)]
    fn site(s: &mut State) {
        let mut b = [core::ptr::null_mut::<core::ffi::c_void>(); SITE_DEPTH];
        let k = unsafe { backtrace(b.as_mut_ptr(), SITE_DEPTH as i32) }.max(0) as usize;
        let mut ips = [0usize; SITE_DEPTH];
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for i in 0..k {
            ips[i] = b[i] as usize;
            h = (h ^ ips[i] as u64).wrapping_mul(0x100_0000_01b3);
        }
        let mut i = (h as usize) & (SITES - 1);
        for _ in 0..SITES {
            let e = &mut s.sites[i];
            if e.n == 0 {
                e.ips = ips;
                e.n = 1;
                return;
            }
            if e.ips == ips {
                e.n += 1;
                return;
            }
            i = (i + 1) & (SITES - 1);
        }
        s.site_overflow += 1;
    }

    fn exe_base() -> usize {
        let exe = std::fs::read_link("/proc/self/exe").ok();
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
        for l in maps.lines() {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() >= 6 && f[2] == "00000000" && exe.as_deref().map(|e| std::path::Path::new(f[5]) == e).unwrap_or(false) {
                if let Some(a) = f[0].split('-').next() {
                    return usize::from_str_radix(a, 16).unwrap_or(0);
                }
            }
        }
        0
    }

    /// Writes the report (plain TSV sections). Called once at exit.
    pub fn finish() {
        let Some(s) = st() else { return };
        ON.store(false, Relaxed);
        use std::fmt::Write;
        let mut o = String::new();
        let n = s.ticks.max(1);
        let _ = writeln!(o, "# effprof report: user-space counters, {} measured ticks (first {} skipped), {} multiplexed/failed reads, {} cb-table overflows, {} ticks on other threads (not counted)", s.ticks, s.skip, s.multiplexed, s.cb_overflow, s.foreign);
        let _ = writeln!(o, "[events]\t{}", EV_NAMES.join("\t"));
        let _ = writeln!(o, "[regions] per tick averages");
        for r in 0..NREG {
            let _ = write!(o, "region\t{}", REG_NAMES[r]);
            for e in 0..NEV {
                let _ = write!(o, "\t{:.1}", s.reg[r][e] as f64 / n as f64);
            }
            o.push('\n');
        }
        let _ = writeln!(o, "[slots] slot class calls_per_tick events_per_tick...");
        for sl in 0..SLOTS {
            for c in 0..CLASSES {
                let i = sl * CLASSES + c;
                if s.slot_calls[i] == 0 {
                    continue;
                }
                let _ = write!(o, "slot\t{sl}\t{c}\t{:.3}", s.slot_calls[i] as f64 / n as f64);
                for e in 0..NEV {
                    let _ = write!(o, "\t{:.1}", s.slot[i][e] as f64 / n as f64);
                }
                o.push('\n');
            }
        }
        let base = exe_base();
        let _ = writeln!(o, "[cbs] exe_offset slot class calls_per_tick events_per_tick... (exe base {base:#x})");
        let mut cbs: Vec<Cb> = s.cbs.iter().copied().filter(|c| c.addr != 0).collect();
        cbs.sort_by(|a, b| b.ev[0].cmp(&a.ev[0]));
        for c in &cbs {
            let _ = write!(o, "cb\t{:#x}\t{}\t{}\t{:.3}", c.addr.wrapping_sub(base), c.slot, c.class, c.calls as f64 / n as f64);
            for e in 0..NEV {
                let _ = write!(o, "\t{:.1}", c.ev[e] as f64 / n as f64);
            }
            o.push('\n');
        }
        let mut ti = s.tick_instr.clone();
        ti.sort_unstable();
        let q = |p: f64| ti.get(((ti.len() as f64 - 1.0) * p).round() as usize).copied().unwrap_or(0);
        let _ = writeln!(o, "[tick_instructions]\tmin {}\tp50 {}\tp99 {}\tmax {}\tmean {:.1}", q(0.0), q(0.5), q(0.99), q(1.0), s.reg[3][0] as f64 / n as f64);
        let nz = s.tick_allocs.iter().filter(|&&a| a > 0).count();
        let mx = s.tick_allocs.iter().copied().max().unwrap_or(0);
        let _ = writeln!(o, "[allocs]\tarena_total {}\tsystem_total {}\tper_tick {:.3}\tticks_with_allocs {}\tmax_in_one_tick {}", s.allocs_arena, s.allocs_sys, (s.allocs_arena + s.allocs_sys) as f64 / n as f64, nz, mx);
        let _ = write!(o, "[alloc_ticks] first ticks (index after skip) with allocations:");
        for (i, a) in s.tick_allocs.iter().enumerate().filter(|(_, a)| **a > 0).take(40) {
            let _ = write!(o, " {i}:{a}");
        }
        o.push('\n');
        if !s.sites.is_empty() {
            let mut v: Vec<&Site> = s.sites.iter().filter(|e| e.n > 0).collect();
            v.sort_by(|a, b| b.n.cmp(&a.n));
            let _ = writeln!(o, "[allocsites] ticks {}\tstacks {}\toverflow {}\t(site count ip... as exe offsets; tools/rust-port/perf/allocsites.py)", n, v.len(), s.site_overflow);
            for e in v {
                let _ = write!(o, "site\t{}", e.n);
                for &ip in e.ips.iter().take_while(|&&ip| ip != 0) {
                    let _ = write!(o, "\t{:x}", ip.wrapping_sub(base));
                }
                o.push('\n');
            }
        }
        if !s.present_instr.is_empty() {
            let mut pi = s.present_instr.clone();
            pi.sort_unstable();
            let pn = pi.len();
            let pq = |p: f64| pi.get(((pn as f64 - 1.0) * p).round() as usize).copied().unwrap_or(0);
            let _ = writeln!(o, "[present_instructions]\tpresents {pn}\tmin {}\tp50 {}\tp99 {}\tmax {}\tmean {:.1}\tper_tick {:.1}", pq(0.0), pq(0.5), pq(0.99), pq(1.0), s.present_sum[0] as f64 / pn as f64, s.present_sum[0] as f64 / n as f64);
            let _ = write!(o, "region\tpresent_per_present");
            for e in 0..NEV {
                let _ = write!(o, "\t{:.1}", s.present_sum[e] as f64 / pn as f64);
            }
            o.push('\n');
        }
        let _ = writeln!(o, "[per_tick_instructions] one per line");
        for v in &s.tick_instr {
            let _ = writeln!(o, "{v}");
        }
        if let Err(e) = std::fs::write(&s.out, o) {
            eprintln!("effprof: cannot write {}: {e}", s.out);
        } else {
            eprintln!("effprof: report written ({} ticks)", s.ticks);
        }
    }
}

#[cfg(all(feature = "effprof", target_os = "linux"))]
pub use imp::{alloc, finish, init, present_begin, present_end, proc_begin, proc_end, region_begin, region_end, tick_begin, tick_end};

/// Proc counter snapshot (opaque).
#[cfg(all(feature = "effprof", target_os = "linux"))]
pub type ProcMark = [u64; imp::NEV];

#[cfg(not(all(feature = "effprof", target_os = "linux")))]
mod off {
    #[inline(always)]
    pub fn init() {}
    #[inline(always)]
    pub fn finish() {}
    #[inline(always)]
    pub fn tick_begin() {}
    #[inline(always)]
    pub fn tick_end() {}
    #[inline(always)]
    pub fn region_begin(_r: usize) {}
    #[inline(always)]
    pub fn region_end(_r: usize) {}
    #[inline(always)]
    pub fn proc_begin() -> super::ProcMark {}
    #[inline(always)]
    pub fn proc_end(_t0: super::ProcMark, _slot: i32, _class: u32, _cb: usize) {}
    #[inline(always)]
    pub fn alloc(_arena: fn() -> bool) {}
    #[inline(always)]
    pub fn present_begin() {}
    #[inline(always)]
    pub fn present_end() {}
}
#[cfg(not(all(feature = "effprof", target_os = "linux")))]
pub use off::*;
/// Proc counter snapshot (opaque; empty when the feature is off).
#[cfg(not(all(feature = "effprof", target_os = "linux")))]
pub type ProcMark = ();

/// Tick part ids for [`region_begin`] / [`region_end`].
pub const R_PROCS: usize = 0;
pub const R_RENDER: usize = 1;
pub const R_FRAME_POST: usize = 2;
