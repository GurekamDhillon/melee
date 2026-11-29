//! Port of src/melee/lb/lbcommand.c (the ten animation-command handlers shared by fighters, items
//! and effects, and `Command_Execute`'s dispatch table). Verified against the C (whole TU) by
//! tests/tu_lbcommand.rs (`python rust/melee_runtime/gen/mtu/run_tu.py lbcommand`).
//!
//! `NEXT_CMD` steps `cmd->u` by one `CmdUnion` (4 bytes natively, like the stream's words in the raw
//! archive image; the jump targets of Command_05/07 are 32-bit guest addresses stored big-endian). The loop counter that `Command_03` parks in an `event_return` slot is a 32-bit
//! value on the console (`(union CmdUnion*) value`); the slots are 32-bit words as on the console (see `er`), so
//! `Command_04` decrements the word the C's `((u32*) info)[loop_count + 3] -= 1` names.
#![allow(non_snake_case, non_upper_case_globals, unused_unsafe, static_mut_refs)]

use melee_types::*;

// BEGIN GENERATED EXT (rust/melee_runtime/gen/mtu/gen_tu.py; the callees of the C TU)
pub mod ext {
    #![allow(non_upper_case_globals, non_snake_case, unused_imports, dead_code)]
    use super::*;
    use core::ffi::c_void;
    macro_rules! ext_fns {
        ($(fn $name:ident($($a:ident: $t:ty),*) $(-> $r:ty)?;)*) => {
            pub mod hook {
                use super::*;
                $( pub static mut $name: Option<fn($($t),*) $(-> $r)?> = None; )*
            }
            $( pub fn $name($($a: $t),*) $(-> $r)? {
                match unsafe { hook::$name } {
                    Some(f) => f($($a),*),
                    None => melee_core::unported!(concat!("TODO: ", stringify!($name), " is not ported")),
                }
            } )*
        };
    }
    ext_fns! {
    fn lbBgFlash_80021C48(a0: u32, a1: u32);
    }
    /// Functions of other TUs whose address this TU stores (callbacks): C-ABI shims over the hooks.
    pub mod cb {
        use super::*;
    }
    // Data defined in other TUs (the tests set them).
}
// END GENERATED EXT

const F32_MAX: f32 = 3.4028235e38;

/// `info->event_return[i]`, the loop / subroutine stack, as the console lays it out: 4-byte slots from
/// `event_return` (GC +0x10 + 4i). The C array is declared with a made-up size of 3 but the scripts nest deeper; on
/// the GameCube the slots run on over `loop_count_dup` / `unk_x18` (5 slots inside the 0x24-byte record) and then into
/// the owner's next field (a ColorOverlay's x24 / x28_colanim, the fighter's x408 overlay after x3E4_fighterCmdScript).
/// A slot holds a 32-bit value: a script cursor (see [`slot_of`]) or a loop count. Natively the slots used to be
/// pointer-wide (8 bytes at +0x18 + 8i): slot 3 already filled the record, slot 4 landed in the owner's next field,
/// and a ColorOverlay's slot 5 was its x28_colanim (retail reaches that only at slot 6; notes/referee.md 10.6, the
/// Fighter_procAnim Fighter+0x428 check). As u32 slots, a native record holds 8 (CommandInfo) or 10 (ColorOverlay,
/// before x28_colanim), at least the console's 5 / 6, and GameCube slot i is native word i from `event_return`.
#[inline(always)]
unsafe fn er(info: *mut CommandInfo, i: usize) -> *mut u32 {
    ((&raw mut (*info).event_return) as *mut u32).add(i)
}

/// Handles of the script cursors that have no 32-bit address (an m-ex / Akaneia stream outside the raw archive
/// images: 23 hero replays hit the old `p >> 32 == 0` assert). Open addressing on the cursor's address; a cursor's
/// handle is its position + 1, so handles are 1..=0xFFFF, below the 64 KiB that no mapping can occupy (Linux
/// mmap_min_addr, the Windows null region), and a slot value tells a handle from a raw cursor by range alone.
///
/// Deterministic: an insert first probes for the address itself, so one address has one handle for as long as its
/// entry lives, and the same inserts in the same order (a resim after a rollback load) land in the same positions.
/// Append-only and lock-free (an entry is set once, by compare-exchange from 0): a rollback that rewinds a slot to an
/// older handle finds it, and a rollback load that also rewinds this static (a writable static: snapshot.rs restores
/// those) drops only entries made after the snapshot, which no restored slot holds. Plain words, no heap
/// (rbstatics_lint). NHV1 reads no slot.
///
/// Bound: 0xFFFF distinct high cursor addresses per process (each is the word after a SetLoop or a Subroutine
/// address word in a high stream, so a stream of n words contributes at most n). At the limit a new cursor gets the
/// sentinel 0, which reads back as a null cursor: the script ends there, as after retail's Command_00 (Reset). That is
/// logged once and never panics (the handlers are `extern "C"`: a panic aborts the process).
static HIGH_CURSORS: [core::sync::atomic::AtomicUsize; HIGH_CAP] = [const { core::sync::atomic::AtomicUsize::new(0) }; HIGH_CAP];
const HIGH_CAP: usize = 0xFFFF;
/// Entries in [`HIGH_CURSORS`] (for the log lines only).
static HIGH_USED: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HIGH_FULL_SAID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The handle of high cursor `p` (above 4 GiB), interned on first use; 0 (a null cursor) when the table is full.
#[cold]
#[inline(never)]
fn high_handle(p: usize) -> u32 {
    use core::sync::atomic::Ordering;
    // Fibonacci hash of the word address (cursors are 4-byte aligned)
    let mut k = ((p >> 2).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) % HIGH_CAP;
    for _ in 0..HIGH_CAP {
        match HIGH_CURSORS[k].compare_exchange(0, p, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => {
                let n = HIGH_USED.fetch_add(1, Ordering::Relaxed) + 1;
                // stderr only, at 1 and every power of two from 256 (at most 9 lines a process)
                if n == 1 || (n.is_power_of_two() && n >= 256) {
                    eprintln!("lbcommand: {n} script cursor(s) above 4 GiB kept as handles (of {HIGH_CAP})");
                }
                return k as u32 + 1;
            }
            Err(q) if q == p => return k as u32 + 1,
            Err(_) => k = if k + 1 == HIGH_CAP { 0 } else { k + 1 },
        }
    }
    if !HIGH_FULL_SAID.swap(true, Ordering::Relaxed) {
        eprintln!("lbcommand: all {HIGH_CAP} handles for script cursors above 4 GiB are used; a loop / return to {p:#x} ends its script");
    }
    0
}

/// A script cursor as a slot value: a cursor below 4 GiB is its own 32-bit address (the raw archive images: the
/// guest's value too, which the live referee's raw identity mapping relies on, and what Command_05/07's 32-bit jump
/// targets name); any other cursor is a [`HIGH_CURSORS`] handle.
#[doc(hidden)]
#[inline(always)]
pub fn slot_of(p: *mut CmdUnion) -> u32 {
    let a = p as usize;
    if a >> 32 == 0 { a as u32 } else { high_handle(a) }
}

/// The script cursor slot value `v` names (the inverse of [`slot_of`]).
#[doc(hidden)]
#[inline(always)]
pub fn cursor_of(v: u32) -> *mut CmdUnion {
    if v != 0 && (v as usize) <= HIGH_CAP {
        HIGH_CURSORS[v as usize - 1].load(core::sync::atomic::Ordering::Acquire) as *mut CmdUnion
    } else {
        v as usize as *mut CmdUnion
    }
}

#[inline(always)]
unsafe fn next_cmd(info: *mut CommandInfo) {
    (*info).anon_8.u = (*info).anon_8.u.add(1);
}

/// Reset
#[inline(never)]
pub unsafe extern "C" fn Command_00(info: *mut CommandInfo) {
    core::hint::black_box(0xC8BEC9D8u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("Command_00");
    melee_core::referee_native!(Command_00, [R(info, "CommandInfo")], v, Command_00(info)); // referee: entry hook (gen_entry_hooks.py)
    (*info).anon_8.u = core::ptr::null_mut();
}

/// SynchronousTimer
#[inline(never)]
pub unsafe extern "C" fn Command_01(info: *mut CommandInfo) {
    core::hint::black_box(0xC9BECB6Bu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("Command_01");
    melee_core::referee_native!(Command_01, [R(info, "CommandInfo")], v, Command_01(info)); // referee: entry hook (gen_entry_hooks.py)
    (*info).timer += (*(*info).anon_8.u).Command_00.value() as f32;
    next_cmd(info);
}

/// AsynchronousTimer
#[inline(never)]
pub unsafe extern "C" fn Command_02(info: *mut CommandInfo) {
    core::hint::black_box(0xCABECCFEu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("Command_02");
    melee_core::referee_native!(Command_02, [R(info, "CommandInfo")], v, Command_02(info)); // referee: entry hook (gen_entry_hooks.py)
    (*info).timer = (*(*info).anon_8.u).Command_02.value() as f32 - (*info).frame_count;
    next_cmd(info);
}

/// SetLoop
#[inline(never)]
pub unsafe extern "C" fn Command_03(info: *mut CommandInfo) {
    core::hint::black_box(0xCBBECE91u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("Command_03");
    melee_core::referee_native!(Command_03, [R(info, "CommandInfo")], v, Command_03(info)); // referee: entry hook (gen_entry_hooks.py)
    let i = &mut *info;
    let lc = i.loop_count as usize;
    *er(info, lc) = slot_of(i.anon_8.u.add(1));
    *er(info, lc + 1) = (*i.anon_8.u).Command_03.value() as u32;
    i.loop_count += 2;
    next_cmd(info);
}

/// Execute Loop
#[inline(never)]
pub unsafe extern "C" fn Command_04(info: *mut CommandInfo) {
    core::hint::black_box(0xCCBED024u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("Command_04");
    melee_core::referee_native!(Command_04, [R(info, "CommandInfo")], v, Command_04(info)); // referee: entry hook (gen_entry_hooks.py)
    let i = &mut *info;
    let lc = i.loop_count as usize;
    let slot = er(info, lc - 1);
    *slot = (*slot).wrapping_sub(1);
    if *slot as i32 != 0 {
        i.anon_8.u = cursor_of(*er(info, lc - 2));
        return;
    }
    next_cmd(info);
    (*info).loop_count = (*info).loop_count.wrapping_sub(2);
}

/// Subroutine
#[inline(never)]
pub unsafe extern "C" fn Command_05(info: *mut CommandInfo) {
    core::hint::black_box(0xCDBED1B7u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("Command_05");
    melee_core::referee_native!(Command_05, [R(info, "CommandInfo")], v, Command_05(info)); // referee: entry hook (gen_entry_hooks.py)
    next_cmd(info);
    let i = &mut *info;
    let lc = i.loop_count as usize;
    *er(info, lc) = slot_of(i.anon_8.u.add(1));
    i.loop_count += 1;
    i.anon_8.u = u32::from_be((*i.anon_8.u).Command_05.ptr) as usize as *mut CmdUnion; // a 32-bit guest address stored big-endian in the raw stream
}

/// Return
#[inline(never)]
pub unsafe extern "C" fn Command_06(info: *mut CommandInfo) {
    core::hint::black_box(0xCEBED34Au32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("Command_06");
    melee_core::referee_native!(Command_06, [R(info, "CommandInfo")], v, Command_06(info)); // referee: entry hook (gen_entry_hooks.py)
    let i = &mut *info;
    i.loop_count = i.loop_count.wrapping_sub(1);
    i.anon_8.u = cursor_of(*er(info, i.loop_count as usize));
}

/// Goto
#[inline(never)]
pub unsafe extern "C" fn Command_07(info: *mut CommandInfo) {
    core::hint::black_box(0xCFBED4DDu32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("Command_07");
    melee_core::referee_native!(Command_07, [R(info, "CommandInfo")], v, Command_07(info)); // referee: entry hook (gen_entry_hooks.py)
    next_cmd(info);
    (*info).anon_8.u = u32::from_be((*(*info).anon_8.u).Command_07.ptr) as usize as *mut CmdUnion;
}

/// SetTimerAnimation
#[inline(never)]
pub unsafe extern "C" fn Command_08(info: *mut CommandInfo) {
    core::hint::black_box(0xC0BEBD40u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("Command_08");
    melee_core::referee_native!(Command_08, [R(info, "CommandInfo")], v, Command_08(info)); // referee: entry hook (gen_entry_hooks.py)
    next_cmd(info);
    (*info).timer = F32_MAX;
}

#[inline(never)]
pub unsafe extern "C" fn Command_09(info: *mut CommandInfo) {
    core::hint::black_box(0xC1BEBED3u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("Command_09");
    melee_core::referee_native!(Command_09, [R(info, "CommandInfo")], v, Command_09(info)); // referee: entry hook (gen_entry_hooks.py)
    let w = &(*(*info).anon_8.u).Command_09;
    ext::lbBgFlash_80021C48(w.param_1(), w.param_2());
    next_cmd(info);
}

pub static lbCommand_803B9840: [Option<unsafe extern "C" fn(*mut CommandInfo)>; 16] = [
    Some(Command_00),
    Some(Command_01),
    Some(Command_02),
    Some(Command_03),
    Some(Command_04),
    Some(Command_05),
    Some(Command_06),
    Some(Command_07),
    Some(Command_08),
    Some(Command_09),
    None,
    None,
    None,
    None,
    None,
    None,
];

#[inline(never)]
pub unsafe extern "C" fn Command_Execute(info: *mut CommandInfo, command: u32) -> bool {
    core::hint::black_box(0x15F27BE7u32); // fn identity (tools/rust-port/fn_identity.py)
    melee_core::ct!("Command_Execute");
    melee_core::referee_native!(Command_Execute, [R(info, "CommandInfo"), I(command)], i, Command_Execute(info, command)); // referee: entry hook (gen_entry_hooks.py)
    if command < 10 {
        (lbCommand_803B9840[command as usize].unwrap())(info);
        return true;
    }
    false
}
