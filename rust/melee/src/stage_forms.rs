//! Forms of a stage: files that stand in for Battlefield or Final Destination and carry a label that says which stage
//! they are of and on which page of the stage select they stand (`melee_modes::tu::mnstagesel::forms`).
//!
//! They are in `<mods>/.forms`, in the `.forms` of any mod that is on, and among the stage looks from Nucleus. The label is at the very end
//! of the file's data, where nothing points, so the same file is an ordinary stage skin everywhere else:
//! the picture (RGB565 as GX reads it), then `"MRSF" u8 1, u8 page, u8 stage, u8 0, u16 width, u16 height, [8] id,
//! u32 0`. The id is the start of the SHA-256 of the whole file with the id itself as zeros.
//!
//! Battlefield and Omega forms change only the look, so each player may have another. The ground of the other two moves:
//! both players load it or neither does ([`agreed`]).
use crate::nucleus::catalog::stage_name;
use melee_data::modreg::RETAIL;
use melee_engine::arena::SysStatic;
use melee_modes::tu::mnstagesel::forms::{carrier, moves, Form, Id, PAGES};
use melee_modes::tu::slippi_css as sc;
use melee_net::slippi::{Client, FormsMsg, Selections};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime};

const LABEL: usize = 24;
/// The largest a picture may be.
const MOST: u16 = 512;
/// As `live_mods::read`'s caller has it.
const MAX_FILE: usize = 64 << 20;

/// What a file's label says, if it has one and the file is as it was labelled.
pub fn read(file: &[u8]) -> Option<Form> {
    let word = |at: usize| Some(u32::from_be_bytes(file.get(at..at + 4)?.try_into().ok()?) as usize);
    let end = 0x20 + word(4)?;
    let at = end.checked_sub(LABEL)?;
    let l = file.get(at..end)?;
    let size = (u16::from_be_bytes([l[8], l[9]]), u16::from_be_bytes([l[10], l[11]]));
    let (page, stage) = (l[5] as usize, l[6]);
    if l[..5] != *b"MRSF\x01" || !(1..PAGES.len()).contains(&page) || [size.0, size.1].iter().any(|s| *s == 0 || *s > MOST || s % 4 != 0) {
        return None;
    }
    let icon = file.get(at.checked_sub(size.0 as usize * size.1 as usize * 2)?..at)?;
    let id: Id = l[12..20].try_into().ok()?;
    (id_of(file, at + 12) == id).then(|| Form { id, stage, page, size, icon: icon.into() })
}

fn id_of(file: &[u8], at: usize) -> Id {
    let mut plain = file.to_vec();
    plain[at..at + 8].fill(0);
    melee_data::sysfiles::sha256(&plain)[..8].try_into().unwrap()
}

/// The forms that are here. The worker of `stage_looks` looks for them, one file at a time.
#[derive(Default)]
pub struct Shelf {
    due: Vec<PathBuf>,
    found: Vec<(Form, PathBuf)>,
    seen: HashMap<(PathBuf, u64, Option<SystemTime>), Option<Form>>,
}

/// What the select and the net ask for: the forms, and where each is.
static HERE: SysStatic<(Arc<Vec<Form>>, HashMap<Id, PathBuf>)> = SysStatic::new(Default::default);
/// The worker has seen every file.
static LOOKED: AtomicBool = AtomicBool::new(false);
/// Those the match that is being set up can have, if it is not every one: an online opponent's.
static OFFER: SysStatic<Option<Arc<Vec<Form>>>> = SysStatic::new(|| None);

/// The files that could be forms in the `.forms` of a folder.
pub fn in_folder(dir: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    let all = std::fs::read_dir(dir.join(crate::live_mods::FORMS)).into_iter().flatten().filter_map(|e| Some(e.ok()?.path()));
    all.filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dat")))
}

impl Shelf {
    /// Look again: in the folder, and at these files of installed looks.
    pub fn look(&mut self, mods: &Path, looks: Vec<PathBuf>) {
        self.due = in_folder(mods).chain(looks).collect();
        self.due.sort();
        self.due.reverse(); // taken from the end
        self.found.clear();
        LOOKED.store(self.due.is_empty(), Relaxed);
    }

    pub fn busy(&self) -> bool {
        !self.due.is_empty()
    }

    /// One file. After the last one the select has them all.
    pub fn step(&mut self) {
        let Some(path) = self.due.pop() else { return };
        let meta = std::fs::metadata(&path);
        let key = (path.clone(), meta.as_ref().map_or(0, |m| m.len()), meta.and_then(|m| m.modified()).ok());
        let form = self.seen.entry(key).or_insert_with(|| read(&melee_core::inlimits::read_capped(&path, MAX_FILE).ok()?)).clone();
        if let Some(form) = form.filter(|f| !self.found.iter().any(|(g, _)| (g.page, g.stage) == (f.page, f.stage))) {
            self.found.push((form, path));
        }
        if self.due.is_empty() {
            let list: Arc<Vec<Form>> = Arc::new(self.found.iter().map(|f| f.0.clone()).collect());
            let paths = self.found.iter().map(|(f, p)| (f.id, p.clone())).collect();
            if !list.is_empty() {
                eprintln!("stage forms: {} here", list.len());
            }
            HERE.with(|h| if *h.0 != *list { *h = (list, paths) } else { h.1 = paths });
            LOOKED.store(true, Relaxed);
        }
    }
}

/// For the select: the forms that the coming match can have, the same Arc until something changed.
pub fn list() -> Arc<Vec<Form>> {
    if !crate::stage_looks::own_menus() {
        return Arc::default();
    }
    OFFER.with(|o| o.clone()).filter(|_| sc::on_sss()).unwrap_or_else(|| HERE.with(|h| h.0.clone()))
}

/// A form and where its file is.
pub fn find(id: Id) -> Option<(Form, PathBuf)> {
    HERE.with(|h| Some((h.0.iter().find(|f| f.id == id)?.clone(), h.1.get(&id)?.clone())))
}

/// The disc's file that a form takes the place of, as a row of [`RETAIL`].
pub fn row_of(id: Id) -> Option<usize> {
    let (form, _) = find(id)?;
    RETAIL.iter().position(|r| r.0 == carrier(form.page) as i32)
}

/// "Temple, Smashville"
pub fn title(f: &Form) -> String {
    let stem = RETAIL.iter().find(|r| r.0 == f.stage as i32).map_or("?", |r| r.1.trim_end_matches(".dat"));
    format!("{}, {}", stage_name(stem), PAGES[f.page])
}

// ---- online

/// Tell the peer what is here and, with the lock-in, which form our stage stands for.
pub fn tell(cl: &mut Client, port: u8, pick: Option<Id>) {
    // a match in a process of its own does not know of the select's pick
    if !crate::slippi_link::inprocess() {
        return;
    }
    let have = HERE.with(|h| h.0.iter().map(|f| f.id).collect());
    if cl.send_our_forms(FormsMsg { port, pick, have }) {
        eprintln!("stage forms: the opponent was told");
    }
    hear(cl);
}

/// What the peer has decides which moving stages the select offers.
pub fn hear(cl: &Client) {
    let theirs = cl.forms()[1].as_ref().map_or(&[][..], |m| &m.have);
    HERE.with(|h| {
        let can: Vec<Form> = h.0.iter().filter(|f| !moves(f.page) || theirs.contains(&f.id)).cloned().collect();
        OFFER.with(|o| if o.as_ref().is_none_or(|o| **o != can) { *o = Some(Arc::new(can)) });
    });
}

/// The form this side's match is on. `mine`, `theirs`: the two messages, and whether that side chose the stage. Both sides
/// come to the same answer for a form that moves: the one who chose named it, and both lists have it.
fn agreed(mine: (Option<&FormsMsg>, bool), theirs: (Option<&FormsMsg>, bool), stage: u16, page_of: &dyn Fn(Id) -> Option<usize>) -> Option<Id> {
    let id = match (mine.1, theirs.1) {
        (true, false) => mine.0?.pick?,
        (false, true) => theirs.0?.pick?,
        _ => return None,
    };
    let page = page_of(id).filter(|&p| carrier(p) == stage)?;
    let both = [mine.0, theirs.0].iter().all(|m| m.is_some_and(|m| m.have.contains(&id)));
    (both || !moves(page)).then_some(id)
}

/// The selections are in: the match that is set up next is on this form, if on any.
pub fn at_match_launch(cl: &Client, by_port: &[Selections; 2], local: u8, stage: u16) {
    let [mine, theirs] = cl.forms();
    let chose = |port: u8| by_port[port as usize & 1].is_stage_selected;
    let form = agreed((mine.as_ref(), chose(local)), (theirs.as_ref(), chose(local ^ 1)), stage, &|id| find(id).map(|f| f.0.page));
    if let Some((f, _)) = form.and_then(find) {
        eprintln!("stage forms: the match is on {}", title(&f));
    }
    melee_engine::swaps::next_form(form);
}

/// A recorded match is played again: on the form it names, if that is here. The mods folder was just mounted, so the worker
/// may still be looking.
pub fn replay(slp: &[u8]) {
    let Some(id) = crate::slp_export::form_of(slp) else { return };
    let t = Instant::now();
    while crate::stage_looks::run_mods().is_some() && !LOOKED.load(Relaxed) && t.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(5));
    }
    match find(id) {
        Some((f, _)) => eprintln!("stage forms: the replay is on {}", title(&f)),
        None => eprintln!("stage forms: the replay is on {}, which is not here: it will not play as it was", name(id)),
    }
    melee_engine::swaps::next_form(Some(id));
}

/// A form by the name that a replay has of it.
pub fn named(name: &str) -> Option<Id> {
    Some(melee_engine::skins_host::SkinSource::parse_hex(&format!("{name:0<64}"))?[..8].try_into().unwrap()).filter(|_| name.len() == 16)
}

pub fn name(id: Id) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// Files of installed looks that could be forms: those for the two stages that forms stand in for.
pub fn candidate(name: &str) -> bool {
    ["GrNBa.", "GrNLa."].iter().any(|s| name.starts_with(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of `data` bytes with a label.
    pub fn labelled(page: u8, stage: u8, data: usize) -> Vec<u8> {
        let mut f = vec![0u8; 0x20 + data];
        f.extend([7; 4 * 4 * 2]);
        f.extend(*b"MRSF\x01");
        f.extend([page, stage, 0, 0, 4, 0, 4]);
        f.extend([0; 12]);
        let end = f.len();
        f[4..8].copy_from_slice(&(end as u32 - 0x20).to_be_bytes());
        f.extend([1, 2, 3]); // what comes after the data
        let id = id_of(&f, end - 12);
        f[end - 12..end - 4].copy_from_slice(&id);
        f
    }

    #[test]
    fn a_label_is_read_and_a_changed_file_has_none() {
        let f = labelled(3, 14, 64);
        let form = read(&f).unwrap();
        assert_eq!((form.page, form.stage, form.size, &form.icon[..]), (3, 14, (4, 4), &[7u8; 32][..]));
        for at in [0x20, f.len() - 1] {
            let mut g = f.clone();
            g[at] ^= 1;
            assert_eq!(read(&g), None);
        }
        assert!(read(&labelled(5, 14, 64)).is_none() && read(&f[..f.len() - 4]).is_none() && read(&[0; 64]).is_none());
        assert_eq!(named(&name(form.id)), Some(form.id));
    }

    #[test]
    fn both_sides_come_to_the_same_ground() {
        let (bf, town, other) = ([1; 8], [4; 8], [9; 8]);
        let page = |id: Id| [(bf, 1), (town, 4)].iter().find(|p| p.0 == id).map(|p| p.1);
        let msg = |pick, have: &[Id]| Some(FormsMsg { port: 0, pick, have: have.to_vec() });
        for (pick, theirs, want) in [
            // (the one who chose, the other one)
            (town, Some(&[bf, town][..]), (Some(town), Some(town))),
            (town, Some(&[bf][..]), (None, None)),
            (town, None, (None, None)),
            (bf, Some(&[bf][..]), (Some(bf), Some(bf))),
            (bf, None, (Some(bf), None)),
            (other, Some(&[bf, town][..]), (None, None)),
        ] {
            let (a, b) = (msg(Some(pick), &[bf, town]), theirs.and_then(|t| msg(None, t)));
            // a peer that has no such build is not told either
            let heard = a.as_ref().filter(|_| b.is_some());
            let here = |id: Id| page(id).filter(|_| theirs.is_some_and(|t| t.contains(&id)));
            assert_eq!(agreed((a.as_ref(), true), (b.as_ref(), false), 0x1F, &page), want.0);
            assert_eq!(agreed((b.as_ref(), false), (heard, true), 0x1F, &here), want.1);
            assert_eq!(agreed((a.as_ref(), true), (b.as_ref(), false), 0x20, &page), None);
        }
    }
}
