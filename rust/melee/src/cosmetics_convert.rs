//! Old skins become slots: each costume in `Cosmetics/skins/` is copied, once, into a skin mod of its own
//! (`<mods>/skins-local-<sha16>`), and the one chosen for a colour stays that colour's pick. Nothing under `Cosmetics/`
//! and no setting is ever changed.
//!
//! What was done is in `<mods>/.skins/converted.json`, one item per file by its hash: a slot the player removes is not
//! made again, a file that failed is not tried again until its bytes change. A failed read or write is not recorded.
//! A file that is a known Nucleus skin becomes that skin, not a local one, so other players can see it.
//!
//! Ice Climbers and Zelda come in halves, each its own old file: both chosen, else the same name, else the disc's half.
use crate::cosmetics::{self, Skin};
use crate::cosmetics_import::{slot_pictures, Json, MAX_MEMBER};
use crate::nucleus::{catalog, install, installed, queue};
use crate::skin_exchange::{blocked_in, ApprovedEntry, BLOCKED};
use crate::skin_store::{install_key, mod_id, partner_of, write_mod, Provenance};
use melee_core::inlimits::{read_capped, read_json_file};
use melee_data::sysfiles::sha256;
use melee_engine::skins_host::{self, hex32, SkinMod, SkinSource, COSTUME_FILE_MAX};
use melee_modes::tu::skins_view;
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub sha: String,
    /// `skins/<slot>/<name>.dat`
    pub file: String,
    /// The mod it became, or why not.
    pub made: Result<String, String>,
    /// It takes its slot's colour on the select.
    pub pick: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub items: Vec<Item>,
}

impl Record {
    fn path(mods: &Path) -> PathBuf {
        mods.join(".skins").join("converted.json")
    }

    pub fn load(mods: &Path) -> io::Result<Record> {
        let text = match read_json_file(Record::path(mods)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Record::default()),
            t => t?,
        };
        let item = |j: &Json| {
            let s = |k: &str| j.get(k).and_then(Json::str).map(str::to_string);
            Some(Item { sha: s("sha")?, file: s("file")?, made: s("mod").ok_or(s("why").unwrap_or_default()), pick: j.get("pick").is_some_and(Json::truthy) })
        };
        Ok(match Json::parse(&text).ok().as_ref().and_then(|j| j.get("items")) {
            Some(Json::Arr(a)) => Record { items: a.iter().filter_map(item).collect() },
            _ => Record::default(),
        })
    }

    /// Change the file: read, change and write under the folder's lock, as another thread or game may do the same.
    fn edit(mods: &Path, f: impl FnOnce(&mut Record)) -> io::Result<()> {
        let _lock = install::lock(mods);
        let mut r = Record::load(mods)?;
        f(&mut r);
        let q = catalog::q;
        let line = |i: &Item| {
            let (k, v) = i.made.as_ref().map_or_else(|why| ("why", why), |id| ("mod", id));
            format!("{{\"sha\": {}, \"file\": {}, \"{k}\": {}, \"pick\": {}}}", q(&i.sha), q(&i.file), q(v), i.pick)
        };
        let text = format!("{{\"items\": [\n{}\n]}}\n", r.items.iter().map(line).collect::<Vec<_>>().join(",\n"));
        std::fs::create_dir_all(mods.join(".skins"))?;
        queue::write_atomic(&Record::path(mods), text.as_bytes())
    }
}

/// A skin's path under `Cosmetics/`, as the record names it.
pub fn file_of(s: &Skin) -> String {
    format!("skins/{}/{}", s.slot, s.path.file_name().unwrap_or_default().to_string_lossy())
}

/// The fighter and the retail colour of an item's slot folder.
fn slot_of(file: &str) -> Option<(usize, usize)> {
    let disc = cosmetics::slot_file(file.split('/').nth(1)?);
    let fk = catalog::fighter_by_pl(disc.get(2..4)?)?;
    Some((fk, catalog::colour_index(fk, disc.get(4..6)?)?))
}

/// Nana -> Popo, Sheik -> Zelda; anyone else is their own.
fn main_of(fk: usize) -> usize {
    [10, 19].into_iter().find(|&m| partner_of(m) == Some(fk)).unwrap_or(fk)
}

/// What a conversion goes by, besides the files.
pub struct Old<'a> {
    pub root: &'a Path,
    pub mods: &'a Path,
    /// Slot -> the name chosen for it.
    pub chosen: &'a HashMap<String, String>,
    /// Whether a slot's own pictures are on.
    pub portrait: &'a dyn Fn(&str) -> bool,
    pub approved: &'a [ApprovedEntry],
    pub blocked: &'a [(&'static str, &'static str)],
}

/// One old costume file.
struct Costume {
    skin: Skin,
    file: String,
    sha: [u8; 32],
    /// The fighter and colour its own bytes name, or why it cannot be used.
    kind: Result<(usize, usize), String>,
    chosen: bool,
}

impl Costume {
    fn read(&self) -> io::Result<Vec<u8>> {
        let b = read_capped(&self.skin.path, MAX_MEMBER)?;
        if sha256(&b) == self.sha { Ok(b) } else { Err(io::Error::other("it is being changed")) }
    }
}

fn kind_of(b: &[u8]) -> Result<(usize, usize), String> {
    let (fk, _, colour) = install::dat_costume(b)?;
    Ok((fk, catalog::colour_index(fk, &colour).ok_or_else(|| format!("{} has no colour {colour}", catalog::FIGHTERS[fk].label))?))
}

impl Old<'_> {
    fn look(&self, skin: Skin, done: &Record) -> Option<Costume> {
        let file = file_of(&skin);
        let b = read_capped(&skin.path, MAX_MEMBER).map_err(|e| eprintln!("old skins: {file}: {e}")).ok()?;
        let sha = sha256(&b);
        let kind = match done.items.iter().find(|i| i.sha == hex32(&sha)) {
            Some(i) => i.made.clone().and_then(|_| kind_of(&b)),
            None if blocked_in(self.blocked, &SkinSource::local(sha, None)).is_some() => Err("It can crash the game.".into()),
            None if b.len() > COSTUME_FILE_MAX => Err("It is too big.".into()),
            None => kind_of(&b).and_then(|k| melee_engine::archive::check_loadable(&b, &[]).map(|()| k)),
        };
        let chosen = self.chosen.get(&skin.slot).is_some_and(|n| n.eq_ignore_ascii_case(&skin.name));
        Some(Costume { skin, file, sha, kind, chosen })
    }

    /// The old file that is `c`'s other half: both chosen, else the same name.
    fn mate<'c>(all: &'c [Costume], c: &Costume, other: usize, colour: usize) -> Option<&'c Costume> {
        let mut halves = all.iter().filter(|m| m.kind == Ok((other, colour)));
        halves.clone().find(|m| c.chosen && m.chosen).or_else(|| halves.find(|m| m.skin.name.eq_ignore_ascii_case(&c.skin.name)))
    }

    /// The mod `c` is in (or why none), and that mod when it was made now. Err: left for the next launch.
    fn make(&self, all: &[Costume], done: &Record, c: &Costume, disc: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> io::Result<(Result<String, String>, Option<SkinMod>)> {
        let (fk, colour) = match &c.kind {
            Ok(k) => *k,
            Err(why) => return Ok((Err(why.clone()), None)),
        };
        // the bytes of one costume or of a pair, the main fighter's first, and the old files they came from
        let (mut dats, mut files) = (vec![c.read()?], vec![c]);
        let main = main_of(fk);
        if let Some(partner) = partner_of(main) {
            let (other, at) = if fk == main { (partner, 1) } else { (main, 0) };
            let mate = Old::mate(all, c, other, colour);
            files.splice(at..at, mate);
            dats.insert(at, match mate {
                Some(m) => m.read()?,
                None => crate::skin_share::slot_file(other as i32, colour as i32).and_then(|f| disc(&f)).ok_or_else(|| io::Error::other("its other half is not on the disc"))?,
            });
        }
        let mut src = SkinSource::local(sha256(&dats[0]), dats.get(1).map(|p| sha256(p)));
        let mut prov = Provenance { title: files[0].skin.name.clone(), ..Default::default() };
        // the key is by both hashes
        let key = install_key(&src);
        if let Some(e) = self.approved.iter().find(|e| install_key(&e.source) == key) {
            src = e.source;
            prov = Provenance { title: e.title.clone(), author: e.author.clone(), page_url: e.page_url.clone() };
        }
        // here already: the same bytes or its other half made it, or it came from Nucleus (on or off, as the player has it)
        let site = format!("skins-nucleus-{key}");
        let known = done.items.iter().filter_map(|i| i.made.clone().ok()).find(|id| id.ends_with(&key));
        if let Some(id) = known.or_else(|| self.mods.join(&site).is_dir().then_some(site)) {
            return Ok((Ok(id), None));
        }
        let id = mod_id(&src);
        if !self.mods.join(&id).is_dir() && install::subdirs(self.mods).len() >= melee_data::modreg::MODS_MAX {
            return Err(io::ErrorKind::QuotaExceeded.into());
        }
        let picture = |kind: &str| {
            let own = files.iter().map(|c| c.skin.path.with_extension(format!("{kind}.png")));
            let on = |slot: &str| files.iter().any(|c| c.chosen && c.skin.slot == slot) && (self.portrait)(slot);
            let slots = slot_pictures(self.root).into_iter().filter(|p| p.1 == kind && on(&p.0)).map(|p| p.2);
            own.chain(slots).find_map(|p| read_capped(&p, crate::skin_art::ART_MAX_BYTES).ok())
        };
        // its bytes are checked by now: what fails here is the disk
        let (dir, ..) = write_mod(self.mods, &src, &prov, &dats[0], dats.get(1).map(Vec::as_slice), picture("csp").as_deref(), picture("stock").as_deref(), &|_| Ok(())).map_err(io::Error::other)?;
        Ok((Ok(id.clone()), Some(SkinMod { id, payload: dir.join("files"), dir })))
    }

    /// Convert what the record does not have yet. `go` is asked before every file (false: stop); `disc` reads the game's
    /// own files; `made` gets every new slot.
    pub fn convert(&self, go: &mut dyn FnMut() -> bool, disc: &mut dyn FnMut(&str) -> Option<Vec<u8>>, made: &mut dyn FnMut(SkinMod)) -> io::Result<Record> {
        let mut done = Record::load(self.mods)?;
        let mut all = Vec::new();
        for s in cosmetics::list(self.root) {
            if !go() {
                return Ok(done);
            }
            all.extend(self.look(s, &done));
        }
        for c in &all {
            let sha = hex32(&c.sha);
            if done.items.iter().any(|i| i.sha == sha && i.file == c.file) {
                continue;
            }
            if !go() {
                break;
            }
            let (id, new) = match self.make(&all, &done, c, disc) {
                Ok(r) => r,
                Err(e) if e.kind() == io::ErrorKind::QuotaExceeded => {
                    eprintln!("old skins: the game takes {} mods: the rest wait until some are removed", melee_data::modreg::MODS_MAX);
                    break;
                }
                Err(e) => {
                    eprintln!("old skins: {}: {e}: tried again at the next launch", c.file);
                    continue;
                }
            };
            eprintln!("old skins: {}: {}", c.file, id.as_ref().unwrap_or_else(|e| e));
            let item = Item { sha, file: c.file.clone(), made: id, pick: c.chosen };
            Record::edit(self.mods, |r| r.items.push(item.clone()))?;
            MEM.with(|m| m.1.items.push(item.clone()));
            done.items.push(item);
            if let Some(m) = new {
                made(m);
            }
        }
        Ok(done)
    }
}

// ---- the running game

/// The mods folder and its record, for the select: no disk on the game thread.
static MEM: melee_engine::arena::SysStatic<(PathBuf, Record)> = melee_engine::arena::SysStatic::new(Default::default);

/// The looks list replaces the old mounts (`MELEE_LOOKS=1`).
pub fn looks() -> bool {
    std::env::var("MELEE_LOOKS").is_ok_and(|v| v == "1")
}

/// Once a run, on a thread of its own, after the game has built its skin registry and never during netplay.
pub fn start_at_launch(mods: PathBuf, iso: Option<String>) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    if !looks() || !crate::cfg::flag("cosmetics", true) {
        return;
    }
    STARTED.call_once(move || {
        unsafe {
            skins_view::PICKS = Some(picks);
            skins_view::DROP_PICK = Some(drop_pick);
            skins_view::BROKEN = Some(broken);
        }
        let _ = std::thread::Builder::new().name("old skins".into()).spawn(move || {
            let _s = melee_engine::arena::SysScope::enter();
            let run = || {
                let rec = Record::load(&mods)?;
                MEM.with(|m| *m = (mods.clone(), rec));
                while !skins_host::booted() {
                    std::thread::sleep(Duration::from_millis(250));
                }
                let root = cosmetics::dir();
                let old = Old {
                    root: &root,
                    mods: &mods,
                    chosen: &cosmetics::chosen(&cosmetics::list(&root)),
                    portrait: &crate::cosmetics_import::portrait_on,
                    approved: &crate::skin_seed::saved_list(&mods).skins,
                    blocked: BLOCKED,
                };
                let mut disc = iso.as_deref().and_then(|p| melee_engine::gcm::Gcm::open(p).ok());
                old.convert(
                    &mut || crate::skin_exchange::wait_out_netplay(Duration::from_secs(24 * 3600)),
                    &mut |f| disc.as_mut()?.read(f).ok(),
                    &mut skins_host::queue_session_skin,
                )
            };
            if let Err(e) = run() {
                eprintln!("old skins: {e}");
            }
        });
    });
}

/// The rows of `ck` by the key of the mod each came from ([`install_key`]): a pick is by hash, whoever made the slot.
fn rows(ck: i32) -> Vec<(String, u8)> {
    skins_host::DrawerRowsCK(ck).iter().filter_map(|r| Some((install_key(&r.source?), r.costume))).collect()
}

fn is_mod(i: &Item, key: &str) -> bool {
    i.made.as_ref().is_ok_and(|id| id.ends_with(key))
}

fn is_for(i: &Item, ck: i32) -> bool {
    let fk = usize::try_from(skins_host::ck_to_fk(ck)).ok();
    slot_of(&i.file).is_some_and(|s| fk.is_some_and(|fk| main_of(s.0) == main_of(fk)))
}

// The select asks these on the game thread: they never wait. While a new item is being added the answer is empty.

/// (retail colour, the costume that takes its place) of external character `ck`.
pub fn picks(ck: i32) -> Vec<(u8, u8)> {
    let rows = rows(ck);
    let mut out = BTreeMap::new();
    MEM.try_with(|m| {
        for i in m.1.items.iter().filter(|i| i.pick && is_for(i, ck)) {
            let (Some((_, colour)), Some(row)) = (slot_of(&i.file), rows.iter().find(|r| is_mod(i, &r.0))) else { continue };
            // the newest: a half chosen later made another pair
            out.insert(colour as u8, row.1);
        }
    });
    out.into_iter().collect()
}

/// The player took `costume` off: its colour is the game's own again.
pub fn drop_pick(ck: i32, costume: u8) {
    let Some((key, _)) = rows(ck).into_iter().find(|r| r.1 == costume) else { return };
    let drop = move |r: &mut Record| {
        let at = |i: &Item| slot_of(&i.file).map(|s| (main_of(s.0), s.1));
        // with any older pick of that colour
        let off: Vec<_> = r.items.iter().filter(|i| i.pick && is_mod(i, &key)).map(at).collect();
        r.items.iter_mut().filter(|i| off.contains(&at(i))).for_each(|i| i.pick = false);
    };
    MEM.try_with(|m| drop(&mut m.1));
    let _ = std::thread::Builder::new().name("old skins".into()).spawn(move || {
        let _s = melee_engine::arena::SysScope::enter();
        let mods = MEM.with(|m| {
            drop(&mut m.1);
            m.0.clone()
        });
        if let Err(e) = Record::edit(&mods, drop) {
            eprintln!("old skins: the pick is not saved: {e}");
        }
    });
}

/// The old skins of `ck` that did not become slots: name and reason.
pub fn broken(ck: i32) -> Vec<(String, String)> {
    let name = |i: &Item| Path::new(&i.file).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    MEM.try_with(|m| m.1.items.iter().filter(|i| is_for(i, ck)).filter_map(|i| Some((name(i), i.made.clone().err()?))).collect()).unwrap_or_default()
}

/// Take the converted slots out again, as the Nucleus page removes a mod: now, or at the next launch when a game has them
/// open. The record keeps them, so they are not made again. Returns those that are out.
pub fn unconvert(mods: &Path) -> io::Result<Vec<String>> {
    let mut ids = install::subdirs(mods);
    ids.retain(|d| d.starts_with("skins-local-"));
    installed::mark_removed(mods, &ids).map_err(io::Error::other)?;
    installed::at_launch(mods);
    ids.retain(|d| !mods.join(d).exists());
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin_art::{png_to_gxtex, test_png, CSP_SIZE};
    use crate::skin_store::installed_sources;
    use melee_data::netid;
    use std::collections::BTreeSet;

    /// The costume an old file of `slot` holds; `tex` makes the bytes its own.
    fn dat(slot: &str, tex: u8) -> Vec<u8> {
        let (fk, colour) = slot_of(&format!("skins/{slot}/x.dat")).unwrap();
        let f = &catalog::FIGHTERS[fk];
        crate::skin_store::tests::costume_of(f.token, f.colours.split(',').nth(colour).unwrap(), tex)
    }
    fn png(red: u8) -> Vec<u8> {
        test_png(4, 4, &|_, _| [red, 0, 0, 255])
    }

    struct Setup {
        dir: PathBuf,
        approved: Vec<ApprovedEntry>,
        blocked: Vec<(&'static str, &'static str)>,
        disc: bool,
        /// How often `go` says yes.
        go: std::cell::Cell<i32>,
    }
    impl Setup {
        fn new(tag: &str, skins: &[(&str, &str, u8)]) -> Setup {
            let dir = std::env::temp_dir().join(format!("old_skins_{tag}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("mods")).unwrap();
            let t = Setup { dir, approved: Vec::new(), blocked: Vec::new(), disc: true, go: i32::MAX.into() };
            skins.iter().for_each(|&(slot, name, tex)| t.put(&format!("skins/{slot}/{name}.dat"), &dat(slot, tex)));
            t
        }
        fn root(&self) -> PathBuf {
            self.dir.join("Cosmetics")
        }
        fn mods(&self) -> PathBuf {
            self.dir.join("mods")
        }
        fn put(&self, file: &str, b: &[u8]) {
            let p = self.root().join(file);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        }
        fn run(&self, chosen: &[(&str, &str)], made: &mut dyn FnMut(SkinMod)) -> Record {
            let (root, mods) = (self.root(), self.mods());
            let chosen = chosen.iter().map(|c| (c.0.to_string(), c.1.to_string())).collect();
            let old = Old { root: &root, mods: &mods, chosen: &chosen, portrait: &|s| s != "plfxla", approved: &self.approved, blocked: &self.blocked };
            // the disc's own costumes are tex 200
            let mut go = || self.go.replace(self.go.get() - 1) > 0;
            old.convert(&mut go, &mut |f| self.disc.then(|| dat(&f[..6].to_ascii_lowercase(), 200)), made).unwrap()
        }
        fn convert(&self, chosen: &[(&str, &str)]) -> Record {
            self.run(chosen, &mut |_| {})
        }
        fn slots(&self) -> Vec<String> {
            install::subdirs(&self.mods())
        }
        /// (main file, partner file) of every slot.
        fn pairs(&self) -> BTreeSet<([u8; 32], Option<[u8; 32]>)> {
            installed_sources(&self.mods()).iter().map(|s| (s.sha256, s.partner.map(|p| p.sha256))).collect()
        }
        /// Every file under Cosmetics/ with the hash of its bytes, and the time of every skin.
        fn snapshot(&self) -> (Vec<netid::FileId>, Vec<std::time::SystemTime>) {
            let times = cosmetics::list(&self.root()).iter().map(|s| s.path.metadata().unwrap().modified().unwrap()).collect();
            (netid::hash_mod("", &self.root(), &mut netid::Cache::in_memory(), netid::Mode::Force).unwrap().files, times)
        }
    }
    impl Drop for Setup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
    fn sha(slot: &str, tex: u8) -> [u8; 32] {
        sha256(&dat(slot, tex))
    }

    /// The select's questions do not wait: another test may be adding an item just then.
    #[track_caller]
    fn soon(f: impl Fn() -> bool) {
        assert!((0..1000).any(|_| f() || { std::thread::sleep(Duration::from_millis(10)); false }));
    }

    #[test]
    fn converts_once_and_touches_nothing() {
        let t = Setup::new("once", &[("plfxnr", "Red", 1), ("plfxnr", "Night", 2), ("plmsbk", "Gold", 3)]);
        let before = t.snapshot();
        let r = t.convert(&[("plfxnr", "Night")]);
        assert_eq!(r.items.iter().filter(|i| i.made.is_ok()).count(), 3);
        assert_eq!(r.items.iter().filter(|i| i.pick).map(|i| i.file.as_str()).collect::<Vec<_>>(), ["skins/plfxnr/Night.dat"]);
        assert_eq!(t.snapshot(), before);
        assert_eq!(Record::load(&t.mods()).unwrap(), r);
        let slots = t.slots();
        assert_eq!(slots.len(), 3);
        // the player removes one
        std::fs::remove_dir_all(t.mods().join(&slots[0])).unwrap();
        t.convert(&[("plfxnr", "Night")]);
        assert_eq!(t.slots().len(), 2, "not made again");
        t.put("skins/plfxnr/Later.dat", &dat("plfxnr", 4));
        t.convert(&[]);
        assert_eq!(t.slots().len(), 3, "a new file is");
    }

    #[test]
    fn same_bytes_make_one_slot() {
        let t = Setup::new("same", &[("plfxnr", "Red", 1), ("plfxnr", "Copy", 1), ("plfxnr", "Site", 2)]);
        let b = dat("plfxnr", 2);
        let site = SkinSource { nucleus_mod: 5, nucleus_file: 6, sha256: sha256(&b), partner: None };
        write_mod(&t.mods(), &site, &Provenance::default(), &b, None, None, None, &|_| Ok(())).unwrap();
        let r = t.convert(&[]);
        let local = mod_id(&SkinSource::local(sha("plfxnr", 1), None));
        assert_eq!(r.items.iter().map(|i| i.made.clone().unwrap()).collect::<Vec<_>>(), [local.clone(), local, mod_id(&site)]);
        assert_eq!(t.slots().len(), 2);
    }

    #[test]
    fn a_known_nucleus_skin_is_that_skin() {
        let mut t = Setup::new("known", &[("plfxnr", "Red", 1), ("plfxnr", "Blue", 2)]);
        let source = |tex| SkinSource { nucleus_mod: 5, nucleus_file: 6, sha256: sha("plfxnr", tex), partner: None };
        let entry = |tex| ApprovedEntry { source: source(tex), character: 2, colour: 0, title: "Theirs".into(), author: "Them".into(), page_url: String::new(), seed: true };
        t.approved = vec![entry(1)];
        let r = t.convert(&[("plfxnr", "Blue")]);
        assert_eq!(r.items[1].made, Ok(mod_id(&source(1))));
        assert_eq!(installed_sources(&t.mods()).iter().filter(|s| **s == source(1)).count(), 1);
        // the seeds bring the other one later: the local slot goes at the next launch, the pick stays
        write_mod(&t.mods(), &source(2), &Provenance::default(), &dat("plfxnr", 2), None, None, None, &|_| Ok(())).unwrap();
        assert_eq!(t.slots().len(), 3);
        installed::at_launch(&t.mods());
        assert!(t.slots().len() == 2 && t.slots().iter().all(|s| s.starts_with("skins-nucleus-")));
        let r = t.convert(&[]);
        assert!(r.items[0].pick && is_mod(&r.items[0], &install_key(&source(2))) && t.slots().len() == 2);
        // had the seeds been first by a hair, the local slot would go too
        let late = SkinSource::local(sha("plfxnr", 2), None);
        write_mod(&t.mods(), &late, &Provenance::default(), &dat("plfxnr", 2), None, None, None, &|_| Ok(())).unwrap();
        assert!(!install::enabled_query(&t.mods(), &mod_id(&late)).unwrap());
    }

    #[test]
    fn pairs() {
        let t = Setup::new("pairs", &[("plppnr", "Pick", 1), ("plppnr", "Same", 2), ("plppgr", "Same", 3), ("plnnnr", "Other", 4), ("plnnnr", "Same", 5), ("plnnaq", "Same", 6)]);
        let r = t.convert(&[("plppnr", "Pick"), ("plnnnr", "Other")]);
        let want = [("plppnr", 1, "plnnnr", 4), ("plppnr", 2, "plnnnr", 5), ("plppgr", 3, "plnnye", 200), ("plppor", 200, "plnnaq", 6)];
        assert_eq!(t.pairs(), want.map(|w| (sha(w.0, w.1), Some(sha(w.2, w.3)))).into());
        assert!(r.items.len() == 6 && r.items.iter().all(|i| i.made.is_ok()));
    }

    #[test]
    fn half_a_pair_uses_the_disc() {
        let mut t = Setup::new("half", &[("plsknr", "Night", 1)]);
        t.disc = false;
        assert!(t.convert(&[]).items.is_empty() && t.slots().is_empty(), "no disc file: later");
        t.disc = true;
        t.convert(&[]);
        assert_eq!(t.pairs(), [(sha("plzdnr", 200), Some(sha("plsknr", 1)))].into());
    }

    #[test]
    fn pictures() {
        let t = Setup::new("pics", &[("plfxnr", "Own", 1), ("plfxor", "Chosen", 2), ("plfxor", "Not", 3), ("plfxla", "Off", 4)]);
        t.put("skins/plfxnr/Own.csp.png", &png(10));
        for (slot, red) in [("plfxnr", 20), ("plfxor", 30), ("plfxla", 40)] {
            t.put(&format!("portraits/{slot}/csp.png"), &png(red));
        }
        let r = t.convert(&[("plfxnr", "Own"), ("plfxor", "Chosen"), ("plfxla", "Off")]);
        let csp = |name: &str| {
            let id = r.items.iter().find(|i| i.file.contains(name)).unwrap().made.clone().unwrap();
            std::fs::read(t.mods().join(&id).join("files/skins").join(id.rsplit('-').next().unwrap()).join("csp.gxtex")).ok()
        };
        let art = |red| Some(png_to_gxtex(&png(red), CSP_SIZE).unwrap());
        assert_eq!((csp("Own"), csp("Chosen"), csp("Not"), csp("Off")), (art(10), art(30), None, None));
    }

    #[test]
    fn a_bad_file_says_why() {
        let mut t = Setup::new("bad", &[("plfxnr", "Good", 1), ("plfxnr", "Crash", 2)]);
        t.put("skins/plfxnr/Text.dat", b"not a costume");
        let b = dat("plfxnr", 3);
        t.put("skins/plfxnr/Cut.dat", &b[..b.len() - 8]);
        t.blocked = vec![(Box::leak(hex32(&sha("plfxnr", 2)).into_boxed_str()), "why")];
        let r = t.convert(&[]);
        let ok = |name: &str| r.items.iter().find(|i| i.file.contains(name)).unwrap().made.clone();
        assert!(ok("Good").is_ok());
        for name in ["Crash", "Text", "Cut"] {
            assert!(ok(name).is_err_and(|why| !why.is_empty()), "{name}");
        }
        t.blocked.clear();
        assert_eq!(t.convert(&[]), r, "the same bytes are not tried again");
        t.put("skins/plfxnr/Text.dat", &b);
        assert_eq!((t.convert(&[]).items.len(), t.slots().len()), (5, 2));
    }

    #[test]
    fn stopped_half_way() {
        let t = Setup::new("stop", &[("plfxnr", "A", 1), ("plfxnr", "B", 2), ("plfxnr", "C", 3)]);
        // a disk that takes no more: nothing is recorded, the rest go on
        let staging = t.mods().join(format!(".staging-{}", mod_id(&SkinSource::local(sha("plfxnr", 1), None))));
        std::fs::write(&staging, b"").unwrap();
        let mut n = 0;
        let stop = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            t.run(&[], &mut |_| {
                n += 1;
                assert!(n < 2, "stopped");
            })
        }));
        assert!(stop.is_err());
        assert_eq!(Record::load(&t.mods()).unwrap().items.len(), 2);
        std::fs::remove_file(&staging).unwrap();
        assert_eq!((t.convert(&[]).items.len(), t.slots().len()), (3, 3));
    }

    #[test]
    fn a_match_online_stops_it() {
        let t = Setup::new("go", &[("plfxnr", "A", 1), ("plfxnr", "B", 2)]);
        // both are read, one is made
        t.go.set(3);
        assert_eq!((t.convert(&[]).items.len(), t.slots().len()), (1, 1));
        t.go.set(0);
        assert_eq!((t.convert(&[]).items.len(), t.slots().len()), (1, 1));
    }

    #[test]
    fn no_slot_is_left_off() {
        let t = Setup::new("off", &[("plfxnr", "Red", 1)]);
        let (mods, id) = (t.mods(), mod_id(&SkinSource::local(sha("plfxnr", 1), None)));
        let list = |text: &str| std::fs::write(mods.join("enabled.txt"), text).unwrap();
        // the list cannot be written: later
        list("other\n");
        std::fs::create_dir(mods.join("enabled.txt.tmp")).unwrap();
        assert!(t.convert(&[]).items.is_empty() && !mods.join(&id).exists());
        std::fs::remove_dir(mods.join("enabled.txt.tmp")).unwrap();
        t.convert(&[]);
        assert!(install::enabled_query(&mods, &id).unwrap());
        // there but off, and not in the record: turned on, and the game gets it
        list("other\n");
        std::fs::remove_file(Record::path(&mods)).unwrap();
        let mut made = String::new();
        t.run(&[], &mut |m| made = m.id);
        assert!(install::enabled_query(&mods, &id).unwrap() && made == id);
        // one from Nucleus that the player turned off stays off
        let (site, b) = (SkinSource { nucleus_mod: 5, nucleus_file: 6, sha256: sha("plfxnr", 2), partner: None }, dat("plfxnr", 2));
        write_mod(&mods, &site, &Provenance::default(), &b, None, None, None, &|_| Ok(())).unwrap();
        list("other\n");
        t.put("skins/plfxnr/Theirs.dat", &b);
        assert_eq!(t.convert(&[]).items[1].made, Ok(mod_id(&site)));
        assert!(!install::enabled_query(&mods, &mod_id(&site)).unwrap());
    }

    #[test]
    fn the_game_takes_so_many_mods() {
        let t = Setup::new("full", &[("plfxnr", "A", 1), ("plfxnr", "B", 2)]);
        (0..melee_data::modreg::MODS_MAX - 1).for_each(|n| std::fs::create_dir_all(t.mods().join(format!("m{n}"))).unwrap());
        assert_eq!(t.convert(&[]).items.len(), 1);
        std::fs::remove_dir_all(t.mods().join("m0")).unwrap();
        assert_eq!(t.convert(&[]).items.len(), 2);
    }

    #[test]
    fn undo() {
        let t = Setup::new("undo", &[("plfxnr", "Red", 1), ("plmsbk", "Gold", 3)]);
        let before = t.snapshot();
        t.convert(&[]);
        assert_eq!(unconvert(&t.mods()).unwrap().len(), 2);
        assert!(t.slots().is_empty() && t.snapshot() == before);
        assert_eq!(install::subdirs(&t.mods().join(".removed")).len(), 2);
        assert_eq!((t.convert(&[]).items.len(), t.slots().len()), (2, 0));
    }

    const ZELDA: i32 = 18;
    /// The game's skins: costumes from 5 up.
    fn registry(skins: &[(i32, SkinSource)]) {
        let mut reg = skins_host::Reg::default();
        for &(fk, source) in skins {
            reg.add(&skins_host::Costume { fk, order: reg.c.len() as i32, source: Some(source), ..Default::default() });
        }
        reg.finalize(&|_| 5, &|_| None);
        skins_host::install_for_test(Some(reg));
    }
    #[track_caller]
    fn is(ck: i32, want: &[(u8, u8)]) {
        soon(|| picks(ck) == want);
    }

    /// Zelda was chosen and converted alone; later the player chose a Sheik for the same colour.
    #[test]
    fn the_newer_pick_wins() {
        let _one = crate::skin_exchange::tests::REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        let t = Setup::new("newer", &[("plzdre", "A", 1)]);
        t.convert(&[("plzdre", "A")]);
        t.put("skins/plskre/B.dat", &dat("plskre", 2));
        let r = t.convert(&[("plzdre", "A"), ("plskre", "B")]);
        MEM.with(|m| *m = (t.mods(), r));
        registry(&[200, 2].map(|sheik| (19, SkinSource::local(sha("plzdre", 1), Some(sha("plskre", sheik))))));
        is(ZELDA, &[(1, 6)]);
        // taken off, the older one does not come back
        drop_pick(ZELDA, 6);
        soon(|| Record::load(&t.mods()).unwrap().items.iter().all(|i| !i.pick));
        skins_host::install_for_test(None);
    }

    #[test]
    fn picks_follow_the_hash() {
        const ROY: i32 = 23;
        let _one = crate::skin_exchange::tests::REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        let t = Setup::new("picks", &[("plfebu", "Blue", 1), ("plfere", "Red", 2), ("plfere", "Spare", 3), ("plsknr", "Night", 4)]);
        t.put("skins/plfegr/Bad.dat", b"not a costume");
        let r = t.convert(&[("plfebu", "Blue"), ("plfere", "Red"), ("plsknr", "Night")]);
        MEM.with(|m| *m = (t.mods(), r));
        // another skin first
        let old = |slot, tex| SkinSource::local(sha(slot, tex), None);
        let zelda = SkinSource::local(sha("plzdnr", 200), Some(sha("plsknr", 4)));
        registry(&[(26, SkinSource::local([9; 32], None)), (26, old("plfere", 2)), (26, old("plfere", 3)), (26, old("plfebu", 1)), (19, zelda)]);
        is(ROY, &[(1, 6), (2, 8)]);
        is(ZELDA, &[(0, 5)]);
        drop_pick(ROY, 6);
        is(ROY, &[(2, 8)]);
        // saved on its own thread
        soon(|| Record::load(&t.mods()).unwrap().items.iter().filter(|i| i.pick).count() == 2);
        MEM.with(|m| m.1 = Record::load(&t.mods()).unwrap());
        is(ROY, &[(2, 8)]);
        soon(|| broken(ROY).iter().any(|b| b.0 == "Bad" && !b.1.is_empty()));
        skins_host::install_for_test(None);
    }
}
