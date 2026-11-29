//! The capacity limit of lbcommand.rs's handles for script cursors above 4 GiB (HIGH_CURSORS, 0xFFFF entries). Its
//! own test binary: filling the process-wide table would starve the other lbcommand tests.
#![cfg(target_pointer_width = "64")]
use melee_runtime::tu::lbcommand::{cursor_of, slot_of, Command_Execute};
use melee_types::*;

#[test]
fn a_full_table_ends_the_script_instead_of_panicking() {
    const CAP: usize = 0xFFFF;
    // one SetLoop(2) word per position, in heap memory above 4 GiB (the heap of a 64-bit test process)
    let mut words: std::vec::Vec<u32> = vec![((3u32 << 26) | 2).to_be(); CAP + 8];
    let base = words.as_mut_ptr() as *mut CmdUnion;
    if (base as usize) >> 32 == 0 {
        eprintln!("heap below 4 GiB: nothing to test");
        return;
    }
    unsafe {
        let mut seen = std::collections::HashSet::new();
        for k in 0..CAP {
            let h = slot_of(base.add(k));
            assert!(h != 0 && h as usize <= CAP);
            assert!(seen.insert(h), "handle {h} given twice");
        }
        // full: the known addresses keep their handles, a new one gets the sentinel 0 (a null cursor)
        assert_eq!(cursor_of(slot_of(base.add(7))), base.add(7));
        assert_eq!(slot_of(base.add(CAP + 1)), 0);
        assert!(cursor_of(0).is_null());
        // a loop whose cursor could not be kept: SetLoop at the new word, ExecuteLoop jumps to the null cursor and the
        // script ends there (the callers stop at u == NULL, as after Command_00)
        let mut i = CommandInfo::zeroed();
        i.anon_8.u = base.add(CAP + 2);
        assert!(Command_Execute(&mut i, 3));
        assert_eq!(i.loop_count, 2);
        assert!(Command_Execute(&mut i, 4));
        assert!(i.anon_8.u.is_null());
    }
    drop(words);
}
