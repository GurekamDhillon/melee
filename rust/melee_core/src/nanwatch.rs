//! NaN watch (notes/nan.md): the x86 MXCSR invalid-operation flag around a sim tick.
//!
//! Every operation that makes a NaN out of non-NaN operands (0/0, inf/inf, inf-inf, 0*inf, the square root of a
//! negative) is an IEEE invalid operation, and SSE sets MXCSR.IE for it. Those are exactly the ops whose result differs
//! between x86 (default NaN FFC00000) and Gekko (7FC00000). A float->int conversion of a NaN or an out-of-range value
//! (cvttss2si, under `as` and `ppc::fctiwz`) sets it too. A NaN operand that only propagates does not.
//!
//! - `MELEE_NAN_WATCH=<file>`: `slpcheck` / `golden` clear IE before each tick and append "<frame>" to the file when the
//!   tick set it. Read-only: nothing in the sim changes.
//! - `MELEE_NAN_TRAP=1`: also unmask the invalid exception (MXCSR.IM) during the tick, so the first such op raises
//!   SIGFPE at the producing instruction (run under gdb for the backtrace). `MELEE_NAN_TRAP=<file>`: the same, with
//!   `melee_engine::nantrap`'s handlers counting every such instruction and the run going on (a census). Diagnosis only.
//!
//! Other targets: every function is a no-op and `take` returns false.

use std::sync::OnceLock;

const IE: u32 = 1 << 0;
const IM: u32 = 1 << 7;

/// The watch file of `MELEE_NAN_WATCH`, opened on first use.
pub fn file() -> Option<&'static std::sync::Mutex<std::fs::File>> {
    static F: OnceLock<Option<std::sync::Mutex<std::fs::File>>> = OnceLock::new();
    F.get_or_init(|| {
        let p = std::env::var_os("MELEE_NAN_WATCH")?;
        std::fs::OpenOptions::new().create(true).append(true).open(p).ok().map(std::sync::Mutex::new)
    })
    .as_ref()
}

fn trap() -> bool {
    static T: OnceLock<bool> = OnceLock::new();
    *T.get_or_init(|| std::env::var_os("MELEE_NAN_TRAP").is_some_and(|v| v != "0"))
}

#[cfg(target_arch = "x86_64")]
fn csr() -> u32 {
    let mut v: u32 = 0;
    unsafe { core::arch::asm!("stmxcsr [{}]", in(reg) &mut v, options(nostack)) };
    v
}
#[cfg(target_arch = "x86_64")]
fn set_csr(v: u32) {
    unsafe { core::arch::asm!("ldmxcsr [{}]", in(reg) &v, options(nostack)) };
}

/// Before a tick: clear the sticky IE flag (and unmask the exception under `MELEE_NAN_TRAP`).
pub fn arm() {
    #[cfg(target_arch = "x86_64")]
    if file().is_some() {
        let v = csr() & !IE;
        set_csr(if trap() { v & !IM } else { v });
    }
}

/// After a tick: whether an invalid operation happened since [`arm`] (the exception masked again).
pub fn take() -> bool {
    #[cfg(target_arch = "x86_64")]
    if file().is_some() {
        let v = csr();
        set_csr((v | IM) & !IE);
        return v & IE != 0;
    }
    false
}

/// [`take`], and append `frame` to the watch file when it fired.
pub fn end_tick(frame: i32) {
    if take() {
        if let Some(f) = file() {
            use std::io::Write;
            let _ = writeln!(f.lock().unwrap(), "{frame}");
        }
    }
}
