//! Hand-made archives that used to make the archive decoder over-allocate or stop (hardening: a count read from a
//! file sized an allocation before anything compared it with the file). Each is a few hundred bytes to ~130 KB,
//! built with `DatBuilder` (no disc data). [`cases`] lists them with the outcome the decoder must give now; the
//! unit test below checks the outcomes, and `melee hardening-check` runs them again with the allocation watch on
//! (any single request over 1 GiB stops the process), so a regression is caught by the gate.

use melee_runtime::dat::DatBuilder;

/// What [`crate::archive::decode`] must answer for a case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// The file is refused (`Err`): a bad header, a count past the decode's allocation cap, or a table cut by the end.
    Refused,
    /// The file decodes (the count is cut to what the data block holds).
    Decodes,
}

/// One regression case: (name, what it used to do, the file bytes, the outcome required now).
pub struct Case {
    pub name: &'static str,
    pub was: &'static str,
    pub file: Vec<u8>,
    pub want: Want,
}

/// `coll_data` (`MapCollData`) whose `vert_count` / `joint_count` is 0x7FFFFFFF.
fn coll_data(field_ptr: u32, field_count: u32) -> Vec<u8> {
    let mut b = DatBuilder::new();
    let c = b.alloc(0x30, 4);
    let arr = b.alloc(0x40, 4);
    b.put_ptr(c + field_ptr, arr);
    b.put_u32(c + field_count, 0x7FFF_FFFF);
    b.public("coll_data", c);
    b.finish()
}

/// `map_texg` (particle texture bank): `{ group count, group offsets[] }` then groups `{ num, fmt, .., slots[] }`.
fn texg(count: u32, groups: &[(u32, u32)], tail: usize) -> Vec<u8> {
    let mut b = DatBuilder::new();
    let t = b.alloc(4 + 4 * groups.len().max(1), 4);
    b.put_u32(t, count);
    for (i, &(g, _)) in groups.iter().enumerate() {
        b.put_u32(t + 4 + 4 * i as u32, g);
    }
    let end = groups.iter().map(|&(g, _)| g as usize + 0x18).max().unwrap_or(0) + tail;
    if end > b.data.len() {
        b.alloc(end - b.data.len(), 1);
    }
    for &(g, num) in groups {
        b.put_u32(t + g, num); // `num`; fmt (+4) stays 0: the slot count is `num`
    }
    b.public("map_texg", t);
    b.finish()
}

pub fn cases() -> Vec<Case> {
    let mut v = Vec::new();
    v.push(Case {
        name: "coll_data vert_count 0x7FFFFFFF",
        was: "MapCollData.verts as 0x7FFFFFFF Vec2 (16 GiB): the shared window did not fit, the plain array was allocated",
        file: coll_data(0x0, 0x4),
        want: Want::Refused,
    });
    v.push(Case {
        name: "coll_data joint_count 0x7FFFFFFF",
        was: "MapCollData.joints as 0x7FFFFFFF MapJoint (over 100 GiB)",
        file: coll_data(0x24, 0x28),
        want: Want::Refused,
    });
    v.push(Case {
        name: "map_texg group count 0xFFFFFFFF",
        was: "ptcl_tex read 2^32 - 1 group offsets (16 GiB Vec) and sized a 32 GiB image from them",
        file: texg(0xFFFF_FFFF, &[], 16),
        want: Want::Decodes,
    });
    v.push(Case {
        name: "map_texg slot count 0xFFFFFFFF",
        was: "ptcl_tex sized one group's slot table from its u32 `num`: a 32 GiB image",
        file: texg(1, &[(8, 0xFFFF_FFFF)], 64),
        want: Want::Refused,
    });
    {
        // 16000 groups that all name one group of 16000 slots: each slot table is in the data, the image is not
        let n = 16000u32;
        let g = (4 + 4 * n + 7) & !7;
        let groups: Vec<(u32, u32)> = (0..n).map(|_| (g, n)).collect();
        v.push(Case {
            name: "map_texg 16000 groups sharing a 16000-slot table",
            was: "ptcl_tex sized each group's copy separately: a 2 GiB image from a 128 KB file",
            file: texg(n, &groups, 4 * n as usize),
            want: Want::Refused,
        });
    }
    {
        let mut b = DatBuilder::new();
        let t = b.alloc(16, 4);
        let bytes = b.alloc(16, 4);
        b.put_u32(t, 0x7FFF_FFFF); // mdl_num
        b.put_ptr(t + 4, bytes);
        b.public("effBehaviorTable", t);
        v.push(Case {
            name: "effBehaviorTable mdl_num 0x7FFFFFFF",
            was: "ef_behavior copied mdl_num (s32) bytes: a 2 GiB array",
            file: b.finish(),
            want: Want::Refused,
        });
    }
    {
        let mut b = DatBuilder::new();
        let t = b.alloc(0x40, 4);
        b.put_u16(t, 0x40); // version 0x40: count at +8
        b.put_u32(t + 8, 1);
        b.put_u32(t + 12, 0xFFFF_FFF0); // the record offset: off + r wrapped
        b.public("map_ptcl", t);
        v.push(Case {
            name: "map_ptcl record offset 0xFFFFFFF0",
            was: "ptcl_cmd placed a record at off + 0xFFFFFFF0 (wrapped) and read its bytes from there",
            file: b.finish(),
            want: Want::Decodes,
        });
    }
    {
        let mut f = coll_data(0x0, 0x4);
        f[8..12].copy_from_slice(&0x3FFF_FFFFu32.to_be_bytes()); // nb_reloc
        v.push(Case {
            name: "header nb_reloc 0x3FFFFFFF",
            was: "archive::decode panicked on the parse error (a shipped build aborts): host_parse checked only the size word",
            file: f,
            want: Want::Refused,
        });
    }
    {
        let mut b = DatBuilder::new();
        let c = b.alloc(0x30, 4);
        b.put_ptr(c, 0x7FFF_0000); // a relocated word pointing far past the data block
        b.public("coll_data", c);
        v.push(Case {
            name: "relocation target past the data block",
            was: "archive::decode panicked on DatError::BadReloc (abort in a shipped build)",
            file: b.finish(),
            want: Want::Refused,
        });
    }
    v
}

/// Run one case through [`crate::archive::decode`] (prepare mode: no game state written). `Ok(outcome)`; the
/// refusal reason is returned for the log.
///
/// # Safety
/// Writes the file into `buf`, which must hold `file.len()` bytes (below 4 GiB for the engine's raw-image rule).
pub unsafe fn run(buf: *mut u8, file: &[u8]) -> (Want, String) {
    core::ptr::copy_nonoverlapping(file.as_ptr(), buf, file.len());
    crate::dat_custom::begin_prepare(0, -1);
    let d = crate::archive::decode(buf, file.len());
    let _ = crate::dat_custom::end_prepare();
    match d {
        Ok(_) => (Want::Decodes, String::new()),
        Err(e) => (Want::Refused, e),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn regression_cases_give_their_outcome() {
        for c in super::cases() {
            let mut buf = c.file.clone();
            let (got, why) = unsafe { super::run(buf.as_mut_ptr(), &c.file) };
            assert_eq!(got, c.want, "{}: {why}", c.name);
        }
    }
}
