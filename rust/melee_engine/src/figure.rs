//! The files behind a figure in a door of the character select (melee_modes `mnfigure.rs`): a costume and the animation its fighter
//! waits in. Like a part's look they live outside the rollback snapshots.

use crate::arena::SysScope;
use crate::archive::{decode_apart, Decoded};
use crate::gxbridge;
use crate::part_looks::target;
use melee_modes::tu::mnfigure::{Body, Figure};
use melee_runtime::dat::DatArchive;
use melee_types::*;
use std::ptr::addr_of;
use std::rc::Rc;
use std::vec::Vec;

/// The animation a fighter waits in, out of its `Pl??.dat` and `Pl??AJ.dat`: row 2 of its actions. Nana's are Popo's.
pub fn idle(data: &[u8], clips: &[u8]) -> Option<Vec<u8>> {
    action(data, clips, 2)
}

fn action(data: &[u8], clips: &[u8], index: u32) -> Option<Vec<u8>> {
    let dat = DatArchive::parse(data).ok()?;
    let row = target(&dat, dat.publics.first()?.offset + 0xC)?.checked_add(index.checked_mul(0x18)?)?;
    let word = |at: u32| Some(u32::from_be_bytes(dat.data.get(at as usize..at as usize + 4)?.try_into().ok()?) as usize);
    let (at, len) = (word(row + 4)?, word(row + 8)?);
    clips.get(at..at.checked_add(len)?).map(<[u8]>::to_vec)
}

fn root(d: &Decoded, end: &str) -> Result<*mut std::ffi::c_void, String> {
    let name = d.dat.publics.iter().map(|p| &p.name).find(|n| n.ends_with(end));
    name.and_then(|n| d.native_root(n)).ok_or_else(|| format!("no {end} in it"))
}

/// A second pose sequence for a figure. Keep both the archive and its backing bytes alive.
pub struct Action {
    pub tree: *mut FigaTree,
    _decoded: Decoded,
    _raw: Vec<u8>,
}

impl Action {
    pub fn load(data: &[u8], clips: &[u8], index: u32) -> Result<Self, String> {
        let mut raw = action(data, clips, index).ok_or("missing action")?;
        let decoded = decode_apart(&mut raw)?;
        Ok(Self { tree: root(&decoded, "_figatree")?.cast(), _decoded: decoded, _raw: raw })
    }
}

/// What a body is read from.
pub struct Source {
    pub costume: Vec<u8>,
    pub idle: Vec<u8>,
    /// The parts that are not seen at rest, by number.
    pub hidden: Vec<bool>,
}

struct Files {
    /// The costume's bytes: meshes and pictures are drawn from here while the figure is shown.
    raw: Vec<u8>,
    _idle: Vec<u8>,
    _decoded: [Decoded; 2],
}

/// A figure that was read. Only the game thread follows its pointers.
pub struct Loaded(Vec<(Body, Files)>);
unsafe impl Send for Loaded {}

/// For a worker.
pub fn load(bodies: Vec<Source>) -> Result<Loaded, String> {
    let _s = SysScope::enter();
    bodies.into_iter().map(read).collect::<Result<_, _>>().map(Loaded)
}

fn read(mut s: Source) -> Result<(Body, Files), String> {
    let (costume, clip) = (decode_apart(&mut s.costume)?, decode_apart(&mut s.idle)?);
    let joint = root(&costume, "_Share_joint")? as *mut HSD_Joint;
    let idle = root(&clip, "_figatree")? as *mut FigaTree;
    let nodes = unsafe { (0..).take_while(|&i| *(*idle).nodes.add(i) != -1).count() };
    if unsafe { solid(joint) } != nodes {
        return Err("another fighter's animation".into());
    }
    Ok((Body { joint, idle, hidden: s.hidden }, Files { raw: s.costume, _idle: s.idle, _decoded: [costume, clip] }))
}

/// Pixel settings: what a material without its own gets by its two flags (`HSD_SetupPEMode`), and an alpha of 255 in the picture,
/// which a fighter's material never writes. So nothing is drawn where a texture is empty.
const PLAIN: HSD_PEDesc = HSD_PEDesc {
    flags: 0x3f, // colour, alpha, that alpha, depth before the texture, depth test, depth
    ref0: 0,
    ref1: 0,
    dst_alpha: 255,
    r#type: 0,
    src_factor: 4,
    dst_factor: 5,
    logic_op: 15,
    z_comp: 3,
    alpha_comp0: 7,
    alpha_op: 0,
    alpha_comp1: 7,
};
static SEE_THROUGH: HSD_PEDesc = HSD_PEDesc { flags: PLAIN.flags & !8, r#type: 1, alpha_comp0: 4, alpha_comp1: 4, ..PLAIN };
static NO_DEPTH: HSD_PEDesc = HSD_PEDesc { flags: PLAIN.flags & !0x28, r#type: 1, alpha_comp0: 4, alpha_comp1: 4, ..PLAIN };
static OPAQUE: HSD_PEDesc = PLAIN;

/// Gives every material below `joint` and beside it these settings; how many joints there are.
unsafe fn solid(mut joint: *mut HSD_Joint) -> usize {
    let mut joints = 0;
    while !joint.is_null() {
        let mut part = (*joint).u.dobjdesc;
        while !part.is_null() {
            if let Some(m) = (*part).mobjdesc.as_mut() {
                let pixels = match m.rendermode & 0x6000_0000 {
                    0x4000_0000 => addr_of!(SEE_THROUGH),
                    0x6000_0000 => addr_of!(NO_DEPTH),
                    _ => addr_of!(OPAQUE),
                };
                m.pedesc = pixels.cast_mut(); // it is copied from there
            }
            part = (*part).next;
        }
        joints += 1 + solid((*joint).child);
        joint = (*joint).next;
    }
    joints
}

/// The files of a figure that is shown.
struct Shown(Vec<Files>);

impl Loaded {
    /// On the game thread, which also drops it.
    pub fn figure(self) -> Rc<Figure> {
        let (bodies, files): (Vec<_>, Vec<_>) = self.0.into_iter().unzip();
        for f in &files {
            gxbridge::register_host_range(f.raw.as_ptr(), f.raw.len());
        }
        Rc::new(Figure { bodies, keep: Box::new(Shown(files)) })
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        for f in &self.0 {
            gxbridge::unregister_host_range(f.raw.as_ptr(), f.raw.len());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_runtime::dat::DatBuilder;

    /// `joints` joints, each below the one before; the last has a part whose material has these flags.
    fn costume(joints: u32, flags: u32) -> Vec<u8> {
        let mut b = DatBuilder::new();
        let tree = b.alloc(0x40 * joints as usize, 4);
        for i in 1..joints {
            b.put_ptr(tree + 0x40 * (i - 1) + 8, tree + 0x40 * i);
        }
        let (part, material) = (b.alloc(0x10, 4), b.alloc(0x18, 4));
        b.put_ptr(tree + 0x40 * (joints - 1) + 0x10, part);
        b.put_ptr(part + 8, material);
        b.put_u32(material + 4, flags);
        b.public("PlyTest5K_Share_joint", tree);
        b.finish()
    }

    /// An animation that moves none of `joints` joints.
    fn clip(joints: usize) -> Vec<u8> {
        let mut b = DatBuilder::new();
        let (tree, nodes) = (b.alloc(0x14, 4), b.alloc(joints + 1, 4));
        b.put_f32(tree + 8, 60.0);
        b.put_ptr(tree + 0xC, nodes);
        b.put_u8(nodes + joints as u32, 0xFF);
        b.public("PlyTest5K_Share_ACTION_Wait1_figatree", tree);
        b.finish()
    }

    #[test]
    fn a_figure_loads_from_its_own_files() {
        let from = |costume, idle| load(vec![Source { costume, idle, hidden: vec![true] }]);
        for (flags, pixels) in [(0x10, addr_of!(OPAQUE)), (0x4000_0010, addr_of!(SEE_THROUGH)), (0x6000_0010, addr_of!(NO_DEPTH))] {
            let l = from(costume(3, flags), clip(3)).unwrap();
            let body = &l.0[0].0;
            let last = unsafe { &*(*(*body.joint).child).child };
            assert_eq!(unsafe { (*(*last.u.dobjdesc).mobjdesc).pedesc }.cast_const(), pixels);
            assert_eq!((unsafe { (*body.idle).frames }, &body.hidden[..]), (60.0, &[true][..]));
        }
        assert_eq!(from(costume(3, 0), clip(4)).err().unwrap(), "another fighter's animation");
        assert!(from(clip(3), clip(3)).is_err() && from(costume(3, 0), costume(3, 0)).is_err() && from(vec![0; 7], clip(3)).is_err());
    }

    #[test]
    fn the_idle_animation_is_the_third_action() {
        let mut b = DatBuilder::new();
        let (root, rows) = (b.alloc(0x60, 4), b.alloc(3 * 0x18, 4));
        b.put_ptr(root + 0xC, rows);
        b.put_u32(rows + 2 * 0x18 + 4, 2);
        b.put_u32(rows + 2 * 0x18 + 8, 3);
        b.public("ftDataTest", root);
        let data = b.finish();
        assert_eq!(idle(&data, &[1, 2, 3, 4, 5, 6]), Some(vec![3, 4, 5]));
        assert_eq!(idle(&data, &[1, 2, 3, 4]), None);
    }
}
