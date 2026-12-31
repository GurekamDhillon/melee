//! The Toy Box: a fighter's outfits put together piece by piece in a 3D room, and the skins made of the pieces.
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
            TABLE.lines.iter().position(|l| l.post == post).filter(|_| TABLE.post_has(post, fighter, slot))
        };
        Some(Made { port, fighter, mix: Slot::ALL.map(line) }).filter(|m| m.mix != Mix::default())
    }
}

/// An outfit as Nucleus has it, with the partner's.
fn source(line: usize, fighter: usize) -> Option<SkinSource> {
    let of = |f: usize| TABLE.outfits.iter().rfind(|o| (o.line, o.fighter) == (line, f));
    let partner = costume_partner(fighter).and_then(of).map(|o| PartnerSource { nucleus_file: o.file, sha256: o.sha256 });
    of(fighter).map(|o| SkinSource { nucleus_mod: TABLE.lines[line].post, nucleus_file: o.file, sha256: o.sha256, partner })
}

/// Where a costume comes from.
pub enum Costume {
    /// A mod's file, or the disc's.
    File(String),
    /// The disc's normal one with the outfit in each slot.
    Pieces([Option<Have>; 5]),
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

/// The name of a skin that is saved: the one it has, or the next that is free.
fn name(mods: &Path, id: &str, fighter: usize) -> String {
    let of = |id: &str| install::meta(mods, id)?.get("name")?.str().map(str::to_string);
    let taken: Vec<_> = install::subdirs(mods).iter().filter(|id| id.starts_with(FOLDER)).filter_map(|id| of(id)).collect();
    let mut free = (1..).map(|n| format!("{} mix {n}", FIGHTERS[fighter].label)).filter(|n| !taken.contains(n));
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

}

