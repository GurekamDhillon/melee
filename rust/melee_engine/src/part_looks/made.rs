//! `MELEE_PART_TEST=1`: every port's articles draw a look made from the disc's own (same bones, every mesh twice, other
//! colours, longer material animations, every joint drawn), and every sword trail has other colours. `MELEE_PART_TEST=2`:
//! no meshes, no material animations and no joint drawn at all. `MELEE_PART_TEST=<folder>`: the installer's own files. The proof that a look cannot reach the simulation: a run's hashes are the same with and
//! without it. `melee` leaves the call to [`install`] out of real-net builds.

use super::*;
use melee_runtime::jobj::{JOBJ_PTCL, JOBJ_SPLINE};
use std::collections::HashMap;

/// By fighter; and what each article's look was made from.
#[derive(Default)]
struct Made {
    looks: HashMap<i32, Vec<(Part, Arc<PartLook>)>>,
    from: HashMap<(i32, u8), (*mut Article, Source)>,
}
static MADE: SysStatic<Made> = SysStatic::new(Made::default);

/// Before the engine boots.
pub fn install() {
    let make = match std::env::var("MELEE_PART_TEST").ok().as_deref() {
        Some("1") => make::<false>,
        Some("2") => make::<true>,
        Some(dir) => return files(dir),
        None => return,
    };
    unsafe { melee_items::tu::item::PART_ARTICLE = Some(make) };
    let trail = Arc::new(PartLook { joint: null_mut(), matanims: Vec::new(), trail: Some([255, 40, 0, 255, 0, 0, 0, 255, 255]), file: None });
    for fighter in [Ft_Kind_Mars, Ft_Kind_Emblem, Ft_Kind_Link, Ft_Kind_CLink] {
        add(fighter as i32, Part::Trail, trail.clone());
    }
}

/// The looks in a folder, named `<FighterKind>-<slot, or trail>.dat`.
fn files(dir: &str) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let Some((fighter, part)) = name.strip_suffix(".dat").and_then(|n| n.split_once('-')) else { continue };
        let part = part.parse().map_or(Part::Trail, Part::Item);
        let look = load(&std::fs::read(f.path()).unwrap()).unwrap();
        eprintln!("part test: {name}: {} material animations", look.matanims.iter().filter(|m| !m.is_null()).count());
        add(fighter.parse().unwrap(), part, Arc::new(look));
    }
}

/// The same look for every port.
fn add(fighter: i32, part: Part, look: Arc<PartLook>) {
    let looks = MADE.with(|m| {
        let l = m.looks.entry(fighter).or_default();
        l.retain(|x| x.0 != part);
        l.push((part, look));
        l.clone()
    });
    for port in 0..6 {
        put(port, fighter, looks.clone());
    }
}

unsafe fn make<const BARE: bool>(parent: *mut HSD_GObj, disc: *mut Article) -> *mut Article {
    let slots = |f: i32| items_table(f).map_or(0, |(dat, items)| (Bounds::of(dat, 0).extent(items) / 4) as u8);
    let _s = SysScope::enter();
    let found = (0..Ft_Kind_Mex0 as i32).filter(|&f| !gFtDataList[f as usize].is_null()).find_map(|f| Some((f, (0..slots(f)).find(|&s| slot_article(f, s) == disc)?)));
    if let Some((fighter, slot)) = found {
        let from = (disc, source(disc));
        if MADE.with(|m| m.from.insert((fighter, slot), from)) != Some(from) {
            let mut c = Copier { bare: BARE, meshes: 0, joints: HashMap::new(), anims: HashMap::new() };
            let joint = c.joint((*(*disc).x10_modelDesc).x0_joint);
            let list = (*disc).xC_itemStates as *const ItemStateDesc;
            let n = items_table(fighter).filter(|_| !list.is_null()).map_or(0, |(dat, items)| states(dat, items, slot));
            let matanims = (0..n).map(|i| c.matanim((*list.add(i)).x4_matanim_joint)).collect();
            eprintln!("part test: fighter {fighter} slot {slot} joints {} meshes {} states {n} animated {}", c.joints.len(), c.meshes, c.anims.len());
            add(fighter, Part::Item(slot), Arc::new(PartLook { joint, matanims, trail: None, file: None }));
        }
    }
    item_article(parent, disc)
}

/// A copy of `p` in host memory, for the rest of the run.
unsafe fn copy<T: Copy>(p: *mut T) -> *mut T {
    Box::leak(Box::new(*p))
}

struct Copier {
    bare: bool,
    meshes: usize,
    /// By the disc's: meshes point back at joints.
    joints: HashMap<*mut HSD_Joint, *mut HSD_Joint>,
    /// By the disc's: a state the file does not have decodes from its neighbour and may loop.
    anims: HashMap<*mut HSD_MatAnimJoint, *mut HSD_MatAnimJoint>,
}

impl Copier {
    unsafe fn joint(&mut self, old: *mut HSD_Joint) -> *mut HSD_Joint {
        if old.is_null() {
            return null_mut();
        }
        if let Some(&new) = self.joints.get(&old) {
            return new;
        }
        let new = copy(old);
        self.joints.insert(old, new);
        // drawing a joint, even without a mesh, makes its matrix, and the next logic frame reads whether that was done
        const DRAWN: u32 = 7 << 18 | 7 << 28; // JOBJ_OPA, XLU, TEXEDGE and the same for what hangs below
        (*new).flags = if self.bare { (*new).flags & !DRAWN } else { (*new).flags | DRAWN };
        (*new).child = self.joint((*old).child);
        (*new).next = self.joint((*old).next);
        if (*old).flags & (JOBJ_SPLINE | JOBJ_PTCL) == 0 {
            (*new).u.dobjdesc = self.meshes((*old).u.dobjdesc);
        }
        new
    }

    unsafe fn meshes(&mut self, old: *mut HSD_DObjDesc) -> *mut HSD_DObjDesc {
        let mut head = null_mut();
        let mut at = &raw mut head;
        for pass in 0..if self.bare { 0 } else { 2 } {
            let mut d = old;
            while !d.is_null() {
                self.meshes += 1;
                *at = copy(d);
                let new = *at;
                if !(*new).mobjdesc.is_null() {
                    (*new).mobjdesc = copy((*new).mobjdesc);
                    if !(*(*new).mobjdesc).mat.is_null() {
                        let mat = copy((*(*new).mobjdesc).mat);
                        (*mat).diffuse = _GXColor { r: 255, g: 60 * pass, b: 200, a: (*mat).diffuse.a };
                        (*(*new).mobjdesc).mat = mat;
                    }
                }
                self.polygons(&raw mut (*new).pobjdesc);
                at = &raw mut (*new).next;
                *at = null_mut();
                d = (*d).next;
            }
        }
        head
    }

    unsafe fn polygons(&mut self, mut at: *mut *mut HSD_PObjDesc) {
        while !(*at).is_null() {
            *at = copy(*at);
            let p = *at;
            match (*p).flags & 0x3000 {
                0 => (*p).u.joint = self.joint((*p).u.joint),
                0x2000 => {
                    let mut lists = Vec::new();
                    let mut l = (*p).u.envelope_p as *const *const HSD_EnvelopeDesc;
                    while !l.is_null() && !(*l).is_null() {
                        let mut list = Vec::new();
                        let mut e = *l;
                        while !(*e).joint.is_null() {
                            list.push(HSD_EnvelopeDesc { joint: self.joint((*e).joint), weight: (*e).weight });
                            e = e.add(1);
                        }
                        list.push(HSD_EnvelopeDesc { joint: null_mut(), weight: 0.0 });
                        lists.push(list.leak().as_mut_ptr());
                        l = l.add(1);
                    }
                    lists.push(null_mut());
                    (*p).u.envelope_p = lists.leak().as_mut_ptr() as _;
                }
                _ => {}
            }
            at = &raw mut (*p).next;
        }
    }

    unsafe fn matanim(&mut self, old: *mut HSD_MatAnimJoint) -> *mut HSD_MatAnimJoint {
        if old.is_null() || self.bare {
            return null_mut();
        }
        if let Some(&new) = self.anims.get(&old) {
            return new;
        }
        let new = copy(old);
        self.anims.insert(old, new);
        (*new).child = self.matanim((*old).child);
        (*new).next = self.matanim((*old).next);
        // the meshes are there twice, so their animations are too
        let mut at = &raw mut (*new).matanim;
        for _ in 0..2 {
            let mut m = (*old).matanim;
            while !m.is_null() {
                *at = copy(m);
                longer(&raw mut (**at).aobjdesc);
                let mut t = &raw mut (**at).texanim;
                while !(*t).is_null() {
                    *t = copy(*t);
                    longer(&raw mut (**t).aobjdesc);
                    t = &raw mut (**t).next;
                }
                at = &raw mut (**at).next;
                *at = null_mut();
                m = (*m).next;
            }
        }
        new
    }
}

unsafe fn longer(anim: *mut *mut HSD_AObjDesc) {
    if !(*anim).is_null() {
        *anim = copy(*anim);
        (**anim).end_frame = (**anim).end_frame * 2.0 + 7.0;
    }
}
