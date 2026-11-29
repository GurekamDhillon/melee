//! The calling thread's own CPU time, for benchmarks (`MELEE_FRAME_TIMES`' cpu column).
//!
//! - Linux / other unix: `clock_gettime(CLOCK_THREAD_CPUTIME_ID)` (ns, exact).
//! - Windows x86_64: `QueryThreadCycleTime` (the TSC cycles the thread ran), turned into ns with the TSC rate measured
//!   against the wall clock since the [`ThreadCpu`] was made. `GetThreadTimes` is not used: it advances only at the
//!   scheduler's clock interrupt (15.6 ms by default), so a 3 ms tick reads 0 or 15.6 ms.
//! - Anything else: `None`.
//!
//! Measurement only: nothing here touches the sim.
use std::time::Instant;

/// A thread-CPU clock. Read it on the thread you measure.
pub struct ThreadCpu {
    #[allow(dead_code)]
    t0: Instant,
    #[allow(dead_code)]
    tsc0: u64,
}

impl Default for ThreadCpu {
    fn default() -> Self {
        Self::new()
    }
}

impl ThreadCpu {
    pub fn new() -> Self {
        ThreadCpu { t0: Instant::now(), tsc0: imp::tsc() }
    }

    /// The calling thread's CPU time so far, ns (cumulative; take differences).
    pub fn now_ns(&self) -> Option<u64> {
        imp::thread_ns(self)
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    #[repr(C)]
    struct Ts {
        s: i64,
        ns: i64,
    }
    extern "C" {
        fn clock_gettime(id: i32, t: *mut Ts) -> i32;
    }
    pub fn tsc() -> u64 {
        0
    }
    pub fn thread_ns(_c: &super::ThreadCpu) -> Option<u64> {
        let mut t = Ts { s: 0, ns: 0 };
        // SAFETY: valid out pointer; 3 = CLOCK_THREAD_CPUTIME_ID
        if unsafe { clock_gettime(3, &mut t) } != 0 {
            return None;
        }
        Some(t.s as u64 * 1_000_000_000 + t.ns as u64)
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod imp {
    use core::ffi::c_void;
    extern "system" {
        fn QueryThreadCycleTime(h: *mut c_void, c: *mut u64) -> i32;
    }
    pub fn tsc() -> u64 {
        // SAFETY: rdtsc has no preconditions on x86_64
        unsafe { core::arch::x86_64::_rdtsc() }
    }
    pub fn thread_ns(c: &super::ThreadCpu) -> Option<u64> {
        let mut cyc = 0u64;
        // SAFETY: the current-thread pseudo handle (-2) and a valid out pointer
        if unsafe { QueryThreadCycleTime(-2isize as *mut c_void, &mut cyc) } == 0 {
            return None;
        }
        let wall = c.t0.elapsed().as_secs_f64();
        if wall < 0.05 {
            return None; // the TSC rate is not known yet
        }
        let hz = tsc().wrapping_sub(c.tsc0) as f64 / wall;
        (hz > 0.0).then(|| (cyc as f64 * 1e9 / hz) as u64)
    }
}

#[cfg(not(any(all(unix, not(target_os = "macos")), all(windows, target_arch = "x86_64"))))]
mod imp {
    pub fn tsc() -> u64 {
        0
    }
    pub fn thread_ns(_c: &super::ThreadCpu) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn advances_with_work() {
        let c = super::ThreadCpu::new();
        std::thread::sleep(std::time::Duration::from_millis(60));
        let Some(a) = c.now_ns() else { return };
        let mut x = 0u64;
        for i in 0..20_000_000u64 {
            x = x.wrapping_add(i * i);
        }
        std::hint::black_box(x);
        let b = c.now_ns().unwrap();
        assert!(b > a);
    }
}
