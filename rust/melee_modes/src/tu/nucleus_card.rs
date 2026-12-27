//! The mod browser's preview card (codex/mod-browser-probe): clean-room procedural HSD descriptors, no disc data.
//! A JObj whose DObj is an inset image quad and four sloped rim faces (real 3D geometry), with an unlit material and
//! a TObj over an 8x8 GX RGB5A3 placeholder texture generated here (two colours, not a Nucleus thumbnail).
//!
//! One builder serves both users through [`CardSink`]: the offscreen probe (melee mn_nucleus_probe.rs) writes it into
//! its in-memory archive image, and the CSS quick-vault drawer (mncharsel.rs) writes a [`DatBuilder`] archive,
//! decodes it like any archive and loads it with `HSD_JObjLoadJoint`.

use melee_runtime::dat::DatBuilder;

const GX_TF_RGB5A3: u32 = 5;
const GX_TG_TEX0: u32 = 4;
const GX_LINEAR: u32 = 1;
const GX_VA_POS: u32 = 9;
const GX_VA_TEX0: u32 = 13;
const GX_VA_NULL: u32 = 0xFF;
const GX_DIRECT: u32 = 1;
const GX_POS_XYZ: u32 = 1;
const GX_TEX_ST: u32 = 1;
const GX_F32: u32 = 4;
const GX_QUADS: u8 = 0x80;
/// jobj.h `JOBJ_OPA`.
const JOBJ_OPA: u32 = 1 << 18;

/// The opaque RGB5A3 colours of the probe's card (cyan / cobalt) and of the drawer plate (two navies).
pub const CARD_COLORS: [u16; 2] = [0x83ff, 0x9599];
pub const PLATE_COLORS: [u16; 2] = [0x8cef, 0x88ab];

/// The public symbol of the card's root joint in a [`card_archive`].
pub const CARD_SYMBOL: &str = "NucleusCard_joint";

/// Where the card's descriptors are written: an archive image's allocator, its big-endian stores and its pointers
/// (an archive records a relocation; the probe's image just stores the offset).
pub trait CardSink {
    fn alloc(&mut self, n: usize) -> u32;
    fn bytes(&mut self, at: u32, v: &[u8]);
    fn ptr(&mut self, at: u32, target: u32);
    fn word(&mut self, at: u32, v: u32) {
        self.bytes(at, &v.to_be_bytes());
    }
    fn float(&mut self, at: u32, v: f32) {
        self.word(at, v.to_bits());
    }
}

impl CardSink for DatBuilder {
    fn alloc(&mut self, n: usize) -> u32 {
        DatBuilder::alloc(self, n, 32)
    }
    fn bytes(&mut self, at: u32, v: &[u8]) {
        for (i, b) in v.iter().enumerate() {
            self.put_u8(at + i as u32, *b);
        }
    }
    fn ptr(&mut self, at: u32, target: u32) {
        self.put_ptr(at, target);
    }
}

/// The card's 8x8 texture: four 4x4 RGB5A3 tiles, `colors[0]` on every third texel diagonal, `colors[1]` elsewhere.
pub fn card_texels(colors: [u16; 2]) -> [u8; 128] {
    let mut px = [0u8; 128];
    for tile in 0..4 {
        for y in 0..4 {
            for x in 0..4 {
                let n = tile * 16 + y * 4 + x;
                let c = colors[usize::from((tile + x + y) % 3 != 0)];
                px[n * 2..n * 2 + 2].copy_from_slice(&c.to_be_bytes());
            }
        }
    }
    px
}

/// The card's display list: five GX_QUADS of position + UV (f32, direct), 20 vertices.
pub fn card_display_list() -> Vec<u8> {
    let mut dl = vec![GX_QUADS, 0, 20];
    let mut quad = |points: [[f32; 3]; 4]| {
        for (v, uv) in points.iter().zip([[0., 0.], [1., 0.], [1., 1.], [0., 1.]]) {
            for f in v.iter().chain(uv.iter()) {
                dl.extend_from_slice(&f.to_be_bytes());
            }
        }
    };
    // inset image, then the four sloped rim faces
    quad([[-8., -5., 1.], [8., -5., 1.], [8., 5., 1.], [-8., 5., 1.]]);
    quad([[-9., -6., 0.], [9., -6., 0.], [8., -5., 1.], [-8., -5., 1.]]);
    quad([[8., -5., 1.], [9., -6., 0.], [9., 6., 0.], [8., 5., 1.]]);
    quad([[-8., 5., 1.], [8., 5., 1.], [9., 6., 0.], [-9., 6., 0.]]);
    quad([[-9., -6., 0.], [-8., -5., 1.], [-8., 5., 1.], [-9., 6., 0.]]);
    dl
}

/// The quick-vault drawer's portrait: the card's inset quad alone, a little in front of it, its V flipped so an image
/// (the skin's CSP, swapped in as the TObj's image at run time) stands upright; 4 vertices.
pub fn portrait_display_list() -> Vec<u8> {
    let mut dl = vec![GX_QUADS, 0, 4];
    for (v, uv) in [[-8., -5., 1.05], [8., -5., 1.05], [8., 5., 1.05], [-8., 5., 1.05f32]].iter().zip([[0., 1.], [1., 1.], [1., 0.], [0., 0.0f32]]) {
        for f in v.iter().chain(uv.iter()) {
            dl.extend_from_slice(&f.to_be_bytes());
        }
    }
    dl
}

/// Which mesh [`write_card_shape`] writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// The inset image and its four rim faces ([`card_display_list`]).
    Card,
    /// The inset alone, upright UVs ([`portrait_display_list`]).
    Portrait,
}

/// Write the card into `d`; returns its root `HSD_Joint` (no translation; the caller places it).
pub fn write_card<S: CardSink>(d: &mut S, colors: [u16; 2]) -> u32 {
    write_card_shape(d, colors, Shape::Card)
}

/// [`write_card`] with the mesh `shape`.
pub fn write_card_shape<S: CardSink>(d: &mut S, colors: [u16; 2], shape: Shape) -> u32 {
    let pixels = d.alloc(128);
    d.bytes(pixels, &card_texels(colors));
    // HSD_ImageDesc: image_ptr, width, height, format
    let image = d.alloc(24);
    d.ptr(image, pixels);
    d.word(image + 4, (8 << 16) | 8);
    d.word(image + 8, GX_TF_RGB5A3);
    // HSD_TObjDesc
    let tex = d.alloc(0x5c);
    d.word(tex + 12, GX_TG_TEX0);
    for p in [0x1c, 0x20, 0x24, 0x44] {
        d.float(tex + p, 1.0);
    }
    d.bytes(tex + 0x3c, &[1, 1]);
    d.word(tex + 0x40, 0x45_0010); // colour map replace, alpha modulate, diffuse lightmap; UV coordinates
    d.word(tex + 0x48, GX_LINEAR);
    d.ptr(tex + 0x4c, image);
    // HSD_Material: ambient, diffuse, specular, alpha, shininess
    let mat = d.alloc(20);
    d.word(mat, 0xffff_ffff);
    d.word(mat + 4, 0xffff_ffff);
    d.word(mat + 8, 0xc0e8_ffff);
    d.float(mat + 12, 1.0);
    d.float(mat + 16, 32.0);
    // HSD_MObjDesc: RENDER_CONSTANT (0, unlit: the mesh has no normals, a lit material would come out black)
    let mo = d.alloc(24);
    d.word(mo + 4, 0);
    d.ptr(mo + 8, tex);
    d.ptr(mo + 12, mat);
    // HSD_VtxDescList: POS and TEX0 direct f32, then the terminator
    let verts = d.alloc(72);
    for (i, (attr, cnt)) in [(GX_VA_POS, GX_POS_XYZ), (GX_VA_TEX0, GX_TEX_ST)].iter().enumerate() {
        let p = verts + i as u32 * 24;
        for (off, v) in [(0, *attr), (4, GX_DIRECT), (8, *cnt), (12, GX_F32)] {
            d.word(p + off, v);
        }
    }
    d.word(verts + 48, GX_VA_NULL);
    let dl = match shape {
        Shape::Card => card_display_list(),
        Shape::Portrait => portrait_display_list(),
    };
    let blocks = dl.len().div_ceil(32);
    let display = d.alloc(blocks * 32);
    d.bytes(display, &dl);
    // HSD_PObjDesc: flags 0 (no POBJ_CULLBACK: double-sided), n_display in 32-byte blocks
    let po = d.alloc(24);
    d.ptr(po + 8, verts);
    d.word(po + 12, blocks as u32);
    d.ptr(po + 16, display);
    // HSD_DObjDesc
    let dobj = d.alloc(16);
    d.ptr(dobj + 8, mo);
    d.ptr(dobj + 12, po);
    // HSD_Joint: opaque, unit scale, a slight Y tilt
    let j = d.alloc(64);
    d.word(j + 4, JOBJ_OPA);
    d.ptr(j + 16, dobj);
    d.float(j + 0x18, -0.12);
    for p in [0x20, 0x24, 0x28] {
        d.float(j + p, 1.0);
    }
    j
}

/// A complete archive holding one card under [`CARD_SYMBOL`].
pub fn card_archive(colors: [u16; 2]) -> Vec<u8> {
    card_archive_shape(colors, Shape::Card)
}

/// [`card_archive`] with the mesh `shape`.
pub fn card_archive_shape(colors: [u16; 2], shape: Shape) -> Vec<u8> {
    let mut b = DatBuilder::new();
    // keep every descriptor off data offset 0
    let _ = DatBuilder::alloc(&mut b, 32, 32);
    let j = write_card_shape(&mut b, colors, shape);
    b.public(CARD_SYMBOL, j);
    b.finish()
}

/// The card decoded to native HSD descriptors for `HSD_JObjLoadJoint`, kept for the process (call once; the arena
/// and the raw block the texel and display-list pointers address are leaked on purpose, as the engine's loaded
/// archives keep theirs).
pub fn card_joint(colors: [u16; 2]) -> Option<*mut melee_types::HSD_Joint> {
    card_joint_shape(colors, Shape::Card)
}

/// [`card_joint`] with the mesh `shape`.
pub fn card_joint_shape(colors: [u16; 2], shape: Shape) -> Option<*mut melee_types::HSD_Joint> {
    let a = melee_runtime::dat::DatArchive::parse(&card_archive_shape(colors, shape)).ok()?;
    let off = a.public_offset(CARD_SYMBOL)?;
    let raw: &'static [u8] = Box::leak(a.data.clone().into_boxed_slice());
    let mut d = a.decoder();
    // blob pointers (the texels, the display list) point into the raw block
    d.set_raw_base(raw.as_ptr() as usize);
    let root = d.object::<melee_types::HSD_Joint>(off);
    let (arena, _issues) = d.finish();
    core::mem::forget(arena);
    (!root.is_null()).then_some(root)
}

/// A loaded joint's first texture (null when `j` has none).
pub unsafe fn first_tobj(j: *mut melee_types::HSD_JObj) -> *mut melee_types::HSD_TObj {
    if j.is_null() || (*j).u.dobj.is_null() || (*(*j).u.dobj).mobj.is_null() {
        return core::ptr::null_mut();
    }
    (*(*(*j).u.dobj).mobj).tobj
}

/// The image a loaded card shows.
pub unsafe fn card_image(j: *mut melee_types::HSD_JObj) -> *mut melee_types::HSD_ImageDesc {
    let t = first_tobj(j);
    if t.is_null() { core::ptr::null_mut() } else { (*t).imagedesc }
}

/// Show `img` on a loaded card; `img` must outlive the card or be replaced first.
pub unsafe fn set_card_image(j: *mut melee_types::HSD_JObj, img: *mut melee_types::HSD_ImageDesc) {
    let t = first_tobj(j);
    if !t.is_null() && !img.is_null() {
        (*t).imagedesc = img;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_runtime::dat::DatArchive;
    use melee_types::{HSD_Joint, GX_TF_RGB5A3 as TF};

    #[test]
    fn card_archive_decodes_to_a_textured_joint() {
        // the archive itself parses and names the card
        let a = DatArchive::parse(&card_archive(CARD_COLORS)).expect("archive");
        assert!(a.public_offset(CARD_SYMBOL).is_some());
        let j: *mut HSD_Joint = card_joint(CARD_COLORS).expect("card joint");
        unsafe {
            assert_eq!((*j).flags, JOBJ_OPA);
            assert_eq!(((*j).scale.x, (*j).rotation.y), (1.0, -0.12));
            let dobj = (*j).u.dobjdesc;
            assert!(!dobj.is_null());
            let mobj = (*dobj).mobjdesc;
            let pobj = (*dobj).pobjdesc;
            assert!(!mobj.is_null() && !pobj.is_null());
            assert_eq!((*mobj).rendermode, 0, "unlit");
            assert_eq!((*pobj).flags, 0, "double-sided");
            let tobj = (*mobj).texdesc;
            assert!(!tobj.is_null());
            let img = (*tobj).imagedesc;
            assert!(!img.is_null());
            assert_eq!(((*img).width, (*img).height, (*img).format as u32), (8, 8, TF as u32));
            // the texels, read through the decoded pointer
            assert!(!(*img).image_ptr.is_null());
            let px = core::slice::from_raw_parts((*img).image_ptr, 128);
            assert_eq!(px, &card_texels(CARD_COLORS)[..]);
            let dl = (*pobj).display as *const u8;
            assert!(!dl.is_null());
            assert_eq!(core::slice::from_raw_parts(dl, 3), &[GX_QUADS, 0, 20]);
        }
    }

    #[test]
    fn portrait_is_the_inset_alone_upright() {
        let dl = portrait_display_list();
        assert_eq!((dl[0], dl[2], dl.len()), (GX_QUADS, 4, 3 + 4 * 5 * 4));
        let f = |i: usize| f32::from_be_bytes(dl[3 + i * 4..7 + i * 4].try_into().unwrap());
        // vertex 0: bottom-left (y -5) takes the image's bottom (v 1); vertex 3: top-left (y 5) its top (v 0)
        assert_eq!((f(1), f(4)), (-5.0, 1.0));
        assert_eq!((f(15 + 1), f(15 + 4)), (5.0, 0.0));
        let j = card_joint_shape(CARD_COLORS, Shape::Portrait).expect("portrait joint");
        unsafe {
            let pobj = (*(*j).u.dobjdesc).pobjdesc;
            assert_eq!(core::slice::from_raw_parts((*pobj).display as *const u8, 3), &[GX_QUADS, 0, 4]);
        }
    }

    #[test]
    fn texels_and_display_list() {
        let t = card_texels([0x1111, 0x2222]);
        assert_eq!(&t[0..2], &[0x11, 0x11]); // tile 0, (0,0): every third diagonal
        assert_eq!(&t[2..4], &[0x22, 0x22]);
        let dl = card_display_list();
        assert_eq!((dl[0], dl[2]), (GX_QUADS, 20));
        assert_eq!(dl.len(), 3 + 20 * 5 * 4);
    }
}
