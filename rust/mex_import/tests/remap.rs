//! Field rewriting (`remap::GuestSpace`) vs the GameCube bytes, with melee_types' own GcDecode as
//! the reference: random GC bytes of a record are decoded into the native struct, the struct is
//! registered at a guest address, and every guest load the rewrite can serve must return the
//! big-endian value at that GC offset. Stores then go to both (guest -> native struct, and the
//! flat GC bytes) and the loads must still agree. Finally a PPC program run by the interpreter
//! reads and writes Fighter fields through the rewrite.

use mex_import::ppc::{Bridge, Cpu, Fault, Machine, Mem};
use mex_import::remap::{GuestSpace, Loc};
use mex_import::translate::{judge, Verdict};
use melee_core::gcdecode::{GcDecode, GcDecoder, RelocSet};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u32) -> u32 {
        (self.next() % n as u64) as u32
    }
}

const BASE: u32 = 0x8100_0000;

fn be(b: &[u8], o: u32, n: u32) -> u64 {
    b[o as usize..(o + n) as usize].iter().fold(0, |v, &x| v << 8 | x as u64)
}

/// GC ranges of the command-script slot words (CommandInfo / ColorOverlay +0x10.., lbcommand.rs `er`): the engine
/// keeps them as u32 words from `event_return`, while GcDecode fills the declared fields (pointers, loop_count_dup),
/// so a decoded record's bytes there are not the guest's view.
fn slot_words(rec: &str) -> &'static [(u32, u32)] {
    match rec {
        "Fighter" => &[(0x3E4 + 0x10, 0x3E4 + 0x24), (0x408 + 0x10, 0x408 + 0x28), (0x488 + 0x10, 0x488 + 0x28), (0x508 + 0x10, 0x508 + 0x28)],
        "Item" => &[(0x524 + 0x10, 0x524 + 0x24), (0x548 + 0x10, 0x548 + 0x28)],
        _ => &[],
    }
}

/// Every byte of [o, o+n) is a plain native scalar/array byte (not bool, padding, pointer or a script slot).
fn plain(gs: &GuestSpace, rec: &str, o: u32, n: u32) -> bool {
    !slot_words(rec).iter().any(|&(a, b)| o < b && o + n > a) && (0..n).all(|k| matches!(gs.layouts.locate(rec, o + k), Loc::Byte(_)))
}

fn check_record<T: GcDecode>(rec: &'static str, seed: u64) -> (u32, u32) {
    let mut g = Rng(seed);
    let gc_size = T::GC_BYTES;
    let mut gc: Vec<u8> = (0..gc_size).map(|_| g.next() as u8).collect();
    let relocs = RelocSet::default();
    let mut d = GcDecoder::new(&gc, &relocs);
    let mut native: Box<T> = Box::new(T::gc_decode(&mut d, 0));
    let (_arena, _issues) = d.finish();
    let mut gs = GuestSpace::new();
    // SAFETY: `native` lives for the whole test; its pointers are null (no relocs).
    unsafe { gs.add_native(Some(BASE), rec, &mut *native as *mut T as *mut u8) }.unwrap();

    let mut checked = 0;
    let mut stores = 0;
    for round in 0..2 {
        for _ in 0..20000 {
            let n = [1u32, 2, 4, 8][g.below(4) as usize];
            let o = g.below(gc_size - n + 1);
            if !plain(&gs, rec, o, n) {
                continue;
            }
            if round == 1 && g.below(2) == 0 {
                let v = g.next() & if n == 8 { u64::MAX } else { (1u64 << (8 * n)) - 1 };
                match n {
                    1 => gs.st8(BASE + o, v as u8),
                    2 => gs.st16(BASE + o, v as u16),
                    4 => gs.st32(BASE + o, v as u32),
                    _ => gs.st64(BASE + o, v),
                }
                .unwrap();
                for k in 0..n {
                    gc[(o + k) as usize] = (v >> (8 * (n - 1 - k))) as u8;
                }
                stores += 1;
                continue;
            }
            let got = match n {
                1 => gs.ld8(BASE + o).unwrap() as u64,
                2 => gs.ld16(BASE + o).unwrap() as u64,
                4 => gs.ld32(BASE + o).unwrap() as u64,
                _ => gs.ld64(BASE + o).unwrap(),
            };
            assert_eq!(got, be(&gc, o, n), "{rec} +{o:#x} size {n} (round {round})");
            checked += 1;
        }
    }
    // bools read 0/1 and pointers (all null here) read handle 0 as a whole word
    for o in 0..gc_size {
        match gs.layouts.locate(rec, o) {
            Loc::Bool(_) => assert_eq!(gs.ld8(BASE + o).unwrap() as u64, (gc[o as usize] != 0) as u64),
            Loc::Ptr(_, 0, _) => {
                assert_eq!(gs.ld32(BASE + o).unwrap(), 0);
                assert!(gs.ld16(BASE + o).is_err(), "partial pointer read must fault");
            }
            _ => {}
        }
    }
    (checked, stores)
}

#[test]
fn rewrite_matches_gc_bytes() {
    use melee_types::*;
    let (c, s) = check_record::<Fighter>("Fighter", 0x1234_5678_9ABC_DEF1);
    assert!(c > 10000 && s > 3000, "{c} loads {s} stores");
    check_record::<Item>("Item", 7);
    check_record::<HSD_JObj>("HSD_JObj", 99);
    check_record::<HSD_GObj>("HSD_GObj", 5);
    check_record::<ftCo_DatAttrs>("ftCo_DatAttrs", 11);
}

struct NoBridge;
impl<M: Mem> Bridge<M> for NoBridge {
    fn in_blob(&self, a: u32) -> bool {
        (0x8000_0000..0x8000_0100).contains(&a)
    }
    fn call(&mut self, _c: &mut Cpu, _m: &mut M, t: u32) -> Result<(), Fault> {
        Err(Fault::Unresolved(t))
    }
}

/// `lfs f1, X(r3); fadds f1, f1, f1; stfs f1, X(r3); lwz r4, Y(r3); addi r4, r4, 1; stw r4, Y(r3); blr`
/// on a native Fighter through the rewrite: the native f32 doubles and the native u32 increments.
#[test]
fn interpreter_on_native_fighter() {
    use melee_types::*;
    let mut fp: Box<Fighter> = {
        let gc = vec![0u8; Fighter::GC_BYTES as usize];
        let relocs = RelocSet::default();
        let mut d = GcDecoder::new(&gc, &relocs);
        Box::new(Fighter::gc_decode(&mut d, 0))
    };
    let mut gs = GuestSpace::new();
    gs.trace = Some(vec![]);
    let lay = &gs.layouts;
    // pick a 4-byte plain scalar field for each of the two accesses from the tables
    let mut f32_off = None;
    let mut u32_off = None;
    for o in (0x40..Fighter::GC_BYTES - 4).step_by(4) {
        if judge(lay, "Fighter", o, 4) == Verdict::Rewritable && (0..4).all(|k| matches!(lay.locate("Fighter", o + k), Loc::Byte(_))) {
            if f32_off.is_none() {
                f32_off = Some(o);
            } else if u32_off.is_none() && o > f32_off.unwrap() + 4 {
                u32_off = Some(o);
                break;
            }
        }
    }
    let (fo, uo) = (f32_off.unwrap(), u32_off.unwrap());
    let nat = |o: u32| match lay.locate("Fighter", o + 3) {
        Loc::Byte(b) => b,
        l => panic!("{l:?}"),
    };
    let (fn_, un) = (nat(fo), nat(uo));
    let p = &mut *fp as *mut Fighter as *mut u8;
    unsafe {
        (p.add(fn_) as *mut f32).write_unaligned(1.25);
        (p.add(un) as *mut u32).write_unaligned(41);
    }
    let code: std::vec::Vec<u32> = vec![
        0xC023_0000 | fo,          // lfs f1, fo(r3)
        0xEC21_082A,               // fadds f1, f1, f1
        0xD023_0000 | fo,          // stfs f1, fo(r3)
        0x8083_0000 | uo,          // lwz r4, uo(r3)
        0x3884_0001,               // addi r4, r4, 1
        0x9083_0000 | uo,          // stw r4, uo(r3)
        0x4E80_0020,               // blr
    ];
    gs.add_bytes(0x8000_0000, code.iter().flat_map(|w| w.to_be_bytes()).chain([0; 0x100 - 28]).collect());
    let h = unsafe { gs.add_native(None, "Fighter", p) }.unwrap();
    let mut cpu = Cpu::default();
    cpu.gpr[3] = h;
    cpu.pc = 0x8000_0000;
    let mut m = Machine::new(cpu);
    m.run(&mut gs, &mut NoBridge, 100).unwrap();
    unsafe {
        assert_eq!((p.add(fn_) as *const f32).read_unaligned(), 2.5);
        assert_eq!((p.add(un) as *const u32).read_unaligned(), 42);
    }
    assert_eq!(gs.trace.as_ref().unwrap().len(), 4);
}

#[test]
fn command_slots_are_console_words() {
    use melee_types::*;
    // GC slot k of the loop / subroutine stack (0x10 + 4k) is native u32 word k from `event_return` (lbcommand.rs
    // `er`), in a CommandInfo and in a ColorOverlay run as one (notes/referee.md 10.6)
    let l = mex_import::remap::Layouts::new();
    let ci = core::mem::offset_of!(CommandInfo, event_return);
    let co = core::mem::offset_of!(ColorOverlay, x10_ptr2);
    for k in 0..5u32 {
        assert_eq!(l.locate("CommandInfo", 0x10 + 4 * k), Loc::Byte(ci + 4 * k as usize + 3), "CommandInfo slot {k}");
    }
    for k in 0..6u32 {
        assert_eq!(l.locate("ColorOverlay", 0x10 + 4 * k + 3), Loc::Byte(co + 4 * k as usize), "ColorOverlay slot {k}");
    }
    // the colour-animation index after the slots keeps its own field
    let c = core::mem::offset_of!(ColorOverlay, x28_colanim);
    assert!(matches!(l.locate("ColorOverlay", 0x28), Loc::Byte(b) | Loc::Ptr(b, ..) if b >= c), "x28_colanim");
}

/// A pointer-table field (`UnkStageDat_x8_t.anims`, a `HSD_AnimJoint**` the decoder builds null-terminated) is padding
/// unless the host opts in (`Layouts::ptr_tables`, the m-ex guest's default), and then a guest table of the entries'
/// handles: retail grAnime_801C7C1C reads `x8[map].anims[set]` and indexes that array (notes/referee.md 10.16).
#[test]
fn pointer_tables_map_as_handle_tables() {
    use melee_types::{HSD_AnimJoint, UnkStageDat_x8_t};
    let mut arrays: Vec<Box<[HSD_AnimJoint; 3]>> = (0..2).map(|_| Box::new([HSD_AnimJoint::zeroed(); 3])).collect();
    let mut table: Vec<*mut HSD_AnimJoint> = arrays.iter_mut().map(|a| a.as_mut_ptr()).collect();
    table.push(core::ptr::null_mut());
    let mut x8 = UnkStageDat_x8_t::zeroed();
    x8.anims = table.as_mut_ptr();
    let mut gs = GuestSpace::new();
    let h = unsafe { gs.add_native(None, "UnkStageDat_x8_t", &mut x8 as *mut _ as *mut u8) }.unwrap();
    assert_eq!(gs.layouts.locate("UnkStageDat_x8_t", 4), Loc::Pad, "off: padding, as before the field was in the layout");
    assert_eq!(gs.ld32(h + 4).unwrap(), 0);
    gs.layouts.ptr_tables = true;
    let t = gs.ld32(h + 4).unwrap();
    assert_ne!(t, 0);
    assert_eq!(gs.ld32(h + 4).unwrap(), t, "one guest table per native table");
    let e0 = gs.ld32(t).unwrap();
    let e1 = gs.ld32(t + 4).unwrap();
    assert_eq!(gs.ld32(t + 8).unwrap(), 0, "the null entry ends the table");
    assert_eq!(gs.native(e0), Some(arrays[0].as_ptr() as usize));
    assert_eq!(gs.native(e1), Some(arrays[1].as_ptr() as usize));
    // the guest indexes past element 0 of an entry's array (`anims[set][part]`): a store lands in native element 2
    let gc = <HSD_AnimJoint as GcDecode>::GC_BYTES;
    let flags_at = mex_import::remap::Layouts::new().locate("HSD_AnimJoint", gc - 4);
    assert!(matches!(flags_at, Loc::Byte(_)), "HSD_AnimJoint's last word is a scalar: {flags_at:?}");
    gs.st32(e1 + 2 * gc + gc - 4, 0x0102_0304).unwrap();
    assert_eq!(gs.ld32(e1 + 2 * gc + gc - 4).unwrap(), 0x0102_0304);
    // a stored table handle names the native table again
    gs.st32(h + 4, t).unwrap();
    assert_eq!(x8.anims, table.as_mut_ptr());
}

/// A pointer field holding an address the host cannot read (a stale or mistyped field: Yoshi's egg, it_802742F4, read
/// 0x1010000000B through one and took the process down) faults the guest load when the host gives `readable`, and is
/// not registered as an object (notes/referee.md 10.18).
#[test]
fn unreadable_pointer_faults_the_guest() {
    use melee_types::HSD_JObj;
    let bad = 0x0101_0000_000Busize;
    let mut j: Box<HSD_JObj> = {
        let gc = vec![0u8; HSD_JObj::GC_BYTES as usize];
        let relocs = RelocSet::default();
        let mut d = GcDecoder::new(&gc, &relocs);
        Box::new(HSD_JObj::gc_decode(&mut d, 0))
    };
    j.child = bad as *mut HSD_JObj;
    let nat = core::mem::offset_of!(HSD_JObj, child);
    let mut gs = GuestSpace::new();
    let at = (0..HSD_JObj::GC_BYTES).step_by(4).find(|&o| matches!(gs.layouts.locate("HSD_JObj", o), Loc::Ptr(n, 0, _) if n == nat)).expect("HSD_JObj.child's GC offset");
    gs.readable = Some(|p, _| p != 0x0101_0000_000B);
    let h = unsafe { gs.add_native(None, "HSD_JObj", &mut *j as *mut HSD_JObj as *mut u8) }.unwrap();
    assert!(gs.ld32(h + at).is_err(), "an unreadable pointee faults the load");
    // a readable pointee still registers
    let mut k: Box<HSD_JObj> = {
        let gc = vec![0u8; HSD_JObj::GC_BYTES as usize];
        let relocs = RelocSet::default();
        let mut d = GcDecoder::new(&gc, &relocs);
        Box::new(HSD_JObj::gc_decode(&mut d, 0))
    };
    j.child = &mut *k;
    let c = gs.ld32(h + at).unwrap();
    assert_eq!(gs.native(c), Some(&*k as *const HSD_JObj as usize));
}
