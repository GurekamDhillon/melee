//! Another look for a part of a fighter (its laser's model, its sword trail's colours), chosen per port. Looks only: the
//! bones equal the disc's, and joint animations, scripts and attributes stay the disc's.
//!
//! Everything here lives outside the rollback snapshots ([`SysStatic`]), and [`set`] waits for the match and the online
//! session to end. So an item that a rollback creates again gets the same model at the same address.

use crate::arena::SysStatic;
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
}

struct Choice {
    port: i32,
    fighter: i32,
    part: Part,
    look: Arc<PartLook>,
}

/// The disc's article with a look in it.
struct OwnArticle {
    /// What it was made from. A later match can load another file at the same address.
    disc: *mut Article,
    was: [usize; 6],
    look: Arc<PartLook>,
    article: Box<Article>,
    _model: Box<ItemModelDesc>,
    _states: Vec<ItemStateDesc>,
}

/// The six pointers of an article.
unsafe fn pointers(a: *const Article) -> [usize; 6] {
    *(a as *const [usize; 6])
}

impl OwnArticle {
    /// Only the model's joint and the states' material animations differ. `states`: how many the disc's block holds.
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
        OwnArticle { disc, was: pointers(disc), look, article, _model: model, _states: list }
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
    CHOICES.with(|c| {
        c.retain(|x| (x.port, x.fighter) != (port as i32, fighter));
        c.extend(looks.into_iter().map(|(part, look)| Choice { port: port as i32, fighter, part, look }));
        COPIES.with(|copies| copies.retain(|k| c.iter().any(|x| Arc::ptr_eq(&x.look, &k.look))));
    });
}

/// The article for an item of `port`: `disc` with the port's look in it, or `disc` itself.
pub fn article(port: i32, disc: *mut Article) -> *mut Article {
    let choice = CHOICES.with(|c| {
        c.iter().find_map(|x| match x.part {
            Part::Item(slot) if x.port == port && unsafe { slot_article(x.fighter, slot) } == disc => Some((x.fighter, slot, x.look.clone())),
            _ => None,
        })
    });
    let Some((fighter, slot, look)) = choice else { return disc };
    COPIES.with(|copies| unsafe {
        let was = pointers(disc);
        let at = copies.iter().position(|c| c.disc == disc && c.was == was && Arc::ptr_eq(&c.look, &look)).unwrap_or_else(|| {
            // the same look in an earlier match's file: nothing uses it any more
            copies.retain(|c| !Arc::ptr_eq(&c.look, &look));
            copies.push(OwnArticle::new(disc, look, states(fighter, slot)));
            copies.len() - 1
        });
        &raw mut *copies[at].article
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

/// The length of the block at `at`: to the next one (`dat_custom::Bounds::extent`).
fn extent(dat: &DatArchive, at: u32) -> u32 {
    let starts = dat.relocs.iter().filter_map(|&r| target(dat, r)).chain(dat.publics.iter().map(|p| p.offset));
    starts.filter(|&t| t > at).min().unwrap_or(dat.data.len() as u32) - at
}

/// How many states the list of a fighter's article holds: the disc's block, as `dat_custom::note_article_states` decodes it.
fn states(fighter: i32, slot: u8) -> usize {
    let count = (|| {
        let (dat, items) = items_table(fighter)?;
        let list = target(dat, target(dat, items + 4 * slot as u32)? + 0xC)?;
        Some(extent(dat, list) as usize / 0x10)
    })();
    count.filter(|n| (8..=32).contains(n)).unwrap_or(8)
}

/// The colours of the sword trail of `port`'s `fighter`. None: the disc's.
pub fn trail(port: i32, fighter: i32) -> Option<[u8; 9]> {
    CHOICES.with(|c| c.iter().find(|x| (x.port, x.fighter, x.part) == (port, fighter, Part::Trail)).and_then(|x| x.look.trail))
}

/// `item.rs`'s hook: the item takes the look of the fighter that makes it, itself or through an item of its own.
unsafe fn item_article(mut parent: *mut HSD_GObj, disc: *mut Article) -> *mut Article {
    if !parent.is_null() && (*parent).classifier == HSD_GOBJ_CLASS_ITEM as u16 {
        parent = (*((*parent).user_data as *const Item)).owner;
    }
    if parent.is_null() || (*parent).classifier != HSD_GOBJ_CLASS_FIGHTER as u16 {
        return disc;
    }
    article((*((*parent).user_data as *const Fighter)).player_idx as i32, disc)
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

    /// The tests that call [`set`]: one of them says a session is on.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn look(joint: usize) -> Arc<PartLook> {
        Arc::new(PartLook { joint: joint as *mut HSD_Joint, matanims: vec![0x30 as *mut _, null_mut()], trail: None })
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
    fn load(fighter: i32, slots: &[*mut Article]) {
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
        let rest = |p: [usize; 6]| [p[0], p[1], p[2], p[5]];
        assert_eq!(rest(unsafe { pointers(a) }), rest(c.was));
        assert_eq!((dm.x0_joint as usize, ds[0].x4_matanim_joint as usize), (0x400, 0x2000));
    }

    #[test]
    fn only_the_owner_sees_it() {
        let _one = ONE.lock();
        let (fighter, laser, gun) = (Ft_Kind_Fox as i32, disc_article(), disc_article());
        load(fighter, &[gun, laser]);
        set(0, fighter, vec![(Part::Item(1), look(0x10))]).unwrap();
        set(1, fighter, vec![(Part::Item(1), look(0x20))]).unwrap();
        let joint = |a: *mut Article| unsafe { (*(*a).x10_modelDesc).x0_joint as usize };
        assert_eq!((joint(article(0, laser)), joint(article(1, laser))), (0x10, 0x20));
        assert_eq!((article(2, laser), article(0, gun)), (laser, gun));
        assert_eq!(unsafe { item_article(null_mut(), laser) }, laser);
        // a trail is one fighter's, not the port's
        let marth = Ft_Kind_Mars as i32;
        set(1, marth, vec![(Part::Trail, Arc::new(PartLook { joint: null_mut(), matanims: Vec::new(), trail: Some([7; 9]) }))]).unwrap();
        assert_eq!((trail(1, marth), trail(1, fighter), trail(0, marth)), (Some([7; 9]), None, None));
    }

    #[test]
    fn looks_hold_until_the_match_ends() {
        let _one = ONE.lock();
        let (fighter, disc) = (Ft_Kind_Falco as i32, disc_article());
        load(fighter, &[disc]);
        set(2, fighter, vec![(Part::Item(0), look(0x10))]).unwrap();
        let first = article(2, disc);
        assert_eq!(in_a_session(|| set(2, fighter, Vec::new())), Err("online"));
        assert_eq!(article(2, disc), first);
        // the choice of another port leaves it where it is
        set(3, fighter, vec![(Part::Item(0), look(0x20))]).unwrap();
        assert_eq!(article(2, disc), first);
        // another file at the same address, in a later match: made again
        unsafe { (*disc).x14_dynamics = 0x600 as *mut _ };
        assert_eq!(unsafe { (*article(2, disc)).x14_dynamics } as usize, 0x600);
        set(2, fighter, Vec::new()).unwrap();
        assert_eq!(article(2, disc), disc);
    }

    fn in_a_session<T>(f: impl FnOnce() -> T) -> T {
        use core::sync::atomic::Ordering::SeqCst;
        melee_hoststate::ROLLBACK_LIVE.fetch_add(1, SeqCst);
        let r = f();
        melee_hoststate::ROLLBACK_LIVE.fetch_sub(1, SeqCst);
        r
    }
}
