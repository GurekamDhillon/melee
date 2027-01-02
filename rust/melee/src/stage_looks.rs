//! Which look each stage gets: a shuffle bag per stage, and the match that moves it on.
//!
//! Which looks are ticked is in enabled.txt. What a stage has shown, and whether the disc's own look is ticked too, is
//! in `<mods>/.looks/stages.json`. Looks are named by their mod's folder; the disc's is "".
use crate::cosmetics_import::Json;
use crate::live_mods::{self, Disc, Kind};
use crate::part_choice::{self, Parts, Who};
use crate::nucleus::{catalog::{q, STAGE_NAMES}, install, installed, queue::write_atomic};
use crate::{stage_check, stage_forms};
use crate::wardrobe::{self, Door, Shelf};
use melee_data::modreg::{skin_file_retail, Mod, ModSet, RETAIL};
use melee_engine::{arena::{SysScope, SysStatic}, asset, figure::Loaded, gcm::Gcm, skins_host::{self, SkinSource}, swaps, swaps::ModFile};
use melee_modes::tu::looks::{Change, Of, Own, Part, Wearer};
use melee_gx::{readback::{Captured, Ring}, render::Renderer};
use melee_modes::tu::{mnfigure::Figure, wardrobe::Slot};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

/// One stage's memory.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Bag {
    /// The disc's look is ticked.
    pub disc: bool,
    /// The looks that had their turn in this round, the last one at the end.
    pub shown: Vec<String>,
}

/// The next look and the bag after it. `on`: ticked, "" too when the disc's is. `ok`: allowed in this match.
/// `roll(n)`: a host random number below n.
pub fn next(bag: &Bag, on: &[String], ok: &dyn Fn(&str) -> bool, roll: &mut dyn FnMut(usize) -> usize) -> (String, Bag) {
    let last = bag.shown.last();
    let mut shown: Vec<String> = bag.shown.iter().filter(|l| on.contains(l)).cloned().collect();
    let may: Vec<&String> = on.iter().filter(|l| l.is_empty() || ok(l)).collect();
    let mut due: Vec<&String> = may.iter().copied().filter(|l| !shown.contains(l)).collect();
    if due.is_empty() {
        // a new round for these; one this match does not allow keeps its place in the old one
        shown.retain(|l| !may.contains(&l));
        due = may;
        if due.len() > 1 {
            due.retain(|l| Some(*l) != last);
        }
    }
    let look = if due.is_empty() { String::new() } else { due[roll(due.len())].clone() };
    shown.push(look.clone());
    (look, Bag { disc: bag.disc, shown })
}

/// One stage's look for each match. Matches are numbered (`swaps::match_no`).
#[derive(Default)]
pub struct Turn {
    /// The look that waits for the next match, and the bag after it.
    waits: Option<(String, Bag)>,
    /// The last match that was set up, and its look.
    set: Option<(u32, String)>,
}

impl Turn {
    /// The look of match `no`. A match that was already set up keeps its look. Any other number gets the look that
    /// waits: drawn the first time anyone asks, then kept until a match uses it.
    pub fn show(&mut self, no: u32, bag: &Bag, on: &[String], ok: &dyn Fn(&str) -> bool, roll: &mut dyn FnMut(usize) -> usize) -> &str {
        if self.set.as_ref().is_some_and(|s| s.0 == no) {
            return &self.set.as_ref().unwrap().1;
        }
        let may = |l: &String| l.is_empty() || ok(l);
        let holds = self.waits.as_ref().is_some_and(|(l, _)| if on.iter().any(may) { on.contains(l) && may(l) } else { l.is_empty() });
        if !holds {
            self.waits = Some(next(bag, on, ok, roll));
        }
        &self.waits.as_ref().unwrap().0
    }

    /// Match `no` is set up with that look. The bag moves once per number. True: it moved.
    pub fn commit(&mut self, no: u32, bag: &mut Bag) -> bool {
        if self.set.as_ref().is_some_and(|s| s.0 == no) {
            return false;
        }
        let Some((look, after)) = self.waits.take() else { return false };
        bag.shown = after.shown; // the disc's tick may have changed since
        self.set = Some((no, look));
        true
    }
}

fn file(mods: &Path) -> PathBuf {
    mods.join(".looks").join("stages.json")
}

/// The bags by stage ("GrNBa"). A missing or damaged file starts afresh.
pub fn load(mods: &Path) -> BTreeMap<String, Bag> {
    let text = melee_core::inlimits::read_capped(&file(mods), 1 << 20).unwrap_or_default();
    let Ok(Json::Obj(stages)) = Json::parse(&String::from_utf8_lossy(&text)) else { return BTreeMap::new() };
    let bag = |j: &Json| Bag {
        disc: j.get("disc").is_some_and(Json::truthy),
        shown: match j.get("shown") {
            Some(Json::Arr(a)) => a.iter().filter_map(Json::str).map(str::to_string).collect(),
            _ => Vec::new(),
        },
    };
    stages.iter().map(|(stem, j)| (stem.clone(), bag(j))).collect()
}

pub fn save(mods: &Path, bags: &BTreeMap<String, Bag>) -> std::io::Result<()> {
    let line = |(stem, b): (&String, &Bag)| {
        let shown: Vec<String> = b.shown.iter().map(|l| q(l)).collect();
        format!("{}: {{\"disc\": {}, \"shown\": [{}]}}", q(stem), b.disc, shown.join(", "))
    };
    write_atomic(&file(mods), format!("{{\n{}\n}}\n", bags.iter().map(line).collect::<Vec<_>>().join(",\n")).as_bytes())
}

// ---- the running game: the hook's side is the game thread, the reading and checking a worker's

/// The longest a load waits for the worker.
const WAIT: Duration = Duration::from_secs(2);

/// One load, or one that may come.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Ask {
    /// The stage's row in [`RETAIL`].
    row: usize,
    no: u32,
    /// The disc's stage, drawn as the look (`stage_check::join`), not the look's own file.
    strict: bool,
    /// Hinted for the Random pool: it takes no other plan's place.
    low: bool,
    /// The form of a stage that was chosen: no turn of the looks.
    form: Option<[u8; 8]>,
}

/// What it gets: a mod's files by their disc names, or none for the disc's.
struct Ready {
    ask: Ask,
    id: String,
    files: Vec<(String, ModFile)>,
    /// The asset service knows.
    hinted: bool,
}

#[derive(Default)]
struct State {
    /// A bit for each row that has a look that is on.
    rows: u32,
    asks: VecDeque<Ask>,
    used: VecDeque<Ask>,
    ready: Vec<Ready>,
    /// The last load, whether the worker's answer was there, and the names it put in the table.
    shown: Option<(Ask, bool, Vec<String>)>,
    /// The match whose files leave no room for a look.
    full: Option<u32>,
    /// The last match that was set up.
    last: Option<Ask>,
    /// The songs that are on. They need no table: the sound asks for a file when it starts one.
    songs: Vec<(String, PathBuf)>,
    /// The effect banks and menu files that are on, and the names of those in the table.
    banks: Vec<(String, ModFile)>,
    menus: Vec<(String, ModFile)>,
    bank_rows: Vec<String>,
    menu_rows: Vec<String>,
    /// The table has these menu files, or none because they are not allowed.
    menus_put: Option<bool>,
    /// The stages for the lists of the select screens, from the first time one is open; and that they are to be made.
    list: Option<Arc<Vec<Wearer>>>,
    list_due: bool,
    parts: Parts,
    /// What the lists turned on or off and is still to be written: the stage's row for the disc's look, the look, on.
    ticks: VecDeque<(usize, String, bool)>,
    rescan: bool,
    quit: bool,
}

impl State {
    /// The answer for `ask`. The look that waits is the same whatever the coming match's number will be.
    fn find(&mut self, ask: Ask) -> Option<&mut Ready> {
        let last = self.last;
        let again = |a: Ask| last.is_some_and(|l| (l.row, l.no) == (a.row, a.no));
        self.ready.iter_mut().find(|r| (r.ask.row, r.ask.strict, r.ask.form, again(r.ask)) == (ask.row, ask.strict, ask.form, again(ask)))
    }

    /// A tick of the lists. They show it at once, and the worker writes it.
    fn tick(&mut self, port: usize, of: Of, id: String, on: bool) {
        match of {
            Of::Stage(kind) => {
                let Some(row) = RETAIL.iter().position(|r| r.0 == kind as i32) else { return };
                let list = self.list.iter_mut().flat_map(|l| Arc::make_mut(l)).filter(|w| w.of == of);
                list.flat_map(|w| &mut w.looks).filter(|l| l.id == id).for_each(|l| l.on = on);
                self.ticks.push_back((row, id, on));
            }
            Of::Part(fighter, part) => self.ticks.extend(self.parts.choose(port, fighter as usize, part, &id, on).into_iter().map(|(id, on)| (0, id, on))),
        }
    }
}

struct Game {
    mods: PathBuf,
    /// `--enable`, instead of enabled.txt.
    enabled: Option<Vec<String>>,
    iso: Option<String>,
    /// The stages that a mounted mod replaces, a bit per row: online both sides have agreed on that file.
    mounted: u32,
    /// The mounted mods' sound files.
    sounds: Vec<(String, PathBuf)>,
    s: Mutex<State>,
    cv: Condvar,
}

static GAME: SysStatic<Option<Arc<Game>>> = SysStatic::new(|| None);
/// The run has a peer, a spectated match or a replay. Until the menus say otherwise, yes.
static STRICT: AtomicBool = AtomicBool::new(true);
/// The menus are this run's own: no other machine and no recording follows them.
static MENUS: AtomicBool = AtomicBool::new(false);
/// The title's demo matches use no turn.
static DEMO: AtomicBool = AtomicBool::new(false);
/// What the lists did, on its way to [`tick`]: the game thread's alone.
static TICKS: SysStatic<Vec<Tick>> = SysStatic::new(Vec::new);
enum Tick {
    /// In a port, a look on or off.
    Turn(usize, Of, String, bool),
    /// See [`keep`], [`left`], [`chose`] and [`pose`].
    Keep(usize),
    Left(usize),
    Chose(usize, Door),
    Posed(Captured),
}
/// The pictures of fighters in doors that become portraits: by port, where the renderer draws them; and those it is sending back. The
/// game thread's alone.
static POSES: SysStatic<(Vec<(usize, u64)>, Option<Ring>)> = SysStatic::new(Default::default);
/// No door: the Toy Box's own picture.
const SHOT_PORT: usize = 4;
static SHOT: SysStatic<Option<Captured>> = SysStatic::new(|| None);
/// How often the mods folder was read: the mod page reads it again then.
static SCANS: AtomicU64 = AtomicU64::new(0);

fn owned(m: &Mod) -> bool {
    live_mods::kind(m) == Some(Kind::Stage)
}

/// The files of a mod for stage `row`: disc names and paths.
fn files_of(m: &Mod, row: usize) -> Vec<(String, PathBuf)> {
    live_mods::files(m).into_iter().filter(|(n, _)| skin_file_retail(n.as_bytes()) == row as i32).collect()
}

/// The check's answer for one file, asked once while the file stays as it is. Reads and hashes: a worker's.
fn check(mods: &Path, name: &str, path: &Path, disc: Disc) -> stage_check::Verdict {
    type Key = (PathBuf, u64, Option<SystemTime>);
    static SEEN: SysStatic<HashMap<Key, stage_check::Verdict>> = SysStatic::new(HashMap::new);
    let meta = std::fs::metadata(path);
    let key = (path.to_path_buf(), meta.as_ref().map_or(0, |m| m.len()), meta.and_then(|m| m.modified()).ok());
    if let Some(v) = SEEN.with(|s| s.get(&key).cloned()) {
        return v;
    }
    let mut there = false;
    let v = stage_check::verdict(mods, name, path, &mut |n| disc(n).inspect(|_| there = true));
    // a file or a disc that could not be read now is not remembered
    if there {
        SEEN.with(|s| s.insert(key, v.clone()));
    }
    v
}

/// Why a look is not used online. None: it is. A worker's.
pub fn why_not(mods: &Path, m: &Mod, disc: Disc) -> Option<&'static str> {
    (0..RETAIL.len()).filter(|r| m.skin_mask >> r & 1 != 0).flat_map(|r| files_of(m, r)).find_map(|(name, path)| check(mods, &name, &path, disc).why)
}

/// Reads the disc's own files.
pub fn disc_of(iso: Option<&str>) -> impl FnMut(&str) -> Option<Vec<u8>> {
    let mut disc = iso.and_then(|i| Gcm::open(i).ok());
    move |n| disc.as_mut()?.read_vanilla(n).ok()
}

fn roll(n: usize) -> usize {
    use std::hash::{BuildHasher, Hasher};
    std::hash::RandomState::new().build_hasher().finish() as usize % n // semantics: allow(host-only)
}

impl Game {
    fn new(mods: &Path, enabled: Option<Vec<String>>, iso: Option<String>, mounted: u32, sounds: Vec<(String, PathBuf)>) -> Game {
        Game { mods: mods.to_path_buf(), enabled, iso, mounted, sounds, s: Mutex::default(), cv: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.s.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set(&self) -> ModSet {
        ModSet::load_with(&self.mods, false, self.enabled.as_deref())
    }

    fn changed(&self) {
        let mut s = self.lock();
        // until the worker has looked, every stage may have a look
        (s.rows, s.rescan) = (!0, true);
        s.ready.clear();
        self.cv.notify_all();
    }

    /// What is on now.
    fn scan(&self, disc: Disc) {
        let set = self.set();
        let rows = set.order.iter().map(|&i| &set.mods[i]).filter(|m| owned(m)).fold(0, |r, m| r | m.skin_mask);
        let songs = live_mods::on(&set, Kind::Song).flat_map(live_mods::files).collect();
        let (parts, (picks, mixes)) = (part_choice::have(&self.mods, &set), part_choice::load(&self.mods));
        let clothes = wardrobe::installed(&self.mods, &set);
        let (banks, menus) = (live_mods::read_all(&set, Kind::Bank, disc), live_mods::read_all(&set, Kind::Menu, disc));
        if rows != 0 || !banks.is_empty() {
            swaps::in_use();
        }
        let mut s = self.lock();
        (s.rows, s.songs, s.banks, s.menus, s.menus_put) = (rows, songs, banks, menus, None);
        s.list_due |= s.list.is_some();
        let State { parts: known, ticks, .. } = &mut *s;
        known.closet.found(clothes, mixes);
        known.found(parts, picks, ticks.iter().map(|t| (t.1.as_str(), t.2)));
        SCANS.fetch_add(1, Relaxed);
    }

    /// Write what was chosen for the fighters' parts, and read the looks it names.
    fn read_parts(&self, disc: Disc) {
        let (picks, new) = self.lock().parts.work();
        if let Some(text) = picks {
            let _lock = install::lock(&self.mods);
            if let Err(e) = part_choice::write(&self.mods, &text) {
                eprintln!("effects: the choices were not saved: {e}");
            }
        }
        let read = |l: (usize, Part, String)| match part_choice::read(&self.mods, &l, disc) {
            Ok(look) => Some((l.2, look)),
            Err(e) => {
                eprintln!("effects: {} is left out: {e}", l.2);
                None
            }
        };
        let looks = new.into_iter().filter_map(read).collect();
        self.lock().parts.done(looks);
    }

    /// Every stage with its looks, for the lists.
    fn stages(&self, disc: Disc) -> Vec<Wearer> {
        let (set, bags, gone) = (self.set(), load(&self.mods), installed::pending(&self.mods));
        let mut all = bare_stages();
        for s in &mut all {
            let row = (0..RETAIL.len()).find(|&r| s.of == Of::Stage(RETAIL[r].0 as u8)).unwrap();
            s.looks[0].on = bags.get(stem(row)).is_some_and(|b| b.disc);
            let there = |m: &&Mod| owned(m) && m.skin_mask >> row & 1 != 0 && (m.enabled_boot || !install::has(&gone, &m.id_str()));
            for m in set.mods.iter().filter(there) {
                let (id, name) = (m.id_str(), String::from_utf8_lossy(&m.name));
                let author = install::meta(&self.mods, &id).and_then(|j| j.get("authors")?.str().map(str::to_string)).unwrap_or_default();
                // the installer puts the stage behind a title that does not say it
                let name = name.strip_suffix(&format!(" ({})", s.name)).unwrap_or(&name).to_string();
                let why = why_not(&self.mods, m, disc);
                s.looks.push(Own { post: live_mods::post(&id), id, name, author, on: m.enabled_boot, why, pic: 0 });
            }
            // by name; the versions of one post together, in its own order
            let first: HashMap<i64, String> = s.looks[1..].iter().rev().map(|l| (l.post, l.name.to_lowercase())).collect();
            s.looks[1..].sort_by_key(|l| (first[&l.post].clone(), l.post, l.id.len(), l.id.clone()));
        }
        all
    }

    /// A tick of the lists, written.
    fn turn(&self, row: usize, id: String, on: bool) {
        let done = if id.is_empty() {
            let _lock = install::lock(&self.mods);
            let mut bags = load(&self.mods);
            bags.entry(stem(row).into()).or_default().disc = on;
            save(&self.mods, &bags).map_err(|e| e.to_string())
        } else {
            installed::set_on(&self.mods, &[id], on).map(|_| ())
        };
        if let Err(e) = done {
            eprintln!("stage looks: a look was not turned {}: {e}", if on { "on" } else { "off" });
        }
        self.changed();
    }

    fn work(&self, disc: Disc) {
        let (mut turns, mut shelf, mut forms) = (HashMap::<usize, Turn>::new(), Shelf::default(), stage_forms::Shelf::default());
        forms.look(&self.mods, self.forms());
        let stamp = || std::fs::metadata(self.mods.join("enabled.txt")).and_then(|m| m.modified()).ok();
        let mut seen = stamp();
        loop {
            let mut s = self.lock();
            if s.quit {
                return;
            } else if std::mem::take(&mut s.rescan) {
                drop(s);
                seen = stamp();
                self.scan(disc);
                forms.look(&self.mods, self.forms());
            } else if let Some(u) = s.used.pop_front() {
                drop(s);
                let _lock = install::lock(&self.mods);
                let mut bags = load(&self.mods);
                if turns.entry(u.row).or_default().commit(u.no, bags.entry(stem(u.row).into()).or_default()) {
                    if let Err(e) = save(&self.mods, &bags) {
                        eprintln!("stage looks: the rotation was not saved: {e}");
                    }
                }
            } else if let Some((row, id, on)) = s.ticks.pop_front() {
                drop(s);
                self.turn(row, id, on);
            } else if s.parts.due || s.parts.closet.save {
                drop(s);
                self.read_parts(disc);
            } else if let Some((port, bodies)) = s.parts.closet.show() {
                drop(s);
                let figure = shelf.figure(&self.mods, &bodies, disc);
                self.lock().parts.closet.shown(port, figure);
            } else if let Some(job) = s.parts.closet.make() {
                // before the stages' looks: with a new skin the folder is read again, and they are too
                drop(s);
                let skin = shelf.make(&self.mods, &job, disc);
                self.lock().parts.closet.finish(job, skin);
            } else if let Some(&ask) = s.asks.front() {
                drop(s);
                let (id, files) = self.pick(ask, &mut turns, disc);
                let mut s = self.lock();
                // the mods folder may have changed meanwhile: once more
                if s.rescan {
                    continue;
                }
                s.asks.retain(|a| (a.row, a.no, a.strict, a.form) != (ask.row, ask.no, ask.strict, ask.form));
                s.ready.push(Ready { ask, id, files, hinted: false });
                self.cv.notify_all();
            } else if forms.busy() {
                drop(s);
                forms.step();
            } else if std::mem::take(&mut s.list_due) {
                drop(s);
                let all = Arc::new(self.stages(disc));
                let mut s = self.lock();
                // a tick that came meanwhile is not in it
                if s.ticks.is_empty() { s.list = Some(all) } else { s.list_due = true }
            } else {
                if s.parts.closet.shut() {
                    shelf = Shelf::default();
                }
                // the launcher and other games write enabled.txt too
                let idle = self.cv.wait_timeout(s, Duration::from_secs(1)).is_ok_and(|(_, t)| t.timed_out());
                if idle && stamp() != seen {
                    self.changed();
                }
            }
        }
    }

    /// The installed looks' files that could be forms, and the forms of the mods that are on.
    fn forms(&self) -> Vec<PathBuf> {
        let set = self.set();
        let looks = set.mods.iter().filter(|m| owned(m)).flat_map(live_mods::files).filter(|(n, _)| stage_forms::candidate(n)).map(|f| f.1);
        let on = set.order.iter().flat_map(|&i| stage_forms::in_folder(&self.mods.join(set.mods[i].id_str())));
        looks.chain(on).collect()
    }

    /// A form for a load, read: as itself if its ground moves, which both players have then, else as a look.
    fn form(&self, id: [u8; 8], ask: Ask, disc: Disc) -> Result<(String, Vec<(String, ModFile)>), String> {
        let (form, path) = stage_forms::find(id).ok_or("it is not here")?;
        let (name, title) = (RETAIL[ask.row].1, stage_forms::title(&form));
        let retail = disc(name).ok_or("the disc has no such file")?;
        let mut file = live_mods::read(&title, name, &path, live_mods::limit(name, retail.len()))?;
        if stage_forms::read(&file.bytes).as_ref() != Some(&form) {
            return Err("it is not the file that was found".into());
        }
        if stage_check::parse(&file.bytes).is_none_or(|a| stage_check::endless(&a)) {
            return Err("the game would not finish loading it".into());
        }
        if ask.strict && !form.moves() {
            file.bytes = stage_check::join(name, &retail, &file.bytes)?.into();
            file.sha256 = melee_data::sysfiles::sha256(&file.bytes);
        }
        Ok((title, vec![(name.into(), file)]))
    }

    /// The look for a load, read.
    fn pick(&self, ask: Ask, turns: &mut HashMap<usize, Turn>, disc: Disc) -> (String, Vec<(String, ModFile)>) {
        if let Some(id) = ask.form {
            return self.form(id, ask, disc).unwrap_or_else(|e| {
                eprintln!("stage forms: {}: {e}: the disc's file loads", stage_forms::name(id));
                Default::default()
            });
        }
        let set = self.set();
        let mine = |m: &&Mod| owned(m) && m.skin_mask >> ask.row & 1 != 0;
        if !set.mods.iter().any(|m| mine(&m)) || ask.strict && self.mounted >> ask.row & 1 != 0 {
            turns.remove(&ask.row);
            return Default::default();
        }
        let mut looks = HashMap::new();
        for m in set.order.iter().map(|&i| &set.mods[i]).filter(mine) {
            let files = files_of(m, ask.row);
            let why = files.iter().find_map(|(n, p)| {
                let Some(retail) = disc(n) else { return Some("the disc has no such file") };
                match std::fs::metadata(p) {
                    Ok(m) if m.len() <= live_mods::limit(n, retail.len()) as u64 => ask.strict.then(|| check(&self.mods, n, p, disc).why).flatten(),
                    _ => Some("it is gone or too big"),
                }
            });
            if let Some(why) = why {
                eprintln!("stage looks: {} is left out: {why}", m.id_str());
            }
            looks.insert(m.id_str(), (files, why.is_none()));
        }
        let bag = load(&self.mods).remove(stem(ask.row)).unwrap_or_default();
        let on: Vec<String> = looks.keys().cloned().chain(bag.disc.then(String::new)).collect();
        let id = turns.entry(ask.row).or_default().show(ask.no, &bag, &on, &|l| looks[l].1, &mut roll).to_string();
        let read = looks.get(&id).into_iter().flat_map(|l| &l.0).map(|(name, path)| {
            let mut file = live_mods::read(&id, name, path, 64 << 20)?;
            if ask.strict {
                if check(&self.mods, name, path, disc).sha256 != file.sha256 {
                    return Err(format!("{name} is not the file that was checked"));
                }
                file.bytes = stage_check::join(name, &disc(name).ok_or("the disc has no such file")?, &file.bytes)?.into();
                file.sha256 = melee_data::sysfiles::sha256(&file.bytes);
            } else if stage_check::parse(&file.bytes).is_none_or(|a| stage_check::endless(&a)) {
                return Err(format!("the game would not finish loading {name}"));
            }
            Ok((name.clone(), file))
        });
        match read.collect::<Result<Vec<_>, String>>() {
            Ok(files) => (id, files),
            Err(e) => {
                eprintln!("stage looks: {id}: {e}: the disc's file loads");
                Default::default()
            }
        }
    }

    /// The files for a load, and whether the worker's answer was there in time.
    fn show(&self, ask: Ask) -> (String, Vec<(String, ModFile)>, bool) {
        let mut s = self.lock();
        if s.rows >> ask.row & 1 == 0 && ask.form.is_none() {
            return Default::default();
        }
        if s.find(ask).is_none() {
            s.asks.push_front(ask);
            self.cv.notify_all();
            s = self.cv.wait_timeout_while(s, WAIT, |s| s.find(ask).is_none()).unwrap_or_else(|e| e.into_inner()).0;
        }
        match s.find(ask) {
            Some(r) => (r.id.clone(), r.files.clone(), true),
            None => {
                eprintln!("stage looks: not read in time: the disc's file loads");
                Default::default()
            }
        }
    }

    /// A mod's sound file: a song that is on, else a mounted one.
    fn sound(&self, path: &str) -> Option<Vec<u8>> {
        let name = path.trim_start_matches('/');
        let file = self.lock().songs.iter().chain(&self.sounds).find(|f| f.0.eq_ignore_ascii_case(name)).map(|f| f.1.clone())?;
        melee_core::inlimits::read_capped(&file, 64 << 20).ok()
    }

    /// The match is set up with what the last load showed.
    fn commit(&self) {
        let mut s = self.lock();
        let Some((ask, answered, _)) = s.shown else { return };
        if s.last != Some(ask) {
            s.last = Some(ask);
            s.ready.clear();
            if answered && ask.form.is_none() {
                s.used.push_back(ask);
                self.cv.notify_all();
            }
        }
    }
}

fn game() -> Option<Arc<Game>> {
    GAME.with(|g| g.clone())
}

fn stem(row: usize) -> &'static str {
    RETAIL[row].1.trim_end_matches(".dat")
}

/// The mods folder of this run: its live mods answer from now on.
pub fn start(mods: &Path, enabled: Option<Vec<String>>, iso: Option<String>, mounted: u32, sounds: Vec<(String, PathBuf)>) {
    let new = Arc::new(Game::new(mods, enabled, iso, mounted, sounds));
    let g = new.clone();
    g.scan(&mut disc_of(g.iso.as_deref()));
    g.read_parts(&mut disc_of(g.iso.as_deref())); // the run may begin with a match
    let _ = std::thread::Builder::new().name("live-mods".into()).spawn(move || g.work(&mut disc_of(g.iso.as_deref())));
    if let Some(old) = GAME.with(|g| g.replace(new)) {
        old.lock().quit = true;
        old.cv.notify_all();
    }
    unsafe {
        melee_world::tu::ground::ext::hook::StageSkin_ApplyForLoad = Some(|_, file, phase| {
            let _h = SysScope::enter();
            apply(file, phase)
        });
        melee_modes::tu::ext_hook::NEW_MATCH = Some(swaps::new_match);
        asset::STAGE_LOOK = Some(hint);
        melee_runtime::tu::lbdvd::TOO_LARGE = Some(leave_out);
    }
}

pub fn own_menus() -> bool {
    MENUS.load(Relaxed)
}

/// This run's mods folder and disc.
pub fn run_mods() -> Option<(PathBuf, Option<String>)> {
    game().map(|g| (g.mods.clone(), g.iso.clone()))
}

/// The stages with the disc's looks alone, the ones played most first.
fn bare_stages() -> Vec<Wearer> {
    let normal = || vec![Own { name: "Normal".into(), ..Own::default() }];
    let kind = |stem: &str| RETAIL.iter().find(|r| r.1.trim_end_matches(".dat") == stem).map(|r| r.0 as u8);
    STAGE_NAMES.iter().filter_map(|(stem, name)| Some(Wearer { of: Of::Stage(kind(stem)?), name: name.to_string(), looks: normal() })).collect()
}

/// For the lists: every stage with its looks, the same Arc until one changed. None: ask again.
pub fn list() -> Option<Arc<Vec<Wearer>>> {
    static BARE: SysStatic<Option<Arc<Vec<Wearer>>>> = SysStatic::new(|| None);
    let _h = SysScope::enter();
    if let Some(g) = game() {
        let mut s = g.s.try_lock().ok()?;
        if s.list.is_some() {
            return s.list.clone();
        }
        if !std::mem::replace(&mut s.list_due, true) {
            g.cv.notify_all();
        }
    }
    BARE.with(|b| Some(b.get_or_insert_with(|| Arc::new(bare_stages())).clone()))
}

/// For the lists: the parts of a fighter in a port with their looks, as [`list`].
pub fn parts(fighter: u8, port: usize) -> Option<Arc<Vec<Wearer>>> {
    static BARE: SysStatic<Parts> = SysStatic::new(Parts::default);
    let _h = SysScope::enter();
    match game() {
        Some(g) => Some(g.s.try_lock().ok()?.parts.rows(fighter as usize, port)),
        None => BARE.with(|p| Some(p.rows(fighter as usize, port))),
    }
}

/// A look of a stage, or of a part in a port, on or off; "" is the disc's.
pub fn turn_look(port: usize, of: Of, id: &str, on: bool) {
    let _h = SysScope::enter();
    TICKS.with(|t| t.push(Tick::Turn(port, of, id.to_string(), on)));
}

/// Every frame while the wardrobe page of a port is open, before [`parts`]: what its door wears, and the line on the row under
/// the cursor of a slot's list. A new figure for the door, or what there is to say, comes once.
pub fn dress(port: usize, ck: i32, costume: u8, tries: Option<(Slot, &str)>) -> Option<Result<Rc<Figure>, String>> {
    let _h = SysScope::enter();
    let g = game()?;
    let mut s = g.s.try_lock().ok()?;
    s.parts.dress(port, ck, costume);
    let closet = &mut s.parts.closet;
    closet.try_on(port, tries);
    if closet.wants(port) {
        g.cv.notify_all();
    }
    closet.news(port).map(|n| n.map(Loaded::figure))
}

/// What the fighter in a port's door wears becomes a skin of its own. [`dress`] says so.
pub fn keep(port: usize) {
    let _h = SysScope::enter();
    TICKS.with(|t| t.push(Tick::Keep(port)));
}

/// The page was left: what was changed becomes a skin, see [`change`].
pub fn left(port: usize) {
    let _h = SysScope::enter();
    TICKS.with(|t| t.push(Tick::Left(port)));
}

/// The player gave the door this costume.
pub fn chose(port: usize, ck: i32, costume: u8) {
    let _h = SysScope::enter();
    TICKS.with(|t| t.extend(Door::of(ck, costume).map(|d| Tick::Chose(port, d))));
}

/// What became of the page that a port left.
pub fn change(port: usize) -> Change {
    let _h = SysScope::enter();
    let Some(g) = game() else { return Change::None };
    // it may have been left just now
    let Some(mut s) = g.s.try_lock().ok().filter(|_| TICKS.with(|t| t.is_empty())) else { return Change::Busy };
    s.parts.closet.change(port, &crate::cosmetics_convert::rows, skins_host::pending_skins() > 0)
}

/// Every frame while a skin is to be made of what the fighter in the door wears. `at`: where the picture of it is, once it stands still;
/// the new skin gets that for its portrait. The last figure, if it comes only now.
pub fn pose(port: usize, at: Option<u64>) -> Option<Rc<Figure>> {
    let _h = SysScope::enter();
    let g = game()?;
    let mut s = g.s.try_lock().ok()?;
    let closet = &mut s.parts.closet;
    let new = closet.figure(port);
    if let Some(at) = at.filter(|_| new.is_none() && closet.pose(port)) {
        POSES.with(|p| p.0.push((port, at)));
    }
    new.map(Loaded::figure)
}

/// The Toy Box's picture: where the renderer draws it, and then the picture itself.
pub fn shoot(at: u64) {
    POSES.with(|p| p.0.push((SHOT_PORT, at)));
}

pub fn shot() -> Option<Captured> {
    SHOT.with(Option::take)
}

/// After every present.
pub fn portraits(r: &Renderer) {
    POSES.with(|(asked, ring)| {
        if asked.is_empty() && ring.is_none() {
            return;
        }
        // two for each door: one that waits for a free buffer here would wait for ever
        let back = ring.get_or_insert_with(|| Ring::new(8));
        let mut came = Vec::new();
        for (port, at) in asked.drain(..) {
            came.extend(r.readback_copy(back, at, port as u32).unwrap_or_default());
        }
        came.extend(r.readback_collect(back, false).unwrap_or_default());
        if back.in_flight() == 0 {
            *ring = None;
        }
        let (mine, doors): (Vec<_>, Vec<_>) = came.into_iter().partition(|p| p.tag == SHOT_PORT as u32);
        SHOT.with(|s| mine.into_iter().for_each(|p| *s = Some(p)));
        TICKS.with(|t| t.extend(doors.into_iter().map(Tick::Posed)));
    });
}

/// Which mixes stand in for a colour on a port's door, or have no place there: `skins_view::MIXES`. It waits for the worker, which
/// has the lock only for moments: without its answer another port's mix would be listed.
pub fn mixes(port: usize, ck: i32) -> Vec<(u8, u8)> {
    match (game(), usize::try_from(skins_host::ck_to_fk(ck))) {
        (Some(g), Ok(fighter)) => g.lock().parts.closet.picks(port, fighter, &crate::cosmetics_convert::rows(ck)),
        _ => Vec::new(),
    }
}

/// What a skin is a mix of, by the posts of its pieces; all 0: it is none.
pub fn posts(skin: &SkinSource) -> [u32; 5] {
    let _h = SysScope::enter();
    match game() {
        Some(g) => g.lock().parts.closet.posts(skin),
        None => [0; 5],
    }
}

/// An online match comes: the mix of the other player, who has `port` in it (from 0), is put together. The outfits it lacks here.
pub fn theirs(port: u8, ck: u8, posts: [u32; 5]) -> Vec<SkinSource> {
    let _h = SysScope::enter();
    let Some(g) = game() else { return Vec::new() };
    let lacks = g.lock().parts.closet.meet(port as usize + 1, ck as i32, posts);
    g.cv.notify_all();
    lacks
}

/// Every tick until that match's scene: their mix is still on its way. Once it is here, their port wears it.
pub fn waits_for_theirs() -> bool {
    let _ = skins_host::drain_pending();
    let _h = SysScope::enter();
    let Some(g) = game() else { return false };
    let Ok(s) = g.s.try_lock() else { return true };
    let Some((ck, made)) = s.parts.closet.theirs else { return false };
    let Some(costume) = s.parts.closet.costume(&made, crate::cosmetics_convert::rows(ck), skins_host::pending_skins() > 0) else { return true };
    if let Some(c) = costume {
        let mut ports: [Option<SkinSource>; 4] = std::array::from_fn(|i| skins_host::PortOverride(i as i32));
        ports[made.port - 1] = skins_host::OwnSourceCK(ck, c as i32);
        skins_host::set_port_override(ports);
    }
    false
}

/// Changes when the mods folder was read again.
pub fn scans() -> u64 {
    SCANS.load(Relaxed)
}

/// What `DiscFs` asks before the disc. A song that plays keeps its bytes.
pub fn sound(path: &str) -> Option<Vec<u8>> {
    game()?.sound(path)
}

/// enabled.txt was written, or a mod came or went.
pub fn changed(mods: &Path) {
    if let Some(g) = game().filter(|g| g.mods == mods) {
        g.changed();
    }
}

/// Every tick, before the game's: what kind of match a load would be for, and whether mods may bring menu files. Those
/// go in the table here, before a screen can ask for them.
/// `who`: whose looks the fighters' parts wear.
pub fn set_run(strict: bool, demo: bool, menus: bool, who: Who) {
    STRICT.store(strict, Relaxed);
    DEMO.store(demo, Relaxed);
    MENUS.store(menus, Relaxed);
    let _h = SysScope::enter();
    let Some(g) = game() else { return };
    let Ok(mut s) = g.s.try_lock() else { return };
    s.parts.put(who);
    if s.menus_put != Some(menus) {
        // Slippi's own menu files go before a mod's
        let files = s.menus.iter().filter(|f| menus && !crate::slippi_menus::owns(&f.0)).cloned().collect();
        if live_mods::put(&mut s.menu_rows, files, false).is_ok() {
            s.menus_put = Some(menus);
        }
    }
}

/// The stage may be loaded soon. True: its look is being read, and [`tick`] hints it when it is there.
fn hint(file: *const i8, low: bool) -> bool {
    let _h = SysScope::enter();
    let (Some(g), Some(row)) = (game(), row(file)) else { return false };
    let Ok(mut s) = g.s.try_lock() else { return false };
    let form = melee_modes::tu::mnstagesel::forms::hovered().unwrap_or_else(swaps::form).filter(|id| stage_forms::row_of(*id) == Some(row));
    let ask = Ask { row, no: swaps::match_no() + 1, strict: STRICT.load(Relaxed), low, form };
    if s.rows >> row & 1 == 0 && form.is_none() {
        return false;
    }
    if let Some(r) = s.find(ask) {
        (r.hinted, r.ask.low) = (r.files.is_empty(), low);
        return !r.hinted;
    }
    if !s.asks.contains(&ask) {
        s.asks.push_back(ask);
        g.cv.notify_all();
    }
    true
}

/// A look that was asked for is not with the asset service yet.
pub fn reading() -> bool {
    game().is_some_and(|g| g.s.try_lock().map_or(true, |s| !s.asks.is_empty() || s.ready.iter().any(|r| !r.hinted)))
}

/// Every tick: hand the lists' ticks to the worker, and tell the asset service of the looks that were read.
pub fn tick() {
    let Some(g) = game() else { return };
    let _h = SysScope::enter();
    let new: Vec<_> = match g.s.try_lock() {
        Ok(mut s) => {
            for t in TICKS.with(std::mem::take) {
                match t {
                    Tick::Turn(port, of, id, on) => s.tick(port, of, id, on),
                    Tick::Keep(port) => s.parts.closet.keep(port),
                    Tick::Left(port) => s.parts.closet.leave(port),
                    Tick::Chose(port, door) => s.parts.closet.chose(port, &door),
                    Tick::Posed(picture) => s.parts.closet.posed(picture.tag as usize, picture),
                }
                g.cv.notify_all();
            }
            s.ready.iter_mut().filter_map(|r| (!std::mem::replace(&mut r.hinted, true)).then(|| (r.ask, r.files.clone()))).collect()
        }
        Err(_) => return,
    };
    for (Ask { row, low, .. }, files) in new {
        let gr = asset::stage_grkind(RETAIL[row].0);
        // the transformations are read in the match, into a buffer of their own
        match files.iter().filter(|(n, _)| n.len() == stem(row).len() + 4).max_by_key(|(n, _)| n.ends_with(".usd")) {
            Some((name, file)) => asset::hint_look(name, file, gr, low),
            None => asset::hint_stage(gr),
        }
    }
}

/// The stage's row, by the name its code asks for ("/GrPs", "GrSt.dat").
fn row(file: *const i8) -> Option<usize> {
    if file.is_null() {
        return None;
    }
    let name = unsafe { std::ffi::CStr::from_ptr(file) }.to_string_lossy();
    let name = name.trim_start_matches('/').trim_end_matches(".dat");
    (0..RETAIL.len()).find(|&r| stem(r) == name)
}

/// The files of the match that is set up need more room than there is. True: it had a look, which it gets no more.
fn leave_out() -> bool {
    let _h = SysScope::enter();
    let Some(g) = game() else { return false };
    let mut s = g.lock();
    let look = s.shown.as_ref().is_some_and(|s| !s.2.is_empty()) && s.full != Some(swaps::match_no());
    if look {
        s.full = Some(swaps::match_no());
        eprintln!("stage looks: match {}: no room for a look, the disc's stage loads", swaps::match_no());
    }
    look
}

/// `StageSkin_ApplyForLoad`: phase 1 comes just before the preload cache takes the stage's files by name, maybe more
/// than once; phase 2 just before the stage opens them. The cache's file and the table's must be the same one, so only
/// phase 1 changes the table.
fn apply(file: *const i8, phase: i32) {
    let Some(g) = game() else { return };
    if phase == 1 {
        // the fighters' effect banks are registered right after the stage. Their particles draw from the match's random
        // numbers, so online the disc's answer
        let mut s = g.lock();
        let banks = if STRICT.load(Relaxed) { Vec::new() } else { s.banks.clone() };
        if let Err(e) = live_mods::put(&mut s.bank_rows, banks, true) {
            eprintln!("mods: the effect banks stay as they are: {e}");
        }
    }
    let Some(row) = row(file) else { return };
    let shown = g.lock().shown.as_ref().map(|s| s.0);
    if phase == 1 || shown.is_none_or(|s| s.row != row) {
        // the one-player modes choose no stage: the next one they load is a new match
        if g.lock().last.is_some_and(|l| l.no == swaps::match_no() && l.row != row) {
            swaps::new_match();
        }
        let ask = Ask { row, no: swaps::match_no(), strict: STRICT.load(Relaxed), low: false, form: swaps::form().filter(|id| stage_forms::row_of(*id) == Some(row)) };
        let (id, files, answered) = if g.lock().full == Some(ask.no) { (String::new(), Vec::new(), true) } else { g.show(ask) };
        let mut names = g.lock().shown.as_ref().map_or(Vec::new(), |s| s.2.clone());
        if let Err(e) = live_mods::put(&mut names, files, true) {
            return eprintln!("stage looks: {} stays as it is: {e}", stem(row));
        }
        if answered && shown != Some(ask) {
            eprintln!("stage looks: match {}, {}: {}", ask.no, stem(row), if id.is_empty() { "the disc's" } else { &id });
        }
        g.lock().shown = Some((ask, answered, names));
    }
    if phase == 2 && !DEMO.load(Relaxed) {
        g.commit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nucleus::installed::tests::Tmp;

    /// A small generator (xorshift), so that a failure repeats.
    fn dice(seed: u64) -> impl FnMut(usize) -> usize {
        let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        move |n| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 32) as usize % n
        }
    }
    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }
    fn any(_: &str) -> bool {
        true
    }
    /// `n` matches in a row.
    fn play(bag: &mut Bag, on: &[String], ok: &dyn Fn(&str) -> bool, roll: &mut dyn FnMut(usize) -> usize, n: usize) -> Vec<String> {
        (0..n)
            .map(|_| {
                let (look, after) = next(bag, on, ok, roll);
                *bag = after;
                look
            })
            .collect()
    }

    #[test]
    fn none_on_is_the_disc_and_one_on_is_always_that_one() {
        for (on, want) in [(ids(&[]), ""), (ids(&["a"]), "a"), (ids(&[""]), "")] {
            assert_eq!(play(&mut Bag::default(), &on, &any, &mut dice(1), 5), vec![want; 5]);
        }
        assert_eq!(next(&Bag::default(), &ids(&["a", "b"]), &|_| false, &mut dice(1)).0, "");
    }

    #[test]
    fn every_look_once_before_a_repeat_and_never_twice_in_a_row() {
        let all = ids(&["", "a", "b", "c", "d"]);
        for n in 2..=5 {
            for seed in 0..1000 {
                let v = play(&mut Bag::default(), &all[..n], &any, &mut dice(seed), 4 * n);
                assert!(v.windows(2).all(|w| w[0] != w[1]), "{v:?}");
                assert!(v.chunks(n).all(|c| all[..n].iter().all(|l| c.contains(l))), "{v:?}");
            }
        }
    }

    #[test]
    fn a_look_that_is_turned_on_joins_the_round() {
        let (mut bag, mut roll) = (Bag::default(), dice(3));
        let mut first = play(&mut bag, &ids(&["a", "b", "c"]), &any, &mut roll, 2);
        first.extend(play(&mut bag, &ids(&["a", "b", "c", "new"]), &any, &mut roll, 2));
        first.sort();
        assert_eq!(first, ["a", "b", "c", "new"]);
    }

    #[test]
    fn removed_and_refused_looks_are_skipped() {
        let (mut bag, mut roll) = (Bag::default(), dice(5));
        let on = ids(&["a", "b", "offline"]);
        let online = |l: &str| l != "offline";
        let v = play(&mut bag, &on, &online, &mut roll, 7);
        assert!(!v.contains(&"offline".to_string()) && v.windows(2).all(|w| w[0] != w[1]), "{v:?}");
        // its turn comes in the round that is under way
        assert!(play(&mut bag, &on, &any, &mut roll, 2).contains(&"offline".to_string()));
        assert!(!play(&mut bag, &ids(&["a", "b"]), &any, &mut roll, 9).contains(&"offline".to_string()));
    }

    #[test]
    fn only_a_new_match_moves_it() {
        let (mut turn, mut bag, mut roll) = (Turn::default(), Bag::default(), dice(7));
        let on = ids(&["a", "b"]);
        let mut before = None;
        for no in 5..9 {
            let look = turn.show(no, &bag, &on, &any, &mut roll).to_string();
            assert_ne!(before.as_ref(), Some(&look));
            let was = bag.clone();
            (0..10).for_each(|_| assert_eq!(turn.show(no, &bag, &on, &any, &mut roll), look));
            assert_eq!(bag, was);
            assert!(turn.commit(no, &mut bag) && !turn.commit(no, &mut bag));
            // the same match again: a restart
            let was = bag.clone();
            assert_eq!(turn.show(no, &bag, &on, &any, &mut roll), look);
            assert!(!turn.commit(no, &mut bag) && bag == was);
            before = Some(look);
        }
    }

    #[test]
    fn a_hover_shows_what_the_match_gets() {
        for no in [6, 7] {
            let (mut turn, mut bag, mut roll) = (Turn::default(), Bag::default(), dice(9));
            let on = ids(&["a", "b", "c"]);
            let used = turn.show(5, &bag, &on, &any, &mut roll).to_string();
            turn.commit(5, &mut bag);
            let hover = turn.show(6, &bag, &on, &any, &mut roll).to_string();
            assert!(hover != used && turn.show(no, &bag, &on, &any, &mut roll) == hover);
        }
    }

    #[test]
    fn unticked_after_a_hover() {
        let (mut turn, mut bag, mut roll) = (Turn::default(), Bag::default(), dice(11));
        let hover = turn.show(1, &bag, &ids(&["a", "b", "c"]), &any, &mut roll).to_string();
        let on: Vec<String> = ids(&["a", "b", "c"]).into_iter().filter(|l| *l != hover).collect();
        let mut seen = Vec::new();
        for no in 1..=2 {
            seen.push(turn.show(no, &bag, &on, &any, &mut roll).to_string());
            turn.commit(no, &mut bag);
        }
        seen.sort();
        assert_eq!(seen, on);
        // the disc's look waits, then one is ticked; and the other way round
        assert_eq!(turn.show(3, &bag, &[], &any, &mut roll), "");
        assert_eq!(turn.show(3, &bag, &ids(&["a"]), &any, &mut roll), "a");
        assert_eq!(turn.show(3, &bag, &[], &any, &mut roll), "");
        bag.disc = true;
        assert!(turn.commit(3, &mut bag) && bag.disc);
    }

    #[test]
    fn it_survives_a_restart() {
        let t = Tmp::new("stage-bags");
        let on = ids(&["a", "b", "c \"d\"", ""]);
        let (mut bag, mut roll) = (Bag { disc: true, ..Default::default() }, dice(13));
        let mut v = play(&mut bag, &on, &any, &mut roll, 2);
        let bags = BTreeMap::from([("GrNBa".to_string(), bag), ("GrPs".to_string(), Bag::default())]);
        save(&t.0, &bags).unwrap();
        let mut back = load(&t.0);
        assert_eq!(back, bags);
        v.extend(play(back.get_mut("GrNBa").unwrap(), &on, &any, &mut roll, 2));
        assert!(on.iter().all(|l| v.contains(l)), "{v:?}");
        for bad in ["", "{\"GrNBa\": {\"dis", "[1]"] {
            t.put(".looks/stages.json", bad);
            assert!(load(&t.0).is_empty());
        }
    }

    /// A look for Battlefield (row 27) of `n` bytes, on.
    fn put_look(t: &Tmp, post: u32, n: usize) -> String {
        let id = format!("nucleus-{post}-stage-grnba");
        let mut b = melee_runtime::dat::DatBuilder::new();
        let at = b.alloc(n, 4);
        b.put_u8(at, post as u8);
        b.public("map_head", at);
        t.put(&format!("{id}/mod.json"), &format!(r#"{{"kind":"stage","nucleus":{{"id":{post}}}}}"#));
        std::fs::create_dir_all(t.0.join(&id).join("files")).unwrap();
        std::fs::write(t.0.join(&id).join("files/GrNBa.dat"), b.finish()).unwrap();
        id
    }
    const ROW: usize = 27;
    fn game_of(t: &Tmp) -> Game {
        let g = Game::new(&t.0, None, None, 0, vec![("audio/x.hps".into(), t.0.join("mounted"))]);
        g.scan(&mut |_| None);
        g
    }
    fn pick(g: &Game, turns: &mut HashMap<usize, Turn>, no: u32, strict: bool) -> (String, Vec<(String, ModFile)>) {
        g.pick(Ask { row: ROW, no, strict, low: false, form: None }, turns, &mut |n| (n == "GrNBa.dat").then(|| vec![0; 64]))
    }

    #[test]
    fn a_load_gets_the_file_of_the_look() {
        let t = Tmp::new("stage-pick");
        let mut turns = HashMap::new();
        assert_eq!((RETAIL[ROW].1, game_of(&t).lock().rows), ("GrNBa.dat", 0));
        t.put("by-hand/mod.json", r#"{"kind":"stage"}"#);
        t.put("by-hand/files/GrNBa.dat", "mounted at boot");
        assert_eq!(game_of(&t).lock().rows, 0);
        let (a, b) = (put_look(&t, 1, 64), put_look(&t, 2, 64));
        let g = game_of(&t);
        assert_eq!(g.lock().rows, 1 << ROW);
        let (first, files) = pick(&g, &mut turns, 1, false);
        assert_eq!((files.len(), files[0].0.as_str(), &files[0].1.mod_id), (1, "GrNBa.dat", &first));
        assert_eq!(files[0].1.sha256, melee_data::sysfiles::sha256(&files[0].1.bytes));
        assert_eq!(pick(&g, &mut turns, 1, false).0, first);
        // too big, cut short or gone: the other one, always
        for bad in [&|p: &Path| std::fs::write(p, vec![0; 65 + (4 << 20)]).unwrap(), &|p: &Path| std::fs::remove_file(p).unwrap()] as [&dyn Fn(&Path); 2] {
            put_look(&t, 1, 64);
            bad(&t.0.join(&a).join("files/GrNBa.dat"));
            assert!((2..6).all(|no| pick(&g, &mut HashMap::new(), no, false).0 == b));
        }
        t.put(&format!("{b}/files/GrNBa.dat"), "no archive");
        t.put("enabled.txt", &b);
        assert!(pick(&g, &mut HashMap::new(), 7, false).1.is_empty());
        t.put("enabled.txt", "by-hand");
        assert_eq!(pick(&g, &mut HashMap::new(), 8, false).0, "");
        // a damaged one: the game would never finish loading it
        t.put("enabled.txt", &a);
        let whole = crate::stage_check::tests::Stage::new().dat();
        for (change, want) in [(None, a.as_str()), (Some(0xC), "")] {
            let mut s = crate::stage_check::tests::Stage::new();
            change.iter().for_each(|&next| s.lead("m1", next, "m1"));
            std::fs::write(t.0.join(&a).join("files/GrNBa.dat"), s.dat()).unwrap();
            let ask = Ask { row: ROW, no: 9, strict: false, low: false, form: None };
            assert_eq!(g.pick(ask, &mut HashMap::new(), &mut |_| Some(whole.clone())).0, want);
        }
        // Stadium reads its other shapes into a buffer of fixed size, in the match
        t.put("enabled.txt", "nucleus-3-stage-grps");
        t.put("nucleus-3-stage-grps/mod.json", r#"{"kind":"stage","nucleus":{"id":3}}"#);
        t.put("nucleus-3-stage-grps/files/readme.txt", "x");
        put_look(&t, 1, 64);
        let good = std::fs::read(t.0.join(&a).join("files/GrNBa.dat")).unwrap();
        std::fs::write(t.0.join("nucleus-3-stage-grps/files/GrPs.usd"), &good).unwrap();
        for (n, want) in [(0x5_0000, "nucleus-3-stage-grps"), (0x5_0020, "")] {
            let mut b = melee_runtime::dat::DatBuilder::new();
            let at = b.alloc(n - 0x40, 4); // and 49 bytes around it
            b.public("map_head", at);
            let shape = b.finish();
            assert!(shape.len() <= n && shape.len() + 0x20 > n);
            std::fs::write(t.0.join("nucleus-3-stage-grps/files/GrPs1.dat"), shape).unwrap();
            let ask = Ask { row: 1, no: 1, strict: false, low: false, form: None };
            assert_eq!(g.pick(ask, &mut HashMap::new(), &mut |_| Some(vec![0; 1 << 20])).0, want);
        }
    }

    #[test]
    fn online_uses_only_checked_files() {
        use crate::stage_check::tests::Stage;
        let t = Tmp::new("stage-online");
        let put = |post: u32, block: &str, v: u32| {
            let (id, mut s) = (format!("nucleus-{post}-stage-grze"), Stage::new());
            s.put(block, 0xC, v);
            t.put(&format!("{id}/mod.json"), &format!(r#"{{"kind":"stage","nucleus":{{"id":{post}}}}}"#));
            std::fs::create_dir_all(t.0.join(&id).join("files")).unwrap();
            let file = t.0.join(&id).join("files/GrZe.dat");
            std::fs::write(&file, s.dat()).unwrap();
            (id, file)
        };
        let ((look, file), (other, _)) = (put(1, "pixels", 0xF00D), put(2, "head", 1));
        let g = game_of(&t);
        let two = |strict| {
            let (mut turns, mut bags) = (HashMap::new(), BTreeMap::new());
            [1, 2].map(|no| {
                save(&t.0, &bags).unwrap();
                let look = g.pick(Ask { row: 4, no, strict, low: false, form: None }, &mut turns, &mut |_| Some(Stage::new().dat())).0;
                turns.get_mut(&4).unwrap().commit(no, bags.entry("GrZe".into()).or_default());
                look
            })
        };
        let mut offline = two(false);
        offline.sort();
        assert_eq!((two(true), offline), ([look.clone(), look.clone()], [look, other]));
        // the disc's file with the look in it, and nothing of that in the folder
        let load = |strict| g.pick(Ask { row: 4, no: 1, strict, low: false, form: None }, &mut HashMap::new(), &mut |_| Some(Stage::new().dat())).1.remove(0).1;
        let (joined, own) = (load(true), std::fs::read(&file).unwrap());
        assert_eq!((&joined.bytes[..], joined.sha256), (&stage_check::join("GrZe.dat", &Stage::new().dat(), &own).unwrap()[..], melee_data::sysfiles::sha256(&joined.bytes)));
        // online both sides play on the file that is mounted
        let mounted = Game::new(&t.0, None, None, 1 << 4, vec![]);
        let ask = |strict| mounted.pick(Ask { row: 4, no: 1, strict, low: false, form: None }, &mut HashMap::new(), &mut |_| Some(Stage::new().dat())).0;
        assert!(ask(true).is_empty() && !ask(false).is_empty());
        // another file in its place, which nobody can tell without reading it
        let when = std::fs::metadata(&file).unwrap().modified().unwrap();
        put(1, "head", 1);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(when).unwrap();
        assert_eq!(two(true), ["", ""]);
    }

    /// The game's own calls: a match that is set up, and the two phases of a load.
    #[test]
    fn the_games_calls_move_the_shuffle() {
        let t = Tmp::new("stage-calls");
        (put_look(&t, 1, 64), put_look(&t, 2, 64));
        for (id, name) in [("nucleus-3-fx", "EfFxData.dat"), ("nucleus-4-menu", "MnSlMap.usd")] {
            t.put(&format!("{id}/files/mod.txt"), "");
            std::fs::rename(t.0.join(id).join("files/mod.txt"), t.0.join(id).join("files").join(name)).unwrap();
            std::fs::write(t.0.join(id).join("files").join(name), melee_runtime::dat::DatBuilder::new().finish()).unwrap();
        }
        let g = Arc::new(Game::new(&t.0, None, None, 0, vec![]));
        g.scan(&mut |_| Some(vec![0; 64]));
        let w = g.clone();
        let work = std::thread::spawn(move || w.work(&mut |_| Some(vec![0; 64])));
        GAME.with(|s| *s = Some(g.clone()));
        let match_set_up = || {
            melee_engine::scenario::install(melee_engine::scenario::Scenario::parse("p1=fox;p2=fox;stage=bf").unwrap());
            melee_engine::scenario::uninstall();
        };
        let load = || {
            let name = c"/GrNBa.dat".as_ptr();
            (0..3).for_each(|_| apply(name, 1));
            let entry = swaps::entry("/GrNBa.dat").expect("a look");
            apply(name, 2);
            assert_eq!(swaps::entry("GrNBa.dat"), Some(entry));
            entry
        };
        let live = || [swaps::entry("/EfFxData.dat").is_some(), swaps::entry("/MnSlMap.usd").is_some()];
        assert_eq!(live(), [false, false]);
        // a menu file answers at once, a bank from the next load
        set_run(false, false, true, Who::All);
        assert_eq!(live(), [false, true]);
        match_set_up();
        let first = load();
        assert_eq!(live(), [true, true]);
        assert_eq!(load(), first, "a restart");
        match_set_up();
        let second = load();
        assert_ne!(second, first);
        // no room for it in this match: the disc's, also when the match starts again
        match_set_up();
        load();
        assert_eq!([leave_out(), leave_out()], [true, false]);
        for phase in [1, 2, 1] {
            apply(c"/GrNBa.dat".as_ptr(), phase);
            assert_eq!(swaps::entry("GrNBa.dat"), None);
        }
        match_set_up();
        load();
        // the title's demo shows the look that waits and leaves it waiting
        match_set_up();
        set_run(false, true, true, Who::All);
        let demo = load();
        set_run(false, false, true, Who::All);
        match_set_up();
        assert_eq!((demo, load()), (first, first));
        // a mode that chooses no stage goes on to another one, and back
        (apply(c"/GrSt.dat".as_ptr(), 1), apply(c"/GrSt.dat".as_ptr(), 2));
        assert_eq!((swaps::entry("GrNBa.dat"), load()), (None, second));
        // online: nothing here was checked, and no banks; menu files too are the disc's where both run the same select
        set_run(true, false, true, Who::All);
        match_set_up();
        apply(c"/GrNBa.dat".as_ptr(), 1);
        assert_eq!((swaps::entry("GrNBa.dat"), live()), (None, [false, true]));
        set_run(true, false, false, Who::All);
        assert_eq!(live(), [false, false]);
        GAME.with(|s| *s = None);
        g.lock().quit = true;
        g.cv.notify_all();
        work.join().unwrap();
    }

    #[test]
    fn a_song_changes_at_its_next_start() {
        let t = Tmp::new("live-songs");
        t.put("mounted", "by hand");
        t.put("nucleus-1-audio/files/audio/X.hps", "one");
        t.put("nucleus-2-audio/files/audio/x.hps", "two");
        let g = game_of(&t);
        let song = || g.sound("/audio/x.hps").map(|b| String::from_utf8(b).unwrap());
        assert_eq!((song().as_deref(), g.sound("/audio/y.hps")), (Some("two"), None));
        for (on, want) in [("nucleus-1-audio", "one"), ("", "by hand")] {
            t.put("enabled.txt", on);
            g.scan(&mut |_| None);
            assert_eq!(song().as_deref(), Some(want));
        }
    }

    #[test]
    fn the_lists_show_and_write_the_ticks() {
        let t = Tmp::new("stage-list");
        let (a, b) = (put_look(&t, 1, 64), put_look(&t, 2, 64));
        t.put(&format!("{a}/mod.json"), r#"{"name":"Night (Battlefield)","kind":"stage","authors":"Ann"}"#);
        t.put("by-hand/mod.json", r#"{"kind":"stage"}"#);
        t.put("by-hand/files/GrNBa.dat", "mounted at boot");
        t.put("enabled.txt", &a);
        let g = game_of(&t);
        let looks = || {
            let all = g.stages(&mut |_| Some(vec![0; 64]));
            assert!(all.len() == RETAIL.len() && all[1..].iter().all(|s| s.looks.len() == 1));
            assert_eq!((all[0].of, all[0].name.as_str()), (Of::Stage(31), "Battlefield"));
            all[0].looks.iter().map(|l| (l.id.clone(), l.post, l.on)).collect::<Vec<_>>()
        };
        let want = |ticks: [bool; 3]| vec![(String::new(), 0, ticks[0]), (a.clone(), 1, ticks[1]), (b.clone(), 2, ticks[2])];
        assert_eq!(looks(), want([false, true, false]));
        let night = g.stages(&mut |_| Some(vec![0; 64]))[0].looks.iter().find(|l| l.post == 1).cloned().unwrap();
        assert_eq!((night.name.as_str(), night.author.as_str(), night.why), ("Night", "Ann", Some("the game could not check it")));
        for (id, on, ticks) in [(&b, true, [false, true, true]), (&String::new(), true, [true, true, true]), (&a, false, [true, false, true]), (&String::new(), false, [false, false, true])] {
            g.turn(ROW, id.clone(), on);
            assert_eq!(looks(), want(ticks));
        }
        assert_eq!(t.on(), [b.clone()]);
        // the row changes before the worker has written it: a second press is the opposite
        let mut s = g.lock();
        s.list = Some(Arc::new(g.stages(&mut |_| Some(vec![0; 64]))));
        let shown = s.list.clone().unwrap();
        s.tick(0, Of::Stage(31), a.clone(), true);
        assert!(s.list.as_ref().unwrap()[0].looks.iter().any(|l| l.id == a && l.on) && !shown[0].looks.iter().any(|l| l.id == a && l.on));
        assert_eq!(s.ticks.pop_front(), Some((ROW, a.clone(), true)));
        drop(s);
        // removed on the mod page: gone from the list, and its post can be installed again
        installed::mark_removed(&t.0, &[b.clone()]).unwrap();
        assert_eq!(looks().len(), 2);
    }

    /// A page that is left with a change: it is written down, and its skin is made. Here it can't be, so the port has the old mix.
    #[test]
    fn a_mix_goes_through_the_worker() {
        use melee_modes::tu::wardrobe::TABLE;
        let t = Tmp::new("stage-wardrobe");
        t.put(".looks/parts.json", r#"{"1 Fc mix": "off kings - - - -"}"#);
        let old = part_choice::load(&t.0).1;
        let falco = TABLE.outfits.iter().find(|o| o.fighter == 22).unwrap();
        // the folder says it has the outfit, but its file is gone
        let source = format!(r#"{{"nucleus_mod":1,"nucleus_file":1,"sha256":"{}"}}"#, skins_host::hex32(&falco.sha256));
        t.put("skins-nucleus-1/mod.json", &format!(r#"{{"kind":"skin","skin":{{"costumes":[{{"source":{source}}}]}}}}"#));
        let g = Arc::new(game_of(&t));
        let mut s = g.lock();
        s.parts.dress(0, 20, 0);
        s.tick(0, Of::Part(22, Part::Wear(Slot::Head)), TABLE.lines[falco.line].key.into(), true);
        s.parts.closet.leave(0);
        drop(s);
        std::fs::remove_file(t.0.join(".looks/parts.json")).unwrap();
        let w = g.clone();
        let work = std::thread::spawn(move || w.work(&mut |_| None));
        let written = (0..500).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            g.lock().parts.closet.shut() && part_choice::load(&t.0).1 == old
        });
        let mut s = g.lock();
        s.parts.dress(0, 20, 0);
        assert!(!old.is_empty() && written && s.parts.closet.news(0).is_some_and(|n| n.is_err()));
        s.quit = true;
        drop(s);
        g.cv.notify_all();
        work.join().unwrap();
    }

    #[test]
    fn every_name_the_game_asks_for_is_a_row() {
        let of = |s: &str| row(std::ffi::CString::new(s).unwrap().as_ptr());
        assert_eq!([of("/GrPs"), of("/GrNBa.dat"), of("GrSt.dat"), of("/GrPs1.dat"), of("/GrNKr.dat")], [Some(1), Some(ROW), Some(6), None, None]);
    }

    /// The hook's side, with the worker running: a preload may come more than once, a restart is the same match, and
    /// a tick that goes away counts at the next load.
    #[test]
    fn a_load_uses_one_turn() {
        let t = Tmp::new("stage-load");
        let on = [put_look(&t, 1, 64), put_look(&t, 2, 64)];
        let g = Arc::new(game_of(&t));
        let w = g.clone();
        // no disc here: the worker is this test's
        let work = std::thread::spawn(move || w.work(&mut |_| Some(vec![0; 64])));
        let load = |no: u32| {
            let ask = Ask { row: ROW, no, strict: false, low: false, form: None };
            let look = g.show(ask).0;
            assert!((0..3).all(|_| g.show(ask).0 == look));
            g.lock().shown = Some((ask, true, vec![]));
            g.commit();
            assert_eq!(g.show(ask).0, look);
            g.commit();
            look
        };
        let v: Vec<String> = (1..=6).map(load).collect();
        assert!(v.windows(2).all(|w| w[0] != w[1]) && v.chunks(2).all(|c| on.iter().all(|l| c.contains(l))), "{v:?}");
        t.put("enabled.txt", &on[0]);
        g.changed();
        assert!([load(7), load(8)].iter().all(|l| *l == on[0]));
        g.lock().quit = true;
        g.cv.notify_all();
        work.join().unwrap();
        assert_eq!(super::load(&t.0)["GrNBa"].shown.last(), Some(&on[0]));
    }
}
