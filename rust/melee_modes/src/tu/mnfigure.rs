//! port: a fighter standing in a door of the character select: a costume's model in the animation it waits in, drawn into a picture that
//! takes the place of the door's portrait. The page (`mncharsel_looks.rs`) says which one and from where; `melee_engine::figure` reads
//! the files.
#![allow(non_snake_case, clippy::missing_safety_doc)]

use super::hsd::HSD_JObjSetTranslate;
use super::menu_parts::{gobj_free, gobj_new, Picture};
use super::mnevent::ext::{HSD_GObjObject_80390A70, HSD_JObjAnimAll, HSD_JObjLoadJoint, HSD_JObjReqAnimAll};
use super::wardrobe::Shot;
use core::ptr::{addr_of, addr_of_mut, null, null_mut};
use melee_runtime::tu::displayfunc_native::HSD_SetEraseColor;
use melee_runtime::tu::dobj::hsd::HSD_DObjSetFlags;
use melee_runtime::tu::gobj::HSD_GObj_80390EB8;
use melee_runtime::tu::gobj_native::HSD_GObj_CameraKind;
use melee_runtime::tu::gobjgxlink::GObj_SetupGXLinkMaxSorted;
use melee_runtime::tu::initialize::{ext::GXSetPixelFmt, HSD_StartRender};
use melee_runtime::tu::jobj::{HSD_JObjDispAll, HSD_JObjRemoveAll_ptr};
use melee_runtime::tu::lbanim::lbAnim_8001E6D8;
use melee_runtime::tu::tobj::HSD_ImageDescCopyFromEFB;
use melee_runtime::tu::{cobj, cobj_world, lobj};
use melee_types::*;
use std::any::Any;
use std::rc::Rc;
use std::vec::Vec;

/// One fighter, or both Ice Climbers, read by a worker.
pub struct Figure {
    pub bodies: Vec<Body>,
    /// What the bodies' pointers lead to.
    pub keep: Box<dyn Any>,
}

pub struct Body {
    pub joint: *mut HSD_Joint,
    /// One node for each joint, depth first.
    pub idle: *mut FigaTree,
    /// The parts that are not seen at rest, by number.
    pub hidden: Vec<bool>,
}

/// A portrait's.
const SIZE: [u16; 2] = [136, 188];
/// How far the camera opens from top to bottom, in degrees.
const OPENING: f32 = 25.0;
/// Frames from one shot to the next, and until that has surely been drawn: the renderer can be some frames behind.
const TURN: u32 = 15;
const DRAWN: u32 = TURN + 4;
/// Where the second Ice Climber stands. The shots of the first one are taken with both (`lead/views.py`).
const BESIDE: Vec3 = Vec3 { x: 7.0, y: 0.0, z: -1.5 };

/// A figure with its camera, its lights and the picture they make, for one door. The box keeps its address: the engine clears `gobj`
/// when it destroys the object, and [`pass`] finds the rest by it.
#[repr(C)]
pub struct Stand {
    gobj: *mut HSD_GObj,
    cam: *mut HSD_CObj,
    /// Ambient, then a lamp that moves with the camera.
    lights: *mut HSD_LObj,
    pub trees: Vec<*mut HSD_JObj>,
    figure: Option<Rc<Figure>>,
    /// Of the animation.
    frame: f32,
    from: Shot,
    to: Shot,
    /// Frames on the way, up to [`DRAWN`].
    turned: u32,
    pic: Picture,
    /// Drawn with the first figure, whose tree it gets: the props of a skin.
    pub with: Option<Box<dyn Fn(&Mtx, *mut HSD_JObj)>>,
}

pub unsafe fn light(kind: i32, grey: u8, next: *mut HSD_LObj) -> *mut HSD_LObj {
    let l = lobj::HSD_LObjAlloc();
    lobj::HSD_LObjSetFlags(l, kind as u32);
    lobj::HSD_LObjSetColor(l, GXColor { r: grey, g: grey, b: grey, a: 255 });
    (*l).next = next;
    l
}

impl Stand {
    pub unsafe fn new(at: Shot) -> Box<Stand> {
        let [w, h] = SIZE;
        let cam = cobj::HSD_CObjAlloc();
        cobj::HSD_CObjSetViewport(cam, &_HSD_RectS16 { xmin: 0, xmax: w as i16, ymin: 0, ymax: h as i16 });
        cobj::HSD_CObjSetScissor(cam, &_Scissor { left: 0, right: w, top: 0, bottom: h });
        cobj::HSD_CObjSetNear(cam, 1.0);
        cobj::HSD_CObjSetFar(cam, 1000.0);
        cobj::HSD_CObjSetPerspective(cam, OPENING, w as f32 / h as f32);
        // the pair of Yoshi's Story
        let lights = light(LOBJ_AMBIENT | LOBJ_DIFFUSE, 0xcc, light(LOBJ_INFINITE | LOBJ_DIFFUSE | LOBJ_SPECULAR, 0xdc, null_mut()));
        let pic = Picture::new(w as usize, h as usize, 6);
        let mut s = Box::new(Stand { gobj: null_mut(), cam, lights, trees: Vec::new(), figure: None, frame: 0.0, from: at, to: at, turned: TURN, pic, with: None });
        let g = gobj_new(addr_of_mut!(s.gobj), 2, 3);
        HSD_GObjObject_80390A70(g, HSD_GObj_CameraKind, cam.cast());
        // before the select's camera
        GObj_SetupGXLinkMaxSorted(g, Some(pass), 0);
        s
    }

    /// Stands there from now on, in the pose the last one was in.
    pub unsafe fn show(&mut self, figure: &Rc<Figure>) {
        if self.figure.as_ref().is_some_and(|f| Rc::ptr_eq(f, figure)) {
            return;
        }
        self.clear();
        self.trees = figure.bodies.iter().map(|b| b.stand(self.frame)).collect();
        self.figure = Some(figure.clone());
        self.turned = self.turned.min(TURN);
    }

    pub fn look(&mut self, at: Shot) {
        if self.to != at {
            (self.from, self.to, self.turned) = (self.shot(), at, 0);
        }
    }

    fn shot(&self) -> Shot {
        self.from.toward(self.to, self.turned.min(TURN) as f32 / TURN as f32) // semantics: allow(menu drawing)
    }

    /// Once a frame. The animation starts again at its end.
    pub unsafe fn step(&mut self) {
        let Some(f) = &self.figure else { return };
        self.frame += 1.0;
        let over = self.frame >= (*f.bodies[0].idle).frames;
        if over {
            self.frame = 0.0;
        }
        for (i, &tree) in self.trees.iter().enumerate() {
            if over {
                HSD_JObjReqAnimAll(tree, 0.0);
            }
            HSD_JObjAnimAll(tree);
            if i > 0 {
                HSD_JObjSetTranslate(tree, &BESIDE);
            }
        }
        self.turned = (self.turned + 1).min(DRAWN);
        let Shot { from, at, half } = self.shot();
        let (sin, cos) = from.to_radians().sin_cos(); // semantics: allow(menu drawing)
        let far = half / (OPENING / 2.0).to_radians().tan(); // semantics: allow(menu drawing)
        // to the camera's right, up, and towards it
        let way = |right: f32, up: f32, near: f32| [right * cos + near * sin, up, near * cos - right * sin];
        let vec = |v: [f32; 3]| Vec3 { x: v[0], y: v[1], z: v[2] };
        let eye = way(0.0, 0.0, far);
        cobj_world::HSD_CObjSetInterest(self.cam, &mut vec(at));
        cobj_world::HSD_CObjSetEyePosition(self.cam, &mut vec(std::array::from_fn(|i| at[i] + eye[i])));
        lobj::HSD_LObjSetPosition((*self.lights).next, &vec(way(-5.0, 8.0, 7.0)));
    }

    /// None: no figure yet.
    pub fn desc(&mut self) -> Option<*mut HSD_ImageDesc> {
        self.figure.is_some().then(|| self.pic.desc())
    }

    /// Where the renderer draws the picture, once it shows this figure from this place.
    pub unsafe fn drawn(&mut self) -> Option<u64> {
        self.desc().filter(|_| self.turned == DRAWN).map(|d| (*d).image_ptr as u64)
    }

    unsafe fn clear(&mut self) {
        self.trees.drain(..).for_each(|t| HSD_JObjRemoveAll_ptr(t));
        self.figure = None;
    }

    /// Free everything; how many objects are still there.
    pub unsafe fn free(&mut self) -> usize {
        self.clear();
        lobj::HSD_LObjRemoveAll(self.lights);
        gobj_free(self.gobj);
        // the engine writes it from outside
        !addr_of!(self.gobj).read_volatile().is_null() as usize
    }
}

/// The picture, then a clean screen again for the select.
unsafe extern "C" fn pass(gobj: *mut HSD_GObj, _: isize) {
    let s = &mut *(*gobj).user_data.cast::<Stand>();
    if s.trees.is_empty() {
        return;
    }
    HSD_StartRender(HSD_RP_OFFSCREEN);
    // the copy has an alpha only in this format
    GXSetPixelFmt(GX_PF_RGBA6_Z24 as u32, GX_ZC_LINEAR as u32);
    if cobj::HSD_CObjSetCurrent(s.cam) {
        HSD_SetEraseColor(0, 0, 0, 0);
        cobj::HSD_CObjEraseScreen(s.cam, 1, 1, 1);
        lobj::HSD_LObj_803668EC(s.lights);
        lobj::HSD_LObjSetupInit(s.cam);
        for i in 0..3 {
            for &tree in &s.trees {
                HSD_JObjDispAll(tree, null(), HSD_GObj_80390EB8(i), 0);
            }
        }
        if let Some(draw) = &s.with {
            draw(&(*s.cam).view_mtx, s.trees[0]);
        }
        // this draws the see-through parts
        cobj::HSD_CObjEndCurrent();
        HSD_ImageDescCopyFromEFB(s.pic.desc(), 0, 0, 1, 0);
    }
    HSD_StartRender(HSD_RP_SCREEN);
}

impl Body {
    pub unsafe fn stand(&self, frame: f32) -> *mut HSD_JObj {
        let tree = HSD_JObjLoadJoint(self.joint);
        // the parts are numbered depth first too
        let (mut node, mut track, mut part) = ((*self.idle).nodes, (*self.idle).tracks, 0);
        each(tree, &mut |joint| {
            let tracks = *node;
            if tracks != 0 {
                lbAnim_8001E6D8(joint, self.idle, track, tracks);
            }
            (node, track) = (node.add(1), track.add(tracks as usize));
            let mut d = (*joint).u.dobj;
            while !d.is_null() {
                if self.hidden.get(part) == Some(&true) {
                    HSD_DObjSetFlags(d, DOBJ_HIDDEN as u32);
                }
                (d, part) = ((*d).next, part + 1);
            }
        });
        HSD_JObjReqAnimAll(tree, frame);
        HSD_JObjAnimAll(tree);
        tree
    }
}

/// Every joint of a fighter's tree, depth first. It has no instances, splines or particles.
unsafe fn each(mut joint: *mut HSD_JObj, f: &mut dyn FnMut(*mut HSD_JObj)) {
    while !joint.is_null() {
        f(joint);
        each((*joint).child, f);
        joint = (*joint).next;
    }
}
