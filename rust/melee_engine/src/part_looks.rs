//! Another look for a part of a fighter (its laser's model, its sword trail's colours), chosen per port. Looks only: the
//! bones equal the disc's, and joint animations, scripts and attributes stay the disc's.
//!
//! Everything here lives outside the rollback snapshots ([`SysStatic`]), and [`set`] waits for the match and the online
//! session to end. So an item that a rollback creates again gets the same model at the same address.

use crate::arena::{SysScope, SysStatic};
use crate::archive::Decoded;
use crate::dat_custom::{Bounds, STATE_LIST};
use crate::gxbridge;
use core::ptr::null_mut;
use melee_core::gc::GcLayout;
use melee_fighter::tu::ftdata::{ftData_803C1F40, gFtDataList};
use melee_runtime::dat::DatArchive;
use melee_types::*;
use std::sync::Arc;
use std::vec::Vec;

pub mod made;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Part {
    /// The slot in the fighter's `x48_items`.
    Item(u8),
    Trail,
}

/// A decoded look in host memory, at one address until no match uses it.
pub struct PartLook {
    pub joint: *mut HSD_Joint,
    /// By item state; null: none.
    pub matanims: Vec<*mut HSD_MatAnimJoint>,
    /// `SwordAttrs` x8 to x10.
    pub trail: Option<[u8; 9]>,
    /// What the pointers lead to. None: they are not a file's.
    file: Option<LookFile>,
}
// made by a worker and handed over whole; only the game thread follows the pointers
unsafe impl Send for PartLook {}
unsafe impl Sync for PartLook {}

struct LookFile {
    /// Meshes and pictures are drawn from here, while the look is chosen.
    raw: Vec<u8>,
    _decoded: Decoded,
}

/// A look from the small file the installer wrote (`melee::nucleus::parts`). For a worker.
pub fn load(dat: &[u8]) -> Result<PartLook, String> {
    let _s = SysScope::enter();
    let mut raw = dat.to_vec();
    let d = crate::archive::decode_apart(&mut raw)?;
    let trail = d.dat.public_offset("trail").and_then(|at| d.dat.data.get(at as usize..at as usize + 9)).map(|b| b.try_into().unwrap());
    let joint = d.native_root("look_joint").unwrap_or(null_mut()) as *mut HSD_Joint;
    if joint.is_null() && trail.is_none() {
        return Err("no look in it".into());
    }
    let matanims = (0..*STATE_LIST.end()).map(|i| d.native_root(&format!("state{i}_matanim")).unwrap_or(null_mut()) as *mut HSD_MatAnimJoint).collect::<Vec<_>>();
    if !matanims.iter().all(|&m| unsafe { pictures_exist(m) }) {
        return Err("an animation shows a picture it does not have".into());
    }
    Ok(PartLook { joint, matanims, trail, file: Some(LookFile { raw, _decoded: d }) })
}

/// Every picture and palette number of the material animations under `m` has its picture: the game does not check.
unsafe fn pictures_exist(m: *const HSD_MatAnimJoint) -> bool {
    let (mut joints, mut steps) = (vec![m], 0..1 << 16);
    while let Some(m) = joints.pop() {
        let Some(m) = m.as_ref() else { continue };
        joints.extend([m.child as *const _, m.next as *const _]);
        let mut mat = m.matanim;
        while let Some(a) = mat.as_ref() {
            let mut tex = a.texanim;
            while let Some(t) = tex.as_ref() {
                // a list that loops ends here
                if steps.next().is_none() || t.aobjdesc.as_ref().is_some_and(|a| !crate::fighter_art::numbers_fit(a, t.n_imagetbl, t.n_tluttbl)) {
                    return false;
                }
                tex = t.next;
            }
            mat = a.next;
        }
    }
    true
}

struct Choice {
    port: i32,
    fighter: i32,
    part: Part,
    look: Arc<PartLook>,
}

/// The disc's article with a look in it.
struct OwnArticle {
    disc: *mut Article,
    was: Source,
    look: Arc<PartLook>,
    article: Box<Article>,
    _model: Box<ItemModelDesc>,
    _states: Vec<ItemStateDesc>,
}

/// What a copy is made from: the pointers of the article and of its first eight states, and the model's description. A
/// later match can load another file at the same address.
type Source = ([usize; 6], Option<[usize; 32]>, (usize, u32, i32, u8));

unsafe fn source(a: *const Article) -> Source {
    let (states, m) = ((*a).xC_itemStates as *const [usize; 32], &*(*a).x10_modelDesc);
    (*(a as *const [usize; 6]), states.as_ref().copied(), (m.x0_joint as usize, m.x4_bone_count, m.x8_bone_attach_id, m.xC_bit_field))
}

impl OwnArticle {
    /// Only the model's joint and the states' material animations differ. `states`: the length of the disc's list.
    unsafe fn new(disc: *mut Article, look: Arc<PartLook>, states: usize) -> OwnArticle {
        let mut article = Box::new(*disc);
        let mut model = Box::new(*article.x10_modelDesc);
        model.x0_joint = look.joint;
        article.x10_modelDesc = &raw mut *model;
        let mut list = Vec::new();
        if !article.xC_itemStates.is_null() {
            list = core::slice::from_raw_parts(article.xC_itemStates as *const ItemStateDesc, states).to_vec();
            for (i, s) in list.iter_mut().enumerate() {
                s.x4_matanim_joint = look.matanims.get(i).copied().unwrap_or(null_mut());
            }
            article.xC_itemStates = list.as_mut_ptr() as *mut ItemStateArray;
        }
        OwnArticle { disc, was: source(disc), look, article, _model: model, _states: list }
    }
}

static CHOICES: SysStatic<Vec<Choice>> = SysStatic::new(Vec::new);
static COPIES: SysStatic<Vec<OwnArticle>> = SysStatic::new(Vec::new);

/// A port's looks for `fighter` (its FighterKind) from the next match on, in place of the ones it had. Err: in a match or
/// a session.
pub fn set(port: usize, fighter: i32, looks: Vec<(Part, Arc<PartLook>)>) -> Result<(), &'static str> {
    crate::skins_host::between_matches()?;
    put(port, fighter, looks);
    Ok(())
}

fn put(port: usize, fighter: i32, looks: Vec<(Part, Arc<PartLook>)>) {
    let raw = |l: &Arc<PartLook>| l.file.as_ref().map(|f| (f.raw.as_ptr(), f.raw.len()));
    for (p, n) in looks.iter().filter_map(|l| raw(&l.1)) {
        gxbridge::register_host_range(p, n);
    }
    CHOICES.with(|c| {
        for old in c.extract_if(.., |x| (x.port, x.fighter) == (port as i32, fighter)) {
            if let Some((p, n)) = raw(&old.look) {
                gxbridge::unregister_host_range(p, n);
            }
        }
        c.extend(looks.into_iter().map(|(part, look)| Choice { port: port as i32, fighter, part, look }));
        COPIES.with(|copies| copies.retain(|k| c.iter().any(|x| Arc::ptr_eq(&x.look, &k.look))));
    });
}

/// The article for an item of `port`: `disc` with the port's look in it, or `disc` itself.
pub fn article(port: i32, disc: *mut Article) -> *mut Article {
    article_of(port, disc, |fighter, slot| items_table(fighter).map(|(dat, items)| states(dat, items, slot)))
}

/// [`article`]. `states`: the length of a fighter's state list by slot. None: its file is not loaded, so the disc's stays.
fn article_of(port: i32, disc: *mut Article, states: impl Fn(i32, u8) -> Option<usize>) -> *mut Article {
    let choice = CHOICES.with(|c| {
        c.iter().find_map(|x| match x.part {
            Part::Item(slot) if x.port == port && unsafe { slot_article(x.fighter, slot) } == disc => Some((x.fighter, slot, x.look.clone())),
            _ => None,
        })
    });
    let Some((fighter, slot, look)) = choice else { return disc };
    COPIES.with(|copies| unsafe {
        let was = source(disc);
        if let Some(c) = copies.iter_mut().find(|c| c.disc == disc && c.was == was && Arc::ptr_eq(&c.look, &look)) {
            return &raw mut *c.article;
        }
        let Some(n) = states(fighter, slot) else { return disc };
        // the same look in an earlier match's file: nothing uses it any more
        copies.retain(|c| !Arc::ptr_eq(&c.look, &look));
        copies.push(OwnArticle::new(disc, look, n));
        &raw mut *copies.last_mut().unwrap().article
    })
}

unsafe fn slot_article(fighter: i32, slot: u8) -> *mut Article {
    let data = gFtDataList[fighter as usize];
    if data.is_null() || (*data).x48_items.is_null() {
        return null_mut();
    }
    (*(*data).x48_items.add(slot as usize)).article
}

/// The file of `fighter`'s data and the offset of its `x48_items` table.
fn items_table(fighter: i32) -> Option<(&'static DatArchive, u32)> {
    let name = unsafe { ftData_803C1F40[fighter as usize].b };
    if name.is_null() {
        return None;
    }
    let name = unsafe { core::ffi::CStr::from_ptr(name) }.to_str().ok()?;
    let dat = &crate::host::Host::try_get()?.archives.values().find(|a| a.dat.public_offset(name).is_some())?.dat;
    Some((dat, target(dat, dat.public_offset(name)? + ftData::gc_field("x48_items")?.offset)?))
}

/// Where the pointer at `at` leads.
fn target(dat: &DatArchive, at: u32) -> Option<u32> {
    let word = dat.is_reloc(at).then(|| dat.data.get(at as usize..at as usize + 4))??;
    Some(u32::from_be_bytes(word.try_into().unwrap()))
}

/// The length of the native state list of an article, which it does not say itself (`dat_custom::note_article_states`).
fn states(dat: &DatArchive, items: u32, slot: u8) -> usize {
    let list = target(dat, items + 4 * slot as u32).and_then(|article| target(dat, article + 0xC));
    list.map(|l| Bounds::of(dat, 0).extent(l) as usize / 0x10).filter(|n| STATE_LIST.contains(n)).unwrap_or(8)
}

/// The colours of the sword trail of `port`'s `fighter`. None: the disc's.
pub fn trail(port: i32, fighter: i32) -> Option<[u8; 9]> {
    CHOICES.with(|c| c.iter().find(|x| (x.port, x.fighter, x.part) == (port, fighter, Part::Trail)).and_then(|x| x.look.trail))
}

/// The port of the fighter that makes an item, itself or through an item of its own.
unsafe fn port_of(mut parent: *mut HSD_GObj) -> Option<i32> {
    if !parent.is_null() && (*parent).classifier == HSD_GOBJ_CLASS_ITEM as u16 {
        parent = (*((*parent).user_data as *const Item)).owner;
    }
    (!parent.is_null() && (*parent).classifier == HSD_GOBJ_CLASS_FIGHTER as u16).then(|| (*((*parent).user_data as *const Fighter)).player_idx as i32)
}

/// `item.rs`'s hook.
unsafe fn item_article(parent: *mut HSD_GObj, disc: *mut Article) -> *mut Article {
    port_of(parent).map_or(disc, |port| article(port, disc))
}

/// Point the item and trail code at the choices.
pub fn install() {
    unsafe {
        (*&raw mut melee_items::tu::item::PART_ARTICLE).get_or_insert(item_article); // `made`'s stays
        melee_fighter::tu::ftafterimage::PART_TRAIL = Some(trail);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skins_host::tests::GLOBAL;
    use melee_runtime::dat::DatBuilder;

    fn article(port: i32, disc: *mut Article) -> *mut Article {
        article_of(port, disc, |_, _| Some(8))
    }

    fn look(joint: usize) -> Arc<PartLook> {
        Arc::new(PartLook { joint: joint as *mut HSD_Joint, matanims: vec![0x30 as *mut _, null_mut()], trail: None, file: None })
    }

    /// An article of eight states whose pointers all differ; never freed.
    fn disc_article() -> *mut Article {
        let state = |i: usize| ItemStateDesc { x0_anim_joint: (0x1000 + i) as *mut _, x4_matanim_joint: (0x2000 + i) as *mut _, x8_parameters: (0x3000 + i) as *mut _, xC_script: (0x4000 + i) as *mut _ };
        Box::leak(Box::new(Article {
            x0_common_attr: 0x100 as *mut _,
            x4_specialAttributes: 0x200 as *mut _,
            x8_hurtbones: 0x300 as *mut _,
            xC_itemStates: Box::leak(Box::new(ItemStateArray { x0_itemStateDesc: core::array::from_fn(state) })),
            x10_modelDesc: Box::leak(Box::new(ItemModelDesc { x0_joint: 0x400 as *mut _, x4_bone_count: 3, x8_bone_attach_id: 2, xC_bit_field: 0x80 })),
            x14_dynamics: 0x500 as *mut _,
        }))
    }

    /// Fighter data whose articles are `slots`; never freed.
    fn fighter_data(fighter: i32, slots: &[*mut Article]) {
        let mut data = ftData::zeroed();
        data.x48_items = slots.iter().map(|&article| ftData_Item { article }).collect::<Vec<_>>().leak().as_mut_ptr();
        unsafe { gFtDataList[fighter as usize] = Box::leak(Box::new(data)) };
    }

    #[test]
    fn a_copy_differs_only_in_looks() {
        let disc = disc_article();
        let c = unsafe { OwnArticle::new(disc, look(0x10), 8) };
        let (a, d) = unsafe { (&*c.article, &*disc) };
        let (m, dm) = unsafe { (&*a.x10_modelDesc, &*d.x10_modelDesc) };
        assert_eq!((m.x0_joint as usize, m.x4_bone_count, m.x8_bone_attach_id, m.xC_bit_field), (0x10, dm.x4_bone_count, dm.x8_bone_attach_id, dm.xC_bit_field));
        let (s, ds) = unsafe { ((*a.xC_itemStates).x0_itemStateDesc, (*d.xC_itemStates).x0_itemStateDesc) };
        for i in 0..8 {
            assert_eq!((s[i].x0_anim_joint, s[i].x8_parameters, s[i].xC_script), (ds[i].x0_anim_joint, ds[i].x8_parameters, ds[i].xC_script));
            assert_eq!(s[i].x4_matanim_joint as usize, [0x30, 0, 0, 0, 0, 0, 0, 0][i]);
        }
        let rest = |s: Source| [s.0[0], s.0[1], s.0[2], s.0[5]];
        assert_eq!(rest(unsafe { source(a) }), rest(c.was));
        assert_eq!((dm.x0_joint as usize, ds[0].x4_matanim_joint as usize), (0x400, 0x2000));
    }

    #[test]
    fn only_the_owner_sees_it() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        let (fighter, laser, gun) = (Ft_Kind_Fox as i32, disc_article(), disc_article());
        fighter_data(fighter, &[gun, laser]);
        set(0, fighter, vec![(Part::Item(1), look(0x10))]).unwrap();
        set(1, fighter, vec![(Part::Item(1), look(0x20))]).unwrap();
        let joint = |a: *mut Article| unsafe { (*(*a).x10_modelDesc).x0_joint as usize };
        assert_eq!((joint(article(0, laser)), joint(article(1, laser))), (0x10, 0x20));
        assert_eq!((article(2, laser), article(0, gun)), (laser, gun));
        // a trail is one fighter's, not the port's
        let marth = Ft_Kind_Mars as i32;
        set(1, marth, vec![(Part::Trail, Arc::new(PartLook { joint: null_mut(), matanims: Vec::new(), trail: Some([7; 9]), file: None }))]).unwrap();
        assert_eq!((trail(1, marth), trail(1, fighter), trail(0, marth)), (Some([7; 9]), None, None));
    }

    #[test]
    fn looks_hold_until_the_match_ends() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        let (fighter, disc) = (Ft_Kind_Falco as i32, disc_article());
        fighter_data(fighter, &[disc]);
        set(2, fighter, vec![(Part::Item(0), look(0x10))]).unwrap();
        let first = article(2, disc);
        assert_eq!(in_a_session(|| set(2, fighter, Vec::new())), Err("online"));
        assert_eq!(article(2, disc), first);
        // the choice of another port leaves it where it is
        set(3, fighter, vec![(Part::Item(0), look(0x20))]).unwrap();
        assert_eq!(article(2, disc), first);
        // another file at the same addresses, in a later match: made again
        let script = |a: *mut Article| unsafe { &raw mut (*(*a).xC_itemStates).x0_itemStateDesc[3].xC_script };
        unsafe { *script(disc) = 0x600 as *mut _ };
        assert_eq!(unsafe { *script(article(2, disc)) } as usize, 0x600);
        // its file is gone: the disc's, not a list cut short
        unsafe { *script(disc) = 0x700 as *mut _ };
        assert_eq!(article_of(2, disc, |_, _| None), disc);
        set(2, fighter, Vec::new()).unwrap();
        assert_eq!(article(2, disc), disc);
    }

    #[test]
    fn the_maker_is_found_through_its_item() {
        let gobj = |class: i32, data: *mut core::ffi::c_void| {
            let mut g = HSD_GObj::zeroed();
            (g.classifier, g.user_data) = (class as u16, data);
            g
        };
        let mut fighter = Box::new(Fighter::zeroed());
        fighter.player_idx = 3;
        let mut fighter = gobj(HSD_GOBJ_CLASS_FIGHTER, &raw mut *fighter as _);
        let mut item = Box::new(Item::zeroed());
        item.owner = &mut fighter;
        let mut held = gobj(HSD_GOBJ_CLASS_ITEM, &raw mut *item as _);
        unsafe {
            assert_eq!((port_of(&mut fighter), port_of(&mut held), port_of(null_mut())), (Some(3), Some(3), None));
            item.owner = null_mut();
            assert_eq!(port_of(&mut held), None);
        }
    }

    #[test]
    fn a_long_state_list_is_copied_whole() {
        // three articles: lists of ten states, of two, and none
        let mut b = DatBuilder::new();
        let items = b.alloc(12, 4);
        for (slot, n) in [(0, 10), (1, 2)] {
            let (article, list) = (b.alloc(0x18, 4), b.alloc(n * 0x10, 4));
            b.put_ptr(items + 4 * slot, article);
            b.put_ptr(article + 0xC, list);
        }
        let last = b.alloc(0x18, 4);
        b.put_ptr(items + 8, last);
        b.public("ftDataTest", items);
        let dat = DatArchive::parse(&b.finish()).unwrap();
        assert_eq!([states(&dat, items, 0), states(&dat, items, 1), states(&dat, items, 2)], [10, 8, 8]);
    }

    #[test]
    fn a_look_loads_from_its_own_file() {
        // one joint with one mesh, and a material animation for the second state
        let mut b = DatBuilder::new();
        let (joint, mesh, anim) = (b.alloc(0x40, 4), b.alloc(0x10, 4), b.alloc(0xC, 4));
        b.put_f32(joint + 0x20, 2.0);
        b.put_ptr(joint + 0x10, mesh);
        b.public("look_joint", joint);
        b.public("state1_matanim", anim);
        let l = load(&b.finish()).unwrap();
        let j = unsafe { &*l.joint };
        assert_eq!((j.scale.x, unsafe { j.u.dobjdesc }.is_null(), l.trail), (2.0, false, None));
        assert_eq!((l.matanims[0].is_null(), l.matanims[1].is_null(), l.matanims[2].is_null()), (true, false, true));

        let mut b = DatBuilder::new();
        let at = b.alloc(9, 4);
        b.data[..9].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        b.public("trail", at);
        assert_eq!(load(&b.finish()).unwrap().trail, Some([1, 2, 3, 4, 5, 6, 7, 8, 9]));

        assert!(load(&DatBuilder::new().finish()).is_err());
        assert!(load(&[0; 7]).is_err());
    }

    fn in_a_session<T>(f: impl FnOnce() -> T) -> T {
        use core::sync::atomic::Ordering::SeqCst;
        melee_hoststate::ROLLBACK_LIVE.fetch_add(1, SeqCst);
        let r = f();
        melee_hoststate::ROLLBACK_LIVE.fetch_sub(1, SeqCst);
        r
    }
}
