//! Nucleus's loose mods that need no restart: a stage's looks (stage_looks.rs), songs, the fighters' effect banks, menu
//! files and the looks of a fighter's parts (nucleus/parts.rs). They are never mounted. Hand-made mods, zips and mods with
//! a file the game keeps from its boot on are.
use crate::nucleus::{catalog::has_ext, install::list_files};
use melee_data::modreg::{Mod, ModSet};
use melee_engine::{swaps, swaps::ModFile};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Stage,
    Song,
    Bank,
    Menu,
    /// Looks of a fighter's parts, by `parts::file_name`. They replace no file of the disc's.
    Part,
    /// Nothing but forms of stages, for the pages of the stage select (stage_forms.rs).
    Form,
}

/// Reads one of the disc's own files.
pub type Disc<'a> = &'a mut dyn FnMut(&str) -> Option<Vec<u8>>;

/// How large a file may be, by its name and the size of the disc's. The preload heap, for one stage and four fighters'
/// banks and skins, has 16 MiB more than the console's. Pokemon Stadium reads its other shapes into a buffer of fixed
/// size in the match (`grStadium_801D511C`).
pub fn limit(name: &str, retail: usize) -> usize {
    match name.to_ascii_lowercase().as_bytes() {
        [b'g', b'r', b'p', b's', b'1'..=b'4', b'.', ..] => 0x5_0000,
        [b'e', b'f', ..] => retail + (1 << 20),
        _ => retail + (4 << 20),
    }
}

/// What a folder that was installed from Nucleus as loose files holds of its post: "audio" for "nucleus-7-audio", and for the
/// second version of the same files, "nucleus-7-audio-2".
pub fn group(id: &str) -> Option<&str> {
    let (post, group) = id.strip_prefix("nucleus-")?.split_once('-')?;
    let first = group.rsplit_once('-').filter(|(_, version)| version.parse::<u32>().is_ok()).map_or(group, |g| g.0);
    post.parse::<u32>().is_ok().then_some(first)
}

/// The post a folder is from, 0 for any other.
pub fn post(id: &str) -> i64 {
    group(id).and_then(|_| id.split('-').nth(1)?.parse().ok()).unwrap_or(0)
}

pub fn is_look(id: &str) -> bool {
    group(id).is_some_and(|g| g.starts_with("stage-"))
}

/// None: it mounts at boot.
pub fn kind(m: &Mod) -> Option<Kind> {
    let id = m.id_str();
    let Some(group) = group(&id) else { return only_forms(m).then_some(Kind::Form) };
    let kind = match group {
        g if g.starts_with("stage-") => return (m.skin_mask != 0).then_some(Kind::Stage),
        "looks" => return Some(Kind::Part),
        "audio" => Kind::Song,
        "fx" => Kind::Bank,
        "menu" => Kind::Menu,
        _ => return None,
    };
    // the sound banks have rooms of fixed size, and the others stay in a heap that outlives the scenes
    let kept = |f: &str| has_ext(f, ".ssm") || ["EfCoData.", "EfMnData.", "IfAll."].iter().any(|k| f.starts_with(k));
    (!files(m).iter().any(|(n, _)| kept(n))).then_some(kind)
}

/// Where a mod has its forms of stages. What starts with a dot is not mounted and is not part of a player's identity.
pub const FORMS: &str = ".forms";

fn only_forms(m: &Mod) -> bool {
    m.payload_is_mod_dir && m.anim_overrides.is_empty() && m.script_overrides.is_empty() && m.payload.join(FORMS).is_dir() && files(m).iter().all(|(n, _)| n.starts_with('.'))
}

/// It brings scripts or animations of its own, which play differently.
pub fn scripted(mods: &Path, m: &Mod) -> bool {
    !m.anim_overrides.is_empty() || !m.script_overrides.is_empty() || mods.join(m.id_str()).join("geno.json").exists()
}

/// A menu mod that never shows: Slippi's own menu files answer first.
pub fn hidden(m: &Mod) -> bool {
    kind(m) == Some(Kind::Menu) && files(m).iter().all(|(n, _)| crate::slippi_menus::owns(n))
}
pub const HIDDEN: &str = "Slippi's menus go before it.";

/// When one that is turned on shows, for the player.
pub fn when(k: Kind) -> &'static str {
    match k {
        Kind::Stage => melee_modes::tu::looks::NEXT_MATCH,
        Kind::Song => "On from the next song.",
        Kind::Bank => "On from the next match, offline only.",
        Kind::Menu => "On the next time that screen opens.",
        Kind::Part => "Choose it on the character select.",
        Kind::Form => "On the stage select: L and R turn the page.",
    }
}

/// A mod's files: disc paths and where they are.
pub fn files(m: &Mod) -> Vec<(String, PathBuf)> {
    let mut names = Vec::new();
    list_files(&m.payload, "", 0, &mut names);
    names.retain(|n| n != "mod.json");
    names.into_iter().map(|n| (n.clone(), m.payload.join(n))).collect()
}

/// A file as the table takes it. A worker's.
pub fn read(id: &str, name: &str, path: &Path, max: usize) -> Result<ModFile, String> {
    let bytes = melee_core::inlimits::read_capped(path, max).map_err(|_| format!("{name} is gone or too big"))?;
    // the game would stop at a file that its load refuses
    melee_engine::archive::check_loadable(&bytes, &[]).map_err(|e| format!("{name} {e}"))?;
    Ok(ModFile { mod_id: id.into(), sha256: melee_data::sysfiles::sha256(&bytes), bytes: bytes.into() })
}

/// The mods of one kind that are on, the last one first: it wins a file.
pub fn on(set: &ModSet, k: Kind) -> impl Iterator<Item = &Mod> {
    set.order.iter().rev().map(|&i| &set.mods[i]).filter(move |m| kind(m) == Some(k))
}

/// Their files, read. A mod with a file that cannot be used is left out whole.
pub fn read_all(set: &ModSet, k: Kind, disc: Disc) -> Vec<(String, ModFile)> {
    let mut all: Vec<(String, ModFile)> = Vec::new();
    for m in on(set, k) {
        let one = files(m).into_iter().map(|(n, p)| {
            let retail = disc(&n).ok_or_else(|| format!("the disc has no {n}"))?;
            read(&m.id_str(), &n, &p, limit(&n, retail.len())).map(|f| (n, f))
        });
        match one.collect::<Result<Vec<_>, String>>() {
            Ok(mut files) => {
                files.retain(|(n, _)| !all.iter().any(|(o, _)| o.eq_ignore_ascii_case(n)));
                all.extend(files);
            }
            Err(e) => eprintln!("mods: {} is left out: {e}", m.id_str()),
        }
    }
    all
}

/// Put `new` in the table, in place of what `old` names. `at_load`: see [`swaps::set`].
pub fn put(old: &mut Vec<String>, new: Vec<(String, ModFile)>, at_load: bool) -> Result<(), &'static str> {
    if at_load { melee_engine::skins_host::no_session() } else { melee_engine::skins_host::between_matches() }?;
    let names = new.iter().map(|f| f.0.clone()).collect();
    let rows = std::mem::replace(old, names).into_iter().map(|n| (n, None)).chain(new.into_iter().map(|(n, f)| (n, Some(f))));
    for (name, file) in rows {
        swaps::set(&name, file, at_load)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nucleus::installed::tests::Tmp;

    #[test]
    fn a_mod_with_a_resident_file_waits_for_launch() {
        let t = Tmp::new("live-kinds");
        t.put("nucleus-1-audio/files/audio/hyaku.hps", "x");
        t.put("nucleus-2-audio/files/audio/us/fox.ssm", "x");
        t.put("nucleus-3-fx/files/EfFxData.dat", "x");
        t.put("nucleus-4-fx/files/EfFxData.dat", "x");
        t.put("nucleus-4-fx/files/EfCoData.dat", "x");
        t.put("nucleus-5-menu/files/MnSlChr.usd", "x");
        t.put("nucleus-6-menu/files/IfAll.usd", "x");
        t.put("nucleus-x-menu/files/MnSlChr.usd", "x");
        t.put("song/files/audio/hyaku.hps", "x");
        for (id, more) in [("town", ".ours"), ("town-and-more", "GrNBa.dat"), ("town-geno", "geno.json")] {
            t.put(&format!("{id}/.forms/Mc.dat"), "x");
            t.put(&format!("{id}/{more}"), "{}");
        }
        let set = ModSet::load(&t.0, false);
        let kinds: Vec<_> = set.mods.iter().map(kind).collect();
        assert_eq!(kinds, [Some(Kind::Song), None, Some(Kind::Bank), None, Some(Kind::Menu), None, None, None, Some(Kind::Form), None, None]);
        let m = crate::mods::Mods::open(&t.0, None).unwrap();
        assert!(m.lookup("EfCoData.dat").is_some() && m.lookup("MnSlChr.usd").is_some_and(|p| p.starts_with(t.0.join("nucleus-x-menu"))));
        assert!(!m.active.iter().any(|a| a.id == "nucleus-1-audio"));
    }

    #[test]
    fn the_last_mod_wins_a_file_and_a_bad_one_is_left_out() {
        let t = Tmp::new("live-read");
        let file = |n| {
            let mut b = melee_runtime::dat::DatBuilder::new();
            b.alloc(n, 4);
            b.finish()
        };
        // the last two: too big, and one that the engine refuses
        let cut = melee_engine::dat_regress::cases().into_iter().find(|c| c.name.starts_with("map_texg slot")).unwrap().file;
        for (post, file) in [(1, file(8)), (2, file(16)), (3, file(1 << 20)), (4, cut)] {
            t.put(&format!("nucleus-{post}-fx/mod.json"), "{}");
            t.put(&format!("nucleus-{post}-fx/files/x"), "");
            std::fs::remove_file(t.0.join(format!("nucleus-{post}-fx/files/x"))).unwrap();
            std::fs::write(t.0.join(format!("nucleus-{post}-fx/files/EfFxData.dat")), file).unwrap();
        }
        let read = || read_all(&ModSet::load(&t.0, false), Kind::Bank, &mut |_| Some(vec![0; 8])).into_iter().map(|f| f.1.mod_id).collect::<Vec<_>>();
        assert_eq!(read(), ["nucleus-2-fx"]);
        t.put("enabled.txt", "nucleus-1-fx");
        assert_eq!(read(), ["nucleus-1-fx"]);
    }
}
