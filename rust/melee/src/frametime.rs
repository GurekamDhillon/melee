//! Per-frame timing for `slpcheck --time` / `--render` (and anything else that wants a frame timer).
//!
//! Two clocks per span: wall time (`Instant`) and, on Windows, the calling thread's own CPU cycles
//! (`QueryThreadCycleTime`, converted with a start-up calibration against the wall clock). The cycle count is
//! what Hero's Source Port reports as `cpu_ms` (game-thread cycles of one sim frame: waits and preemption by other
//! processes excluded), so it is the figure to compare. Elsewhere the CPU figure falls back to wall.
//!
//! Zero cost when off: the caller holds an `Option<FrameTimes>`; nothing here runs without it.
use std::io::Write;
use std::time::Instant;

#[cfg(windows)]
mod sys {
    #[link(name = "kernel32")]
    extern "system" {
        fn QueryThreadCycleTime(h: isize, cycles: *mut u64) -> i32;
    }
    pub fn thread_cycles() -> u64 {
        let mut c = 0u64;
        // SAFETY: -2 is GetCurrentThread()'s pseudo handle (the calling thread) and a valid out pointer.
        unsafe { QueryThreadCycleTime(-2, &mut c) };
        c
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn QueryProcessCycleTime(h: isize, cycles: *mut u64) -> i32;
        fn GetProcessTimes(h: isize, c: *mut u64, e: *mut u64, k: *mut u64, u: *mut u64) -> i32;
        fn K32GetProcessMemoryInfo(h: isize, pmc: *mut [usize; 10], cb: u32) -> i32;
    }
    /// The whole process (every thread: game, GX decode, driver): CPU cycles, CPU time (kernel + user, ms), peak
    /// working set and peak private bytes. Benchmark summary only.
    pub fn process() -> (u64, f64, usize, usize) {
        let (mut cyc, mut c, mut e, mut k, mut u) = (0u64, 0u64, 0u64, 0u64, 0u64);
        let mut m = [0usize; 10];
        // SAFETY: -1 is GetCurrentProcess()'s pseudo handle; every out pointer is valid and `m` (80 bytes) holds the
        // 72-byte PROCESS_MEMORY_COUNTERS.
        unsafe {
            QueryProcessCycleTime(-1, &mut cyc);
            GetProcessTimes(-1, &mut c, &mut e, &mut k, &mut u);
            // PROCESS_MEMORY_COUNTERS (x64): u32 cb, u32 PageFaultCount, then 8 SIZE_Ts:
            // PeakWorkingSetSize, WorkingSetSize, QuotaPeakPagedPoolUsage, QuotaPagedPoolUsage,
            // QuotaPeakNonPagedPoolUsage, QuotaNonPagedPoolUsage, PagefileUsage, PeakPagefileUsage
            K32GetProcessMemoryInfo(-1, &mut m, 72);
        }
        (cyc, (k + u) as f64 / 1e4, m[1], m[8])
    }

    #[repr(C)]
    struct ThreadEntry32 {
        size: u32,
        usage: u32,
        tid: u32,
        owner_pid: u32,
        base_pri: i32,
        delta_pri: i32,
        flags: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
        fn Thread32First(h: isize, e: *mut ThreadEntry32) -> i32;
        fn Thread32Next(h: isize, e: *mut ThreadEntry32) -> i32;
        fn OpenThread(access: u32, inherit: i32, tid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
        fn GetCurrentProcessId() -> u32;
        fn GetThreadTimes(h: isize, c: *mut u64, e: *mut u64, k: *mut u64, u: *mut u64) -> i32;
        fn GetThreadDescription(h: isize, d: *mut *mut u16) -> i32;
        fn LocalFree(p: *mut u16) -> isize;
    }
    /// Every thread of the process: (name, CPU ms), busiest first. Benchmark summary only.
    pub fn threads() -> Vec<(String, f64)> {
        let mut v = Vec::new();
        // SAFETY: Toolhelp snapshot of this process's threads; handles are closed; the description buffer is freed
        // with LocalFree as GetThreadDescription requires.
        unsafe {
            let pid = GetCurrentProcessId();
            let snap = CreateToolhelp32Snapshot(0x4, 0);
            if snap == -1 {
                return v;
            }
            let mut e = ThreadEntry32 { size: std::mem::size_of::<ThreadEntry32>() as u32, usage: 0, tid: 0, owner_pid: 0, base_pri: 0, delta_pri: 0, flags: 0 };
            let mut ok = Thread32First(snap, &mut e);
            while ok != 0 {
                if e.owner_pid == pid {
                    let h = OpenThread(0x0800 | 0x0040, 0, e.tid); // QUERY_LIMITED_INFORMATION | QUERY_INFORMATION
                    if h != 0 {
                        let (mut c, mut x, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
                        GetThreadTimes(h, &mut c, &mut x, &mut k, &mut u);
                        let mut d: *mut u16 = core::ptr::null_mut();
                        let mut name = String::new();
                        if GetThreadDescription(h, &mut d) >= 0 && !d.is_null() {
                            let mut n = 0;
                            while *d.add(n) != 0 {
                                n += 1;
                            }
                            name = String::from_utf16_lossy(std::slice::from_raw_parts(d, n));
                            LocalFree(d);
                        }
                        if name.is_empty() {
                            name = format!("tid {}", e.tid);
                        }
                        v.push((name, (k + u) as f64 / 1e4));
                        CloseHandle(h);
                    }
                }
                ok = Thread32Next(snap, &mut e);
            }
            CloseHandle(snap);
        }
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v
    }
}
#[cfg(not(windows))]
mod sys {
    pub fn thread_cycles() -> u64 {
        0
    }
    pub fn process() -> (u64, f64, usize, usize) {
        (0, 0.0, 0, 0)
    }
    pub fn threads() -> Vec<(String, f64)> {
        Vec::new()
    }
}

/// A point in time on both clocks.
#[derive(Clone, Copy)]
pub struct Mark {
    wall: Instant,
    cyc: u64,
}

pub fn mark() -> Mark {
    Mark { wall: Instant::now(), cyc: sys::thread_cycles() }
}

struct Row {
    fr: i32,
    sim_wall: f32,
    sim_cpu: f32,
    rnd_wall: f32,
    rnd_cpu: f32,
}

pub struct FrameTimes {
    rows: Vec<Row>,
    csv: Option<std::io::BufWriter<std::fs::File>>,
    /// thread cycles per second (0: no cycle counter, CPU figures are wall)
    cps: f64,
    pub render: bool,
    start: Instant,
    /// the process's cycles and CPU ms at the first match frame (steady state, boot excluded)
    p0: Option<(u64, f64)>,
}

impl FrameTimes {
    /// `csv`: a per-frame CSV (Hero's `MELEE_SIM_TIMES` columns first, so scratch/perfcmp/analyze.py reads it).
    pub fn new(csv: Option<&str>, render: bool) -> Self {
        let cps = {
            // calibrate: spin 40 ms on this thread, cycles / seconds
            let a = mark();
            while a.wall.elapsed().as_millis() < 40 {
                std::hint::spin_loop();
            }
            let b = mark();
            if b.cyc > a.cyc { (b.cyc - a.cyc) as f64 / b.wall.duration_since(a.wall).as_secs_f64() } else { 0.0 }
        };
        let mut csv = csv.and_then(|p| std::fs::File::create(p).ok()).map(std::io::BufWriter::new);
        if let Some(f) = csv.as_mut() {
            let _ = f.write_all(b"retrace,scene_major,scene_minor,match_frame,sim_ms,cpu_ms,sim_only_ms,sim_only_cpu_ms,render_ms,render_cpu_ms\n");
        }
        FrameTimes { rows: Vec::new(), csv, cps, render, start: Instant::now(), p0: None }
    }

    fn ms(&self, a: Mark, b: Mark) -> (f32, f32) {
        let w = b.wall.duration_since(a.wall).as_secs_f64() * 1e3;
        let c = if self.cps > 0.0 { b.cyc.saturating_sub(a.cyc) as f64 / self.cps * 1e3 } else { w };
        (w as f32, c as f32)
    }

    /// One replay frame: the sim span `a..b`, then the render span `b..c` (== `b` when not rendering).
    pub fn push(&mut self, fr: i32, a: Mark, b: Mark, c: Mark) {
        let (sw, sc) = self.ms(a, b);
        let (rw, rc) = self.ms(b, c);
        if let Some(f) = self.csv.as_mut() {
            // match_frame: the replay frame + 1 (0 for the pre-game frames); sim_ms/cpu_ms are the whole frame
            let _ = writeln!(f, "{},0,0,{},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4}", self.rows.len(), (fr + 1).max(0), sw + rw, sc + rc, sw, sc, rw, rc);
        }
        if fr >= 0 && self.p0.is_none() {
            let (c, ms, _, _) = sys::process();
            self.p0 = Some((c, ms));
        }
        self.rows.push(Row { fr, sim_wall: sw, sim_cpu: sc, rnd_wall: rw, rnd_cpu: rc });
    }

    /// The summary block `slpcheck` prints. Frames before replay frame 0 (the pre-game countdown) are left out.
    pub fn summary(&mut self) -> String {
        if let Some(f) = self.csv.as_mut() {
            let _ = f.flush();
        }
        let wall_total = self.start.elapsed().as_secs_f64();
        let sel = |g: &dyn Fn(&Row) -> f32| -> Vec<f32> { self.rows.iter().filter(|r| r.fr >= 0).map(g).collect() };
        let mut out = format!("TIMING frames={} total_wall_s={:.2} clock={}\n", self.rows.iter().filter(|r| r.fr >= 0).count(), wall_total, if self.cps > 0.0 { "thread-cycles+wall" } else { "wall" });
        // the whole process over the run (every thread; boot and disc reads included): what a benchmark compares
        // between a `--render` run and a sim-only run of the same replay
        let (pcyc, pms, peak_ws, peak_priv) = sys::process();
        let n = self.rows.len().max(1) as f64;
        {
            // threads alive now, whole run (boot included); threads that already exited are not listed
            let t = sys::threads();
            let s: Vec<String> = t.iter().filter(|x| x.1 >= 1.0).take(16).map(|(n, ms)| format!("{n}={ms:.0}")).collect();
            out.push_str(&format!("TIMING threads cpu_ms {}\n", s.join(" ")));
        }
        if let Some((c0, ms0)) = self.p0 {
            let m = self.rows.iter().filter(|r| r.fr >= 0).count().max(1) as f64;
            out.push_str(&format!("TIMING steady (match frames) process cpu_ms per_frame {:.4} mcycles {:.4}\n", (pms - ms0) / m, (pcyc - c0) as f64 / 1e6 / m));
        }
        out.push_str(&format!(
            "TIMING process cpu_ms {:.1} cycles_g {:.3} per_frame cpu_ms {:.4} mcycles {:.4} | peak_ws_mb {:.1} peak_private_mb {:.1} | ticks {}\n",
            pms,
            pcyc as f64 / 1e9,
            pms / n,
            pcyc as f64 / 1e6 / n,
            peak_ws as f64 / 1048576.0,
            peak_priv as f64 / 1048576.0,
            self.rows.len()
        ));
        let mut line = |name: &str, v: Vec<f32>| {
            if v.is_empty() {
                return;
            }
            let mean = v.iter().map(|&x| x as f64).sum::<f64>() / v.len() as f64;
            let mut s = v.clone();
            s.sort_by(|a, b| a.total_cmp(b));
            let q = |p: f64| s[((s.len() - 1) as f64 * p).round() as usize];
            // histogram: <0.25 <0.5 <1 <2 <4 <8 <16 >=16 ms
            let edges = [0.25f32, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0];
            let mut h = [0usize; 8];
            for &x in &v {
                h[edges.iter().position(|&e| x < e).unwrap_or(7)] += 1;
            }
            out.push_str(&format!(
                "TIMING {name:<14} mean {mean:.3} p50 {:.3} p99 {:.3} max {:.3} ms | hist <.25:{} <.5:{} <1:{} <2:{} <4:{} <8:{} <16:{} >=16:{}\n",
                q(0.5), q(0.99), s[s.len() - 1], h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]
            ));
        };
        line("sim_cpu_ms", sel(&|r| r.sim_cpu));
        line("sim_wall_ms", sel(&|r| r.sim_wall));
        if self.render {
            line("render_cpu_ms", sel(&|r| r.rnd_cpu));
            line("render_wall_ms", sel(&|r| r.rnd_wall));
            line("frame_cpu_ms", sel(&|r| r.sim_cpu + r.rnd_cpu));
            line("frame_wall_ms", sel(&|r| r.sim_wall + r.rnd_wall));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_counts_frames_and_skips_pregame() {
        let mut t = FrameTimes::new(None, true);
        for fr in -3..10 {
            let a = mark();
            std::thread::sleep(std::time::Duration::from_micros(200));
            let b = mark();
            t.push(fr, a, b, b);
        }
        let s = t.summary();
        assert!(s.contains("TIMING frames=10 "), "{s}");
        assert!(s.contains("sim_cpu_ms") && s.contains("render_cpu_ms") && s.contains("hist"), "{s}");
    }
}
