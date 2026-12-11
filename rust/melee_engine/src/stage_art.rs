//! Stage icons, previews and name plates for the presentation layer (the set flow's strike board), read from the
//! player's own stage-select file at boot.
//!
//! [`build`] reads `MnSlMap` from the mounted disc (a mod's copy when one overrides it), decodes it with the engine's
//! archive decoder into host memory and walks the *descriptors*, as [`crate::fighter_art`] does for `MnSlChr`: no game
//! object is created, no game heap is touched and nothing here is read back by the sim. The pictures go to the UI host
//! (`melee_modhost::ui::stage_art`) and are never written anywhere; the log gets counts only.
//!
//! What is read, by stage select row (the same rules as `mnStageSel_PcArtIcon` / `mnStageSel_PcArtName`, which do it on
//! live objects; `mnStageSel_803F06D0`'s `x9` is the row's animation index):
//! - icon: rows 0-21 the stacked-icon model (odd rows its first child, even rows the next), texture frame x9 / 2 + 2;
//!   rows 22-23 the large icon at x9 - 0x14; rows 24-28 the special icon at x9 - 0x16; the largest texture there;
//! - name plate: the stage-name model at frame 20 * x9, its widest texture;
//! - preview: the preview model at frame 50 * x9 (`fn_8025A090`): its largest texture-animated texture. The model's
//!   stage minis are meshes the joint animation shows and hides (not pictures); the texture animation swaps one plate
//!   per row (paired rows share it), and that plate is what is kept.
//!
//! m-ex stage rows (`mexMapData` with an `Mex_SssTable`) are not read: the port's `Mex_SssTable` is empty, so the
//! stage select itself shows the retail rows, and so does this.

use crate::fighter_art::{pic, tex_at, Tree};
use melee_modhost::ui::stage_art::{Pic, StageArt};
use melee_types::*;
use std::vec::Vec;

/// Retail rows below this use the stacked-icon model (`mnStageSel_PcArtIcon`).
const STACKED_ROWS: usize = 22;
const LARGE_ROWS: usize = 24;
const RETAIL_STAGES: usize = 29;

/// Whether texture `t` has a texture animation in `anim` (an image table it picks from).
unsafe fn animated(t: *const _HSD_TObjDesc, mut a: *const _HSD_TexAnim) -> bool {
    while !a.is_null() {
        if (*a).id == (*t).id && !(*a).aobjdesc.is_null() && !(*a).imagetbl.is_null() && (*a).n_imagetbl > 0 {
            return true;
        }
        a = (*a).next;
    }
    false
}

/// Over the whole tree at `frame`, the texture with the largest `key` (a strictly larger one wins); `anim_only`: only
/// textures a texture animation picks. `mnStageSel_PcWidest` is the key `width`.
unsafe fn pick(t: &Tree, frame: f32, anim_only: bool, key: fn(&HSD_ImageDesc) -> i32) -> Option<Pic> {
    let mut best: Option<(i32, *const HSD_ImageDesc, *const _HSD_TlutDesc)> = None;
    for &(j, a, _) in &t.joints {
        if (*j).flags & 0x4020 != 0 {
            continue;
        }
        let mut d = (*j).u.dobjdesc as *const HSD_DObjDesc;
        let mut m: *const _HSD_MatAnim = if a.is_null() { core::ptr::null() } else { (*a).matanim };
        let mut n = 0;
        while !d.is_null() && n < 256 {
            let mo = (*d).mobjdesc;
            let mut tx = if mo.is_null() { core::ptr::null() } else { (*mo).texdesc as *const _HSD_TObjDesc };
            let ta = if m.is_null() { core::ptr::null() } else { (*m).texanim as *const _HSD_TexAnim };
            let mut tn = 0;
            while !tx.is_null() && tn < 16 {
                let (img, tlut) = tex_at(tx, ta, frame);
                if !img.is_null() && !(*img).image_ptr.is_null() && (!anim_only || animated(tx, ta)) && key(&*img) > best.map_or(0, |b| b.0) {
                    best = Some((key(&*img), img, tlut));
                }
                tx = (*tx).next;
                tn += 1;
            }
            d = (*d).next;
            m = if m.is_null() { m } else { (*m).next };
            n += 1;
        }
    }
    let (_, img, tlut) = best?;
    pic(img, tlut)
}

fn none_for(ids: &[u16]) -> Vec<StageArt> {
    ids.iter().map(|&id| StageArt { id, icon: None, preview: None, name: None }).collect()
}

/// The art of each stage in `ids` (external stage ids) from the stage-select file image `file` (decoded in place).
/// Every entry is None when the image is not an archive with a stage-select table; a stage the retail rows do not
/// list gets None too.
pub fn from_file(file: &mut [u8], ids: &[u16]) -> Vec<StageArt> {
    let mut out = none_for(ids);
    if file.len() < 0x40 || u32::from_be_bytes(file[0..4].try_into().unwrap()) as usize != file.len() {
        return out;
    }
    let rows = melee_modes::tu::mnstagesel::retail_art_rows();
    unsafe {
        let Ok(dec) = crate::archive::decode(file.as_mut_ptr(), file.len()) else { return out };
        let tbl = dec.native_root("MnSelectStageDataTable").unwrap_or(core::ptr::null_mut()) as *const MnSelectStageDataTable;
        if tbl.is_null() {
            return out;
        }
        let ms = &(*tbl).models;
        let model = |m: &StaticModelDesc| Tree::new(m.joint, m.matanim_joint);
        let (stacked, large, special) = (model(&ms.icon_stacked), model(&ms.icon_large), model(&ms.icon_special));
        let (name, preview) = (model(&ms.stage_name), model(&ms.stage_preview));
        for a in out.iter_mut() {
            let Some(row) = rows.iter().take(RETAIL_STAGES).position(|r| r.0 == a.id as i32) else { continue };
            let x9 = rows[row].1 as i32;
            a.icon = if row < STACKED_ROWS {
                // the root's first child (odd rows) or that child's next sibling (even rows)
                let first = stacked.joints.get(1).map(|_| 1usize);
                let at = match first {
                    Some(c) if row & 1 != 0 => Some(c),
                    Some(c) => Some(c + stacked.joints[c].2).filter(|&n| n < stacked.joints[0].2),
                    None => None,
                };
                at.and_then(|at| stacked.best(at, ((x9 >> 1) + 2) as f32, core::ptr::null()))
            } else if row < LARGE_ROWS {
                large.best(0, (x9 - 0x14) as f32, core::ptr::null())
            } else {
                special.best(0, (x9 - 0x16) as f32, core::ptr::null())
            };
            a.name = pick(&name, (20 * x9) as f32, false, |i| i.width as i32);
            // the preview model is the stages' 3D minis, swapped by joint animation, over static textures: the
            // picture is the one texture its texture animation swaps per row
            a.preview = pick(&preview, (50 * x9) as f32, true, |i| i.width as i32 * i.height as i32);
        }
        drop(dec);
    }
    out
}

/// Read the stage art of `ids` (external stage ids) from the mounted disc. All None when the file is not there or does
/// not decode. Call it with the game arena off (harness code): everything here lives on the system heap.
pub fn build(ids: &[u16]) -> Vec<StageArt> {
    let mut f = read_file();
    build_from(f.as_deref_mut(), ids)
}

/// `MnSlMap` from the mounted disc, read in the caller's heap scope (see `fighter_art::read_file`).
pub fn read_file() -> Option<Vec<u8>> {
    if !crate::host::Host::is_booted() {
        return None;
    }
    let disc = &mut crate::host::Host::get().disc;
    ["MnSlMap.usd", "MnSlMap.dat"].iter().find_map(|n| disc.read(n).ok())
}

/// The art of `ids` from a `MnSlMap` read by [`read_file`]. Touches no disc and no game state.
pub fn build_from(file: Option<&mut [u8]>, ids: &[u16]) -> Vec<StageArt> {
    let t0 = std::time::Instant::now();
    let out = match file {
        Some(file) => from_file(file, ids),
        None => none_for(ids),
    };
    let n = |f: fn(&StageArt) -> bool| out.iter().filter(|a| f(a)).count();
    eprintln!("stage art: {} icons, {} previews, {} names in {:.1} ms", n(|a| a.icon.is_some()), n(|a| a.preview.is_some()), n(|a| a.name.is_some()), t0.elapsed().as_secs_f64() * 1e3);
    out
}

/// `build`, handed to the UI host.
pub fn build_into_ui(ids: &[u16]) {
    melee_modhost::ui::stage_art::set(build(ids));
}

/// `build_from`, handed to the UI host.
pub fn build_into_ui_from(file: Option<&mut [u8]>, ids: &[u16]) {
    melee_modhost::ui::stage_art::set(build_from(file, ids));
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_modes::tu::slippi_css::ONLINE_STAGES;

    /// Invented bytes, not an HSD archive (no disc bytes anywhere in these tests).
    fn junk(n: usize, consistent_header: bool) -> Vec<u8> {
        let mut b: Vec<u8> = (0..n).map(|i| (i.wrapping_mul(131) ^ 0x5A) as u8).collect();
        if consistent_header {
            b[0..4].copy_from_slice(&(n as u32).to_be_bytes());
        }
        b
    }

    fn all_none(v: &[StageArt]) -> bool {
        v.len() == ONLINE_STAGES.len()
            && v.iter().zip(ONLINE_STAGES).all(|(a, id)| a.id == id && a.icon.is_none() && a.preview.is_none() && a.name.is_none())
    }

    #[test]
    fn stage_art_bad_archive_falls_back() {
        for (n, h) in [(0, false), (3, false), (0x40, false), (0x400, true), (0x4000, true)] {
            let mut f = junk(n, h);
            assert!(all_none(&from_file(&mut f, &ONLINE_STAGES)), "{n} bytes, header {h}");
        }
    }

    #[test]
    fn stage_art_writes_nothing() {
        let dir = std::env::temp_dir().join(format!("stage_art_writes_nothing_{}", std::process::id()));
        let shots = dir.join("shots");
        std::fs::create_dir_all(&shots).unwrap();
        let cwd = std::env::current_dir().unwrap();
        std::env::set_current_dir(&dir).unwrap();
        std::env::set_var("MELEE_SHOT_DIR", &shots);
        let a = build(&ONLINE_STAGES);
        let mut f = junk(0x400, true);
        let b = from_file(&mut f, &ONLINE_STAGES);
        std::env::set_current_dir(&cwd).unwrap();
        std::env::remove_var("MELEE_SHOT_DIR");
        assert!(all_none(&a) && all_none(&b));
        let shot_files = std::fs::read_dir(&shots).unwrap().count();
        let cwd_files: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.path() != shots).collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(shot_files, 0, "nothing in the shot dir");
        assert!(cwd_files.is_empty(), "nothing in the cwd");
    }
}
