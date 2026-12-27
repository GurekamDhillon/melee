//! Debug environment switches read once per process (notes/efficiency.md, "tickcost1").
//!
//! `std::env::var_os` takes the process-wide env lock and walks the environment on every call. The debug switches
//! (`MELEE_DBG_CPU` in `ftCo_800B24B8` and its CPU-AI neighbours, `MELEE_NH_DUMP` in `RB_NeutralHash`,
//! `MELEE_SLIPPI_CODES` in `Slippi_Codes`, `MELEE_ENGINE_LOG` in the DVD seam, ...) were read that way inside the
//! fight tick, about 25 times per tick in cpu_fox_falco_dl (1.85% of the tick). Each call site now reads its
//! variable once and keeps the answer in a static.
//!
//! Only for variables nothing sets in-process after start-up (the launcher shim sets its variables before the game
//! starts, `launcher_compat::prepare`). The value is a plain integer: no heap, so a rollback load that rewinds the
//! static (the snapshot covers the executable's writable statics) only returns it to "not read yet", and the next
//! call reads the same value again.

use core::sync::atomic::{AtomicI64, Ordering::Relaxed};

const UNREAD: i64 = i64::MIN;

/// A value computed from the environment on first use (`env_once!`).
pub struct Once(AtomicI64);

impl Once {
    pub const fn new() -> Self {
        Once(AtomicI64::new(UNREAD))
    }
    /// The cached value, computing it with `f` on first use. `f` must not return `i64::MIN`.
    #[inline]
    pub fn get(&self, f: impl FnOnce() -> i64) -> i64 {
        match self.0.load(Relaxed) {
            UNREAD => self.init(f),
            v => v,
        }
    }
    #[cold]
    #[inline(never)]
    fn init(&self, f: impl FnOnce() -> i64) -> i64 {
        let v = f();
        debug_assert_ne!(v, UNREAD);
        self.0.store(v, Relaxed);
        v
    }
}

impl Default for Once {
    fn default() -> Self {
        Self::new()
    }
}

/// `std::env::var_os(NAME).is_some()`, read once per call site.
#[macro_export]
macro_rules! env_flag {
    ($name:literal) => {{
        static V: $crate::dbgenv::Once = $crate::dbgenv::Once::new();
        V.get(|| ::std::env::var_os($name).is_some() as i64) != 0
    }};
}

/// An integer computed from the environment once per call site: `env_once!(|| expr)` (the closure returns `i64`).
#[macro_export]
macro_rules! env_once {
    ($f:expr) => {{
        static V: $crate::dbgenv::Once = $crate::dbgenv::Once::new();
        V.get($f)
    }};
}

/// `NAME=<i32>`: `Some(n)` when set to an integer (`str::parse::<i32>`, as the call sites did), read once per call site.
#[macro_export]
macro_rules! env_i32 {
    ($name:literal) => {{
        static V: $crate::dbgenv::Once = $crate::dbgenv::Once::new();
        let v = V.get(|| ::std::env::var($name).ok().and_then(|s| s.parse::<i32>().ok()).map_or(i64::MIN + 1, |n| n as i64));
        if v == i64::MIN + 1 { None } else { Some(v as i32) }
    }};
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_once() {
        std::env::set_var("MELEE_DBGENV_TEST_FLAG", "1");
        let f = || crate::env_flag!("MELEE_DBGENV_TEST_FLAG");
        assert!(f());
        std::env::remove_var("MELEE_DBGENV_TEST_FLAG");
        assert!(f(), "the first answer is kept");
        std::env::set_var("MELEE_DBGENV_TEST_INT", "7");
        assert_eq!(crate::env_i32!("MELEE_DBGENV_TEST_INT"), Some(7));
        assert_eq!(crate::env_i32!("MELEE_DBGENV_TEST_UNSET"), None);
        assert_eq!(crate::env_once!(|| 41 + 1), 42);
    }
}

/// MELEE_SPEED=2..8, for tests: the game's clock and a simulated lag run that many times as fast (in real time a match mostly
/// waits). Both sides of a match need the same.
pub fn speed() -> u32 {
    crate::env_once!(|| std::env::var("MELEE_SPEED").ok().and_then(|v| v.parse().ok()).filter(|n| (1..=8).contains(n)).unwrap_or(1)) as u32
}
