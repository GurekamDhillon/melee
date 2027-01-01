//! What the doors of the character select wear, piece by piece: the mixes their players put together, and the skins made of them.
//! The [`Closet`] is in the state that stage_looks.rs's worker shares with the game, the [`Shelf`] is the worker's alone.
//!
//! A port's mix is remembered in `<mods>/.looks/parts.json`. The skin made of it is a mod of its own, `skins-mix-<key>`, whose
//! mod.json names the mix. It joins the game as every skin does; one that is missing is made again.
pub mod build;
pub mod room;

use crate::cosmetics_convert::main_of;
use crate::cosmetics_import::{zip, Json};
use crate::live_mods::Disc;
use crate::nucleus::catalog::{costume_partner, fighter_by_pl, FIGHTERS};
use crate::nucleus::{install, queue::write_atomic};
use crate::part_choice;
use crate::skin_art;
use crate::skin_store::{costume_sources, install_key, write_mod, Provenance};
use melee_core::inlimits::read_capped;
use melee_data::{modreg::ModSet, sysfiles::sha256};
use melee_engine::figure::{self, Loaded};
use melee_engine::skins_host::{self, PartnerSource, SkinMod, SkinSource, COSTUME_FILE_MAX};
use melee_gx::readback::Captured;
use melee_modes::tu::looks::{Change, Of, Own, Part, Wearer, MIX};
use melee_modes::tu::skins_view::NOWHERE;
use melee_modes::tu::wardrobe::{Mix, Outfit, Slot, TABLE};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The folder of a skin that is a mix: this and the skin's key.
const FOLDER: &str = "skins-mix-";

pub fn folder(skin: &SkinSource) -> String {
    format!("{FOLDER}{}", install_key(skin))
}

const COVERED: &str = "Another piece covers it.";
const FULL: &str = "No room for more looks until the game restarts.";
const UNREADABLE: &str = "These pieces can't be put together.";
/// How long a new skin waits for its portrait.
const PORTRAIT: Duration = Duration::from_secs(1);
/// The size of the largest costume that was played in Slippi's Dolphin, with three heavy ones beside it.
const SLIPPI_MOST: usize = 1_175_562;

/// One of our outfits that is installed, and its file.
#[derive(Clone)]
pub struct Have {
    outfit: &'static Outfit,
    file: PathBuf,
}

/// The mix a skin is made of, and the port it is for: 1 to 4, or 0 for one that was saved.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Made {
    pub port: usize,
    fighter: usize,
    mix: Mix,
}

/// By port, 1 to 4, and fighter: the mix, and whether it comes up by itself.
pub type Mixes = BTreeMap<(usize, usize), (bool, Mix)>;

/// The index of a line of the table.
fn line(key: &str) -> Option<usize> {
    TABLE.lines.iter().position(|l| l.key == key)
}

/// "kings - - heatwave -": the line in each slot. One that the table doesn't know is the fighter's own.
fn words(mix: &Mix) -> String {
    mix.map(|l| l.map_or("-", |l| TABLE.lines[l].key)).join(" ")
}

impl Made {
    /// "1 Fc kings - - heatwave -"
    fn words(&self) -> String {
        format!("{} {} {}", self.port, FIGHTERS[self.fighter].pl, words(&self.mix))
    }

    fn parse(words: &str) -> Option<Made> {
        let [port, fighter, lines]: [&str; 3] = words.splitn(3, ' ').collect::<Vec<_>>().try_into().ok()?;
        let mix = lines.split(' ').map(line).collect::<Vec<_>>().try_into().ok()?;
        Some(Made { port: port.parse().ok().filter(|p| *p <= 4)?, fighter: fighter_by_pl(fighter)?, mix })
    }

    /// From the skin's folder.
    fn of(mods: &Path, id: &str) -> Option<Made> {
        Made::parse(install::meta(mods, id)?.get("mix")?.str()?)
    }

    /// As another player's game or a replay tells it, see [`Closet::posts`]. What the table doesn't know is the fighter's own.
    fn told(port: usize, ck: i32, posts: [u32; 5]) -> Option<Made> {
        let fighter = main_of(usize::try_from(skins_host::ck_to_fk(ck)).ok()?);
        let line = |slot: Slot| {
            let post = posts[slot as usize] as i64;
            TABLE.lines.iter().position(|l| post > 0 && l.post == post).filter(|_| TABLE.post_has(post, fighter, slot))
        };
        Some(Made { port, fighter, mix: Slot::ALL.map(line) }).filter(|m| m.mix != Mix::default())
    }
}

/// An outfit as Nucleus has it, with the partner's.
pub fn source(line: usize, fighter: usize) -> Option<SkinSource> {
    let of = |f: usize| TABLE.outfits.iter().rfind(|o| (o.line, o.fighter) == (line, f));
    let partner = costume_partner(fighter).and_then(of).map(|o| PartnerSource { nucleus_file: o.file, sha256: o.sha256 });
    of(fighter).map(|o| SkinSource { nucleus_mod: TABLE.lines[line].post, nucleus_file: o.file, sha256: o.sha256, partner })
}

/// The mixes in parts.json: `"1 Fc mix": "on kings - - heatwave -"`.
pub fn kept(all: &[(String, Json)]) -> Mixes {
    let one = |(k, v): &(String, Json)| {
        let (on, lines) = v.str()?.split_once(' ')?;
        let m = Made::parse(&format!("{} {lines}", k.strip_suffix(" mix")?)).filter(|m| m.port > 0 && m.mix != Mix::default())?;
        Some(((m.port, m.fighter), (on == "on", m.mix)))
    };
    all.iter().filter_map(one).collect()
}

/// What the mods that are on have for the wardrobe: our outfits, of two versions of one the one the table names last, and the skins
/// that are mixes, by their key. A worker's.
pub fn installed(mods: &Path, set: &ModSet) -> (Vec<Have>, HashMap<String, Made>) {
    let (mut files, mut made) = (HashMap::new(), HashMap::new());
    for (id, on) in set.mods.iter().filter(|m| m.kind_str() == "skin").map(|m| (m.id_str(), m.enabled_boot)) {
        if let Some(key) = id.strip_prefix(FOLDER) {
            made.extend(Made::of(mods, &id).map(|m| (key.to_string(), m))); // it has no switch
            continue;
        }
        for src in costume_sources(&mods.join(&id)).into_iter().flatten().filter(|_| on) {
            let at = mods.join(&id).join("files/skins").join(install_key(&src));
            files.insert(src.sha256, at.join("skin.dat"));
            files.extend(src.partner.map(|p| (p.sha256, at.join("partner.dat"))));
        }
    }
    let mut have: Vec<Have> = Vec::new();
    for outfit in TABLE.outfits.iter().rev() {
        let newer = have.iter().any(|h| (h.outfit.line, h.outfit.fighter) == (outfit.line, outfit.fighter));
        have.extend(files.get(&outfit.sha256).filter(|_| !newer).map(|file| Have { outfit, file: file.clone() }));
    }
    have.sort_by_key(|h| h.outfit.line); // they are in the order of their names
    (have, made)
}

/// Before the mods are read: the skins of mixes that no port has any more go. The caller holds the folder's lock.
pub fn sweep(mods: &Path) {
    let (_, mixes) = part_choice::load(mods);
    let old = |m: Made| m.port > 0 && mixes.get(&(m.port, m.fighter)).is_none_or(|x| x.1 != m.mix);
    let mut ids = install::subdirs(mods);
    ids.retain(|id| id.starts_with(FOLDER) && Made::of(mods, id).is_some_and(old));
    if ids.is_empty() {
        return;
    }
    if mods.join("enabled.txt").is_file() {
        let _ = install::enabled_edit(mods, &[], &ids);
    }
    ids.iter().for_each(|id| install::rmtree(&mods.join(id)));
    eprintln!("wardrobe: {} old mixes cleared", ids.len());
}

/// A door of the select, and what it wears.
pub struct Door {
    pub ck: i32,
    pub costume: u8,
    fighter: usize,
    /// The costume's file, and the partner's.
    files: Vec<String>,
    source: Option<SkinSource>,
}

impl Door {
    /// The game thread's. None: a fighter without a wardrobe.
    pub fn of(ck: i32, costume: u8) -> Option<Door> {
        let (fk, c) = (skins_host::ck_to_fk(ck), costume as i32);
        let fighter = usize::try_from(fk).ok().filter(|f| *f < TABLE.fighters.len())?;
        let files = std::iter::once(fighter).chain(costume_partner(fighter)).filter_map(|f| skins_host::costume_file(f as i32, c)).collect();
        Some(Door { ck, costume, fighter, files, source: skins_host::Source(fk, c) })
    }
}

/// Where a costume comes from.
pub enum Costume {
    /// A mod's file, or the disc's.
    File(String),
    /// The disc's normal one with the outfit in each slot.
    Pieces([Option<Have>; 5]),
}

/// A wardrobe page, until its door has what was put together there.
struct Open {
    door: Door,
    /// As the door wears it, and as its player wants it.
    was: Mix,
    mix: Mix,
    /// The row under the cursor of a slot's list.
    tries: Option<(Slot, Option<usize>)>,
    /// What the last figure was asked to wear, whether that can't be built, and what the figure that was built last wears; the figure
    /// until the game takes it.
    asked: Option<Mix>,
    fails: bool,
    stands: Option<Mix>,
    figure: Option<Result<Loaded, String>>,
    /// It is on the screen; once it was left with a change, what the port had before in place of its mix.
    on: bool,
    before: Option<Option<(bool, Mix)>>,
    /// A skin is to be made of it, and waits this long for the portrait. Whether that was asked for, and the portrait.
    until: Option<Instant>,
    posed: bool,
    portrait: Option<Captured>,
}

impl Open {
    /// What its figure is to wear.
    fn seen(&self) -> Mix {
        let mut mix = self.mix;
        if let Some((slot, line)) = self.tries {
            mix[slot as usize] = line;
        }
        mix
    }

    fn wait(&mut self) {
        (self.until, self.posed, self.portrait) = (Some(Instant::now() + PORTRAIT), false, None);
    }

    fn waits(&self) -> bool {
        !self.fails && self.portrait.is_none() && self.until.is_some_and(|t| Instant::now() < t)
    }
}

/// A skin to be made, for a port's page.
pub struct Job {
    port: usize,
    made: Made,
    bodies: Vec<(usize, Costume)>,
    portrait: Option<Captured>,
}

/// `port` is a door's number, from 0.
#[derive(Default)]
pub struct Closet {
    have: Vec<Have>,
    made: HashMap<String, Made>,
    mixes: Mixes,
    /// The mixes are to be written.
    pub save: bool,
    open: [Option<Open>; 4],
    /// What a port's page is to save.
    keeps: [Option<Made>; 4],
    /// What a port's page has to say, for its fighter.
    says: [Option<(usize, String)>; 4],
    /// The mixes that could not be made in this run.
    bad: Vec<Made>,
    /// The other player's in the online match that comes, and the character.
    pub theirs: Option<(i32, Made)>,
    /// The last port that got a figure.
    last: usize,
}

impl Closet {
    /// The mods folder was read.
    pub fn found(&mut self, (have, made): (Vec<Have>, HashMap<String, Made>), mixes: Mixes) {
        (self.have, self.made) = (have, made);
        if !self.save {
            self.mixes = mixes;
        }
    }

    /// The lines of [`kept`].
    pub fn lines(&self) -> impl Iterator<Item = String> + '_ {
        self.mixes.iter().map(|(&(port, fighter), (on, mix))| format!("\"{port} {} mix\": \"{} {}\"", FIGHTERS[fighter].pl, if *on { "on" } else { "off" }, words(mix)))
    }

    /// The outfit in each slot. None: the fighter's own, or it isn't there any more.
    fn worn(&self, fighter: usize, mix: &Mix) -> [Option<&Have>; 5] {
        Slot::ALL.map(|slot| {
            let line = mix[slot as usize]?;
            self.have.iter().find(|h| (h.outfit.fighter, h.outfit.line) == (fighter, line) && h.outfit.slots.contains(&slot))
        })
    }

    /// The mix without what isn't there.
    fn held(&self, fighter: usize, mix: &Mix) -> Mix {
        self.worn(fighter, mix).map(|h| h.map(|h| h.outfit.line))
    }

    /// The outfits of a mix that aren't here.
    fn lacks(&self, m: &Made) -> Vec<SkinSource> {
        let gone: BTreeSet<_> = m.mix.iter().zip(self.worn(m.fighter, &m.mix)).filter(|x| x.1.is_none()).filter_map(|x| *x.0).collect();
        gone.into_iter().filter_map(|line| source(line, m.fighter)).filter(|src| !src.is_local()).collect()
    }

    /// The costume that a mix is, among those of its character (`rows`, by their keys). Some(None): it gets none. None: it is still on
    /// its way, or others are (`coming`).
    pub fn costume(&self, made: &Made, rows: Vec<(String, u8)>, coming: bool) -> Option<Option<u8>> {
        let row = rows.into_iter().find(|r| self.made.get(&r.0) == Some(made)).map(|r| r.1);
        // offered to the game, which has no room for it; or it could not be made
        let none = !coming && self.made.values().any(|m| m == made) || self.bad.contains(made);
        (row.is_some() || none).then_some(row)
    }

    /// A mix for the fighter and for the partner. There the slots that the fighter itself has no say in go with Body: Sheik's legs,
    /// and a cape of an outfit that has none for Zelda.
    fn pieces(&self, fighter: usize, mix: &Mix) -> Vec<(usize, Costume)> {
        let body = self.worn(fighter, mix)[Slot::Body as usize];
        let theirs = Slot::ALL.map(|s| {
            let says = mix[s as usize].is_some() || body.is_some_and(|b| b.outfit.slots.contains(&s));
            let from = if says && TABLE.fighters[fighter].slots.contains(&s) { s } else { Slot::Body };
            mix[from as usize]
        });
        let both = std::iter::once((fighter, *mix)).chain(costume_partner(fighter).map(|p| (p, theirs)));
        both.map(|(f, m)| (f, Costume::Pieces(self.worn(f, &m).map(|h| h.cloned())))).collect()
    }

    // ---- the page, from the game thread

    /// The page of a port's door is open. True: it was not, or the door wears something else now, so its rows are new.
    pub fn dress(&mut self, port: usize, ck: i32, costume: u8) -> bool {
        if let Some(o) = self.open[port].as_mut().filter(|o| (o.door.ck, o.door.costume) == (ck, costume)) {
            if !std::mem::replace(&mut o.on, true) {
                o.until = None;
            }
            return false;
        }
        Door::of(ck, costume).map(|d| self.enter(port, d)).is_some()
    }

    fn enter(&mut self, port: usize, door: Door) {
        // a mix's own choices; one of our outfits is its line wherever it has something
        let wears = door.source.and_then(|src| {
            let ours = TABLE.by_sha(&src.sha256).map(|o| Slot::ALL.map(|s| o.slots.contains(&s).then_some(o.line)));
            self.made.get(&install_key(&src)).map(|m| m.mix).or(ours)
        });
        let was = self.held(door.fighter, &wears.unwrap_or_default());
        self.open[port] = Some(Open { door, was, mix: was, tries: None, asked: None, fails: false, stands: None, figure: None, on: true, before: None, until: None, posed: false, portrait: None });
    }

    /// The row under the cursor of a slot's list, by its line's key.
    pub fn try_on(&mut self, port: usize, tries: Option<(Slot, &str)>) {
        if let Some(o) = &mut self.open[port] {
            o.tries = tries.map(|(slot, key)| (slot, line(key)));
        }
    }

    pub fn choose(&mut self, port: usize, slot: Slot, key: &str, on: bool) {
        if let Some(o) = &mut self.open[port] {
            o.mix[slot as usize] = line(key).filter(|_| on);
        }
    }

    /// A row for each slot of the fighter, as the door of the port wears it.
    pub fn rows(&self, port: usize, fighter: usize) -> Vec<Wearer> {
        let Some(table) = TABLE.fighters.get(fighter) else { return Vec::new() };
        let mix = self.open[port].as_ref().filter(|o| o.door.fighter == fighter).map_or(Mix::default(), |o| o.mix);
        let covered = table.claims(&self.worn(fighter, &mix).map(|h| h.map(|h| h.outfit))).covered;
        let row = |&slot: &Slot| {
            let has = |h: &&Have| h.outfit.fighter == fighter && h.outfit.slots.contains(&slot) && !covered.contains(&slot);
            let look = |h: &Have| {
                let line = &TABLE.lines[h.outfit.line];
                Own { id: line.key.into(), post: line.post, name: line.name.into(), on: mix[slot as usize] == Some(h.outfit.line), ..Own::default() }
            };
            let mut looks = vec![Own { name: "Default".into(), ..Own::default() }];
            looks.extend(self.have.iter().filter(has).map(look));
            looks[0].on = !looks.iter().any(|l| l.on);
            if covered.contains(&slot) {
                (looks[0].name, looks[0].why) = ("Covered".into(), Some(COVERED));
            }
            Wearer { of: Of::Part(fighter as u8, Part::Wear(slot)), name: slot.name().into(), looks }
        };
        table.slots.iter().map(row).collect()
    }

    /// A new figure for the port's door, or what there is to say, each once.
    pub fn news(&mut self, port: usize) -> Option<Result<Loaded, String>> {
        let o = self.open[port].as_mut()?;
        self.says[port].take().filter(|s| s.0 == o.door.fighter).map(|s| Err(s.1)).or_else(|| o.figure.take())
    }

    /// What the door's fighter wears is to be a skin of its own, whatever the port wears later.
    pub fn keep(&mut self, port: usize) {
        let Some(o) = self.open[port].as_mut() else { return };
        o.wait();
        let (fighter, mix) = (o.door.fighter, o.mix);
        self.keeps[port] = Some(Made { port: 0, fighter, mix: self.held(fighter, &mix) });
    }

    /// The page was left: a changed mix becomes a skin, and the door gets that.
    pub fn leave(&mut self, port: usize) {
        let Some(mut o) = self.open[port].take() else { return };
        let mix = self.held(o.door.fighter, &o.mix);
        if mix == o.was || o.fails && o.asked == Some(mix) {
            return self.undo(port, &o);
        }
        let made = Made { port: port + 1, fighter: o.door.fighter, mix };
        self.bad.retain(|b| *b != made); // chosen again: tried again
        let before = self.set((made.port, made.fighter), Some((true, mix)).filter(|_| mix != Mix::default()));
        o.before.get_or_insert(before);
        (o.mix, o.tries, o.on) = (mix, None, false);
        o.wait();
        self.open[port] = Some(o);
    }

    /// A port's mix for a fighter, or none any more; what it was.
    fn set(&mut self, at: (usize, usize), new: Option<(bool, Mix)>) -> Option<(bool, Mix)> {
        let old = self.mixes.remove(&at);
        self.mixes.extend(new.map(|m| (at, m)));
        self.save |= new != old;
        old
    }

    /// The change that a page was left with is off.
    fn undo(&mut self, port: usize, o: &Open) {
        if let Some(before) = o.before {
            self.set((port + 1, o.door.fighter), before);
        }
    }

    /// The door was given a skin by hand, or none: the port's own mix comes up by itself from now on, any other puts that off.
    pub fn chose(&mut self, port: usize, door: &Door) {
        let at = (port + 1, door.fighter);
        let own = door.source.and_then(|s| self.made.get(&install_key(&s))).filter(|m| (m.port, m.fighter) == at);
        let new = own.map(|m| (true, m.mix)).or(self.mixes.get(&at).map(|m| (false, m.1)));
        self.set(at, new);
    }

    /// What became of the change a port's page was left with. `rows`: the skins of a character by their keys; `coming`: more are on
    /// their way.
    pub fn change(&mut self, port: usize, rows: &dyn Fn(i32) -> Vec<(String, u8)>, coming: bool) -> Change {
        let Some(o) = self.open[port].as_ref().filter(|o| !o.on) else { return Change::None };
        let (ck, was, made) = (o.door.ck, o.door.costume, Made { port: port + 1, fighter: o.door.fighter, mix: o.mix });
        let new = match self.costume(&made, rows(ck), coming) {
            _ if made.mix == Mix::default() => None,
            Some(None) => {
                (self.open[port], self.says[port]) = (None, Some((made.fighter, FULL.into())));
                return Change::None;
            }
            Some(new) => new,
            None => return Change::Coming { ck, was },
        };
        self.open[port] = None;
        Change::Here { ck, was, new }
    }

    // ---- the other player's mix in an online match

    /// What a skin is a mix of: the post of the outfit in each slot, 0 for the fighter's own. All 0: it is none.
    pub fn posts(&self, skin: &SkinSource) -> [u32; 5] {
        let mix = self.made.get(&install_key(skin)).map_or(Mix::default(), |m| m.mix);
        mix.map(|l| l.map_or(0, |l| TABLE.lines[l].post as u32))
    }

    /// The match comes, and the other player has `port` in it, 1 or 2: their mix is put together. What is missing here for it.
    pub fn meet(&mut self, port: usize, ck: i32, posts: [u32; 5]) -> Vec<SkinSource> {
        let made = Made::told(port, ck, posts);
        let lacks = made.map_or(Vec::new(), |m| self.lacks(&m));
        self.theirs = made.filter(|_| lacks.is_empty()).map(|m| (ck, m));
        lacks
    }

    /// The figure alone.
    pub fn figure(&mut self, port: usize) -> Option<Loaded> {
        self.open[port].as_mut()?.figure.take_if(|f| f.is_ok())?.ok()
    }

    /// The fighter in the port's door stands still. True, once: as the new skin will look, so that picture is to be its portrait.
    pub fn pose(&mut self, port: usize) -> bool {
        let last = |o: &Open| o.until.is_some() && o.stands == Some(o.mix) && o.figure.is_none();
        self.open[port].as_mut().is_some_and(|o| last(o) && !std::mem::replace(&mut o.posed, true))
    }

    pub fn posed(&mut self, port: usize, portrait: Captured) {
        if let Some(o) = self.open[port].as_mut().filter(|o| o.posed) {
            o.portrait = Some(portrait);
        }
    }

    /// Which of a fighter's skins (`rows`, by their keys) stand in for a colour on a port's door: its own mix for the normal one, if it
    /// is on. Those of other ports and the ones that were replaced aren't offered.
    pub fn picks(&self, port: usize, fighter: usize, rows: &[(String, u8)]) -> Vec<(u8, u8)> {
        let own = self.mixes.get(&(port + 1, fighter));
        let place = |m: &Made| match own {
            _ if m.port == 0 => None,
            Some((on, mix)) if (m.port, m.mix) == (port + 1, *mix) => on.then_some(0),
            _ => Some(NOWHERE),
        };
        rows.iter().filter_map(|(key, row)| Some((place(self.made.get(key)?)?, *row))).collect()
    }

    // ---- the worker's jobs

    /// A port's figure doesn't wear yet what it is to.
    pub fn wants(&self, port: usize) -> bool {
        self.open[port].as_ref().is_some_and(|o| o.asked != Some(o.seen()))
    }

    /// No page is open.
    pub fn shut(&self) -> bool {
        self.open.iter().all(Option::is_none)
    }

    /// The next figure to make, always a door's latest: the port and the bodies.
    pub fn show(&mut self) -> Option<(usize, Vec<(usize, Costume)>)> {
        let port = (1..5).map(|i| (self.last + i) % 4).find(|&p| self.wants(p))?;
        self.last = port;
        let o = self.open[port].as_mut()?;
        let (fighter, mix) = (o.door.fighter, o.seen());
        o.asked = Some(mix);
        let mut bodies = if mix == o.was {
            // what the door wears, whatever that is
            let files = o.door.files.iter().cloned().map(Costume::File);
            std::iter::once(fighter).chain(costume_partner(fighter)).zip(files).collect()
        } else {
            self.pieces(fighter, &mix)
        };
        // Nana stands beside Popo, Sheik isn't there
        bodies.truncate(1 + (FIGHTERS[fighter].pl == "Pp") as usize);
        Some((port, bodies))
    }

    pub fn shown(&mut self, port: usize, figure: Result<Loaded, String>) {
        // the page may have been left meanwhile, or opened again on something else
        let Some(o) = self.open[port].as_mut().filter(|o| o.asked.is_some()) else { return };
        o.fails = figure.is_err();
        o.stands = o.asked.filter(|_| !o.fails);
        // a skin that can't stand there: the door keeps its portrait
        o.figure = Some(figure).filter(|f| f.is_ok() || o.asked != Some(o.was));
    }

    /// The next skin to make: what a page is to save, then the mixes that have none yet, the other player's first. One waits while its
    /// portrait can still come, a mix also while a piece of it isn't there or its page is open.
    pub fn make(&mut self) -> Option<Job> {
        let keep = (0..4).find(|&p| self.keeps[p].is_some() && !self.open[p].as_ref().is_some_and(Open::waits));
        let (port, made) = keep.and_then(|p| Some((p, self.keeps[p].take()?))).or_else(|| {
            let page = |m: &Made| self.open[m.port - 1].as_ref().filter(|o| o.door.fighter == m.fighter);
            let due = |m: &Made| !self.bad.contains(m) && self.made.values().all(|o| o != m) && self.held(m.fighter, &m.mix) == m.mix;
            let own = self.mixes.iter().map(|(&(port, fighter), &(_, mix))| Made { port, fighter, mix });
            let mut all = self.theirs.map(|t| t.1).into_iter().chain(own);
            all.find(|m| due(m) && !page(m).is_some_and(|o| o.on || o.mix == m.mix && o.waits())).map(|m| (m.port - 1, m))
        })?;
        let page = self.open[port].as_mut().filter(|o| (o.door.fighter, o.mix) == (made.fighter, made.mix));
        let portrait = page.and_then(|o| o.portrait.take());
        Some(Job { port, made, bodies: self.pieces(made.fighter, &made.mix), portrait })
    }

    /// The skin and what there is to say, or why it could not be made.
    pub fn finish(&mut self, Job { port, made, .. }: Job, skin: Result<(SkinSource, Option<String>), String>) {
        let says = match skin {
            Ok((src, says)) => {
                self.made.insert(install_key(&src), made);
                says
            }
            Err(why) if made.port == 0 => Some(why),
            Err(why) => {
                self.bad.push(made);
                let page = self.open[port].take_if(|o| !o.on && (o.door.fighter, o.mix) == (made.fighter, made.mix));
                page.map(|o| {
                    self.undo(port, &o);
                    why
                })
            }
        };
        self.says[port] = says.map(|s| (made.fighter, s)).or(self.says[port].take());
    }
}

/// What the worker has read, while a page is open.
#[derive(Default)]
pub struct Shelf {
    outfits: HashMap<PathBuf, Vec<u8>>,
    idles: HashMap<&'static str, Vec<u8>>,
}

/// For the player. The log has the rest.
fn plain(why: String) -> String {
    if why == build::TOO_MANY {
        return why;
    }
    eprintln!("wardrobe: {why}");
    UNREADABLE.into()
}

/// The name of a skin that is saved: the one it has, or the next that is free, in `zips` too.
fn name(mods: &Path, id: &str, fighter: usize, zips: Option<&Path>) -> String {
    let of = |id: &str| install::meta(mods, id)?.get("name")?.str().map(str::to_string);
    let taken: Vec<_> = install::subdirs(mods).iter().filter(|id| id.starts_with(FOLDER)).filter_map(|id| of(id)).collect();
    let mut free = (1..).map(|n| format!("{} mix {n}", FIGHTERS[fighter].label)).filter(|n| !taken.contains(n) && !zips.is_some_and(|z| z.join(format!("{n}.zip")).exists()));
    of(id).or_else(|| free.next()).unwrap_or_default()
}

/// A saved skin for Slippi, as in our posts: a zip has the costume and its pictures. The Ice Climbers share one; Sheik has her own, for
/// which the Nucleus app draws the pictures.
fn packs(name: &str, fighter: usize, dats: &[Vec<u8>], art: [Option<&[u8]>; 2]) -> Vec<(String, Vec<u8>)> {
    let pngs: Vec<_> = ["csp", "stc"].into_iter().zip(art).filter_map(|(what, g)| Some((what, skin_art::gxtex_to_png(g?).ok()?))).collect();
    let bodies: Vec<_> = std::iter::once(fighter).chain(costume_partner(fighter)).zip(dats).collect();
    let share = FIGHTERS[fighter].pl == "Pp";
    let pack = |(i, bodies): (usize, &[(usize, &Vec<u8>)])| {
        let mut files = Vec::new();
        for &(f, dat) in bodies {
            let pl = FIGHTERS[f].pl;
            files.push((format!("Pl{pl}NrMod.dat"), &dat[..]));
            let of = if share { format!("Pl{pl}Nr_") } else { String::new() };
            files.extend(pngs.iter().filter(|_| i == 0).map(|(what, png)| (format!("{of}{what}.png"), &png[..])));
        }
        let title = if i == 0 { format!("{name}.zip") } else { format!("{name} ({}).zip", FIGHTERS[bodies[0].0].label) };
        (title, zip(&files.iter().map(|(n, b)| (n.as_str(), *b)).collect::<Vec<_>>()))
    };
    bodies.chunks(1 + share as usize).enumerate().map(pack).collect()
}

/// Its zips go to `dir`; what there is to say.
fn saved(dir: Option<PathBuf>, name: &str, fighter: usize, dats: &[Vec<u8>], art: [Option<&[u8]>; 2]) -> String {
    if dats.iter().map(Vec::len).sum::<usize>() > SLIPPI_MOST {
        return format!("Saved as {name}. Too big for Slippi.");
    }
    let put = |dir: PathBuf| -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        packs(name, fighter, dats, art).iter().try_for_each(|(file, bytes)| write_atomic(&dir.join(file), bytes))
    };
    match dir.ok_or(std::io::ErrorKind::NotFound.into()).and_then(put) {
        Ok(()) => format!("Saved as {name}."),
        Err(e) => {
            eprintln!("wardrobe: no zip of {name}: {e}");
            format!("Saved as {name}. Its zip could not be written.")
        }
    }
}

impl Shelf {
    /// A costume's bytes. `mark`: see [`build::build`].
    fn costume(&mut self, mods: &Path, fighter: usize, from: &Costume, mark: u8, disc: Disc) -> Result<Vec<u8>, String> {
        let read = |p: &Path| read_capped(p, COSTUME_FILE_MAX).map_err(|e| format!("{}: {e}", p.display()));
        let worn = match from {
            Costume::File(name) => {
                let there = |id: &String| mods.join(id).join("files").join(name).is_file() && install::enabled_query(mods, id).unwrap_or(false);
                return match install::subdirs(mods).into_iter().find(there) {
                    Some(id) => read(&mods.join(id).join("files").join(name)),
                    None => disc(name).ok_or_else(|| format!("no {name}")),
                };
            }
            Costume::Pieces(worn) => worn,
        };
        for h in worn.iter().flatten() {
            if !self.outfits.contains_key(&h.file) {
                let bytes = read(&h.file)?;
                if sha256(&bytes) != h.outfit.sha256 {
                    return Err(format!("{} was changed", h.file.display()));
                }
                self.outfits.insert(h.file.clone(), bytes);
            }
        }
        let own = disc(&format!("Pl{}Nr.dat", FIGHTERS[fighter].pl)).ok_or("the disc has no such costume")?;
        let worn = worn.each_ref().map(|w| w.as_ref().map(|h| (h.outfit, &self.outfits[&h.file][..])));
        build::build(&TABLE.fighters[fighter], &own, &worn, mark)
    }

    /// The figure of these bodies.
    pub fn figure(&mut self, mods: &Path, bodies: &[(usize, Costume)], disc: Disc) -> Result<Loaded, String> {
        if bodies.is_empty() {
            return Err(plain("no file for what the door wears".into()));
        }
        let mut all = Vec::new();
        for (fighter, from) in bodies {
            let costume = self.costume(mods, *fighter, from, 0, disc).map_err(plain)?;
            let pl = match FIGHTERS[*fighter].pl {
                "Nn" => "Pp",
                pl => pl,
            };
            if !self.idles.contains_key(pl) {
                let clip = disc(&format!("Pl{pl}.dat")).and_then(|data| figure::idle(&data, &disc(&format!("Pl{pl}AJ.dat"))?));
                self.idles.insert(pl, clip.ok_or_else(|| plain(format!("Pl{pl}.dat has no idle animation")))?);
            }
            let hidden = TABLE.fighters[*fighter].parts.iter().map(|p| !p.1).collect();
            all.push(figure::Source { costume, idle: self.idles[pl].clone(), hidden });
        }
        figure::load(all).map_err(plain)
    }

    /// Make a skin and put it into the game: which one it is, and what there is to say about one that was saved.
    pub fn make(&mut self, mods: &Path, Job { made: m, bodies, portrait, .. }: &Job, disc: Disc) -> Result<(SkinSource, Option<String>), String> {
        let dats = bodies.iter().map(|(f, from)| self.costume(mods, *f, from, m.port as u8, disc)).collect::<Result<Vec<_>, _>>().map_err(plain)?;
        let src = SkinSource::local(sha256(&dats[0]), dats.get(1).map(|d| sha256(d)));
        let id = folder(&src);
        // a run that nobody watches keeps its zips beside its mods, out of the player's documents
        let home = if crate::agent_direct::agent_run() { mods.parent().map(Path::to_path_buf) } else { crate::links::documents().map(|d| d.join("melee.rs")) };
        let zips = home.map(|h| h.join("Skins"));
        let title = if m.port > 0 { MIX.into() } else { name(mods, &id, m.fighter, zips.as_deref()) };
        // the stock icon shows the head; without a picture of the whole mix the portrait shows the body's outfit
        let art = |slot: Slot, name: &str| match &bodies[0].1 {
            Costume::Pieces(worn) => std::fs::read(worn[slot as usize].as_ref()?.file.with_file_name(name)).ok(),
            Costume::File(_) => None,
        };
        let (w, h) = skin_art::CSP_SIZE;
        let own = portrait.as_ref().and_then(|p| skin_art::gxtex_rgb5a3(w, h, &skin_art::fit(p.width, p.height, &p.pixels(), w, h)).ok());
        let (csp, stock) = (own.or_else(|| art(Slot::Body, "csp.gxtex")), art(Slot::Head, "stock.gxtex"));
        let prov = Provenance { title: title.clone(), mix: m.words(), ..Provenance::default() };
        let (dir, ..) = write_mod(mods, &src, &prov, &dats[0], dats.get(1).map(Vec::as_slice), csp.as_deref(), stock.as_deref(), &|_| Ok(()))?;
        skins_host::queue_session_skin(SkinMod { id, payload: dir.join("files"), dir });
        let says = (m.port == 0).then(|| saved(zips, &title, m.fighter, &dats, [csp.as_deref(), stock.as_deref()]));
        Ok((src, says))
    }
}

/// The mix in a port of a replay, 1 to 4, as a skin in the mods folder: before that is read. One that is there stays as it is.
pub fn replayed(mods: &Path, port: usize, ck: i32, posts: [u32; 5], disc: Disc) -> Result<SkinSource, String> {
    let mut closet = Closet::default();
    closet.found(installed(mods, &ModSet::load_with(mods, false, None)), Mixes::new());
    let made = Made::told(port, ck, posts).ok_or("its mix has no outfit that this version knows")?;
    let there = closet.made.iter().find(|m| *m.1 == made).map(|m| costume_sources(&mods.join(format!("{FOLDER}{}", m.0))));
    if let Some(src) = there.and_then(|all| all.into_iter().flatten().next()) {
        return Ok(src);
    }
    if !closet.lacks(&made).is_empty() {
        return Err("an outfit of its mix is not installed".into());
    }
    let job = Job { port: port - 1, made, bodies: closet.pieces(made.fighter, &made.mix), portrait: None };
    Shelf::default().make(mods, &job, disc).map(|skin| skin.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cosmetics_import::Zip, nucleus::installed::tests::Tmp};
    use Slot::*;

    const MARIO: usize = 0;
    const SHEIK: usize = 7;
    const ZELDA: usize = 19;
    const FALCO: usize = 22;

    fn outfit(line: &str, fighter: usize) -> &'static Outfit {
        TABLE.outfits.iter().rfind(|o| (TABLE.lines[o.line].key, o.fighter) == (line, fighter)).unwrap()
    }
    fn have(lines: &str) -> Vec<Have> {
        let there = |o: &&Outfit| lines.split(' ').any(|l| l == TABLE.lines[o.line].key);
        TABLE.outfits.iter().filter(there).map(|outfit| Have { outfit, file: PathBuf::new() }).collect()
    }
    /// A skin that is a mix, by a number.
    fn skin(n: u8) -> SkinSource {
        SkinSource::local([n; 32], None)
    }
    fn mixes(lines: &[&str]) -> Mixes {
        let line = |l: &&str| l.split_once(": ").map(|(k, v)| (k.to_string(), Json::Str(v.to_string()))).unwrap();
        kept(&lines.iter().map(line).collect::<Vec<_>>())
    }
    /// These lines are installed for every fighter, and these mixes are skins.
    fn closet(lines: &str, made: &[(u8, &str)], kept: &[&str]) -> Closet {
        let made = made.iter().map(|(n, words)| (install_key(&skin(*n)), Made::parse(words).unwrap()));
        let mut c = Closet::default();
        c.found((have(lines), made.collect()), mixes(kept));
        c
    }
    fn door(fighter: usize, costume: u8, source: Option<SkinSource>) -> Door {
        Door { ck: 1, costume, fighter, files: vec!["own.dat".into(), "partner.dat".into()], source }
    }
    /// The look of each slot, by its row.
    fn says(c: &Closet, port: usize, fighter: usize) -> String {
        let on = |w: &Wearer| w.looks.iter().find(|l| l.on).unwrap().name.clone();
        c.rows(port, fighter).iter().map(on).collect::<Vec<_>>().join(", ")
    }
    /// The next figure: a file, or each body's lines.
    fn shows(c: &mut Closet) -> Vec<String> {
        c.show().map_or(Vec::new(), |(_, bodies)| bodies.iter().map(|b| worn(&b.1)).collect())
    }
    fn worn(from: &Costume) -> String {
        match from {
            Costume::File(name) => name.clone(),
            Costume::Pieces(p) => words(&p.each_ref().map(|h| h.as_ref().map(|h| h.outfit.line))),
        }
    }
    /// The skins still to be made.
    fn makes(c: &mut Closet) -> Vec<String> {
        std::iter::from_fn(|| c.make().map(|j| { c.bad.push(j.made); j.made.words() })).collect()
    }
    /// The page is left, and no portrait comes.
    fn leave(c: &mut Closet, port: usize) {
        c.leave(port);
        c.open[port].iter_mut().for_each(|o| o.until = Some(Instant::now()));
    }

    #[test]
    fn the_rows_say_what_the_door_wears() {
        let mut c = closet("gravewrought heatwave regalia", &[(1, "0 Fc gravewrought - - heatwave -")], &[]);
        for (source, rows, file) in [
            (Some(SkinSource::local(outfit("regalia", FALCO).sha256, None)), "Regalia, Default, Regalia, Regalia, Regalia", "own.dat"),
            (Some(skin(1)), "Gravewrought, Default, Default, Heatwave, Default", "own.dat"),
            // another skin
            (Some(skin(2)), "Default, Default, Default, Default, Default", "own.dat"),
            (None, "Default, Default, Default, Default, Default", "own.dat"),
        ] {
            c.enter(0, door(FALCO, 5, source));
            assert_eq!((says(&c, 0, FALCO).as_str(), shows(&mut c)), (rows, vec![file.to_string()]));
        }
        assert_eq!(c.rows(0, FALCO)[1].looks.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Default", "Gravewrought", "Heatwave"], "Regalia has nothing for his back");
        for f in 0..FIGHTERS.len() {
            assert_eq!(c.rows(0, f).len(), TABLE.fighters[f].slots.len());
        }
    }

    #[test]
    fn a_change_is_made_when_the_page_is_left() {
        let mut c = closet("gravewrought heatwave", &[], &[]);
        c.enter(0, door(FALCO, 0, None));
        c.leave(0);
        assert!(makes(&mut c).is_empty() && !c.save, "nothing was changed");
        c.enter(0, door(FALCO, 0, None));
        c.choose(0, Head, "gravewrought", true);
        c.choose(0, Shoes, "heatwave", true);
        assert_eq!((shows(&mut c), shows(&mut c)), (vec!["gravewrought - - - heatwave".to_string()], vec![]), "only the last");
        assert!(makes(&mut c).is_empty());
        leave(&mut c, 0);
        assert_eq!((c.make().unwrap().made.words(), c.save), ("1 Fc gravewrought - - - heatwave".into(), true));
        // back at once: the change is still on
        assert!(!c.dress(0, 1, 0) && c.make().is_none());
        assert_eq!(says(&c, 0, FALCO), "Gravewrought, Default, Default, Default, Heatwave");
        c.choose(0, Head, "gravewrought", false);
        c.choose(0, Shoes, "", true);
        c.leave(0);
        assert!(c.mixes.is_empty() && c.open[0].is_none(), "nothing was changed after all");
    }

    #[test]
    fn a_new_skin_waits_for_its_portrait() {
        let mut c = closet("heatwave", &[], &[]);
        c.enter(0, door(FALCO, 0, None));
        c.choose(0, Head, "heatwave", true);
        c.leave(0);
        // faster than its figure, which still comes
        assert!(!c.pose(0) && c.make().is_none());
        assert_eq!(shows(&mut c), ["heatwave - - - -"]);
        c.shown(0, figure::load(Vec::new()));
        assert!(!c.pose(0) && c.news(0).is_some_and(|n| n.is_ok()));
        assert_eq!([(); 2].map(|_| c.pose(0)), [true, false]);
        assert!(c.make().is_none());
        c.open[0].as_mut().unwrap().until = Some(Instant::now());
        assert_eq!(makes(&mut c), ["1 Fc heatwave - - - -"], "not for ever");
    }

    #[test]
    fn a_saved_mix_is_made_with_its_page_open() {
        let mut c = closet("heatwave", &[], &[]);
        c.enter(0, door(FALCO, 0, None));
        c.choose(0, Head, "heatwave", true);
        assert!(shows(&mut c).len() == 1 && c.make().is_none());
        c.keep(0);
        assert!(!c.pose(0), "the last figure still stands there");
        c.shown(0, figure::load(Vec::new()));
        assert!(!c.pose(0) && c.news(0).is_some());
        assert_eq!([(); 2].map(|_| c.pose(0)), [true, false]);
        assert!(!c.dress(0, 1, 0) && !c.pose(0) && c.make().is_none());
        c.open[0].as_mut().unwrap().until = Some(Instant::now());
        let job = c.make().unwrap();
        assert_eq!((job.made.words(), job.port), ("0 Fc heatwave - - - -".into(), 0));
        c.finish(job, Ok((skin(1), Some("Saved.".into()))));
        assert_eq!(c.news(0).and_then(Result::err), Some("Saved.".into()));
        // the port has none of its own until the page is left
        assert!(c.make().is_none() && c.mixes.is_empty());
        leave(&mut c, 0);
        assert_eq!(makes(&mut c), ["1 Fc heatwave - - - -"]);
        // left at once: all the same
        c.enter(1, door(FALCO, 5, Some(skin(1))));
        c.keep(1);
        c.leave(1);
        assert_eq!(makes(&mut c), ["0 Fc heatwave - - - -"]);
    }

    #[test]
    fn a_saved_mix_has_a_name_and_a_zip() {
        let t = Tmp::new("wardrobe-saved");
        for (id, name) in [("skins-mix-1", "Falco mix 1"), ("skins-mix-2", "Falco mix 3"), ("skins-mix-3", "Fox mix 2"), ("mine", "Falco mix 2")] {
            t.put(&format!("{id}/mod.json"), &format!(r#"{{"name": "{name}"}}"#));
        }
        let to = t.0.join("Skins");
        assert_eq!(["skins-mix-2", "skins-mix-9"].map(|id| name(&t.0, id, FALCO, Some(&to))), ["Falco mix 3", "Falco mix 2"]);
        let csp = skin_art::png_to_gxtex(&skin_art::test_png(4, 4, &|_, _| [9; 4]), skin_art::CSP_SIZE).unwrap();
        let save = |name: &str, fighter: usize, size: usize| {
            let dats = vec![vec![1; size]; 1 + costume_partner(fighter).is_some() as usize];
            saved(Some(to.clone()), name, fighter, &dats, [Some(&csp), None])
        };
        let files = |zip: &str| Zip::parse(std::fs::read(to.join(zip)).unwrap()).unwrap().entries.into_iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(save("Falco mix 1", FALCO, 9), "Saved as Falco mix 1.");
        assert_eq!(files("Falco mix 1.zip"), ["PlFcNrMod.dat", "csp.png"]);
        save("Zelda mix 1", ZELDA, 9);
        assert_eq!(files("Zelda mix 1.zip"), ["PlZdNrMod.dat", "csp.png"]);
        assert_eq!(files("Zelda mix 1 (Sheik).zip"), ["PlSkNrMod.dat"]);
        save("Ice Climbers mix 1", 10, 9);
        assert_eq!(files("Ice Climbers mix 1.zip"), ["PlPpNrMod.dat", "PlPpNr_csp.png", "PlNnNrMod.dat", "PlNnNr_csp.png"]);
        assert_eq!(save("Falco mix 2", FALCO, SLIPPI_MOST + 1), "Saved as Falco mix 2. Too big for Slippi.");
        assert!(!to.join("Falco mix 2.zip").exists());
        save("Falco mix 2", FALCO, 9);
        assert_eq!(name(&t.0, "skins-mix-9", FALCO, Some(&to)), "Falco mix 4", "a zip stays");
    }

    #[test]
    fn trying_on_is_not_choosing() {
        let mut c = closet("gravewrought heatwave", &[], &[]);
        c.enter(0, door(FALCO, 0, None));
        c.try_on(0, Some((Head, "gravewrought")));
        assert_eq!(shows(&mut c), ["gravewrought - - - -"]);
        c.try_on(0, None);
        assert_eq!(shows(&mut c), ["own.dat"], "what the door wears, from its own file");
        c.leave(0);
        assert!(makes(&mut c).is_empty());
    }

    #[test]
    fn what_cannot_be_built_is_not_made() {
        let mut c = closet("heatwave", &[], &[]);
        c.enter(0, door(FALCO, 0, None));
        assert!(shows(&mut c).len() == 1);
        c.shown(0, Err("another skeleton".into()));
        assert!(c.news(0).is_none(), "a skin that can't stand in the door has its portrait");
        c.choose(0, Head, "heatwave", true);
        shows(&mut c);
        c.shown(0, Err(build::TOO_MANY.into()));
        assert!(c.news(0).is_some_and(|n| n.err() == Some(build::TOO_MANY.into())) && c.news(0).is_none());
        c.leave(0);
        assert!(makes(&mut c).is_empty());
        // a figure for a page that is open again on something else
        c.enter(0, door(FALCO, 0, None));
        c.shown(0, figure::load(Vec::new()));
        assert!(c.news(0).is_none());
    }

    #[test]
    fn a_covered_slot_says_so() {
        // the robe of Mario's Hollow Night
        let mut c = closet("gravewrought hollow", &[], &[]);
        c.enter(0, door(MARIO, 0, None));
        c.choose(0, Legs, "gravewrought", true);
        c.choose(0, Body, "hollow", true);
        let legs = c.rows(0, MARIO).remove(3);
        assert_eq!((legs.looks.len(), legs.looks[0].name.as_str(), legs.looks[0].why), (1, "Covered", Some(COVERED)));
        c.choose(0, Body, "", true);
        assert_eq!(says(&c, 0, MARIO), "Default, Default, Default, Gravewrought, Default");
    }

    #[test]
    fn an_outfit_that_is_gone_is_default() {
        let mut c = closet("heatwave", &[(1, "1 Fc gravewrought - - heatwave -")], &["1 Fc mix: on gravewrought - - heatwave -"]);
        c.enter(0, door(FALCO, 5, Some(skin(1))));
        assert_eq!((says(&c, 0, FALCO).as_str(), shows(&mut c)), ("Default, Default, Default, Heatwave, Default", vec!["own.dat".to_string()]), "the finished skin still has it");
        c.leave(0);
        assert!(makes(&mut c).is_empty());
        c.enter(0, door(FALCO, 5, Some(skin(1))));
        c.choose(0, Shoes, "heatwave", true);
        leave(&mut c, 0);
        assert_eq!(makes(&mut c), ["1 Fc - - - heatwave heatwave"]);
    }

    #[test]
    fn partners_follow() {
        let mut c = closet("gravewrought heatwave", &[], &[]);
        assert!(!outfit("heatwave", ZELDA).slots.contains(&Back) && outfit("heatwave", SHEIK).slots.contains(&Back));
        for (zelda, sheik) in [
            ("gravewrought - heatwave - -", "gravewrought heatwave heatwave heatwave heatwave"),
            ("- gravewrought heatwave - -", "- gravewrought heatwave heatwave heatwave"),
            // it has one for her, which was taken off
            ("- - gravewrought - -", "- - gravewrought gravewrought gravewrought"),
            ("heatwave - - - -", "heatwave - - - -"),
        ] {
            let m = Made::parse(&format!("0 Zd {zelda}")).unwrap();
            assert_eq!(c.pieces(ZELDA, &m.mix).iter().map(|b| worn(&b.1)).collect::<Vec<_>>(), [zelda, sheik]);
        }
        for (fighter, bodies) in [(ZELDA, 1), (10, 2)] {
            c.enter(0, door(fighter, 0, None));
            assert_eq!(shows(&mut c).len(), bodies);
            c.choose(0, Head, "heatwave", true);
            assert_eq!(shows(&mut c).len(), bodies);
        }
    }

    #[test]
    fn a_mix_takes_the_place_of_the_normal_colour() {
        let made = [(1, "1 Fc heatwave - - - -"), (2, "2 Fc heatwave - - - -"), (3, "1 Fc - heatwave - - -"), (4, "0 Fc - - - heatwave -")];
        let mut c = closet("heatwave", &made, &["1 Fc mix: on heatwave - - - -", "2 Fc mix: off heatwave - - - -"]);
        let rows: Vec<_> = [1, 2, 3, 4, 9].iter().map(|&n| (install_key(&skin(n)), 3 + n)).collect();
        assert_eq!(c.picks(0, FALCO, &rows), [(0, 4), (NOWHERE, 5), (NOWHERE, 6)]);
        assert_eq!(c.picks(1, FALCO, &rows), [(NOWHERE, 4), (NOWHERE, 6)], "taken off, it is listed like any");
        // another skin on the SKINS page, and the mix again
        c.chose(0, &door(FALCO, 12, Some(skin(9))));
        assert_eq!((c.picks(0, FALCO, &rows).len(), std::mem::take(&mut c.save)), (2, true));
        c.chose(0, &door(FALCO, 0, None));
        assert!(!c.save);
        c.chose(0, &door(FALCO, 4, Some(skin(1))));
        assert_eq!((c.picks(0, FALCO, &rows)[0], c.save), ((0, 4), true));
    }

    #[test]
    fn the_door_gets_it_when_it_is_in_the_game() {
        let mut c = closet("heatwave", &[], &[]);
        let change = |c: &mut Closet, port: usize, key: &str| {
            c.enter(port, door(FALCO, 0, None));
            c.choose(port, Head, key, true);
            leave(c, port);
        };
        // two ports with one fighter: each its own
        for port in [0, 1] {
            change(&mut c, port, "heatwave");
            let job = c.make().unwrap();
            c.finish(job, Ok((skin(port as u8), None)));
        }
        assert!(c.make().is_none());
        let row = |n: u8| move |_: i32| vec![(install_key(&skin(n)), 7u8)];
        let coming = Change::Coming { ck: 1, was: 0 };
        assert_eq!([0, 1].map(|port| c.change(port, &|_| Vec::new(), true)), [coming; 2]);
        // its page is open again
        assert_eq!((c.dress(1, 1, 0), c.change(1, &row(1), true)), (false, Change::None));
        c.leave(1);
        assert_eq!([0, 1, 1].map(|port| c.change(port, &row(1), true)), [coming, Change::Here { ck: 1, was: 0, new: Some(7) }, Change::None], "once");
        // no room in the game
        assert_eq!([(); 2].map(|_| c.change(0, &|_| Vec::new(), false)), [Change::None; 2]);
        c.enter(0, door(FALCO, 0, None));
        assert!(c.news(0).is_some_and(|n| n.err() == Some(FULL.into())));
        // could not be made: the port has the one from before, and Falco's wardrobe says why; and everything taken off
        c.mixes = mixes(&["3 Fc mix: off - heatwave - - -"]);
        c.made.insert(install_key(&skin(8)), Made::parse("3 Fc - heatwave - - -").unwrap());
        for fighter in [MARIO, FALCO] {
            change(&mut c, 2, "heatwave");
            let job = c.make().unwrap();
            c.finish(job, Err("The disk is full.".into()));
            assert!(c.make().is_none() && c.open[2].is_none() && c.lines().eq([r#""3 Fc mix": "off - heatwave - - -""#]));
            c.enter(2, door(fighter, 0, None));
            assert_eq!(c.news(2).is_some(), fighter == FALCO);
        }
        c.made.insert(install_key(&skin(9)), Made::parse("4 Fc heatwave - - - -").unwrap());
        c.enter(3, door(FALCO, 9, Some(skin(9))));
        c.choose(3, Head, "", true);
        c.leave(3);
        assert_eq!(c.change(3, &|_| Vec::new(), true), Change::Here { ck: 1, was: 9, new: None });
        assert!(!c.mixes.contains_key(&(4, FALCO)));
    }

    #[test]
    fn the_other_player_wears_a_mix_too() {
        let mut c = closet("gravewrought heatwave", &[(1, "0 Fc gravewrought - - heatwave -")], &["1 Fc mix: on - - - - heatwave"]);
        let post = |l: &str| TABLE.lines[line(l).unwrap()].post as u32;
        let mix = [post("gravewrought"), 0, 0, post("heatwave"), 0];
        assert_eq!([1, 2].map(|n| c.posts(&skin(n))), [mix, [0; 5]], "as mine is told");
        let rows = || vec![(install_key(&skin(2)), 7u8)];
        assert!(c.meet(2, 20, mix).is_empty());
        let (job, made) = (c.make().unwrap(), c.theirs.unwrap().1);
        assert_eq!((job.made.words(), c.costume(&made, rows(), false)), ("2 Fc gravewrought - - heatwave -".into(), None), "before my own");
        c.finish(job, Ok((skin(2), None)));
        assert_eq!([(rows(), true), (vec![], true), (vec![], false)].map(|(r, coming)| c.costume(&made, r, coming)), [Some(Some(7)), None, Some(None)]);
        // in the other port, where it can't be made
        assert!(c.meet(1, 20, mix).is_empty());
        let (job, made) = (c.make().unwrap(), c.theirs.unwrap().1);
        c.finish(job, Err("The disk is full.".into()));
        assert_eq!(c.costume(&made, rows(), true), Some(None));
        // an outfit that isn't here comes with the partner's
        let lacks = c.meet(1, 19, [post("kings"), 0, post("heatwave"), 0, 0]);
        let [zelda, sheik] = [ZELDA, SHEIK].map(|f| outfit("kings", f));
        let partner = Some(PartnerSource { nucleus_file: sheik.file, sha256: sheik.sha256 });
        assert_eq!((lacks, c.theirs), (vec![SkinSource { nucleus_mod: 17732, nucleus_file: zelda.file, sha256: zelda.sha256, partner }], None));
        // no post of ours, one without this fighter, one without this slot
        for (ck, posts) in [(20, [1, 0, 0, 0, 0]), (14, [post("kings"), 0, 0, 0, 0]), (18, [0, 0, 0, post("heatwave"), 0])] {
            assert!(c.meet(1, ck, posts).is_empty() && c.theirs.is_none(), "{ck}");
        }
    }

    #[test]
    fn a_replay_takes_the_mix_that_is_there() {
        let t = Tmp::new("wardrobe-replayed");
        let dat = crate::skin_store::tests::costume_of("Falco", "", 1);
        let src = SkinSource::local(sha256(&dat), None);
        let prov = Provenance { mix: "1 Fc heatwave - - - -".into(), ..Provenance::default() };
        write_mod(&t.0, &src, &prov, &dat, None, None, None, &|_| Ok(())).unwrap();
        let posts = [TABLE.lines[line("heatwave").unwrap()].post as u32, 0, 0, 0, 0];
        let ask = |port: usize, posts: [u32; 5]| replayed(&t.0, port, 20, posts, &mut |_| None).ok();
        assert_eq!([ask(1, posts), ask(2, posts), ask(1, [1, 0, 0, 0, 0])], [Some(src), None, None]);
        t.put("enabled.txt", "another");
        assert_eq!(ask(1, posts), Some(src), "a mix has no switch");
        assert!(Shelf::default().figure(&t.0, &[], &mut |_| None).is_err());
    }

    #[test]
    fn damaged_lines_are_left_out() {
        let all = ["1 Fc mix: on heatwave - - nope -", "4 Zd mix: off - kings - - -", "0 Fc mix: on kings - - - -", "5 Fc mix: on kings - - - -", "1 Zz mix: on kings - - - -", "2 Fc mix: on kings - - -", "3 Fc mix: on - - nope - -", "1 Fc 0: on kings - - - -"];
        let c = closet("", &[], &all);
        assert_eq!(c.lines().collect::<Vec<_>>(), [r#""1 Fc mix": "on heatwave - - - -""#, r#""4 Zd mix": "off - kings - - -""#]);
    }

    #[test]
    fn only_what_is_named_stays() {
        let t = Tmp::new("wardrobe-sweep");
        t.put(".looks/parts.json", r#"{"1 Fc mix": "off heatwave - - - -"}"#);
        for (id, mix) in [("skins-mix-1", "1 Fc heatwave - - - -"), ("skins-mix-2", "2 Fc heatwave - - - -"), ("skins-mix-3", "0 Fc - - - - kings"), ("skins-mix-4", "?"), ("mine", "2 Fc heatwave - - - -")] {
            t.put(&format!("{id}/mod.json"), &format!(r#"{{"kind": "skin", "mix": "{mix}"}}"#));
        }
        t.put("enabled.txt", "skins-mix-1\nskins-mix-2\nmine");
        sweep(&t.0);
        assert_eq!((install::subdirs(&t.0), t.on()), (["mine", "skins-mix-1", "skins-mix-3", "skins-mix-4"].map(String::from).to_vec(), vec!["skins-mix-1".to_string(), "mine".into()]));
    }
}
