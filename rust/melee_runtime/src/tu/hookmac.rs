#![allow(unused_macros, unused_imports)]
//! The hook macros of the `ext` modules (callees outside the ported TU). One line per hook, so
//! gen/oracle/oracle.py can read the signatures: `hook!(STATIC, c_name, (a: T, ..) -> R);` is a
//! TODO stub (an unset hook panics), `hook_or!(STATIC, c_name, (a: T, ..) -> R, port);` runs the
//! native port `port` when unset. The oracle installs a logging closure into every hook.

macro_rules! hook {
    ($hook:ident, $name:ident, ($($a:ident: $t:ty),*) $(-> $r:ty)?) => {
        pub static mut $hook: Option<fn($($t),*) $(-> $r)?> = None;
        #[allow(non_snake_case)]
        pub fn $name($($a: $t),*) $(-> $r)? {
            match unsafe { $hook } {
                Some(f) => f($($a),*),
                None => melee_core::unported!(concat!("TODO: ", stringify!($name), " is not ported")),
            }
        }
    };
}

macro_rules! hook_or {
    ($hook:ident, $name:ident, ($($a:ident: $t:ty),*) $(-> $r:ty)?, $port:expr) => {
        pub static mut $hook: Option<fn($($t),*) $(-> $r)?> = None;
        #[allow(non_snake_case)]
        pub fn $name($($a: $t),*) $(-> $r)? {
            match unsafe { $hook } {
                Some(f) => f($($a),*),
                None => $port($($a),*),
            }
        }
    };
}

pub(crate) use hook;
pub(crate) use hook_or;

/// Fallback arm of the `ext_fns!` / `todo_fns!` macros: with an `= expr` clause the unset hook runs
/// that expression (a call to the native port), without one it panics as before.
macro_rules! fallback {
    // No String unless it panics or MELEE_LOG_STUBS logs it: a render-stub answer is taken per call on the drawn path
    // (env_cache_mode: one per envelope PObj, 157 a fight tick; efficiency.md section 8 row 4).
    ($n:expr) => {{
        if melee_core::ct::render_stub() {
            melee_core::ct::log_stub_with(|| format!("TODO: {} is not ported", $n));
            #[allow(unreachable_code)]
            return unsafe { core::mem::zeroed() };
        }
        panic!("TODO: {} is not ported", $n)
    }};
    ($n:expr, $def:expr) => {{
        #[allow(unused_unsafe)]
        let r = unsafe { $def };
        r
    }};
}
pub(crate) use fallback;
