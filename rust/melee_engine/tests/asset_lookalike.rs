//! A decode plan keeps a file's numbers as they are when they read as an address of the recording heap (asset.rs `prepare`).
use melee_engine::{asset, recheap};
use melee_runtime::dat::DatBuilder;
use melee_types::{ftData, Ft_Kind_Peach};
use std::alloc::{GlobalAlloc, Layout, System};

/// The recording heap's routing, as the game's allocator does it (its replay blocks start zeroed).
struct Routed;
unsafe impl GlobalAlloc for Routed {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if recheap::active() { recheap::alloc(l) } else { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if recheap::in_range(p) { recheap::free(p) } else { System.dealloc(p, l) }
    }
}
#[global_allocator]
static A: Routed = Routed;

/// Two numbers side by side that read as an address of the slot: a motion row's clip offset and size (Peach's quick ledge
/// attack in slot 0: the replayed row had a pointer there, and the attack crashed), and two offsets in the relocation set.
#[test]
fn data_that_spells_an_address_stays_data() {
    assert!(recheap::init());
    let (offset, size) = (0x2000, (recheap::slot_base(0) >> 32) as u32);
    let kind = Ft_Kind_Peach as usize;
    let rows = unsafe { melee_fighter::tu::ftdata::ftData_Table_Unk0[kind].count } as usize;
    let mut b = DatBuilder::new();
    let root = b.alloc(0x60, 4);
    let table = b.alloc(rows * 0x18, 4);
    b.put_ptr(root + 0xC, table);
    b.put_u32(table + 0x18 + 4, offset);
    b.put_u32(table + 0x18 + 8, size);
    let pointers = b.alloc(0x10000, 4);
    let end = pointers + 0x10000;
    for at in (pointers..end).step_by(4) {
        b.put_ptr(at, 0);
    }
    b.public("ftDataPeach", root);
    let mut file = b.finish();

    // the first free slot is 0, then each whose addresses start with a multiple of 4, as the offsets are
    let mut held = 0;
    for first in [0, 8, 24, 40, 56] {
        while held < first {
            assert_eq!(recheap::take_slot(&[]), Some(held));
            held += 1;
        }
        let plan = asset::prepare(&file, kind as i32, -1).expect("a plan");
        let out = unsafe { asset::apply(&plan, file.as_mut_ptr()) };
        let row = unsafe { *(*(out.native_root("ftDataPeach").unwrap() as *const ftData)).xC.add(1) };
        assert_eq!((row.x4 as u32, row.x8 as u32), (offset, size));
        assert!((pointers..end).step_by(4).all(|at| out.dat.is_reloc(at)));
    }
}
