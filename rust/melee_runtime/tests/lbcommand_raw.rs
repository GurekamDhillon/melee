//! lbcommand.c over a raw command stream: 4-byte big-endian words in memory below 4 GiB (as the archive host lays
//! fighter / item / effect scripts out), jump targets as 32-bit guest addresses. `tu_lbcommand.rs` (the C oracle) walks
//! native 8-byte `CmdUnion` arrays and is ignored: the C build's pointer-bearing union cannot have the raw stream's layout.
#![cfg(any(windows, target_os = "linux"))]
use core::ffi::c_void;
use melee_runtime::tu::lbcommand::Command_Execute;
use melee_types::*;

#[cfg(windows)]
extern "system" {
    fn VirtualAlloc(addr: *mut c_void, size: usize, ty: u32, prot: u32) -> *mut c_void;
}
#[cfg(target_os = "linux")]
extern "C" {
    fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut c_void;
}

/// 4 KiB of read-write memory at or near `hint`, or null.
unsafe fn low_page(hint: usize) -> *mut c_void {
    #[cfg(windows)]
    return VirtualAlloc(hint as *mut c_void, 4096, 0x3000, 0x04);
    #[cfg(target_os = "linux")]
    {
        // PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS; the hint is kept when the range is free
        let p = mmap(hint as *mut c_void, 4096, 3, 0x22, -1, 0);
        if p as isize == -1 || p as usize >= 0x1_0000_0000 { core::ptr::null_mut() } else { p }
    }
}

/// A stream of `words.len()` words below 4 GiB; `words` may name positions of the stream itself through `Addr`.
enum W {
    Op(u32, u32),
    Addr(usize),
}

fn stream(words: &[W]) -> *mut CmdUnion {
    let mut hint = 0x8100_0000usize;
    let base = loop {
        let p = unsafe { low_page(hint) };
        if !p.is_null() {
            break p as *mut u32;
        }
        hint += 0x0100_0000;
        assert!(hint < 0xF000_0000, "no low memory");
    };
    fill(base, words)
}

/// The same stream in heap memory above 4 GiB (an m-ex / Akaneia script outside the raw archive images: the slots
/// keep its cursors as handles). `W::Addr` words still name the stream's own positions by their low 32 bits, so a
/// high stream holds no jump target (Command_05/07 take 32-bit guest addresses).
fn high_stream(words: &[W]) -> *mut CmdUnion {
    // leaked: a script outlives the test's CommandInfo, as an archive image does
    let mut v: std::vec::Vec<u32> = vec![0; words.len()];
    let mut base = v.as_mut_ptr();
    if (base as usize) >> 32 == 0 {
        // a heap below 4 GiB (rare on 64-bit hosts): a synthetic high page
        base = unsafe { high_page() };
    } else {
        core::mem::forget(v);
    }
    assert!((base as usize) >> 32 != 0, "no memory above 4 GiB");
    fill(base, words)
}

/// 4 KiB of read-write memory above 4 GiB.
unsafe fn high_page() -> *mut u32 {
    let mut hint = 0x7_0000_0000usize;
    loop {
        #[cfg(windows)]
        let p = VirtualAlloc(hint as *mut c_void, 4096, 0x3000, 0x04);
        #[cfg(target_os = "linux")]
        let p = {
            let p = mmap(hint as *mut c_void, 4096, 3, 0x22, -1, 0);
            if p as isize == -1 { core::ptr::null_mut() } else { p }
        };
        if !p.is_null() && (p as usize) >> 32 != 0 {
            return p as *mut u32;
        }
        hint += 0x1_0000_0000;
        assert!(hint < 0x7F_0000_0000, "no memory above 4 GiB");
    }
}

fn fill(base: *mut u32, words: &[W]) -> *mut CmdUnion {
    for (i, w) in words.iter().enumerate() {
        let v = match *w {
            W::Op(op, val) => (op << 26) | (val & 0x03FF_FFFF),
            W::Addr(k) => base as usize as u32 + 4 * k as u32,
        };
        unsafe { base.add(i).write(v.to_be()) };
    }
    base as *mut CmdUnion
}

fn info(u: *mut CmdUnion) -> CommandInfo {
    let mut i = CommandInfo::zeroed();
    i.anon_8.u = u;
    i
}

/// The opcode of the word `u` points at (the top six bits of the big-endian word).
unsafe fn op(u: *mut CmdUnion) -> u32 {
    u32::from_be(*(u as *const u32)) >> 26
}

/// Run until the stream resets (`u == NULL`); returns the number of commands executed.
unsafe fn run(i: &mut CommandInfo) -> u32 {
    let mut n = 0;
    while !i.anon_8.u.is_null() {
        let o = op(i.anon_8.u);
        assert!(Command_Execute(i, o));
        n += 1;
        assert!(n < 100, "runaway stream");
    }
    n
}

#[test]
fn words_are_four_bytes() {
    assert_eq!(core::mem::size_of::<CmdUnion>(), 4);
    assert_eq!(core::mem::align_of::<CmdUnion>(), 4);
}

#[test]
fn timers_and_reset() {
    unsafe {
        // SynchronousTimer 5, AsynchronousTimer 9 (timer = value - frame_count), Reset
        let s = stream(&[W::Op(1, 5), W::Op(2, 9), W::Op(0, 0)]);
        let mut i = info(s);
        i.frame_count = 4.0;
        assert_eq!(run(&mut i), 3);
        assert_eq!(i.timer, 5.0);
    }
}

#[test]
fn loop_runs_its_body_count_times() {
    unsafe {
        // SetLoop(3) { SynchronousTimer 1 } ExecuteLoop; Reset
        let s = stream(&[W::Op(3, 3), W::Op(1, 1), W::Op(4, 0), W::Op(0, 0)]);
        let mut i = info(s);
        run(&mut i);
        assert_eq!(i.timer, 3.0);
        assert_eq!(i.loop_count, 0);
    }
}

#[test]
fn subroutine_returns_to_the_word_after_its_address() {
    unsafe {
        // 0: Subroutine -> 5; 1: address; 2: SynchronousTimer 2; 3: Reset; 4: pad; 5: SynchronousTimer 7; 6: Return
        let s = stream(&[W::Op(5, 0), W::Addr(5), W::Op(1, 2), W::Op(0, 0), W::Op(0, 0), W::Op(1, 7), W::Op(6, 0)]);
        let mut i = info(s);
        run(&mut i);
        assert_eq!(i.timer, 9.0);
        assert_eq!(i.loop_count, 0);
    }
}

#[test]
fn goto_jumps_over_words() {
    unsafe {
        // 0: Goto -> 4; 1: address; 2: SynchronousTimer 100 (skipped); 3: Reset; 4: SynchronousTimer 3; 5: Reset
        let s = stream(&[W::Op(7, 0), W::Addr(4), W::Op(1, 100), W::Op(0, 0), W::Op(1, 3), W::Op(0, 0)]);
        let mut i = info(s);
        run(&mut i);
        assert_eq!(i.timer, 3.0);
    }
}

#[test]
fn set_timer_animation_and_dispatch_limit() {
    unsafe {
        let s = stream(&[W::Op(8, 0), W::Op(0, 0)]);
        let mut i = info(s);
        assert!(Command_Execute(&mut i, 8));
        assert_eq!(i.timer, f32::MAX);
        assert!(!Command_Execute(&mut i, 10));
    }
}

#[test]
fn nested_loops_keep_the_console_slots() {
    unsafe {
        // three nested SetLoop(2) { ... } ExecuteLoop: six slots, as deep as a ColorOverlay's slot 5 (GC x24). The
        // slots are u32 words from x10_ptr2 (GC 0x10 + 4k), so x28_colanim, after the console's six slots, is kept;
        // with pointer-wide slots the sixth one was x28_colanim natively (notes/referee.md 10.6).
        let s = stream(&[
            W::Op(3, 2), W::Op(3, 2), W::Op(3, 2), W::Op(1, 1), W::Op(4, 0), W::Op(4, 0), W::Op(4, 0), W::Op(0, 0),
        ]);
        let mut co: ColorOverlay = core::mem::zeroed();
        co.x8_ptr1 = s as *mut ColorOverlay_x8_t;
        co.x28_colanim.i = 0x1234_5678;
        let i = &mut *(&raw mut co as *mut CommandInfo);
        run(i);
        assert_eq!(i.timer, 8.0);
        assert_eq!(i.loop_count, 0);
        assert_eq!(co.x28_colanim.i, 0x1234_5678);
        // slot 4 (the inner loop's cursor) is GC x20, slot 5 its count: GC x24
        let w = (&raw const co.x10_ptr2) as *const u32;
        assert_eq!(*w.add(4), s as usize as u32 + 4 * 3);
        assert_eq!(*w.add(5), 0);
    }
}

#[test]
fn loops_in_a_script_above_4_gib() {
    unsafe {
        // the hero-replay case (Command_03 parked a cursor above 4 GiB): SetLoop(3) { SetLoop(2) { Timer 1 } } x2
        let s = high_stream(&[W::Op(3, 3), W::Op(3, 2), W::Op(1, 1), W::Op(4, 0), W::Op(4, 0), W::Op(0, 0)]);
        let mut i = info(s);
        run(&mut i);
        assert_eq!(i.timer, 6.0);
        assert_eq!(i.loop_count, 0);
        // a slot is 32 bits and holds a handle, not the truncated address
        let w = (&raw const i.event_return) as *const u32;
        assert_ne!(*w, s as usize as u32 + 4);
        assert!(*w != 0 && *w < 0x1_0000);
    }
}

#[test]
fn subroutine_from_a_script_above_4_gib_returns_there() {
    unsafe {
        // a high script calls a low (archive) subroutine: the return cursor above 4 GiB comes back through its handle
        let sub = stream(&[W::Op(1, 7), W::Op(3, 2), W::Op(1, 1), W::Op(4, 0), W::Op(6, 0)]);
        let s = high_stream(&[W::Op(5, 0), W::Op(0, 0), W::Op(1, 2), W::Op(0, 0)]);
        // word 1: the subroutine's 32-bit address, big-endian (Command_05)
        (s as *mut u32).add(1).write((sub as usize as u32).to_be());
        let mut i = info(s);
        run(&mut i);
        assert_eq!(i.timer, 11.0);
        assert_eq!(i.loop_count, 0);
    }
}

#[test]
fn high_cursor_handles_are_stable() {
    unsafe {
        // the same cursor gets the same handle every time (a rollback that rewinds a slot finds it again)
        let s = high_stream(&[W::Op(3, 1), W::Op(4, 0), W::Op(0, 0)]);
        let mut a = info(s);
        assert!(Command_Execute(&mut a, 3));
        let mut b = info(s);
        assert!(Command_Execute(&mut b, 3));
        let wa = *((&raw const a.event_return) as *const u32);
        let wb = *((&raw const b.event_return) as *const u32);
        assert_eq!(wa, wb);
        // a restored copy of the record (a rollback load) resumes the loop at the high cursor
        let mut c = a;
        assert!(Command_Execute(&mut c, 4));
        assert!(Command_Execute(&mut c, 0));
        assert!(c.anon_8.u.is_null());
        assert_eq!(c.loop_count, 0);
    }
}

#[test]
fn full_depth_in_a_colour_overlay_above_4_gib_keeps_x28_colanim() {
    unsafe {
        // a ColorOverlay at the console's full depth (six slots: three nested loops, slots 0..5 = GC x10..x24) from a
        // script above 4 GiB: x28_colanim (GC x28, the word after slot 5) and everything after it are kept
        let s = high_stream(&[
            W::Op(3, 2), W::Op(3, 3), W::Op(3, 2), W::Op(1, 1), W::Op(4, 0), W::Op(4, 0), W::Op(4, 0), W::Op(0, 0),
        ]);
        let mut co: ColorOverlay = core::mem::zeroed();
        co.x8_ptr1 = s as *mut ColorOverlay_x8_t;
        co.x28_colanim.i = 0x1234_5678;
        co.x2C_hex = _GXColor { r: 1, g: 2, b: 3, a: 4 };
        co.x30_color_red = 0.5;
        let i = &mut *(&raw mut co as *mut CommandInfo);
        // stop at the innermost loop's first body word: all six slots are live
        for _ in 0..3 {
            let o = op(i.anon_8.u);
            assert!(Command_Execute(i, o));
        }
        assert_eq!(i.loop_count, 6);
        let w = (&raw const co.x10_ptr2) as *const u32;
        assert_eq!(*w.add(1), 2);
        assert_eq!(*w.add(3), 3);
        assert_eq!(*w.add(5), 2);
        assert!((&raw const co.x28_colanim) as usize >= w.add(6) as usize);
        let i = &mut *(&raw mut co as *mut CommandInfo);
        run(i);
        assert_eq!(i.timer, 12.0);
        assert_eq!(i.loop_count, 0);
        assert_eq!(co.x28_colanim.i, 0x1234_5678);
        assert_eq!((co.x2C_hex.r, co.x2C_hex.g, co.x2C_hex.b, co.x2C_hex.a), (1, 2, 3, 4));
        assert_eq!(co.x30_color_red, 0.5);
    }
}

#[test]
fn full_depth_in_a_command_info_stays_in_the_record() {
    unsafe {
        // five slots (the console's CommandInfo, 0x24 bytes): SetLoop, SetLoop, Subroutine from a high script. The
        // native record holds eight u32 slots, so the word after it (a fighter's x408 overlay) is kept.
        #[repr(C)]
        struct Owner {
            ci: CommandInfo,
            next: u64,
        }
        let sub = stream(&[W::Op(1, 1), W::Op(6, 0)]);
        let s = high_stream(&[W::Op(3, 2), W::Op(3, 2), W::Op(5, 0), W::Op(0, 0), W::Op(4, 0), W::Op(4, 0), W::Op(0, 0)]);
        (s as *mut u32).add(3).write((sub as usize as u32).to_be());
        let mut o = Owner { ci: info(s), next: 0xDEAD_BEEF_CAFE_F00D };
        assert!(core::mem::offset_of!(CommandInfo, event_return) + 5 * 4 <= core::mem::size_of::<CommandInfo>());
        run(&mut o.ci);
        assert_eq!(o.ci.timer, 4.0);
        assert_eq!(o.ci.loop_count, 0);
        assert_eq!(o.next, 0xDEAD_BEEF_CAFE_F00D);
    }
}

#[test]
fn one_high_address_has_one_handle() {
    use melee_runtime::tu::lbcommand::{cursor_of, slot_of};
    // dedupe by address on insert: a resim after a rollback load that parks the same cursor again stores the same
    // handle, whatever was interned in between
    let s = high_stream(&[W::Op(0, 0), W::Op(0, 0), W::Op(0, 0), W::Op(0, 0)]);
    unsafe {
        let h = slot_of(s.add(1));
        let other = slot_of(s.add(2));
        assert_ne!(h, other);
        assert_eq!(slot_of(s.add(1)), h);
        assert_eq!(slot_of(s.add(2)), other);
        assert_eq!(cursor_of(h), s.add(1));
        assert_eq!(cursor_of(other), s.add(2));
        // a low cursor is its own address, both ways
        let l = stream(&[W::Op(0, 0)]);
        assert_eq!(slot_of(l), l as usize as u32);
        assert_eq!(cursor_of(l as usize as u32), l);
    }
}
