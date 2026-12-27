//! port: the table of a menu page of ours: nine rows, each a title with a tag at its end, the highlight, and an arrow for
//! each way the rows go on. The Nucleus page (mnnucleus.rs) has one, and a page of mnrows.rs can.
//! The table and the highlight are one tree of our own quads, drawn with the disc's materials, and the words are SIS texts
//! in the disc's font. The arrows are Event Match's.
#![allow(non_snake_case, static_mut_refs, clippy::missing_safety_doc)]

use super::hsd::{HSD_JObjSetTranslateX, HSD_JObjSetTranslateY};
use super::menu_parts::{desc_at, gobj_free, joint_no, load, model_new, proc_new, show, text, texts_free, width, Cursor, CREAM, DIM, WHITE, Z};
use super::mnevent::ext::{lbArchive_LoadSections, mn_8022ED6C, HSD_JObjLoadJoint};
use super::mnevent::mnEvent_803EF758;
use super::mnmain::{mn_804D6BB8, MenMainPanel_Top};
use super::nucleus_page::{fit, LINES};
use core::ptr::{null, null_mut};
use melee_runtime::tu::hsd_3A64::{HSD_SisLib_803A6B98, HSD_SisLib_803A70A0, HSD_SisLib_803A74F0};
use melee_types::*;
use std::collections::BTreeMap;
use std::vec::Vec;

// ---- layout, in menu units (y up; SIS texts take -y)
/// The width of the table's frame, and of the texture's.
const EDGE: f32 = 0.43;
const ROW_Y: f32 = 5.35;
const ROW_STEP: f32 = 1.32;
const ROW_FONT: f32 = 0.035;
/// A title's letters, for each unit it has: the text squeezes them a little.
const ROW_MAX: f32 = 1.65;
/// "Installed", "Next launch"...
const TAG_FONT: f32 = 0.026;
const TAG_GAP: f32 = 0.6;

#[derive(Default, PartialEq)]
pub(super) struct ListRow {
    pub title: String,
    pub tag: String,
    pub dim: bool,
}

pub(super) struct List {
    /// The page's two slots: the table, and the arrows.
    gobjs: *mut [*mut HSD_GObj; 2],
    rows: *mut HSD_Text,
    tags: *mut HSD_Text,
    /// Where a title starts and a tag ends.
    ends: [f32; 2],
    /// What the texts read now, so only a change is written.
    shown: [Option<ListRow>; LINES],
}

fn ends(table: [f32; 4]) -> [f32; 2] {
    [table[0] + 0.8, table[2] - EDGE - 0.35]
}

impl List {
    /// `owner`: two slots of the page's for our GObjs. `table`: its left, bottom, right and top edge.
    pub unsafe fn build(owner: *mut *mut HSD_GObj, table: [f32; 4]) -> List {
        build_plates(owner, table);
        arrows(owner.add(1), table);
        let [x, end] = ends(table);
        let rows = text(x, -ROW_Y - 16.0 * ROW_FONT, ROW_FONT, WHITE);
        (*rows).default_fitting = 1;
        (*rows).box_size_x = (end - x) / ROW_FONT;
        let tags = text(end, -ROW_Y - 16.0 * TAG_FONT, TAG_FONT, CREAM);
        (*tags).default_alignment = 2;
        for i in 0..LINES {
            HSD_SisLib_803A6B98(rows, 0.0, i as f32 * ROW_STEP / ROW_FONT, Some(""));
            HSD_SisLib_803A6B98(tags, 0.0, i as f32 * ROW_STEP / TAG_FONT, Some(""));
        }
        List { gobjs: owner.cast(), rows, tags, ends: [x, end], shown: Default::default() }
    }

    /// `row`: what stands on each line of the screen; `of`: how many rows there are.
    pub unsafe fn draw(&mut self, row: &dyn Fn(usize) -> Option<ListRow>, at: &Cursor, of: usize) {
        for (i, shown) in self.shown.iter_mut().enumerate() {
            let now = row(i);
            if now != *shown {
                *shown = now;
                let title = shown.as_ref().map_or(String::new(), |r| row_title(&r.title, &r.tag, self.ends));
                let (tag, dim) = shown.as_ref().map_or(("", false), |r| (&r.tag, r.dim));
                HSD_SisLib_803A70A0(self.rows, i as i32, Some(&title));
                HSD_SisLib_803A70A0(self.tags, i as i32, Some(tag));
                HSD_SisLib_803A74F0(self.rows, i as i32, if dim { &DIM } else { &WHITE });
            }
        }
        let [plates, arrows] = *self.gobjs;
        let hilite = joint_no((*plates).hsd_obj.cast(), 2);
        show(hilite, of != 0);
        HSD_JObjSetTranslateY(hilite, ROW_Y - (at.cur - at.top) as f32 * ROW_STEP);
        point(arrows, at, of, LINES);
    }

    /// It goes at once, with its page's texts. How many of its own are still there.
    pub unsafe fn free(&mut self) -> usize {
        for g in *self.gobjs {
            gobj_free(g);
        }
        texts_free(&[self.rows, self.tags])
    }
}

/// A row's title, cut to end clear of its tag.
fn row_title(title: &str, tag: &str, [x, end]: [f32; 2]) -> String {
    let max = ((end - x) * ROW_MAX) as usize; // semantics: allow(menu drawing)
    if tag.is_empty() {
        return fit(title, max);
    }
    let room = (end - x - TAG_GAP - width(tag) * TAG_FONT) / ROW_FONT;
    (1..=max).rev().map(|n| fit(title, n)).find(|t| width(t) <= room).unwrap_or_default()
}

// ---- the models

/// Event Match's list model.
unsafe fn con_ev() -> StaticModelDesc {
    let mut m = StaticModelDesc { joint: null_mut(), animjoint: null_mut(), matanim_joint: null_mut(), shapeanim_joint: null_mut() };
    lbArchive_LoadSections(
        mn_804D6BB8,
        (&raw mut m.joint).cast(),
        &[
            c"MenMainConEv_Top_joint".as_ptr().cast(),
            (&raw const m.animjoint).cast(),
            c"MenMainConEv_Top_animjoint".as_ptr().cast(),
            (&raw const m.matanim_joint).cast(),
            c"MenMainConEv_Top_matanim_joint".as_ptr().cast(),
            (&raw const m.shapeanim_joint).cast(),
            c"MenMainConEv_Top_shapeanim_joint".as_ptr().cast(),
            null(),
        ],
    );
    m
}

/// Its scroll arrows, beside `table`: its character icon, score and row marks are hidden.
pub(super) unsafe fn arrows(slot: *mut *mut HSD_GObj, table: [f32; 4]) {
    let tree = load(&con_ev());
    let g = model_new(slot, tree);
    for n in [4, 6, 10, 12] {
        show(joint_no(tree, n), false);
    }
    HSD_JObjSetTranslateX(joint_no(tree, 1), table[2] + 0.55);
    proc_new(g, swing);
}

unsafe extern "C" fn swing(g: *mut HSD_GObj) {
    mn_8022ED6C(joint_no((*g).hsd_obj.cast(), 1), &raw mut mnEvent_803EF758);
}

/// An arrow for each way it goes on: `of` rows, `lines` of them on screen.
pub(super) unsafe fn point(arrows: *mut HSD_GObj, at: &Cursor, of: usize, lines: usize) {
    let tree = (*arrows).hsd_obj.cast();
    show(joint_no(tree, 3), at.top > 0);
    show(joint_no(tree, 2), at.top + lines < of);
}

/// The tree's descriptors: made once for each width and kept, with the disc's two materials set again on each visit.
struct Plates {
    root: *mut HSD_Joint,
    /// The joints that wear the disc's materials, and their meshes.
    table: (*mut HSD_Joint, *mut HSD_DObjDesc),
    hilite: (*mut HSD_Joint, *mut HSD_DObjDesc),
}

pub(super) fn keep<T>(v: T) -> *mut T {
    Box::leak(Box::new(v))
}

pub(super) fn joint(flags: u32, x: f32, y: f32, z: f32) -> HSD_Joint {
    let mut j = HSD_Joint::zeroed();
    j.flags = flags;
    j.scale = Vec3 { x: 1.0, y: 1.0, z: 1.0 };
    j.position = Vec3 { x, y, z };
    j
}

/// A mesh of quads. `attr`: what each vertex holds after its position, as GX attribute, count and type.
pub(super) fn quads(attr: (u32, u32, u32), list: Vec<u8>) -> *mut HSD_DObjDesc {
    let vtx = |attr: u32, cnt: u32, ty: u32| {
        let mut v = HSD_VtxDescList::zeroed();
        (v.attr, v.attr_type, v.comp_cnt, v.comp_type) = (attr as _, 1, cnt as _, ty as _);
        v
    };
    let verts = keep([vtx(9, 1, 4), vtx(attr.0, attr.1, attr.2), vtx(0xff, 0, 0)]);
    let mut list = list;
    list.resize(list.len().next_multiple_of(32), 0);
    let mut p = HSD_PObjDesc::zeroed();
    p.verts = verts.cast();
    p.n_display = (list.len() / 32) as u16;
    p.display = Box::leak(list.into_boxed_slice()).as_mut_ptr();
    let mut d = HSD_DObjDesc::zeroed();
    d.pobjdesc = keep(p);
    keep(d)
}

/// The table: a left edge, the fill and a right edge out of the disc's table texture (its u 0..0.22 is the left edge,
/// 0.77..1 the right one, the fill lies just inside it; v runs up the nine rows).
fn table_list(at: [f32; 4]) -> Vec<u8> {
    let [x0, y0, x1, y1] = at;
    let mut dl = vec![0x80, 0, 12];
    for (xa, xb, ua, ub) in [(x0, x0 + EDGE, 0.0, 0.22), (x0 + EDGE, x1 - EDGE, 0.765, 0.77), (x1 - EDGE, x1, 0.77, 1.0)] {
        for (x, y, u, v) in [(xa, y0, ua, 1.0), (xb, y0, ub, 1.0), (xb, y1, ub, 0.0), (xa, y1, ua, 0.0f32)] {
            for f in [x, y, 0.0, u, v] {
                dl.extend_from_slice(&f32::to_be_bytes(f));
            }
        }
    }
    dl
}

/// Event Match's row highlight.
pub(super) const HILITE_COLOR: [u8; 4] = [255, 178, 0, 117];

/// A plain quad: left, bottom, right and top.
pub(super) fn tint_list(at: [f32; 4], color: [u8; 4]) -> Vec<u8> {
    let [x0, y0, x1, y1] = at;
    let mut dl = vec![0x80, 0, 4];
    for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
        for f in [x, y, 0.0] {
            dl.extend_from_slice(&f32::to_be_bytes(f));
        }
        dl.extend_from_slice(&color);
    }
    dl
}

unsafe fn build_plates(slot: *mut *mut HSD_GObj, table: [f32; 4]) {
    static mut MADE: BTreeMap<u32, Plates> = BTreeMap::new();
    let p = MADE.entry(table[2].to_bits()).or_insert_with(|| {
        const XLU: u32 = JOBJ_XLU as u32 | 8;
        let hilite = quads((11, 1, 5), tint_list([table[0] + EDGE - 0.1, -0.52, table[2] - EDGE + 0.1, 0.62], HILITE_COLOR));
        let table = quads((13, 1, 4), table_list(table));
        let h = keep(joint(XLU, 0.0, ROW_Y, Z + 0.1));
        let mut t = joint(XLU, 0.0, 0.0, Z);
        t.next = h;
        let t = keep(t);
        let mut root = joint((JOBJ_ROOT_OPA | JOBJ_ROOT_XLU) as u32, 0.0, 0.0, 0.0);
        root.child = t;
        Plates { root: keep(root), table: (t, table), hilite: (h, hilite) }
    });
    // the disc's table and highlight materials (panel joint 88, list joint 11)
    for (ours, from, mut n) in [(p.table, MenMainPanel_Top.joint, 88), (p.hilite, con_ev().joint, 11)] {
        let joint = desc_at(from, null_mut(), &mut n).map_or(null_mut(), |d| d.0);
        let theirs = if joint.is_null() { null_mut() } else { (*joint).u.dobjdesc };
        let mat = if theirs.is_null() { null_mut() } else { (*theirs).mobjdesc };
        // without one (a modded menu) the part is not drawn; the last visit's material is gone with its scene
        (*ours.1).mobjdesc = mat;
        (*ours.0).u.dobjdesc = if mat.is_null() { null_mut() } else { ours.1 };
    }
    model_new(slot, HSD_JObjLoadJoint(p.root));
}

#[cfg(test)]
mod tests {
    use super::super::{mnnucleus::TABLE, mnrows};
    use super::*;

    #[test]
    fn titles_end_clear_of_their_tags() {
        let ends @ [x, end] = ends(TABLE);
        for tag in ["Next launch", "Turning off", "Not loaded", "100"] {
            for title in [&"W".repeat(40), &"i".repeat(40), "Sunset Battlefield 3"] {
                let t = row_title(title, tag, ends);
                assert!(t.len() > 6 && x + width(&t) * ROW_FONT + TAG_GAP <= end - width(tag) * TAG_FONT + 0.01, "{t} {tag}");
            }
        }
        assert_eq!(row_title("Sunset Battlefield 3", "", ends), "Sunset Battlefield 3");
        // the longest rows of replays.rs
        for (title, tag) in [("Mewtwo CPU, Mewtwo CPU", "Dec 24"), ("Mewtwo, Mewtwo, Mewtwo", "Dec 24"), ("Pikachu, Pikachu, Pikachu, Pikachu", "")] {
            assert_eq!(row_title(title, tag, super::ends(mnrows::TABLE)), title);
        }
    }

    #[test]
    fn meshes_fill_their_boxes() {
        let floats = |dl: &[u8], at: usize| f32::from_be_bytes(dl[at..at + 4].try_into().unwrap());
        let t = table_list(TABLE);
        assert_eq!((t[0], t[2] as usize, t.len()), (0x80, 12, 3 + 12 * 20));
        assert_eq!((floats(&t, 3), floats(&t, 3 + 9 * 20)), (TABLE[0], TABLE[2]));
        assert_eq!(tint_list([0.0, 0.0, 1.0, 1.0], HILITE_COLOR).len(), 3 + 4 * 16);
    }
}
