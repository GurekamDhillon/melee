//! NaN trap census (notes/nan.md; linux x86_64 only): with `MELEE_NAN_TRAP=<file>`, `melee_core::nanwatch` unmasks the
//! SSE invalid-operation exception during each sim tick. The SIGFPE handler here counts the faulting instruction
//! address, masks the exception in the interrupted context and sets the trap flag; after that one instruction has run
//! (with x86's masked result) the SIGTRAP handler unmasks it again. So every invalid operation of the run is counted
//! where it happens and the run goes on unchanged. [`dump`] writes "<offset in the exe> <count>" lines for addr2line.
//! Diagnosis only: never on in a normal run.

const N: usize = 4096;
static mut RIPS: [u64; N] = [0; N];
static mut COUNTS: [u64; N] = [0; N];
static mut LOST: u64 = 0;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod imp {
    use super::*;
    const IM: u32 = 1 << 7;
    const IE: u32 = 1 << 0;
    const TF: i64 = 0x100;

    unsafe fn ctx(c: *mut libc::c_void) -> &'static mut libc::ucontext_t {
        unsafe { &mut *(c as *mut libc::ucontext_t) }
    }

    extern "C" fn on_fpe(_: libc::c_int, _: *mut libc::siginfo_t, c: *mut libc::c_void) {
        unsafe {
            let uc = ctx(c);
            let rip = uc.uc_mcontext.gregs[libc::REG_RIP as usize] as u64;
            let mut h = (rip.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 52) as usize;
            let mut done = false;
            for _ in 0..N {
                let i = h & (N - 1);
                if RIPS[i] == rip || RIPS[i] == 0 {
                    RIPS[i] = rip;
                    COUNTS[i] += 1;
                    done = true;
                    break;
                }
                h += 1;
            }
            if !done {
                LOST += 1;
            }
            let fp = uc.uc_mcontext.fpregs;
            (*fp).mxcsr = ((*fp).mxcsr | IM) & !IE;
            uc.uc_mcontext.gregs[libc::REG_EFL as usize] |= TF;
        }
    }

    extern "C" fn on_trap(_: libc::c_int, _: *mut libc::siginfo_t, c: *mut libc::c_void) {
        unsafe {
            let uc = ctx(c);
            uc.uc_mcontext.gregs[libc::REG_EFL as usize] &= !TF;
            let fp = uc.uc_mcontext.fpregs;
            (*fp).mxcsr = ((*fp).mxcsr & !IM) & !IE;
        }
    }

    pub fn install() {
        unsafe {
            for (sig, f) in [(libc::SIGFPE, on_fpe as usize), (libc::SIGTRAP, on_trap as usize)] {
                let mut sa: libc::sigaction = core::mem::zeroed();
                sa.sa_sigaction = f;
                sa.sa_flags = libc::SA_SIGINFO;
                libc::sigemptyset(&mut sa.sa_mask);
                libc::sigaction(sig, &sa, core::ptr::null_mut());
            }
        }
    }

    /// The exe's load address (its first mapping in /proc/self/maps).
    pub fn base() -> u64 {
        let exe = std::fs::read_link("/proc/self/exe").ok().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
        for l in maps.lines() {
            if l.ends_with(&exe) {
                if let Some(a) = l.split('-').next() {
                    return u64::from_str_radix(a, 16).unwrap_or(0);
                }
            }
        }
        0
    }
}

fn path() -> Option<std::ffi::OsString> {
    std::env::var_os("MELEE_NAN_TRAP").filter(|v| !v.is_empty() && v != "0" && v != "1")
}

/// Install the handlers when `MELEE_NAN_TRAP=<file>` is set (the caller also needs `MELEE_NAN_WATCH`, which arms the
/// ticks).
pub fn install() {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if path().is_some() {
        imp::install();
        extern "C" fn at_exit() {
            dump();
        }
        unsafe { libc::atexit(at_exit) };
    }
}

/// Write the census to the `MELEE_NAN_TRAP` file (also at process exit).
pub fn dump() {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if let Some(p) = path() {
        let b = imp::base();
        let mut s = String::new();
        unsafe {
            for i in 0..N {
                if RIPS[i] != 0 {
                    s.push_str(&format!("{:x} {}\n", RIPS[i] - b, COUNTS[i]));
                }
            }
            if LOST != 0 {
                s.push_str(&format!("lost {LOST}\n"));
            }
        }
        let _ = std::fs::write(p, s);
    }
}
