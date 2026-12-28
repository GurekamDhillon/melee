//! A stage segment's points (`stage_info.x280`) go when the segment is freed, whichever record of the stage file is its
//! own. Icicle Mountain frees its segments during play (`grIceMt_801F9ACC`): a point that stays leads into freed memory,
//! and the next segment freed walks over it.
use melee_types::*;
use melee_world::tu::ground;

/// The records of GrIm.dat, by map, in the file's order.
const MAPS: [i32; 7] = [5, 3, 1, 0, 6, 4, 2];
static mut ARCHIVE: *mut UnkArchiveStruct = core::ptr::null_mut();

#[test]
fn every_segment_takes_its_points_along() {
    unsafe {
        let mut roots: [HSD_JObj; 7] = core::mem::zeroed();
        let mut joints: [HSD_Joint; 7] = core::mem::zeroed();
        // one point each, on the segment's root: (joint 0, point 32 + map)
        let mut pairs = MAPS.map(|map| [0i16, 32 + map as i16]);
        let mut records: [Ground_801C34AC_entry; 7] = core::mem::zeroed();
        for i in 0..7 {
            records[i] = Ground_801C34AC_entry { joint: &raw mut joints[i], pairs: &raw mut pairs[i] as _, pair_count: 1 };
        }
        let mut dat = UnkStageDat { unk0: records.as_mut_ptr(), count: 7, ..UnkStageDat::zeroed() };
        let mut archive = UnkArchiveStruct { unk4: &raw mut dat, ..UnkArchiveStruct::zeroed() };
        ARCHIVE = &raw mut archive;
        ground::ext::hook::grDatFiles_801C6330 = Some(|_| ARCHIVE);
        for i in 0..7 {
            ground::Ground_801C34AC(MAPS[i], &raw mut roots[i], &raw mut joints[i]);
        }
        let left = || (0..7).filter(|&i| !ground::stage_info.x280[32 + MAPS[i] as usize].is_null()).map(|i| MAPS[i]).collect::<std::vec::Vec<_>>();
        assert_eq!(left(), MAPS);
        for i in 0..7 {
            ground::Ground_801C36F4(MAPS[i], &raw mut roots[i], &raw mut joints[i] as _);
            assert_eq!(left(), MAPS[i + 1..], "map {} freed", MAPS[i]);
        }
        ground::ext::hook::grDatFiles_801C6330 = None;
    }
}
