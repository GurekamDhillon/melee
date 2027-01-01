//! port: the wardrobe's table: which part of which outfit belongs to which slot of a fighter. The page shows it, and the builder
//! (melee `wardrobe/build.rs`) makes one costume out of several outfits by it.
//!
//! The rows of `wardrobe.txt`; its letters are the slots' first ones, K for Back:
//! - `line <key> <its Nucleus post, 0: none yet> <name>`, in the order the menu shows them
//! - `fighter <slots> <a letter for each part of the disc's costume, small: not seen at rest> <shots> <name>`, in the order of
//!   [`FIGHTERS`]; the shots are [`Fighter::shots`], each as `<from>,<x>,<y>,<z>,<half>`
//! - `fit <line> <the slots it has something for> <a letter for each new part> <disc parts that go with another slot> <its file in
//!   the post> <SHA-256>`: an outfit of the fighter above. A disc part is named for its own slot too when two pieces want it: the
//!   first slot gets it (Phoenix King's tail goes with cape and uniform, his beak's feathers with the uniform unless a mask hides it)
use super::nucleus_page::FIGHTERS;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Slot {
    Head,
    Back,
    Body,
    Legs,
    Shoes,
}

impl Slot {
    pub const ALL: [Slot; 5] = [Slot::Head, Slot::Back, Slot::Body, Slot::Legs, Slot::Shoes];

    pub fn name(self) -> &'static str {
        ["Head", "Back", "Body", "Legs", "Shoes"][self as usize]
    }

    fn of(letter: char) -> Option<Slot> {
        "HKBLS".find(letter).map(|i| Slot::ALL[i])
    }
}

pub struct Line {
    pub key: &'static str,
    pub name: &'static str,
    /// Its Nucleus post; 0: it has none yet, and is only worn where its file is.
    pub post: i64,
}

pub struct Fighter {
    pub slots: Vec<Slot>,
    /// The parts of the disc's costume: the slot, and whether it is seen at rest.
    pub parts: Vec<(Slot, bool)>,
    /// The whole figure, then each of `slots`: everything any outfit has there is in the picture.
    pub shots: Vec<Shot>,
}

/// Where a camera stands for a fighter in the first frame of its idle animation, in the model's own measures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    /// Which side of the model it stands on, in degrees: 0 in front of it, 90 on its left.
    pub from: f32,
    /// What it looks at.
    pub at: [f32; 3],
    /// Half the height it sees there.
    pub half: f32,
}

impl Shot {
    /// The place on the way to `to` at `t`, 0 to 1: slow at both ends, and the shorter way round.
    pub fn toward(self, to: Shot, t: f32) -> Shot {
        let t = t * t * (3.0 - 2.0 * t);
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let round = (to.from - self.from + 540.0).rem_euclid(360.0) - 180.0; // semantics: allow(menu drawing)
        Shot { from: self.from + round * t, at: std::array::from_fn(|i| mix(self.at[i], to.at[i])), half: mix(self.half, to.half) }
    }
}

/// One fighter's costume of one line, as one file.
pub struct Outfit {
    pub sha256: [u8; 32],
    /// The number of its file in the line's post.
    pub file: i64,
    /// Into [`Table::lines`] and [`Table::fighters`].
    pub line: usize,
    pub fighter: usize,
    /// What it has something for.
    pub slots: Vec<Slot>,
    /// The parts behind the disc's.
    pub new: Vec<Slot>,
    /// The disc's parts that go with a piece of another slot: it covers them.
    pub with: Vec<(usize, Slot)>,
}

#[derive(Default)]
pub struct Table {
    pub lines: Vec<Line>,
    pub fighters: Vec<Fighter>,
    pub outfits: Vec<Outfit>,
}

pub static TABLE: LazyLock<Table> = LazyLock::new(|| Table::parse(include_str!("wardrobe.txt")));

/// The line in each slot, by `Slot as usize`: an index into [`Table::lines`]. None: the fighter's own.
pub type Mix = [Option<usize>; 5];

/// The same as outfits.
pub type Worn<'a> = [Option<&'a Outfit>; 5];

/// Where a mix has the disc's parts from.
pub struct Claims {
    /// For each part the slot whose outfit it comes from; None: the disc.
    pub parts: Vec<Option<Slot>>,
    /// The slots another one stands in for, as a robe does for the trousers: nothing of theirs is taken.
    pub covered: Vec<Slot>,
}

impl Table {
    /// Our own file: a row that is wrong ends the unit test.
    fn parse(text: &'static str) -> Table {
        let mut table = Table::default();
        for row in text.lines() {
            table.row(row).unwrap_or_else(|| panic!("wardrobe.txt: {row}"));
        }
        table
    }

    fn row(&mut self, row: &'static str) -> Option<()> {
        let words = |n| row.splitn(n, ' ').collect::<Vec<_>>();
        let slots = |word: &str| word.chars().map(Slot::of).collect::<Option<Vec<_>>>();
        if let ["line", key, post, name] = words(4)[..] {
            self.lines.push(Line { key, name, post: post.parse().ok()? });
        } else if let ["fighter", own, parts, shots, _floor, name] = words(6)[..] {
            if name != *FIGHTERS.get(self.fighters.len())? {
                return None;
            }
            let part = |c: char| Some((Slot::of(c.to_ascii_uppercase())?, c.is_ascii_uppercase()));
            let shot = |s: &str| match s.split(',').map(|n| n.parse().ok()).collect::<Option<Vec<f32>>>()?[..] {
                // the file has the box in the picture: the side, then x, bottom, z, top and the half width
                [from, x, bottom, z, top, wide] => Some(Shot { from, at: [x, (bottom + top) * 0.5, z], half: wide.max((top - bottom) * 0.5) }),
                _ => None,
            };
            self.fighters.push(Fighter {
                slots: slots(own)?,
                parts: parts.chars().map(part).collect::<Option<_>>()?,
                shots: shots.split('/').map(shot).collect::<Option<_>>()?,
            });
        } else if let ["fit", line, own, new, with, _boxes, file, sha] = words(8)[..] {
            let parts = self.fighters.last()?.parts.len();
            let with = with.split(',').filter(|w| *w != "-").map(|w| {
                let (part, slot) = w.split_at(w.len() - 1);
                Some((part.parse().ok().filter(|p| *p < parts)?, Slot::of(slot.chars().next()?)?))
            });
            let sha = (0..sha.len()).step_by(2).map(|i| u8::from_str_radix(sha.get(i..i + 2)?, 16).ok());
            self.outfits.push(Outfit {
                sha256: sha.collect::<Option<Vec<_>>>()?.try_into().ok()?,
                file: file.parse().ok()?,
                line: self.lines.iter().position(|l| l.key == line)?,
                fighter: self.fighters.len() - 1,
                slots: slots(own)?,
                new: slots(new.trim_matches('-'))?,
                with: with.collect::<Option<_>>()?,
            });
        } else {
            return None;
        }
        Some(())
    }

    /// The camera's place for a slot of the fighter; None: a fighter the table has nothing for.
    pub fn shot(&self, fighter: usize, _mix: &Mix, slot: Option<Slot>) -> Option<Shot> {
        self.fighters.get(fighter).map(|f| f.shot(slot))
    }

    pub fn by_sha(&self, sha: &[u8; 32]) -> Option<&Outfit> {
        self.outfits.iter().find(|o| o.sha256 == *sha)
    }

    /// A Nucleus post has something for this slot of the fighter.
    pub fn post_has(&self, post: i64, fighter: usize, slot: Slot) -> bool {
        self.outfits.iter().any(|o| (self.lines[o.line].post, o.fighter) == (post, fighter) && o.slots.contains(&slot))
    }
}

impl Fighter {
    /// None: the whole figure.
    pub fn shot(&self, slot: Option<Slot>) -> Shot {
        self.shots[slot.and_then(|s| self.slots.iter().position(|o| *o == s)).map_or(0, |i| i + 1)]
    }

    pub fn claims(&self, worn: &Worn) -> Claims {
        let mut parts = vec![None; self.parts.len()];
        for slot in Slot::ALL {
            for &(part, _) in worn[slot as usize].iter().flat_map(|o| &o.with).filter(|w| w.1 == slot) {
                parts[part].get_or_insert(slot);
            }
        }
        let own = |slot| (0..self.parts.len()).filter(move |&p| self.parts[p].0 == slot);
        let stands_in = |slot| own(slot).count() > 0 && own(slot).all(|p| parts[p].is_some_and(|by| by != slot));
        let covered: Vec<_> = Slot::ALL.into_iter().filter(|&s| stands_in(s)).collect();
        for (p, &(slot, _)) in self.parts.iter().enumerate() {
            let elsewhere = |o: &&Outfit| o.with.iter().any(|w| w.0 == p);
            if parts[p].is_none() && !covered.contains(&slot) && worn[slot as usize].is_some_and(|o| !elsewhere(&o)) {
                parts[p] = Some(slot);
            }
        }
        Claims { parts, covered }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Slot::*;

    #[test]
    fn a_hidden_part_goes_with_the_piece_that_covers_it() {
        // a's robe stands in for both legs, b has trousers and boots
        let t = Table::parse(concat!(
            "line a 0 Alpha\nline b 0 Beta\nfighter HBLS HhBLLS 0,0,0,0,2,1 0.8 Mario\n",
            "fit a HBS HB 3B,4B - 1 0101010101010101010101010101010101010101010101010101010101010101\n",
            "fit b LS LS - - 2 0202020202020202020202020202020202020202020202020202020202020202\n",
        ));
        // the line worn in each slot, "-" the fighter's own; then whose the six parts are
        for (worn, parts, covered) in [
            ("--abb", [None, None, Some(Body), Some(Body), Some(Body), Some(Shoes)], vec![Legs]),
            ("--a--", [None, None, Some(Body), Some(Body), Some(Body), None], vec![Legs]),
            ("---b-", [None, None, None, Some(Legs), Some(Legs), None], vec![]),
            // a has no legs of its own to give: they only go with the robe
            ("---a-", [None; 6], vec![]),
            ("a-aaa", [Some(Head), Some(Head), Some(Body), Some(Body), Some(Body), Some(Shoes)], vec![Legs]),
        ] {
            let on = |i: usize| t.outfits.iter().find(|o| worn[i..].starts_with(t.lines[o.line].key));
            let claims = t.fighters[0].claims(&std::array::from_fn(on));
            assert_eq!((claims.parts, claims.covered), (parts.to_vec(), covered), "{worn}");
        }
    }

    #[test]
    fn the_camera_turns_the_shorter_way() {
        let shot = |from, half| Shot { from, at: [0.0; 3], half };
        let on = |from, to, t| shot(from, 10.0).toward(shot(to, 20.0), t);
        assert_eq!((on(350.0, 30.0, 0.0), on(350.0, 30.0, 0.5), on(350.0, 30.0, 1.0)), (shot(350.0, 10.0), shot(370.0, 15.0), shot(390.0, 20.0)));
        assert_eq!((on(30.0, 350.0, 1.0).from, on(390.0, 40.0, 1.0).from), (-10.0, 400.0));
    }

    #[test]
    fn every_fighter_has_a_wardrobe() {
        assert_eq!(TABLE.fighters.len(), FIGHTERS.len());
        for (i, f) in TABLE.fighters.iter().enumerate() {
            let outfits = || TABLE.outfits.iter().filter(|o| o.fighter == i);
            assert!(f.parts.iter().all(|p| f.slots.contains(&p.0)), "{}", FIGHTERS[i]);
            assert_eq!(f.shots.len(), 1 + f.slots.len(), "{}", FIGHTERS[i]);
            let [whole, head, shoes] = [None, Some(Head), Some(Shoes)].map(|s| f.shot(s));
            assert!(shoes == whole || (shoes.half < whole.half && shoes.at[1] < head.at[1]), "{}", FIGHTERS[i]);
            assert!(f.slots.iter().all(|s| outfits().filter(|o| o.slots.contains(s)).count() > 1), "{}", FIGHTERS[i]);
            for o in outfits() {
                let name = (FIGHTERS[i], TABLE.lines[o.line].name);
                assert!(o.slots.iter().all(|s| f.slots.contains(s)), "{name:?}");
                assert!(o.new.iter().all(|s| o.slots.contains(s)), "{name:?}");
                for &(part, slot) in &o.with {
                    let contested = outfits().any(|other| other.with.iter().any(|&(p, s)| p == part && s != slot));
                    assert!(o.slots.contains(&slot) && (f.parts[part].0 != slot || contested), "{name:?}");
                }
                assert!(std::ptr::eq(TABLE.by_sha(&o.sha256).unwrap(), o), "{name:?}: twice");
            }
        }
    }
}
