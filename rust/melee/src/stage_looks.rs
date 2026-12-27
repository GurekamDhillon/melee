//! Which look each stage gets: a shuffle bag per stage, and the match that moves it on.
//!
//! Which looks are ticked is in enabled.txt. What a stage has shown, and whether the disc's own look is ticked too, is
//! in `<mods>/.looks/stages.json`. Looks are named by their mod's folder; the disc's is "".
use crate::cosmetics_import::Json;
use crate::nucleus::{catalog::q, queue::write_atomic};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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
    std::fs::create_dir_all(mods.join(".looks"))?;
    write_atomic(&file(mods), format!("{{\n{}\n}}\n", bags.iter().map(line).collect::<Vec<_>>().join(",\n")).as_bytes())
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
}
