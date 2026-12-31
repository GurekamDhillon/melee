//! Which looks the parts of the fighters wear: what each port chose for each fighter, kept in `<mods>/.looks/parts.json`,
//! and what the next match gets of it (`melee_engine::part_looks`). The files are read by stage_looks.rs's worker. The
//! costume's own pieces are the [`Closet`]'s.
use crate::cosmetics_import::Json;
use crate::live_mods::{self, Disc, Kind};
use crate::nucleus::{catalog::{q, FIGHTERS}, install::{has, list_files, meta}, installed::pending, parts};
use crate::wardrobe::{self, Closet, Mixes};
use melee_data::modreg::ModSet;
use melee_engine::part_looks::{self, PartLook};
use melee_modes::tu::looks::{Of, Own, Part, Wearer, PARTICLES};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// An installed look of a part.
#[derive(Clone, PartialEq, Debug)]
pub struct Have {
    /// Index into [`FIGHTERS`], which is the game's own number too.
    fighter: usize,
    part: Part,
    /// Its mod and the file's name: "nucleus-7-looks/Fx-0-70.dat". An effects file's is the mod's alone.
    id: String,
    post: i64,
    name: String,
    author: String,
    /// An effects file that is on.
    on: bool,
}

/// Whose choices the next match shows, and in which port.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Who {
    /// Each port its own.
    All,
    /// An online match: the first port's, in the port the player has there. The other player's looks are not known.
    Own(usize),
    Nobody,
}

/// The port, the fighter and the part.
type Place = (usize, usize, Part);

#[derive(Default)]
pub struct Parts {
    pub closet: Closet,
    have: Vec<Have>,
    picks: BTreeMap<Place, String>,
    /// The picks are to be written; the looks they name are to be read.
    save: bool,
    pub due: bool,
    looks: HashMap<String, Arc<PartLook>>,
    /// What the lists show, by fighter and port, until something changes.
    rows: HashMap<(usize, usize), Arc<Vec<Wearer>>>,
    /// What the engine was given.
    put: Option<Who>,
    placed: Vec<(usize, usize)>,
}

/// The two letters in the name of a fighter's effects file on the disc. Some share one.
pub fn bank(fighter: usize) -> Option<&'static str> {
    Some(match FIGHTERS[fighter].pl {
        "Fc" => "Fx",
        "Dr" => "Mr",
        "Cl" => "Lk",
        "Pc" => "Pk",
        "Sk" => "Zd",
        "Pp" | "Nn" => "Ic",
        "Gw" => return None,
        pl => pl,
    })
}

/// The effects file `name` ("EfFxData.dat") is `fighter`'s.
pub fn is_bank(fighter: usize, name: &str) -> bool {
    bank(fighter).is_some_and(|b| name.strip_prefix("Ef").and_then(|n| n.strip_prefix(b)).is_some_and(|n| n.eq_ignore_ascii_case("Data.dat")))
}

fn engine_part(p: Part) -> Option<part_looks::Part> {
    match p {
        Part::Item(slot) => Some(part_looks::Part::Item(slot)),
        Part::Trail => Some(part_looks::Part::Trail),
        Part::Wear(_) | Part::Bank => None,
    }
}

/// What is installed. A worker's.
pub fn have(mods: &Path, set: &ModSet) -> Vec<Have> {
    let mut all = Vec::new();
    let gone = pending(mods);
    for m in &set.mods {
        let (id, kind) = (m.id_str(), live_mods::kind(m));
        if !matches!(kind, Some(Kind::Part | Kind::Bank)) || !m.enabled_boot && (kind == Some(Kind::Part) || has(&gone, &id)) {
            continue;
        }
        let j = meta(mods, &id);
        let author = j.as_ref().and_then(|j| j.get("authors")?.str()).unwrap_or_default().to_string();
        let one = |fighter, part, id: String, name: String| Have { fighter, part, post: live_mods::post(&id), id, name, author: author.clone(), on: m.enabled_boot };
        let title = String::from_utf8_lossy(&m.name).into_owned();
        if kind == Some(Kind::Bank) {
            let files = live_mods::files(m);
            // one of several versions in a post is known by its word, as a fighter file's looks are
            let version = j.as_ref().and_then(|j| j.get("nucleus")?.get("version")?.str()).filter(|v| !v.is_empty());
            let title = version.map_or(title, str::to_string);
            all.extend((0..FIGHTERS.len()).filter(|&f| files.iter().any(|(n, _)| is_bank(f, n))).map(|f| one(f, Part::Bank, id.clone(), title.clone())));
            continue;
        }
        let mut names = Vec::new();
        list_files(&mods.join(&id).join("looks"), "", 0, &mut names);
        let looks: Vec<_> = names.iter().filter_map(|n| Some((n, parts::of_file_name(n)?))).collect();
        for (n, (fighter, part, file)) in &looks {
            // a post can have a fighter in several colours: then their files say which
            let several = looks.iter().filter(|l| (l.1.0, l.1.1) == (*fighter, *part)).count() > 1;
            let name = if several { file_title(j.as_ref(), *file) } else { None };
            all.push(one(*fighter, *part, format!("{id}/{n}"), name.unwrap_or(title.clone())));
        }
    }
    all.sort_by_key(|h| (h.name.to_lowercase(), h.id.clone()));
    all
}

/// The name the author gave the file with the site's number `file`, without its ending.
fn file_title(j: Option<&Json>, file: i64) -> Option<String> {
    let Json::Arr(files) = j?.get("nucleus")?.get("files")? else { return None };
    let it = files.iter().find(|f| matches!(f.get("id"), Some(Json::Num(n)) if *n as i64 == file))?;
    Some(it.get("name")?.str()?.rsplit_once('.')?.0.to_string())
}

fn file(mods: &Path) -> PathBuf {
    mods.join(".looks").join("parts.json")
}

/// The picks on the disk: `"1 Fx 0": "nucleus-7-looks/Fx-0-70.dat"`. And the wardrobe's mixes.
pub fn load(mods: &Path) -> (BTreeMap<Place, String>, Mixes) {
    let text = melee_core::inlimits::read_capped(&file(mods), 1 << 20).unwrap_or_default();
    let Ok(Json::Obj(all)) = Json::parse(&String::from_utf8_lossy(&text)) else { return Default::default() };
    let place = |k: &str| {
        let mut w = k.split(' ');
        let port = w.next()?.parse::<usize>().ok()?.checked_sub(1).filter(|p| *p < 4)?;
        let fighter = crate::nucleus::catalog::fighter_by_pl(w.next()?)?;
        Some((port, fighter, match w.next()? { "trail" => Part::Trail, slot => Part::Item(slot.parse().ok()?) }))
    };
    (all.iter().filter_map(|(k, v)| Some((place(k)?, v.str()?.to_string()))).collect(), wardrobe::kept(&all))
}

pub fn write(mods: &Path, text: &str) -> std::io::Result<()> {
    crate::nucleus::queue::write_atomic(&file(mods), text.as_bytes())
}

/// Read one look, by its id, and compare its bones with the disc's. A worker's.
pub fn read(mods: &Path, (fighter, part, id): &(usize, Part, String), disc: Disc) -> Result<PartLook, String> {
    let (m, name) = id.split_once('/').ok_or("no file")?;
    let dat = melee_core::inlimits::read_capped(&mods.join(m).join("looks").join(name), 16 << 20).map_err(|e| e.to_string())?;
    let own = disc(&format!("Pl{}.dat", FIGHTERS[*fighter].pl)).ok_or("the disc has no such fighter")?;
    parts::fits(*fighter, *part, &own, &dat)?;
    part_looks::load(&dat)
}

impl Parts {
    /// The mods folder was read. `waits`: what is still to be turned on or off in it.
    pub fn found<'a>(&mut self, have: Vec<Have>, picks: BTreeMap<Place, String>, waits: impl Iterator<Item = (&'a str, bool)>) {
        self.have = have;
        for (id, on) in waits {
            let of: Vec<usize> = self.have.iter().filter(|h| h.part == Part::Bank && h.id == id).map(|h| h.fighter).collect();
            for h in self.have.iter_mut().filter(|h| h.part == Part::Bank && of.contains(&h.fighter)) {
                h.on = if h.id == id { on } else { h.on && !on }; // one at a time
            }
        }
        if !self.save {
            self.picks = picks;
        }
        // a new version of a post has the same names
        self.looks.clear();
        self.rows.clear();
        self.due = true;
    }

    /// What the worker has to do: the picks to write, and the looks to read.
    pub fn work(&mut self) -> (Option<String>, Vec<(usize, Part, String)>) {
        self.due = false;
        let line = |((port, fighter, part), id): (&Place, &String)| {
            let part = if let Part::Item(slot) = part { slot.to_string() } else { "trail".into() };
            format!("{}: {}", q(&format!("{} {} {part}", port + 1, FIGHTERS[*fighter].pl)), q(id))
        };
        let save = std::mem::take(&mut self.save) | std::mem::take(&mut self.closet.save);
        let text = save.then(|| format!("{{\n{}\n}}\n", self.picks.iter().map(line).chain(self.closet.lines()).collect::<Vec<_>>().join(",\n")));
        self.looks.retain(|id, _| self.picks.values().any(|p| p == id));
        let mut new: Vec<_> = self.worn().filter(|(_, id)| !self.looks.contains_key(*id)).map(|((_, f, part), id)| (*f, *part, id.clone())).collect();
        new.sort();
        new.dedup();
        (text, new)
    }

    /// The picks that the folder has a look of that part for, whatever the file says.
    fn worn(&self) -> impl Iterator<Item = (&Place, &String)> {
        self.picks.iter().filter(|((_, f, part), id)| self.have.iter().any(|h| (h.fighter, h.part, &h.id) == (*f, *part, *id)))
    }

    pub fn done(&mut self, looks: Vec<(String, PartLook)>) {
        self.looks.extend(looks.into_iter().map(|(id, l)| (id, Arc::new(l))));
        self.put = None;
    }

    /// The wardrobe page of a port's door is open: see [`Closet::dress`].
    pub fn dress(&mut self, port: usize, ck: i32, costume: u8) {
        if self.closet.dress(port, ck, costume) {
            self.rows.clear();
        }
    }

    /// The rows of the wardrobe page for a fighter in a port: the slots, then what isn't in the costume.
    pub fn rows(&mut self, fighter: usize, port: usize) -> Arc<Vec<Wearer>> {
        if fighter >= FIGHTERS.len() {
            return Arc::default();
        }
        if let Some(r) = self.rows.get(&(fighter, port)) {
            return r.clone();
        }
        let row = |f: usize, part: Part, name: String| {
            let there = self.have.iter().filter(|h| (h.fighter, h.part) == (f, part));
            let mut looks = vec![Own { name: "Default".into(), ..Own::default() }];
            looks.extend(there.map(|h| Own {
                id: h.id.clone(),
                post: h.post,
                name: h.name.clone(),
                author: h.author.clone(),
                on: if part == Part::Bank { h.on } else { self.picks.get(&(port, f, part)) == Some(&h.id) },
                why: (part == Part::Bank).then_some(PARTICLES),
                pic: 0,
            }));
            looks[0].on = !looks.iter().any(|l| l.on);
            Wearer { of: Of::Part(f as u8, part), name, looks }
        };
        // Zelda can become Sheik
        let both = [Some(fighter), crate::nucleus::catalog::costume_partner(fighter)];
        let mut rows = self.closet.rows(port, fighter);
        rows.extend(both.into_iter().flatten().flat_map(|f| parts::parts_of(f).into_iter().map(move |p| (f, p))).map(|(f, p)| row(f, p, parts::part_name(f, engine_part(p).unwrap()))));
        if bank(fighter).is_some() {
            rows.push(row(fighter, Part::Bank, "Effects file".into()));
        }
        let rows = Arc::new(rows);
        self.rows.insert((fighter, port), rows.clone());
        rows
    }

    /// Look `id` on or off, "" the disc's. An effects file is a mod of its own: what is to be turned on and off for it.
    pub fn choose(&mut self, port: usize, fighter: usize, part: Part, id: &str, on: bool) -> Vec<(String, bool)> {
        self.rows.clear();
        if let Part::Wear(slot) = part {
            self.closet.choose(port, slot, id, on);
            return Vec::new();
        }
        let on = on && !id.is_empty();
        if part == Part::Bank {
            let mut off = Vec::new();
            for h in self.have.iter_mut().filter(|h| (h.fighter, h.part) == (fighter, part)) {
                if h.on && !on {
                    off.push((h.id.clone(), false));
                }
                h.on = on && h.id == id;
            }
            // one that is turned on turns the others off itself
            return if on { vec![(id.into(), true)] } else { off };
        }
        self.put = None; // the disc's until it is read
        if on {
            self.picks.insert((port, fighter, part), id.into());
        } else {
            self.picks.remove(&(port, fighter, part));
        }
        (self.save, self.due) = (true, true);
        Vec::new()
    }

    /// The looks of a match, by port and fighter.
    fn wanted(&self, who: Who) -> BTreeMap<(usize, usize), Vec<(part_looks::Part, Arc<PartLook>)>> {
        let mut all = BTreeMap::<_, Vec<_>>::new();
        for ((port, fighter, part), id) in self.worn() {
            let port = match who {
                Who::All => *port,
                Who::Own(mine) if *port == 0 => mine,
                _ => continue,
            };
            if let (Some(part), Some(look)) = (engine_part(*part), self.looks.get(id)) {
                all.entry((port, *fighter)).or_default().push((part, look.clone()));
            }
        }
        all
    }

    /// The game thread's, between matches: the next match gets these. In a match it is refused, and tried again.
    pub fn put(&mut self, who: Who) {
        if self.put == Some(who) || melee_engine::skins_host::between_matches().is_err() {
            return;
        }
        let mut new = self.wanted(who);
        for old in &self.placed {
            new.entry(*old).or_default();
        }
        for ((port, fighter), looks) in new {
            let some = !looks.is_empty();
            let names: Vec<_> = looks.iter().map(|l| parts::part_name(fighter, l.0)).collect();
            if part_looks::set(port, fighter as i32, looks).is_err() {
                return;
            }
            eprintln!("effects: port {} {}: {}", port + 1, FIGHTERS[fighter].label, if some { names.join(", ") } else { "the disc's".into() });
            self.placed.retain(|p| *p != (port, fighter));
            if some {
                self.placed.push((port, fighter));
            }
        }
        self.put = Some(who);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nucleus::installed::tests::Tmp;

    const FOX: usize = 1;
    const MARTH: usize = 18;
    const LASER: Part = Part::Item(0);

    fn look() -> PartLook {
        let mut b = melee_runtime::dat::DatBuilder::new();
        let at = b.alloc(9, 4);
        b.public("trail", at);
        part_looks::load(&b.finish()).unwrap()
    }
    /// The parts of a folder, with every look read.
    fn parts_in(t: &Tmp) -> Parts {
        let (mut p, (picks, mixes)) = (Parts::default(), load(&t.0));
        p.closet.found(Default::default(), mixes);
        p.found(have(&t.0, &ModSet::load(&t.0, false)), picks, std::iter::empty());
        read_all(&mut p, t);
        p
    }
    fn read_all(p: &mut Parts, t: &Tmp) {
        let (text, ids) = p.work();
        if let Some(text) = text {
            write(&t.0, &text).unwrap();
        }
        p.done(ids.into_iter().map(|l| (l.2, look())).collect());
    }
    /// The rows below the wardrobe's.
    fn rows(p: &mut Parts, fighter: usize, port: usize) -> Vec<Wearer> {
        let all = p.rows(fighter, port);
        let slots = all.iter().take_while(|w| matches!(w.of, Of::Part(_, Part::Wear(_)))).count();
        assert_eq!(slots, p.closet.rows(port, fighter).len());
        all[slots..].to_vec()
    }
    /// The look of each part that has one, by the part's name.
    fn worn(p: &mut Parts, fighter: usize, port: usize) -> Vec<(String, String)> {
        let on = |w: &Wearer| w.looks[1..].iter().find(|l| l.on).map(|l| (w.name.clone(), l.name.clone()));
        rows(p, fighter, port).iter().filter_map(on).collect()
    }
    fn two_posts(tag: &str) -> Tmp {
        let t = Tmp::new(tag);
        t.put("nucleus-1-looks/mod.json", r#"{"name":"Neon","authors":"Ann","nucleus":{"id":1,"files":[{"id":70,"name":"Red PlFx.dat"},{"id":71,"name":"Blue PlFx.dat"}]}}"#);
        for f in ["Fx-0-70.dat", "Fx-0-71.dat", "Fx-1-70.dat", "Ms-trail-70.dat", "Fx-9-70.dat", "note.txt"] {
            t.put(&format!("nucleus-1-looks/looks/{f}"), "x");
        }
        t.put("nucleus-2-looks/mod.json", r#"{"name":"Desert Eagle"}"#);
        t.put("nucleus-2-looks/looks/Fx-1-5.dat", "x");
        t
    }
    fn of(p: &mut Parts, fighter: usize, at: usize) -> Vec<String> {
        rows(p, fighter, 0)[at].looks.iter().map(|l| l.name.clone()).collect()
    }

    #[test]
    fn a_fighter_has_a_row_for_each_part() {
        let mut p = parts_in(&two_posts("parts-rows"));
        let names = |p: &mut Parts, f| rows(p, f, 0).iter().map(|w| w.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&mut p, FOX), ["Laser", "Blaster", "Illusion", "Effects file"]);
        assert_eq!(names(&mut p, MARTH), ["Sword trail", "Effects file"]);
        // Zelda with Sheik's, and one effects file
        assert_eq!(names(&mut p, 19), ["Din's Fire", "Din's Fire blast", "Needle", "Held needles", "Vanish", "Chain", "Effects file"]);
        assert_eq!(names(&mut p, 24).last().unwrap(), "Fire", "Mr. Game & Watch has none");
        assert!(names(&mut p, FIGHTERS.len()).is_empty());
        // two files of one post say which
        assert_eq!((of(&mut p, FOX, 0), of(&mut p, FOX, 1)), (vec!["Default".into(), "Blue PlFx".into(), "Red PlFx".into()], vec!["Default".into(), "Desert Eagle".into(), "Neon".into()]));
        assert_eq!(rows(&mut p, FOX, 0)[1].looks[2].author, "Ann");
    }

    #[test]
    fn each_port_keeps_its_own_and_two_posts_mix() {
        let (t, mix) = (two_posts("parts-ports"), r#""1 Fx mix": "on kings - - - -""#);
        t.put(".looks/parts.json", &format!("{{{mix}}}"));
        let mut p = parts_in(&t);
        p.choose(0, FOX, LASER, "nucleus-1-looks/Fx-0-70.dat", true);
        p.choose(1, FOX, LASER, "nucleus-1-looks/Fx-0-71.dat", true);
        p.choose(1, FOX, Part::Item(1), "nucleus-2-looks/Fx-1-5.dat", true);
        p.choose(1, MARTH, Part::Trail, "nucleus-1-looks/Ms-trail-70.dat", true);
        read_all(&mut p, &t);
        let laser = |c: &str| ("Laser".to_string(), format!("{c} PlFx"));
        // now, and from the file after a restart
        for p in [&mut p, &mut parts_in(&t)] {
            assert_eq!((worn(p, FOX, 0), worn(p, FOX, 1), worn(p, FOX, 2)), (vec![laser("Red")], vec![laser("Blue"), ("Blaster".into(), "Desert Eagle".into())], vec![]));
            assert_eq!(p.wanted(Who::All).iter().map(|(at, l)| (*at, l.len())).collect::<Vec<_>>(), [((0, FOX), 1), ((1, FOX), 2), ((1, MARTH), 1)]);
        }
        assert!(rows(&mut p, FOX, 0)[1].looks[0].on && !rows(&mut p, FOX, 0)[0].looks[0].on);
        p.choose(0, FOX, LASER, "", true);
        p.choose(1, FOX, LASER, "nucleus-1-looks/Fx-0-71.dat", false);
        assert_eq!((worn(&mut p, FOX, 0).len(), worn(&mut p, FOX, 1).len()), (0, 1));
        assert_eq!(parts_in(&t).closet.lines().collect::<Vec<_>>(), [mix], "the wardrobe's are in the same file");
    }

    #[test]
    fn a_removed_look_is_default() {
        let t = two_posts("parts-gone");
        let mut p = parts_in(&t);
        p.choose(0, FOX, LASER, "nucleus-1-looks/Fx-0-70.dat", true);
        p.choose(0, FOX, Part::Item(1), "nucleus-2-looks/Fx-1-5.dat", true);
        read_all(&mut p, &t);
        // one mod is turned off, the other's file is gone
        t.put("enabled.txt", "nucleus-1-looks");
        std::fs::remove_file(t.0.join("nucleus-1-looks/looks/Fx-0-70.dat")).unwrap();
        let mut p = parts_in(&t);
        assert!(worn(&mut p, FOX, 0).is_empty() && rows(&mut p, FOX, 0)[0].looks[0].on && p.wanted(Who::All).is_empty());
        // turned on again, it is worn again
        t.put("enabled.txt", "nucleus-1-looks\nnucleus-2-looks");
        assert_eq!(worn(&mut parts_in(&t), FOX, 0), [("Blaster".to_string(), "Desert Eagle".to_string())]);
    }

    #[test]
    fn a_look_is_only_for_its_own_part() {
        let t = two_posts("parts-file");
        t.put(".looks/parts.json", r#"{"1 Fx 1":"nucleus-1-looks/Fx-0-70.dat","1 Fx 250":"nucleus-1-looks/Fx-0-70.dat","2 Fx 0":"nucleus-1-looks/../../x","9 Fx 0":"a","1 Zz 0":"a","1 Fx":"a","3 Fx 0":"nucleus-1-looks/Fx-0-70.dat"}"#);
        let mut p = parts_in(&t);
        assert_eq!(p.wanted(Who::All).into_iter().map(|(at, l)| (at, l.iter().map(|l| l.0).collect::<Vec<_>>())).collect::<Vec<_>>(), [((2, FOX), vec![part_looks::Part::Item(0)])]);
        assert!(worn(&mut p, FOX, 0).is_empty());
    }

    /// The other player's port must not show what someone chose for it offline.
    #[test]
    fn an_online_match_has_only_your_looks() {
        let t = two_posts("parts-online");
        let mut p = parts_in(&t);
        p.choose(0, MARTH, Part::Trail, "nucleus-1-looks/Ms-trail-70.dat", true);
        p.choose(1, MARTH, Part::Trail, "nucleus-1-looks/Ms-trail-70.dat", true);
        read_all(&mut p, &t);
        let seen = |p: &mut Parts, who| {
            while p.put != Some(who) {
                p.put(who); // another test can have a match on
            }
            [0, 1, 2].map(|port| part_looks::trail(port, MARTH as i32).is_some())
        };
        assert_eq!(seen(&mut p, Who::All), [true, true, false]);
        assert_eq!(seen(&mut p, Who::Own(0)), [true, false, false]);
        assert_eq!(seen(&mut p, Who::Own(1)), [false, true, false]);
        assert_eq!(seen(&mut p, Who::Nobody), [false; 3]);
        assert_eq!(seen(&mut p, Who::All), [true, true, false]);
        // only the second player chose: nobody's
        p.choose(0, MARTH, Part::Trail, "", true);
        read_all(&mut p, &t);
        assert_eq!(seen(&mut p, Who::Own(1)), [false; 3]);
    }

    #[test]
    fn an_effects_file_is_a_mod() {
        let t = Tmp::new("parts-bank");
        for post in [1, 2] {
            t.put(&format!("nucleus-{post}-fx/files/EfFxData.dat"), "x");
        }
        t.put("nucleus-3-fx/files/EfMsData.dat", "x");
        t.put("enabled.txt", "nucleus-1-fx");
        let mut p = parts_in(&t);
        let on = |p: &mut Parts, f| rows(p, f, 3).last().unwrap().looks.iter().map(|l| l.on).collect::<Vec<_>>();
        assert_eq!((on(&mut p, FOX), on(&mut p, 22), on(&mut p, MARTH)), (vec![false, true, false], vec![false, true, false], vec![true, false]));
        let id = |n| format!("nucleus-{n}-fx");
        assert_eq!(p.choose(0, 22, Part::Bank, &id(2), true), [(id(2), true)]);
        assert_eq!((on(&mut p, 22), p.due), (vec![false, false, true], false));
        // the folder is read before that is written
        p.found(have(&t.0, &ModSet::load(&t.0, false)), BTreeMap::new(), std::iter::once((id(2).as_str(), true)));
        assert_eq!(on(&mut p, 22), [false, false, true]);
        assert_eq!(p.choose(0, 22, Part::Bank, "", true), [(id(2), false)]);
        assert!(on(&mut p, 22)[0]);
        // and written, it is the only one that is on
        crate::nucleus::installed::set_on(&t.0, &[id(2)], true).unwrap();
        assert_eq!(on(&mut parts_in(&t), FOX), [false, false, true]);
    }
}
