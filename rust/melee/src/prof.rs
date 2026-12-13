//! Opt-in in-process sampling profiler (`MELEE_SAMPLE=<report.txt>`), for machines without admin rights (no ETW/WPR).
//! A helper thread suspends the main thread every ~1 ms, unwinds its stack with the PE unwind tables and counts
//! the frames; at exit the addresses are named through dbghelp (the release profile keeps a PDB) and a flat
//! (self time) and an inclusive table are written. No OS input is involved. Windows only; elsewhere a no-op.

#[cfg(windows)]
mod imp {
    use core::ffi::c_void;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    #[repr(C, align(16))]
    struct Ctx([u8; 1232]);

    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetCurrentThread() -> *mut c_void;
        fn DuplicateHandle(sp: *mut c_void, sh: *mut c_void, tp: *mut c_void, th: *mut *mut c_void, access: u32, inh: i32, opt: u32) -> i32;
        fn SuspendThread(h: *mut c_void) -> u32;
        fn ResumeThread(h: *mut c_void) -> u32;
        fn GetThreadContext(h: *mut c_void, c: *mut Ctx) -> i32;
        fn RtlLookupFunctionEntry(pc: u64, base: *mut u64, hist: *mut c_void) -> *mut c_void;
        fn RtlVirtualUnwind(ty: u32, base: u64, pc: u64, fe: *mut c_void, c: *mut Ctx, hd: *mut *mut c_void, est: *mut u64, cp: *mut c_void) -> *mut c_void;
        fn timeBeginPeriod(ms: u32) -> u32;
        fn SymInitialize(p: *mut c_void, path: *const u8, invade: i32) -> i32;
        fn SymSetOptions(o: u32) -> u32;
        fn GetLastError() -> u32;
        fn SymFromAddr(p: *mut c_void, addr: u64, disp: *mut u64, sym: *mut u8) -> i32;
        fn GetModuleHandleW(n: *const u16) -> *mut c_void;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
        fn Thread32First(h: isize, e: *mut [u32; 7]) -> i32;
        fn Thread32Next(h: isize, e: *mut [u32; 7]) -> i32;
        fn OpenThread(access: u32, inherit: i32, tid: u32) -> *mut c_void;
        fn CloseHandle(h: *mut c_void) -> i32;
        fn GetCurrentProcessId() -> u32;
        fn GetThreadDescription(h: *mut c_void, d: *mut *mut u16) -> i32;
        fn LocalFree(p: *mut u16) -> isize;
    }

    /// `MELEE_SAMPLE_THREAD=<name>`: the first thread of this process whose description is `name` (e.g. "gx decode"),
    /// opened for suspend / get-context; null when there is none (yet).
    fn find_thread(name: &str) -> *mut c_void {
        unsafe {
            let pid = GetCurrentProcessId();
            let snap = CreateToolhelp32Snapshot(0x4, 0);
            if snap == -1 {
                return core::ptr::null_mut();
            }
            let mut e = [0u32; 7];
            e[0] = 28;
            let mut ok = Thread32First(snap, &mut e);
            let mut found: *mut c_void = core::ptr::null_mut();
            while ok != 0 && found.is_null() {
                if e[3] == pid {
                    let h = OpenThread(0x2 | 0x8 | 0x40 | 0x800, 0, e[2]);
                    if !h.is_null() {
                        let mut d: *mut u16 = core::ptr::null_mut();
                        let mut keep = false;
                        if GetThreadDescription(h, &mut d) >= 0 && !d.is_null() {
                            let mut n = 0;
                            while *d.add(n) != 0 {
                                n += 1;
                            }
                            keep = String::from_utf16_lossy(std::slice::from_raw_parts(d, n)) == name;
                            LocalFree(d);
                        }
                        if keep {
                            found = h;
                        } else {
                            CloseHandle(h);
                        }
                    }
                }
                ok = Thread32Next(snap, &mut e);
            }
            CloseHandle(snap as *mut c_void);
            found
        }
    }

    pub struct Guard {
        stop: Arc<AtomicBool>,
        join: Option<std::thread::JoinHandle<()>>,
        data: Arc<Mutex<Vec<Vec<u64>>>>,
        out: String,
    }

    pub fn start(out: String) -> Guard {
        let stop = Arc::new(AtomicBool::new(false));
        let data: Arc<Mutex<Vec<Vec<u64>>>> = Arc::new(Mutex::new(Vec::with_capacity(200_000)));
        let mut th: *mut c_void = core::ptr::null_mut();
        unsafe {
            DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &mut th, 0, 0, 2);
            timeBeginPeriod(1);
        }
        let thv = th as usize;
        let (s2, d2) = (stop.clone(), data.clone());
        let join = std::thread::spawn(move || {
            let mut th = thv as *mut c_void;
            // another thread than the main one (sampled whenever it runs: the gate is the main thread's)
            let other = std::env::var("MELEE_SAMPLE_THREAD").ok().filter(|v| !v.is_empty());
            if let Some(name) = other.as_deref() {
                loop {
                    let h = find_thread(name);
                    if !h.is_null() {
                        th = h;
                        break;
                    }
                    if s2.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
            let mut ctx = Box::new(Ctx([0; 1232]));
            let mut frames = [0u64; 48];
            let hang_secs: Option<u64> = std::env::var("MELEE_HANG_SECS").ok().and_then(|v| v.parse().ok());
            let mut last_tick = (u64::MAX, std::time::Instant::now());
            while !s2.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(1));
                // Only while the main thread is inside a gated region (play's Game::tick): suspended in a driver or
                // the loader it can hold the function-table lock RtlLookupFunctionEntry takes, a deadlock at boot.
                if other.is_none() && super::GATED.load(Ordering::Relaxed) && !super::IN_GATE.load(Ordering::Acquire) {
                    continue;
                }
                let mut n = 0;
                unsafe {
                    if SuspendThread(th) == u32::MAX {
                        continue;
                    }
                    ctx.0[0x30..0x34].copy_from_slice(&0x10000Bu32.to_le_bytes());
                    if GetThreadContext(th, &mut *ctx) != 0 {
                        while n < frames.len() {
                            let rip = u64::from_le_bytes(ctx.0[0xF8..0x100].try_into().unwrap());
                            if rip == 0 {
                                break;
                            }
                            frames[n] = rip;
                            n += 1;
                            let mut base = 0u64;
                            let fe = RtlLookupFunctionEntry(rip, &mut base, core::ptr::null_mut());
                            if fe.is_null() {
                                let rsp = u64::from_le_bytes(ctx.0[0x98..0xA0].try_into().unwrap());
                                if rsp == 0 {
                                    break;
                                }
                                let ret = *(rsp as *const u64);
                                ctx.0[0xF8..0x100].copy_from_slice(&ret.to_le_bytes());
                                ctx.0[0x98..0xA0].copy_from_slice(&(rsp + 8).to_le_bytes());
                            } else {
                                let mut hd = core::ptr::null_mut();
                                let mut est = 0u64;
                                RtlVirtualUnwind(0, base, rip, fe, &mut *ctx, &mut hd, &mut est, core::ptr::null_mut());
                            }
                        }
                    }
                    ResumeThread(th);
                }
                if n > 0 {
                    // [the gated region's number, then the stack] (MELEE_SAMPLE_SLOW_MS keeps only slow regions' samples)
                    let mut v = Vec::with_capacity(n + 1);
                    v.push(super::TICKS.load(Ordering::Relaxed));
                    v.extend_from_slice(&frames[..n]);
                    d2.lock().unwrap().push(v);
                }
                // MELEE_HANG_SECS=N: a tick that has not returned for N s is a hang: print the main thread's stack, exit 3
                if let Some(secs) = hang_secs {
                    let t = super::TICKS.load(Ordering::Relaxed);
                    if t != last_tick.0 {
                        last_tick = (t, std::time::Instant::now());
                    } else if n > 0 && last_tick.1.elapsed().as_secs() >= secs {
                        let names = symbolize(frames[..n].iter().copied());
                        eprintln!("prof: HANG: tick {t} running for {secs} s; main thread stack:");
                        for a in &frames[..n] {
                            eprintln!("prof:   {a:#x} {}", names[a]);
                        }
                        std::process::exit(3);
                    }
                }
            }
        });
        Guard { stop, join: Some(join), data, out }
    }

    fn demangle(s: &str) -> String {
        // legacy Rust mangling: _ZN <len><seg>... 17h<hash>E
        let Some(rest) = s.strip_prefix("_ZN") else { return s.to_string() };
        let mut out: Vec<String> = Vec::new();
        let b = rest.as_bytes();
        let mut i = 0;
        while i < b.len() && b[i].is_ascii_digit() {
            let mut n = 0;
            while i < b.len() && b[i].is_ascii_digit() {
                n = n * 10 + (b[i] - b'0') as usize;
                i += 1;
            }
            if i + n > b.len() {
                break;
            }
            let seg = &rest[i..i + n];
            i += n;
            if !(seg.starts_with('h') && seg.len() == 17) {
                out.push(seg.replace("$LT$", "<").replace("$GT$", ">").replace("$u20$", " ").replace("$C$", ",").replace("..", "::"));
            }
        }
        out.join("::")
    }

    /// Names for code addresses (dbghelp; the release profile keeps a PDB, `MELEE_SAMPLE_PDB` adds a search path).
    pub fn symbolize(addrs: impl Iterator<Item = u64>) -> HashMap<u64, String> {
        let mut names: HashMap<u64, String> = HashMap::new();
        unsafe {
            let p = GetCurrentProcess();
            SymSetOptions(2);
            let sp = std::env::var("MELEE_SAMPLE_PDB").unwrap_or_default() + "\0";
            SymInitialize(p, if sp.len() > 1 { sp.as_ptr() } else { core::ptr::null() }, 1);
            let mut buf = vec![0u8; 88 + 1024];
            let mut name = |a: u64| -> String {
                buf.iter_mut().for_each(|x| *x = 0);
                buf[0..4].copy_from_slice(&88u32.to_le_bytes());
                buf[80..84].copy_from_slice(&1000u32.to_le_bytes());
                let mut disp = 0u64;
                if SymFromAddr(p, a, &mut disp, buf.as_mut_ptr()) != 0 {
                    let nl = u32::from_le_bytes(buf[76..80].try_into().unwrap()) as usize;
                    let s = String::from_utf8_lossy(&buf[84..84 + nl.min(1000)]).to_string();
                    demangle(&s)
                } else {
                    if std::env::var_os("MELEE_SAMPLE_DBG").is_some() { eprintln!("SymFromAddr {a:#x}: {}", GetLastError()); }
                    format!("{a:#x}")
                }
            };
            for a in addrs {
                names.entry(a).or_insert_with(|| name(a));
            }
        }
        names
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
            let data = std::mem::take(&mut *self.data.lock().unwrap());
            // MELEE_SAMPLE_SLOW_MS=N: only the samples of gated regions (ticks) that took N ms or more
            let slow: Option<std::collections::HashSet<u64>> =
                super::slow_ms().map(|_| super::SLOW.with(|s| s.iter().copied().collect()));
            let data: Vec<Vec<u64>> =
                data.into_iter().filter(|s| slow.as_ref().map_or(true, |k| k.contains(&s[0]))).map(|mut s| { s.remove(0); s }).collect();
            // the exe's load address: when dbghelp names nothing (addresses only), symbolize offline against the PDB at
            // (address - base + the image base)
            eprintln!("prof: exe base {:#x}", unsafe { GetModuleHandleW(core::ptr::null()) } as u64);
            // MELEE_SAMPLE_RAW=<file>: every sample's stack as hex return addresses, innermost first (offline trees)
            if let Ok(raw) = std::env::var("MELEE_SAMPLE_RAW") {
                let mut t = String::new();
                for s in &data {
                    for a in s {
                        t += &format!("{a:x} ");
                    }
                    t.push('\n');
                }
                let _ = std::fs::write(raw, t);
            }
            let names = symbolize(data.iter().flatten().copied());
            let data: Vec<Vec<u64>> = match std::env::var("MELEE_SAMPLE_ROOT") {
                Ok(r) => data.into_iter().filter(|s| s.iter().any(|a| names[a].contains(&r))).collect(),
                Err(_) => data,
            };
            let total = data.len();
            let mut flat: HashMap<&str, usize> = HashMap::new();
            let mut incl: HashMap<&str, usize> = HashMap::new();
            for s in &data {
                *flat.entry(names[&s[0]].as_str()).or_default() += 1;
                let mut seen = std::collections::HashSet::new();
                for a in s {
                    let n = names[a].as_str();
                    if seen.insert(n) {
                        *incl.entry(n).or_default() += 1;
                    }
                }
            }
            let mut rep = format!("samples {total}\n\n== self time ==\n");
            let mut v: Vec<_> = flat.into_iter().collect();
            v.sort_by(|a, b| b.1.cmp(&a.1));
            for (n, c) in v.iter().take(60) {
                rep += &format!("{:6.2}% {:7} {}\n", *c as f64 * 100.0 / total as f64, c, n);
            }
            rep += "\n== inclusive ==\n";
            let mut v: Vec<_> = incl.into_iter().collect();
            v.sort_by(|a, b| b.1.cmp(&a.1));
            for (n, c) in v.iter().take(120) {
                rep += &format!("{:6.2}% {:7} {}\n", *c as f64 * 100.0 / total as f64, c, n);
            }
            // MELEE_SAMPLE_STACKS=<leaf substring>: the commonest call stacks (innermost 10 frames) of samples whose
            // innermost frame matches, to see who calls a hot leaf such as memmove
            if let Ok(leaf) = std::env::var("MELEE_SAMPLE_STACKS") {
                let mut st: HashMap<Vec<&str>, usize> = HashMap::new();
                for s in data.iter().filter(|s| names[&s[0]].contains(&leaf)) {
                    *st.entry(s.iter().take(10).map(|a| names[a].as_str()).collect()).or_default() += 1;
                }
                let mut v: Vec<_> = st.into_iter().collect();
                v.sort_by(|a, b| b.1.cmp(&a.1));
                rep += &format!("
== stacks ending in {leaf} ==
");
                for (k, c) in v.iter().take(15) {
                    rep += &format!("{c:6}  {}
", k.join(" <- "));
                }
            }
            match std::fs::write(&self.out, rep) {
                Ok(()) => eprintln!("prof: {total} samples -> {}", self.out),
                Err(e) => eprintln!("prof: {}: {e}", self.out),
            }
        }
    }
}

#[cfg(windows)]
pub use imp::{symbolize, Guard};

use std::sync::atomic::{AtomicBool, Ordering};
/// MELEE_SAMPLE_GATE (default on in `play`): sample only between [`gate`]`(true)` and `gate(false)`.
static GATED: AtomicBool = AtomicBool::new(false);
static IN_GATE: AtomicBool = AtomicBool::new(false);
/// Gated regions left so far (the hang watchdog's progress counter).
static TICKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Turn gating on (samples are then taken only inside [`gate`] regions).
pub fn set_gated(on: bool) {
    GATED.store(on, Ordering::Relaxed);
}

/// A sampled region for the guard's lifetime (every return path of a tick).
pub struct Gate;
impl Gate {
    pub fn enter() -> Gate {
        gate(true);
        Gate
    }
}
impl Drop for Gate {
    fn drop(&mut self) {
        gate(false);
    }
}

/// Enter / leave a sampled region (cheap: one atomic store).
#[inline]
pub fn gate(inside: bool) {
    IN_GATE.store(inside, Ordering::Release);
    if let Some(ms) = slow_ms() {
        let mut t = GATE_T0.lock().unwrap();
        if inside {
            *t = Some(std::time::Instant::now());
        } else if t.take().is_some_and(|t0| t0.elapsed().as_secs_f64() * 1e3 >= ms) {
            SLOW.with(|s| s.push(TICKS.load(Ordering::Relaxed)));
        }
    }
    if !inside {
        TICKS.fetch_add(1, Ordering::Relaxed);
    }
}

/// `MELEE_SAMPLE_SLOW_MS` (with MELEE_SAMPLE): the report counts only gated regions at least this long.
fn slow_ms() -> Option<f64> {
    static V: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("MELEE_SAMPLE_SLOW_MS").ok().and_then(|v| v.parse().ok()))
}
static GATE_T0: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
/// (Host state: on the system heap, never rewound by a rollback load.)
static SLOW: melee_engine::arena::SysStatic<Vec<u64>> = melee_engine::arena::SysStatic::new(Vec::new);

#[cfg(windows)]
pub fn from_env() -> Option<Guard> {
    std::env::var("MELEE_SAMPLE").ok().map(imp::start)
}

#[cfg(not(windows))]
pub struct Guard;
#[cfg(not(windows))]
pub fn from_env() -> Option<Guard> {
    None
}
