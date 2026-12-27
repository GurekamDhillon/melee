//! Calls from a ported TU into TUs that are not ported yet.
//!
//! Each such callee is declared in the TU file's `mod ext` with [`ext_fns!`], under exactly the
//! C function's name. Until the callee's TU is ported (and the declaration is replaced by a
//! `pub use` of the real function) a call goes through [`EXT_HOOK`]: unset, it panics with the
//! callee's name (the TODO stub); the TU state oracles (`tests/tu_*.rs`) install a mock there
//! that records the call and returns values from a seeded stream, the same stream the C oracle's
//! mock of that function draws from.
#![allow(static_mut_refs)]

/// Dispatcher installed by tests: callee name, raw arguments (integers sign-extended, floats as
/// their bit patterns, pointers as addresses) -> raw return value.
pub type ExtHook = unsafe fn(&'static str, &[u64]) -> u64;

pub static mut EXT_HOOK: Option<ExtHook> = None;

/// Answer for a callee that has no port and no default: the engine installs the "feature off" answers of its host
/// seams here (`melee_engine::seams_gen::ext_fallback`); unset, the call panics with the callee's name.
pub static mut EXT_FALLBACK: Option<ExtHook> = None;

/// A scalar that crosses the hook as a `u64`.
pub trait Val: Copy {
    fn to_u64(self) -> u64;
    fn from_u64(v: u64) -> Self;
}

macro_rules! val_int {
    ($($t:ty => $w:ty),*) => {$(
        impl Val for $t {
            #[inline] fn to_u64(self) -> u64 { self as $w as u64 }
            #[inline] fn from_u64(v: u64) -> Self { v as $t }
        }
    )*};
}
val_int!(i8 => i64, i16 => i64, i32 => i64, i64 => i64, isize => i64,
         u8 => u64, u16 => u64, u32 => u64, u64 => u64, usize => u64);

impl Val for bool {
    #[inline] fn to_u64(self) -> u64 { self as u64 }
    #[inline] fn from_u64(v: u64) -> Self { v != 0 }
}
impl Val for f32 {
    #[inline] fn to_u64(self) -> u64 { self.to_bits() as u64 }
    #[inline] fn from_u64(v: u64) -> Self { f32::from_bits(v as u32) }
}
impl Val for f64 {
    #[inline] fn to_u64(self) -> u64 { self.to_bits() }
    #[inline] fn from_u64(v: u64) -> Self { f64::from_bits(v) }
}
impl<T> Val for *mut T {
    #[inline] fn to_u64(self) -> u64 { self as usize as u64 }
    #[inline] fn from_u64(v: u64) -> Self { v as usize as *mut T }
}
impl<T> Val for *const T {
    #[inline] fn to_u64(self) -> u64 { self as usize as u64 }
    #[inline] fn from_u64(v: u64) -> Self { v as usize as *const T }
}
macro_rules! val_fnptr {
    ($(($($A:ident),*)),*) => {$(
        impl<$($A,)* R> Val for Option<unsafe extern "C" fn($($A),*) -> R> {
            #[inline] fn to_u64(self) -> u64 { self.map_or(0, |f| f as usize as u64) }
            #[inline] fn from_u64(v: u64) -> Self { if v == 0 { None } else { Some(unsafe { core::mem::transmute(v as usize) }) } }
        }
        // a bare callback (ext_dflt's by-name arm passes one): its address; a NULL word cannot be one
        impl<$($A,)* R> Val for unsafe extern "C" fn($($A),*) -> R {
            #[inline] fn to_u64(self) -> u64 { self as usize as u64 }
            #[inline] fn from_u64(v: u64) -> Self { assert!(v != 0); unsafe { core::mem::transmute(v as usize) } }
        }
    )*};
}
val_fnptr!((), (A0), (A0, A1), (A0, A1, A2), (A0, A1, A2, A3), (A0, A1, A2, A3, A4), (A0, A1, A2, A3, A4, A5));

/// Declare stubs for callees in TUs that are not ported yet.
///
/// ```ignore
/// ext_fns! {
///     fn pl_80039450(a0: i32);                       // TODO: panics until the callee's TU is ported
///     fn gm_GetCurrentGameMode() -> u8;
///     fn fn_8017AD04(a0: i32, a1: i32) -> i32 = crate::gm::fn_8017AD04;   // ported elsewhere: called
/// }
/// ```
/// Under a test hook ([`EXT_HOOK`]) every stub goes to the hook, ported or not, so the state
/// oracles can mock the callee exactly as the C oracle does.
/// MSL `memzero(void*, ssize_t)`: the real behaviour, used by ext stubs when no hook is installed.
///
/// # Safety
/// `p` is valid for `n` bytes.
pub unsafe fn memzero(p: *mut core::ffi::c_void, n: i32) { unsafe { melee_runtime::tu::lb_00B0::memzero(p as _, n as _); } }

impl Val for () {
    #[inline] fn to_u64(self) -> u64 { 0 }
    #[inline] fn from_u64(_v: u64) -> Self {}
}

/// `()` when no return type is given.
#[doc(hidden)]
#[macro_export]
macro_rules! ext_rty {
    () => { () };
    ($r:ty) => { $r };
}

/// The call made when no hook is installed: the ported callee, or the TODO panic.
#[doc(hidden)]
#[macro_export]
macro_rules! ext_default {
    ([] ($($a:ident),*) $name:ident) => {
        melee_core::unported!(concat!("TODO ext: ", stringify!($name), " is in a TU that is not ported yet"))
    };
    ([$def:path] ($($a:ident),*) $name:ident) => {
        return $def($($a),*)
    };
}

/// The `None` arm of [`ext_fns!`]: the ported callee, else the engine's fallback, else the TODO panic.
#[doc(hidden)]
#[macro_export]
macro_rules! ext_none {
    ([] ($($a:ident),*) $name:ident [$($r:ty)?]) => {
        match $crate::tu::ext_hook::EXT_FALLBACK {
            Some(f) => <$crate::ext_rty!($($r)?) as $crate::tu::ext_hook::Val>::from_u64(
                f(stringify!($name), &[$($crate::tu::ext_hook::Val::to_u64($a)),*])),
            None => melee_core::unported!(concat!("TODO ext: ", stringify!($name), " is in a TU that is not ported yet")),
        }
    };
    ([$def:path] ($($a:ident),*) $name:ident [$($r:ty)?]) => {
        return $def($($a),*)
    };
}

/// Default arm of a local `ext_fns!`: the verified port (`= path`), or the TODO panic.
#[doc(hidden)]
#[macro_export]
macro_rules! ext_dflt {
    // menuguard: no verified port: the engine's by-name table (ext_hook::fallback), else the TODO stop
    ([] ($($a:ident),*) $name:ident) => {
        $crate::tu::ext_hook::Val::from_u64($crate::tu::ext_hook::fallback(stringify!($name), &[$($crate::tu::ext_hook::Val::to_u64($a)),*]))
    };
    ([$def:path] ($($a:ident),*) $name:ident) => {
        return $def($($a),*)
    };
}

#[macro_export]
macro_rules! ext_fns {
    () => {};
    // a callee whose address is taken as a C callback (`extern "C" fn` pointer)
    ($(#[$m:meta])* extern "C" fn $name:ident($($a:ident : $t:ty),* $(,)?) $(-> $r:ty)? $(= $def:path)? ; $($rest:tt)*) => {
        $(#[$m])*
        #[allow(non_snake_case, unused_variables, clippy::missing_safety_doc)]
        pub unsafe extern "C" fn $name($($a: $t),*) -> $crate::ext_rty!($($r)?) {
            match $crate::tu::ext_hook::EXT_HOOK {
                Some(h) => <$crate::ext_rty!($($r)?) as $crate::tu::ext_hook::Val>::from_u64(
                    h(stringify!($name), &[$($crate::tu::ext_hook::Val::to_u64($a)),*])),
                None => { $crate::ext_none!([$($def)?] ($($a),*) $name [$($r)?]) }
            }
        }
        $crate::ext_fns! { $($rest)* }
    };
    ($(#[$m:meta])* fn $name:ident($($a:ident : $t:ty),* $(,)?) $(-> $r:ty)? $(= $def:path)? ; $($rest:tt)*) => {
        $(#[$m])*
        #[allow(non_snake_case, unused_variables, clippy::missing_safety_doc)]
        pub unsafe fn $name($($a: $t),*) -> $crate::ext_rty!($($r)?) {
            match $crate::tu::ext_hook::EXT_HOOK {
                Some(h) => <$crate::ext_rty!($($r)?) as $crate::tu::ext_hook::Val>::from_u64(
                    h(stringify!($name), &[$($crate::tu::ext_hook::Val::to_u64($a)),*])),
                None => { $crate::ext_none!([$($def)?] ($($a),*) $name [$($r)?]) }
            }
        }
        $crate::ext_fns! { $($rest)* }
    };
}

/// Small records returned by value cross the hook as their bytes.
impl Val for melee_types::_GXColor {
    #[inline] fn to_u64(self) -> u64 { u32::from_le_bytes([self.r, self.g, self.b, self.a]) as u64 }
    #[inline] fn from_u64(v: u64) -> Self { let b = (v as u32).to_le_bytes(); melee_types::_GXColor { r: b[0], g: b[1], b: b[2], a: b[3] } }
}

/// The by-name fallback for a stub whose callee is not linked: [`EXT_FALLBACK`] (the engine's table of canonical
/// ports and host seams), else the TODO stop naming the callee.
pub fn fallback(name: &'static str, args: &[u64]) -> u64 {
    match unsafe { EXT_FALLBACK } {
        Some(f) => unsafe { f(name, args) },
        None => panic!("TODO: {name} is not ported"),
    }
}

/// An argument's words for [`fallback`]: one for a scalar, each element for a C `...` passed as a slice.
pub trait PushW {
    fn push_w(self, w: &mut std::vec::Vec<u64>);
}
impl<T: Val> PushW for T {
    #[inline] fn push_w(self, w: &mut std::vec::Vec<u64>) { w.push(self.to_u64()) }
}
impl PushW for &[usize] {
    #[inline] fn push_w(self, w: &mut std::vec::Vec<u64>) { w.extend(self.iter().map(|&x| x as u64)) }
}

/// Set by the engine's retail mode loop (`Engine::boot_modes`): the game's sound library (lbaudio_ax.c) is a host seam
/// there (its `main` init, `lbAudioAx_8002838C`, is not run; the sound is the audio driver's), so the menu TUs' direct
/// `lbAudioAx_*` adapters answer the seam's "off" value (zero) instead of entering the uninitialised library.
pub static mut AUDIO_LIB_OFF: bool = false;

/// `MELEE_LOG_STUBS=1`: the first call of each callee answered with a seam's zero (`engine: stub NAME -> 0x0 (audio)`).
pub fn log_off(name: &'static str) {
    use std::sync::Mutex;
    static SEEN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    if std::env::var_os("MELEE_LOG_STUBS").is_none_or(|v| v == "0") {
        return;
    }
    let mut seen = SEEN.lock().unwrap();
    if !seen.contains(&name) {
        seen.push(name);
        eprintln!("engine: stub {name} -> 0x0 (audio)");
    }
}

/// Reads [`AUDIO_LIB_OFF`].
#[inline]
pub fn audio_lib_off() -> bool {
    unsafe { AUDIO_LIB_OFF }
}

/// The sound bridge for the lbAudioAx calls of the string-hook TUs (the menus): set by the `melee` crate when its sound stack
/// (melee_audio's sim) runs; `None` keeps the library off (AUDIO_LIB_OFF) or the TU port.
pub static mut AUDIO_ROUTE: Option<fn(&str, &[u64]) -> Option<u64>> = None;

/// The stage select leaves with a stage (`melee_engine::swaps::new_match`).
pub static mut NEW_MATCH: Option<fn()> = None;

pub fn audio_route(name: &str, a: &[u64]) -> Option<u64> {
    unsafe { AUDIO_ROUTE }.and_then(|f| f(name, a))
}

/// A bridge result as an adapter's return type.
pub trait FromAudio {
    fn from_audio(v: u64) -> Self;
}
impl FromAudio for () {
    fn from_audio(_: u64) -> Self {}
}
impl FromAudio for i32 {
    fn from_audio(v: u64) -> Self { v as i32 }
}
impl FromAudio for u32 {
    fn from_audio(v: u64) -> Self { v as u32 }
}
impl FromAudio for u64 {
    fn from_audio(v: u64) -> Self { v }
}

/// menuguard: the C `lbArchive_LoadSections(archive, out0, name0, out1, ..., NULL)` of the variadic stubs: the state
/// oracle's recorder when one is installed, else the real port (melee_runtime lbarchive.rs), NULL-terminated.
pub unsafe fn archive_sections(archive: *mut melee_types::HSD_Archive, out0: *mut *mut core::ffi::c_void, rest: &[*const core::ffi::c_void]) {
    use crate::oracle::{arg, ext_call, K};
    if ext_call("lbArchive_LoadSections", &[arg(archive), arg(out0)], K::V).is_some() { return; }
    melee_runtime::tu::lbarchive::lbArchive_LoadSections(archive, &va_words(out0.cast(), rest));
}
/// As [`archive_sections`] for `lbArchive_LoadSymbols(file, out0, name0, ..., NULL)`.
pub unsafe fn archive_symbols(file: *const i8, out0: *mut core::ffi::c_void, rest: &[*const core::ffi::c_void]) -> *mut melee_types::HSD_Archive {
    use crate::oracle::{arg, ext_call, OVal, K};
    if let Some(v) = ext_call("lbArchive_LoadSymbols", &[arg(file), arg(out0)], K::P) { return <*mut melee_types::HSD_Archive as OVal>::from_bits(v); }
    melee_runtime::tu::lbarchive::lbArchive_LoadSymbols(file, &va_words(out0, rest))
}
/// As [`archive_sections`] for `lbArchive_800171CC(dst, file, out0, name0, ..., NULL)` (the script_game Va form).
pub unsafe fn archive_800171cc(dst: *mut *mut melee_types::HSD_Archive, file: *const i8, out0: *mut core::ffi::c_void, va: &[crate::oracle::Va]) -> i32 {
    if let Some(h) = EXT_HOOK { return h("lbArchive_800171CC", &[dst as usize as u64, file as usize as u64, out0 as usize as u64]) as i32; }
    let rest: std::vec::Vec<*const core::ffi::c_void> = va.iter().map(|x| match *x { crate::oracle::Va::P(p) => p, crate::oracle::Va::I32(i) => i as isize as *const _, crate::oracle::Va::I64(i) => i as isize as *const _, crate::oracle::Va::D(_) => core::ptr::null() }).collect();
    melee_runtime::tu::lbarchive::lbArchive_800171CC(dst, file, &va_words(out0, &rest)) as i32
}
fn va_words(first: *mut core::ffi::c_void, rest: &[*const core::ffi::c_void]) -> std::vec::Vec<*mut core::ffi::c_void> {
    let mut v = std::vec![first];
    v.extend(rest.iter().map(|p| *p as *mut core::ffi::c_void));
    if v.last().is_some_and(|p| !p.is_null()) { v.push(core::ptr::null_mut()); }
    v
}
