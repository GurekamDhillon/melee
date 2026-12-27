//! Installing a downloaded Nucleus post (ports of gw_nucleus_install.h, gw_nucleus_loose.h and gw_nucleus_bundle.h).
//! Pure file work over what the worker downloaded; no network, no game state. Where each kind goes:
//!
//! * COSTUME: an additive skins_host skin per file (skins everywhere, plan Task 5): `mods/skins-nucleus-<sha16>/`
//!   through `skin_store::write_mod`, its identity the post id, the file id and the SHA-256 of the bytes; the fighter
//!   and colour typed by CONTENT (the archive's `Ply<Fighter>5K<Colour>_Share_joint`), as the C installer does. Ice
//!   Climbers and Zelda take their Nana / Sheik file from the same post as one unit. The Cosmetics catalog is no
//!   longer written (what is in it stays).
//! * STAGE SKIN / EFFECT / MENU / AUDIO (loose overrides): `mods/nucleus-<post>-<group>/{mod.json, files/<disc path>}`,
//!   each file identified by its CONTENT against the game's own copy (a stage by its `outline`, the others
//!   by HSD public symbols: >= 55% alike, no structural symbol missing), written through a `.staging-*` folder swapped
//!   in whole; other mods replacing the same file are recorded in `conflicts` and turned off (the newest install wins);
//!   enabled for the next boot. The same layout and mod.json as the C, which `melee_data::modreg`'s overlay mounts.
//! * FIGHTER FILE: only its looks (parts.rs), `mods/nucleus-<post>-looks/{mod.json, looks/<Pl>-<slot>-<file>.dat}`. The
//!   file itself is never written there, and nothing in the folder has the name of a disc file.
//! * GD MOD ZIP (a post whose archive carries `mods/<id>/mod.json`): each folder to `mods/<id>/` (never the exe, never
//!   .exe/.py/.sha256/.zip, never a path outside the folder), a `.nucleus-bundle` marker so only this post's own
//!   earlier copy is ever replaced (the player's own folder of the same name is kept).
//! * Custom stages and MexManager fighter zips need the m-ex runtime (parity.md: not ported): refused with a reason.
use super::installed::{keep, pending, turned_off};
use super::catalog::{self, has_ext, basename, stage_name, q, FIGHTERS, FC_AUDIO, FC_EFFECT, FC_FIGHTER, FC_MENU, FC_STAGE};
use super::parts;
use crate::live_mods::{self, is_look, Kind};
use crate::stage_check::outline;
use melee_modes::tu::nucleus_page::{drawable, fit, usable};
use std::path::Path;

/// The game's own files, read off the game thread (the worker's own disc handle).
pub struct Env<'a> {
    pub reference: &'a mut dyn FnMut(&str) -> Option<Vec<u8>>,
    pub gate: Gate<'a>,
}

/// Asked before a mod's folder is written and again before it is put in place: may this one change now?
pub type Gate<'a> = &'a dyn Fn(&str) -> Result<(), String>;

pub struct Post<'a> {
    pub id: i64,
    pub title: &'a str,
    pub author: &'a str,
    pub page: &'a str,
    pub updated: &'a str,
    pub installed_at: String,
    /// Every file of it that can be installed was downloaded.
    pub whole: bool,
}

/// What an install did.
#[derive(Debug, Default)]
pub struct Done {
    /// The panel's sentence.
    pub msg: String,
    /// For the page: something to know about it, or "".
    pub note: String,
    /// How many of the post's parts went in, and how many did not.
    pub good: usize,
    pub bad: usize,
}

/// For the player: a file that could not be written.
pub const DISK_FULL: &str = "The disk is full.";
pub const NO_WRITE: &str = "The mods folder can't be written.";
pub fn io_reason(e: &std::io::Error) -> &'static str {
    if e.kind() == std::io::ErrorKind::StorageFull { DISK_FULL } else { NO_WRITE }
}

fn be32(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map_or(0, |s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

/// The public + external symbol names of an HSD archive (`nc_dat_symbols`).
pub fn dat_symbols(raw: &[u8]) -> Result<Vec<String>, String> {
    if raw.len() < 0x20 {
        return Err("too small to be a DAT".into());
    }
    let (fsize, dsize, nreloc, npub, next) = (be32(raw, 0) as usize, be32(raw, 4) as u64, be32(raw, 8) as u64, be32(raw, 12) as u64, be32(raw, 16) as u64);
    if fsize < 0x20 || fsize > raw.len() || npub > 8192 || next > 8192 || nreloc > 4_000_000 {
        return Err("not an HSD archive".into());
    }
    let o_pub = 0x20 + dsize + nreloc * 4;
    let o_sym = o_pub + (npub + next) * 8;
    if o_sym > fsize as u64 {
        return Err("archive tables run past the end".into());
    }
    let mut v = Vec::new();
    for i in 0..(npub + next) {
        let at = (o_sym + be32(raw, (o_pub + i * 8 + 4) as usize) as u64) as usize;
        if at >= fsize {
            continue;
        }
        let s = &raw[at..fsize];
        let Some(e) = s.iter().take(199).position(|&c| c == 0) else { continue };
        v.push(String::from_utf8_lossy(&s[..e]).into_owned());
    }
    Ok(v)
}

fn is_tex(s: &str) -> bool {
    s.ends_with("_image") || s.ends_with("_tlut") || s.ends_with("_tlut_desc") || s.ends_with("_image_desc")
}

/// |common| * 100 / |either|, and how many of the reference's non-texture names the candidate lacks.
fn similarity(cand: &[String], reference: &[String]) -> (u32, u32) {
    let cs: std::collections::HashSet<&str> = cand.iter().map(|s| s.as_str()).collect();
    let (mut common, mut miss) = (0u32, 0u32);
    for r in reference {
        if cs.contains(r.as_str()) {
            common += 1;
        } else if !is_tex(r) {
            miss += 1;
        }
    }
    let uni = cand.len() as u32 + reference.len() as u32 - common;
    (if uni > 0 { common * 100 / uni } else { 0 }, miss)
}

/// (fighter index, colour code) from a costume archive's `Ply<Token>5K<Colour>_Share_joint` (`nc_dat_costume`).
pub fn dat_costume(raw: &[u8]) -> Result<(usize, String, String), String> {
    let syms = dat_symbols(raw)?;
    for s in &syms {
        let Some(mid) = s.strip_prefix("Ply").and_then(|m| m.strip_suffix("_Share_joint")) else { continue };
        if s.len() < 20 {
            continue;
        }
        let Some(k) = mid.get(1..).and_then(|t| t.find("5K")).map(|k| k + 1) else { continue };
        let (tok, col) = (&mid[..k], &mid[k + 2..]);
        if let Some(f) = catalog::fighter_by_token(tok) {
            return Ok((f, tok.to_string(), col.to_string()));
        }
        return Err(format!("a {tok} costume (not a retail fighter)"));
    }
    Err("no costume symbol (Ply<Fighter>5K<Colour>_Share_joint) in it".into())
}

// ---------------------------------------------------------------- folders, enabled.txt

fn lock_file(mods: &Path) -> Option<std::fs::File> {
    if !crate::data_home::may_write(mods) {
        return None;
    }
    std::fs::create_dir_all(mods).ok()?;
    std::fs::File::options().create(true).truncate(false).write(true).open(mods.join(".write-lock")).ok()
}

/// Held while the mods folder is changed: one installer at a time, over all threads and all running games. The system
/// lets go of it when a game closes. Not to be taken twice. None: the folder cannot be written, which the change itself
/// then reports.
pub fn lock(mods: &Path) -> Option<std::fs::File> {
    lock_file(mods).filter(|f| f.lock().is_ok())
}

/// [`lock`] for the game thread, which does not wait. None: busy.
pub fn try_lock(mods: &Path) -> Option<std::fs::File> {
    lock_file(mods).filter(|f| f.try_lock().is_ok())
}

pub fn rmtree(p: &Path) {
    let _ = std::fs::remove_dir_all(p);
}

/// Move a finished staging folder over `to` in one rename (the old copy aside first, put back on failure).
fn swap_dir(from: &Path, to: &Path) -> bool {
    let had = to.is_dir();
    let old = to.with_file_name(format!(".staging-old-{}", to.file_name().unwrap_or_default().to_string_lossy()));
    if had {
        rmtree(&old);
        if std::fs::rename(to, &old).is_err() {
            return false;
        }
    }
    let mut put = std::fs::rename(from, to);
    if put.is_err() {
        // a virus scanner may still have the new files open: one more try
        std::thread::sleep(std::time::Duration::from_millis(700));
        put = std::fs::rename(from, to);
    }
    if put.is_err() {
        if had {
            let _ = std::fs::rename(&old, to);
        }
        return false;
    }
    if had {
        rmtree(&old);
    }
    true
}

/// The files of a mod's folder, by their path in it.
pub type Files<'a> = Vec<(String, std::borrow::Cow<'a, [u8]>)>;

/// Write a mod's folder whole: into `.staging-new-<id>`, then over the old one in one rename. A folder that has just these
/// files already is left alone. The caller holds [`lock`].
pub fn put_dir(mods: &Path, id: &str, files: &Files, gate: Gate) -> Result<(), String> {
    if !crate::data_home::may_write(mods) {
        return Err(crate::data_home::READS_ONLY.into());
    }
    let (dir, stage) = (mods.join(id), mods.join(format!(".staging-new-{id}")));
    let mut have = Vec::new();
    list_files(&dir, "", 0, &mut have);
    if have.len() <= files.len() && files.iter().all(|(n, b)| std::fs::read(dir.join(n)).is_ok_and(|have| have == **b)) {
        return Ok(());
    }
    gate(id)?;
    if !dir.exists() {
        room(mods)?;
    }
    rmtree(&stage);
    let r = files
        .iter()
        .try_for_each(|(n, b)| {
            let p = stage.join(n);
            p.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&p, b)).map_err(|e| {
                eprintln!("mods: {}: {e}", p.display());
                io_reason(&e).to_string()
            })
        })
        .and_then(|_| gate(id))
        .and_then(|_| if swap_dir(&stage, &dir) { Ok(()) } else { Err(if dir.is_dir() { "The old copy is in use. Restart the game first." } else { NO_WRITE }.into()) });
    if r.is_err() {
        rmtree(&stage);
    }
    r
}

/// Err: the folder has as many mods as the game takes. One that is being removed leaves at the next launch.
pub fn room(mods: &Path) -> Result<(), String> {
    if subdirs(mods).len() < melee_data::modreg::MODS_MAX {
        return Ok(());
    }
    Err(format!("The game takes {} mods. {}", melee_data::modreg::MODS_MAX, if pending(mods).is_empty() { "Remove one first." } else { "Restart to finish removing." }))
}

/// The mod folders (no dot folders, not `_incoming`).
pub fn subdirs(mods: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(mods)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with('.') && n.len() <= 63 && !n.eq_ignore_ascii_case("_incoming"))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// enabled.txt. None: there is none, and every mod is on. Any other trouble reading it is an error.
fn enabled_text(mods: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(mods.join("enabled.txt")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        r => r.map(Some),
    }
}

fn line_id(line: &str) -> &str {
    std::str::from_utf8(melee_data::modreg::enabled_id(line.as_bytes())).unwrap_or("")
}

pub fn has(ids: &[String], id: &str) -> bool {
    ids.iter().any(|x| x.eq_ignore_ascii_case(id))
}

/// Whether the mod is in the next-boot set.
pub fn enabled_query(mods: &Path, id: &str) -> std::io::Result<bool> {
    Ok(enabled_text(mods)?.is_none_or(|t| t.lines().any(|l| line_id(l).eq_ignore_ascii_case(id))))
}

/// Mods on and off in enabled.txt, whose comments stay. With no enabled.txt everything is on: only turning one off
/// writes it, with every other folder (`nc_enabled_edit` / `nc_enabled_materialize`). On also takes back a pending
/// removal. The caller holds [`lock`].
pub fn enabled_edit(mods: &Path, on: &[String], off: &[String]) -> std::io::Result<()> {
    let old = enabled_text(mods)?;
    on.iter().try_for_each(|id| keep(mods, id).map(|_| ()))?;
    let old = match old {
        None if off.is_empty() => {
            crate::stage_looks::changed(mods);
            return Ok(());
        }
        t => t.unwrap_or_else(|| subdirs(mods).iter().filter(|n| !n.eq_ignore_ascii_case("targettest")).map(|n| format!("{n}\n")).collect()),
    };
    // a comment outlives the mod it stood behind
    let mut lines: Vec<&str> = old.lines().map(|l| if has(off, line_id(l)) { l.find('#').map_or("", |h| &l[h..]) } else { l }).filter(|l| !l.is_empty()).collect();
    lines.extend(on.iter().map(String::as_str).filter(|id| !old.lines().any(|l| line_id(l).eq_ignore_ascii_case(id))));
    super::queue::write_atomic(&mods.join("enabled.txt"), (lines.join("\n") + "\n").as_bytes())?;
    crate::stage_looks::changed(mods);
    Ok(())
}

/// Turn a mod on; the others that replace the same files (`over`, from [`conflicts`]) go off: the newest wins. Returns
/// the names of those. The caller holds [`lock`].
pub fn turn_on(mods: &Path, id: &str, over: Vec<String>) -> std::io::Result<Vec<String>> {
    let mut off = Vec::new();
    for o in over {
        if enabled_query(mods, &o)? {
            off.push(o);
        }
    }
    enabled_edit(mods, &[id.to_string()], &off)?;
    Ok(off.into_iter().map(|o| meta(mods, &o).and_then(|j| Some(j.get("name")?.str()?.to_string())).unwrap_or(o)).collect())
}

/// The mods that cannot be on with an installed one.
pub fn conflicts(mods: &Path, id: &str) -> Vec<String> {
    if is_look(id) {
        return Vec::new();
    }
    let (targets, own) = replaces(mods, id);
    let theirs = find_conflicts(mods, id, &targets);
    subdirs(mods).into_iter().filter(|n| !is_look(n) && has(&own, n) || has(&theirs, n)).collect()
}

pub(crate) fn list_files(dir: &Path, pre: &str, depth: usize, out: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = format!("{pre}{}", e.file_name().to_string_lossy());
        match e.path().is_dir() {
            true if depth < 8 => list_files(&e.path(), &format!("{name}/"), depth + 1, out),
            // a folder further down stands for its files: the game mounts them
            true => out.push(name + "/"),
            false => out.push(name),
        }
    }
}

/// A mod's mod.json.
pub fn meta(mods: &Path, id: &str) -> Option<crate::cosmetics_import::Json> {
    crate::cosmetics_import::Json::parse(&melee_core::inlimits::read_json_file(&mods.join(id).join("mod.json")).ok()?).ok()
}

/// The files a mod replaces, those in its folder and those its mod.json names, and the mods it says it conflicts with.
fn replaces(mods: &Path, id: &str) -> (Vec<String>, Vec<String>) {
    let mut files = Vec::new();
    list_files(&mods.join(id).join("files"), "", 0, &mut files);
    let Some(j) = meta(mods, id) else { return (files, vec![]) };
    let arr = |v: Option<&crate::cosmetics_import::Json>| -> Vec<String> {
        match v {
            Some(crate::cosmetics_import::Json::Arr(a)) => a.iter().filter_map(|s| s.str().map(|s| s.to_string())).collect(),
            _ => vec![],
        }
    };
    let nu = j.get("nucleus").or_else(|| j.get("local"));
    files.extend(arr(nu.and_then(|n| n.get("targets"))));
    (files, arr(j.get("conflicts")))
}

/// Other mod folders that replace any of `targets`, whatever the capitals, or that list `id` as a conflict. Never a
/// stage's look: those take turns, and go before what is mounted.
fn find_conflicts(mods: &Path, id: &str, targets: &[String]) -> Vec<String> {
    subdirs(mods)
        .into_iter()
        .filter(|n| !n.eq_ignore_ascii_case(id) && !is_look(n))
        .filter(|n| {
            let (theirs, conf) = replaces(mods, n);
            targets.iter().any(|t| has(&theirs, t)) || has(&conf, id)
        })
        .collect()
}

fn fnv64(b: &[u8]) -> u64 {
    b.iter().fold(1469598103934665603u64, |h, &c| (h ^ c as u64).wrapping_mul(1099511628211))
}

// ---------------------------------------------------------------- costumes

pub struct CostumeIn {
    pub file_id: i64,
    pub filename: String,
    pub color: String,
    pub data: Vec<u8>,
    pub csp: Option<Vec<u8>>,
    pub stock: Option<Vec<u8>>,
}

/// The skin name (`nc_costume_name`): the post title, plus the colour when the post has several costumes.
fn costume_name(title: &str, colour: &str, several: bool) -> String {
    let t = if several && !colour.is_empty() { format!("{title} {colour}") } else { title.to_string() };
    let s: String = t.chars().filter(|c| (' '..'\x7f').contains(c)).take(23).collect();
    let s = s.trim_end().to_string();
    if s.is_empty() { "Nucleus".into() } else { s }
}

/// A costume file name's stem for pairing a main file with its partner: the base name without its extensions and
/// without a leading costume code (`PlPpOr`, `PlNnAq`), lowercased, separators trimmed. "PlPpOr Jessie.dat" and
/// "PlNnAq Jessie.dat" both give "jessie".
pub(crate) fn name_stem(filename: &str) -> String {
    let mut b = basename(filename).to_ascii_lowercase();
    while let Some((head, ext)) = b.rsplit_once('.') {
        if ["dat", "usd", "zip", "7z"].contains(&ext) {
            b = head.to_string();
        } else {
            break;
        }
    }
    let by = b.as_bytes();
    if by.len() >= 6 && by.starts_with(b"pl") && by[2..6].iter().all(|c| c.is_ascii_alphabetic()) && by.get(6).is_none_or(|c| !c.is_ascii_alphanumeric()) {
        b = b[6..].to_string();
    }
    b.trim_matches(|c: char| c == ' ' || c == '_' || c == '-' || c == '.').to_string()
}

/// A post's costume files -> additive skins_host skins (skins everywhere, plan Task 5): each one
/// `<mods>/skins-nucleus-<sha16>/` through skin_store::write_mod, its `source` the post id, the file id and the SHA-256
/// of its bytes, enabled, and queued for the registry (it joins at the next between-matches point on the game thread).
/// The Cosmetics catalog is no longer written (its existing entries stay; it stays the "how I see everyone" system).
/// Ice Climbers and Zelda are one unit with their partner file from the same post (Nana / Sheik of the same colour
/// slot): a Popo or Zelda file without one, and a Nana or Sheik file alone, install nothing (the desktop's partner
/// contract). The post's portrait and stock icon (`csp`, `stock`: the media host's PNGs) are carried into the skin as
/// `.gxtex` files (skin_store::write_mod); a file without them, or one whose picture cannot be converted, shows the
/// default art.
pub fn install_costumes(mods: &Path, post: &Post, files: Vec<CostumeIn>, gate: Gate, log: &mut dyn FnMut(String)) -> Result<Done, String> {
    use melee_engine::skins_host::{PartnerSource, SkinMod, SkinSource};
    let several = files.len() > 1;
    let (mut first_err, given) = (String::new(), files.len());
    let mut used = 0; // files that went into a skin
    let fail = |first_err: &mut String, f: &CostumeIn, e: String, log: &mut dyn FnMut(String)| {
        log(format!("install {}: file {} ({}): {e}", post.id, f.file_id, f.filename));
        if first_err.is_empty() {
            *first_err = e;
        }
    };
    // type every file by its content: (file, fighter, colour index)
    let mut typed: Vec<(CostumeIn, usize, usize)> = Vec::new();
    for f in files {
        let read = dat_costume(&f.data).map_err(|e| {
            log(format!("install {}: file {}: {e}", post.id, f.file_id));
            "This file is not a skin the game can load.".to_string()
        });
        let t = read.and_then(|(fighter, tok, col)| {
            let col = if col.is_empty() { "Nr".to_string() } else { col };
            catalog::colour_index(fighter, &col).map(|c| (fighter, c)).ok_or_else(|| format!("{tok} colour {col} is not a retail costume slot."))
        });
        match t {
            Ok((fighter, c)) => typed.push((f, fighter, c)),
            Err(e) => fail(&mut first_err, &f, e, log),
        }
    }
    let is_partner = |fi: usize| fi == 11 || fi == 7;
    let (partners, mains): (Vec<_>, Vec<_>) = typed.into_iter().partition(|t| is_partner(t.1));
    let mut partners: Vec<Option<(CostumeIn, usize, usize)>> = partners.into_iter().map(Some).collect();
    let mut mains_per_slot: std::collections::HashMap<(usize, usize), usize> = std::collections::HashMap::new();
    for m in &mains {
        *mains_per_slot.entry((m.1, m.2)).or_default() += 1;
    }
    let mut done = Vec::new();
    for (f, fighter, colour) in mains {
        if !FIGHTERS[fighter].installable {
            fail(&mut first_err, &f, format!("{} costumes come with another fighter (not yet).", FIGHTERS[fighter].label), log);
            continue;
        }
        let partner = match catalog::costume_partner(fighter) {
            None => None,
            Some(pf) => {
                // no guessing: with one main and one partner file for this colour slot they pair; with more of either,
                // only a partner whose file-name stem equals this file's pairs (exactly one), else nothing installs
                let slot_mains = mains_per_slot.get(&(fighter, colour)).copied().unwrap_or(0);
                let cands: Vec<usize> = partners.iter().enumerate().filter(|(_, p)| p.as_ref().is_some_and(|p| p.1 == pf && p.2 == colour)).map(|(i, _)| i).collect();
                let pick = if cands.len() == 1 && slot_mains == 1 {
                    Some(cands[0])
                } else {
                    let stem = name_stem(&f.filename);
                    let exact: Vec<usize> = cands.iter().copied().filter(|&i| partners[i].as_ref().is_some_and(|p| !stem.is_empty() && name_stem(&p.0.filename) == stem)).collect();
                    if cands.is_empty() {
                        None
                    } else if exact.len() == 1 {
                        Some(exact[0])
                    } else {
                        log(format!("skins: post {} file {} ({}) stays retail: partner ambiguous ({} {} files for colour {colour}, {} with the stem \"{stem}\")", post.id, f.file_id, f.filename, cands.len(), FIGHTERS[pf].label, exact.len()));
                        if first_err.is_empty() {
                            first_err = "Nothing in this post could be installed.".into();
                        }
                        continue;
                    }
                };
                match pick.and_then(|i| partners[i].take()) {
                    Some(p) => Some(p),
                    None => {
                        log(format!("install {}: file {} ({}): no {} file of the same colour in the post - not installed (one unit)", post.id, f.file_id, f.filename, FIGHTERS[pf].label));
                        if first_err.is_empty() {
                            first_err = "Nothing in this post could be installed.".into();
                        }
                        continue;
                    }
                }
            }
        };
        let src = SkinSource {
            nucleus_mod: post.id,
            nucleus_file: f.file_id,
            sha256: melee_data::sysfiles::sha256(&f.data),
            partner: partner.as_ref().map(|p| PartnerSource { nucleus_file: p.0.file_id, sha256: melee_data::sysfiles::sha256(&p.0.data) }),
        };
        if let Some(why) = crate::skin_exchange::blocked(&src) {
            log(format!("install {}: file {}: blocked: {why}", post.id, f.file_id));
            first_err = "This skin is blocked.".into();
            continue;
        }
        let prov = crate::skin_store::Provenance { title: costume_name(post.title, &f.color, several), author: post.author.to_string(), page_url: post.page.to_string() };
        match crate::skin_store::write_mod(mods, &src, &prov, &f.data, partner.as_ref().map(|p| p.0.data.as_slice()), f.csp.as_deref(), f.stock.as_deref(), gate) {
            Ok((dir, _, like)) => {
                let id = crate::skin_store::mod_id(&src);
                log(format!("install {}: file {} ({}): {id} ({} colour {like}{})", post.id, f.file_id, f.filename, FIGHTERS[fighter].label, partner.as_ref().map_or(String::new(), |p| format!(", with file {}", p.0.file_id))));
                melee_engine::skins_host::queue_session_skin(SkinMod { id, payload: dir.join("files"), dir });
                done.push(prov.title);
                used += 1 + partner.is_some() as usize;
            }
            Err(e) => {
                log(format!("install {}: file {} ({}): {e}", post.id, f.file_id, f.filename));
                if first_err.is_empty() {
                    first_err = e;
                }
            }
        }
    }
    for (f, fighter, _) in partners.into_iter().flatten() {
        log(format!("install {}: file {} ({}): a {} file with no main costume of its colour in the post - not installed", post.id, f.file_id, f.filename, FIGHTERS[fighter].label));
        if first_err.is_empty() {
            first_err = "Sheik and Nana costumes come with Zelda and Popo (not yet).".into();
        }
    }
    if done.is_empty() {
        return Err(if first_err.is_empty() { "Nothing in this post could be installed.".into() } else { first_err });
    }
    let n = done.len();
    Ok(Done { msg: format!("Installed {n} skin{} ({}).", if n == 1 { "" } else { "s" }, done.join(", ")), note: String::new(), good: n, bad: given - used })
}

// ---------------------------------------------------------------- loose overrides

pub struct LooseIn {
    pub file_id: i64,
    pub cat: usize,
    pub filename: String,
    pub stem: String,
    pub data: Vec<u8>,
}

struct Plan {
    input: usize,
    group: String,
    kind: &'static str,
    targets: Vec<String>,
    what: String,
    note: String,
    /// A fighter file's looks, by the name each gets in the folder. They go in instead of the file.
    looks: Vec<(String, Vec<u8>)>,
}

const SIM_MIN: u32 = 55;
const STAGE_PROBE: [&str; 6] = ["GrNBa", "GrNLa", "GrSt", "GrOp", "GrPs", "GrIz"];

/// The game has room for the file.
fn fits(bn: &str, target: &str, retail: usize, len: usize) -> Result<(), String> {
    if len <= live_mods::limit(target, retail) { Ok(()) } else { Err(format!("{bn} is too big for the game.")) }
}

/// Identify one file by content (`nc_loose_plan_file`).
fn plan_file(f: &LooseIn, env: &mut Env) -> Result<Plan, String> {
    let bn = basename(&f.filename).to_string();
    if f.cat == FC_AUDIO {
        if has_ext(&bn, ".hps") {
            if f.data.len() < 0x20 || &f.data[..7] != b" HALPST" {
                return Err(format!("{bn} is not an HPS music file"));
            }
        } else if f.data.len() < 0x20 {
            return Err(format!("{bn} is too small to be a sound bank"));
        }
        let path = ["audio/", "audio/us/"].iter().map(|d| format!("{d}{bn}")).find(|p| (env.reference)(p).is_some()).ok_or(format!("{bn} is not one of the game's audio files"))?;
        return Ok(Plan { input: 0, group: "audio".into(), kind: "misc", targets: vec![path], what: bn.chars().take(40).collect(), note: String::new(), looks: Vec::new() });
    }
    if f.cat == FC_FIGHTER {
        let own = (env.reference)(&f.stem).ok_or(format!("this game has no {}", f.stem))?;
        let fighter = f.stem.get(2..4).and_then(catalog::fighter_by_pl).ok_or(format!("{bn}: not a game file name"))?;
        let r = parts::take(fighter, &own, &f.data)?;
        let looks = r.taken.into_iter().map(|t| (parts::file_name(fighter, t.part, f.file_id), t.dat)).collect();
        return Ok(Plan { input: 0, group: "looks".into(), kind: "misc", targets: vec![], what: FIGHTERS[fighter].label.into(), note: r.left_out.join(" "), looks });
    }
    if f.cat != FC_STAGE && f.cat != FC_EFFECT && f.cat != FC_MENU {
        return Err(catalog::cat_why_not(f.cat, false).into());
    }
    if f.cat == FC_STAGE {
        let (own, materials) = outline(&f.data).ok_or("This file is not a stage the game can load.")?;
        let is = |disc: &Vec<u8>| outline(disc).is_some_and(|(theirs, n)| theirs == own && (materials == 0 || materials == n));
        let stem = f.stem.split('.').next().unwrap_or("");
        let ext = if has_ext(&f.stem, ".usd") { ".usd" } else { ".dat" };
        // the stage it is named after, or the one of these that it really is
        let (best, size) = std::iter::once(stem)
            .chain(STAGE_PROBE)
            .find_map(|s| (env.reference)(&format!("{s}.dat")).filter(is).map(|disc| (s, disc.len())))
            .ok_or_else(|| format!("This is not a look for {}.", stage_name(stem)))?;
        let target = format!("{best}{ext}");
        fits(&bn, &target, size, f.data.len())?;
        let note = if stem != best { format!("{bn} is named {stem} but is {}", stage_name(best)) } else { String::new() };
        let fam = if best.starts_with("GrPs") { "GrPs" } else { best };
        return Ok(Plan { input: 0, group: format!("stage-{}", fam.to_ascii_lowercase()), kind: "stage", targets: vec![target], what: stage_name(best).chars().take(47).collect(), note, looks: Vec::new() });
    }
    // an effect or a menu file: the game's own copy of the same name exists and has this file's structure
    let target = f.stem.clone();
    if target.is_empty() {
        return Err(format!("{bn}: not a game file name"));
    }
    let rb = (env.reference)(&target).ok_or(format!("this game has no {target} to replace"))?;
    let cs = dat_symbols(&f.data).map_err(|e| format!("{bn}: {e}"))?;
    let rs = dat_symbols(&rb).map_err(|_| format!("the game's {target} could not be read"))?;
    let (sim, miss) = similarity(&cs, &rs);
    if miss > 0 {
        return Err(format!("{bn} lacks {miss} part{} the game's own {target} has", if miss == 1 { "" } else { "s" }));
    }
    if sim < SIM_MIN {
        return Err(format!("{bn} does not look like the game's {target} ({sim}% alike)"));
    }
    fits(&bn, &target, rb.len(), f.data.len())?;
    let note = if f.cat == FC_MENU { format!("menu files are global: only one mod can replace {target}") } else { String::new() };
    Ok(Plan { input: 0, group: if f.cat == FC_EFFECT { "fx" } else { "menu" }.into(), kind: "misc", targets: vec![target.clone()], what: target, note, looks: Vec::new() })
}

fn source_json(post: &Post) -> String {
    format!(
        ",\n  \"source\": \"nucleus\",\n  \"nucleus\": {{\n    \"id\": {},\n    \"author\": {},\n    \"page_url\": {},\n    \"updated_at\": {},\n    \"installed_at\": {}",
        post.id,
        q(post.author),
        q(post.page),
        q(post.updated),
        q(&post.installed_at)
    )
}

/// What a file's name says besides the game's own name for it, else its folder's name: the author's word for that version.
fn version_word(f: &LooseIn, target: &str) -> String {
    let (folder, file) = f.filename.rsplit_once(['/', '\\']).unwrap_or(("", &f.filename));
    let file = file.rsplit_once('.').map_or(file, |n| n.0);
    let game = [&f.stem, basename(target)].map(|g| g.split('.').next().unwrap_or(""));
    let own: Vec<&str> = file.split(|c: char| !c.is_alphanumeric()).filter(|w| !game.iter().any(|g| g.eq_ignore_ascii_case(w))).collect();
    [drawable(&own.join(" ")), drawable(basename(folder))].into_iter().find(|w| usable(w)).unwrap_or_default()
}

/// A short name for each version of a file, no two the same: its word without what all of them say, and without the title's
/// words if any others are left. One letter says too little: then it is the number.
fn version_names(title: &str, words: &[String]) -> Vec<String> {
    let has = |all: &str, w: &str| all.split(' ').any(|o| o.eq_ignore_ascii_case(w));
    let title = drawable(title);
    let mut names: Vec<String> = Vec::new();
    for (i, all) in words.iter().enumerate() {
        let own: Vec<&str> = all.split(' ').filter(|w| !words.iter().all(|o| has(o, w))).collect();
        let more: Vec<&str> = own.iter().copied().filter(|w| !has(&title, w)).collect();
        let word = Some(if more.is_empty() { own } else { more }.join(" ")).filter(|w| w.len() > 1).unwrap_or_default();
        let taken = |n: &String| names.iter().any(|o| o.eq_ignore_ascii_case(n));
        let numbered = (i + 1..).map(|n| if word.is_empty() { n.to_string() } else { format!("{} {n}", fit(&word, 9)) });
        names.push(Some(fit(&word, 12)).filter(|_| !word.is_empty()).into_iter().chain(numbered).find(|n| !taken(n)).unwrap());
    }
    names
}

/// Turn on what one install or press brings. Of versions that replace the same file only the first goes on; what others had there
/// goes off (the newest wins). Returns the names of those. The caller holds [`lock`].
pub fn turn_on_all(mods: &Path, ids: &[String]) -> std::io::Result<Vec<String>> {
    let (mut on, mut names) = (Vec::new(), Vec::new());
    // also one that stays off is not to be removed any more
    ids.iter().try_for_each(|id| keep(mods, id).map(|_| ()))?;
    for id in ids {
        let (ours, theirs): (Vec<_>, Vec<_>) = conflicts(mods, id).into_iter().partition(|o| has(ids, o));
        if ours.iter().any(|o| has(&on, o)) {
            enabled_edit(mods, &[], std::slice::from_ref(id))?;
            continue;
        }
        if !ours.is_empty() {
            enabled_edit(mods, &[], &ours)?;
        }
        names.extend(turn_on(mods, id, theirs)?);
        on.push(id.clone());
    }
    Ok(names)
}

pub fn install_loose(mods: &Path, post: &Post, input: &[LooseIn], env: &mut Env, log: &mut dyn FnMut(String)) -> Result<Done, String> {
    let mut plans: Vec<Plan> = Vec::new();
    let (mut first_err, mut left_out) = (String::new(), String::new());
    for (i, f) in input.iter().enumerate() {
        match plan_file(f, env) {
            Ok(mut p) => {
                p.input = i;
                if !p.note.is_empty() {
                    log(format!("install {}: {}", post.id, p.note));
                }
                plans.push(p);
            }
            Err(e) => {
                log(format!("install {}: file {} ({}) refused: {e}", post.id, f.file_id, f.filename));
                if f.cat == FC_FIGHTER && left_out.is_empty() {
                    left_out = format!("{}: {e}", f.stem.get(2..4).and_then(catalog::fighter_by_pl).map_or("", |g| FIGHTERS[g].label));
                }
                if first_err.is_empty() {
                    first_err = e;
                }
            }
        }
    }
    // a folder holds one file for each target; another version of it goes into the folder with files of the same word, else
    // into the first that has room, else into a new one
    let word = |p: &Plan| p.targets.first().map_or(String::new(), |t| version_word(&input[p.input], t));
    let mut groups: Vec<(String, usize, Vec<&Plan>)> = Vec::new();
    for p in &plans {
        let of_group = |g: &(String, usize, Vec<&Plan>)| g.0 == p.group;
        let room = |g: &(String, usize, Vec<&Plan>)| of_group(g) && !g.2.iter().any(|o| o.targets.iter().any(|t| has(&p.targets, t)));
        let mine = |g: &(String, usize, Vec<&Plan>)| room(g) && g.2.iter().any(|o| word(o) == word(p));
        match groups.iter().position(mine).or_else(|| groups.iter().position(room)) {
            Some(g) => groups[g].2.push(p),
            None => groups.push((p.group.clone(), 1 + groups.iter().filter(|g| of_group(g)).count(), vec![p])),
        }
    }
    let (mut installed, mut ids, wanted) = (0, Vec::<String>::new(), groups.len());
    for (g, version, sub) in &groups {
        // prefix-named stages (GrPs ...) read the .usd on an American disc: the .dat is mirrored there unless the post has one
        let mut extra: Vec<(usize, String)> = Vec::new();
        for (k, p) in sub.iter().enumerate().filter(|p| p.1.kind == "stage") {
            let t = &p.targets[0];
            if t.ends_with(".dat") {
                let stem = &t[..t.len() - 4];
                let want = format!("{stem}.usd");
                if catalog::STAGE_USD_STEMS.contains(&stem) && !sub.iter().any(|o| o.targets[0] == want) {
                    extra.push((k, want));
                }
            }
        }
        let cat = if g.starts_with("stage") { "stage" } else { g.as_str() };
        let mod_id = if *version == 1 { format!("nucleus-{}-{g}", post.id) } else { format!("nucleus-{}-{g}-{version}", post.id) };
        let grp_name = sub[0].what.clone();
        let mut title: String = if post.title.is_empty() { if cat == "stage" { "Stage skin" } else { "Nucleus mod" }.into() } else { post.title.chars().take(60).collect() };
        // a row of the lists shows about 19 letters beside its "On" and cuts the rest: the title gives way to the version
        let words: Vec<_> = groups.iter().filter(|o| o.0 == *g).map(|o| o.2.iter().map(|p| word(p)).find(|w| !w.is_empty()).unwrap_or_default()).collect();
        let mut name = String::new();
        if words.len() > 1 {
            name = version_names(&title, &words).swap_remove(version - 1);
            title = format!("{} {name}", fit(&title, 18 - name.len()));
        }
        if cat == "stage" && !title.contains(&grp_name) {
            title += &format!(" ({})", grp_name.chars().take(28).collect::<String>());
        }
        let locked = lock(mods);
        let mut targets: Vec<String> = Vec::new();
        let mut files: Files = Vec::new();
        for (k, p) in sub.iter().enumerate() {
            let data = &input[p.input].data;
            let mut ts = p.targets.clone();
            ts.extend(extra.iter().filter(|e| e.0 == k).map(|e| e.1.clone()));
            for t in ts {
                files.push((format!("files/{t}"), data.into()));
                targets.push(t);
            }
            files.extend(p.looks.iter().map(|(name, dat)| (name.clone(), dat.into())));
        }
        let conf = if cat == "stage" { Vec::new() } else { find_conflicts(mods, &mod_id, &targets) };
        let desc = format!(
            "By {}. From SSBM Nucleus: {}/post/{}.{}",
            if post.author.is_empty() { "unknown" } else { post.author },
            catalog::SITE,
            post.id,
            match cat {
                "menu" => " Menu files are global: one active per file.",
                _ => "",
            }
        );
        let files_json: Vec<String> = sub.iter().map(|p| format!("{{\"id\": {}, \"name\": {}, \"size\": {}, \"fnv64\": \"{:016x}\"}}", input[p.input].file_id, q(&input[p.input].filename), input[p.input].data.len(), fnv64(&input[p.input].data))).collect();
        let json = format!(
            "{{\n  \"id\": {},\n  \"name\": {},\n  \"version\": {},\n  \"kind\": {},\n  \"authors\": {},\n  \"description\": {},\n  \"conflicts\": [{}]{},\n    \"category\": {},\n    \"version\": {},\n    \"stage\": {},\n    \"targets\": [{}],\n    \"files\": [{}]\n  }}\n}}\n",
            q(&mod_id),
            q(&title),
            q(post.updated),
            q(sub[0].kind),
            q(post.author),
            q(&desc),
            conf.iter().take(16).map(|c| q(c)).collect::<Vec<_>>().join(", "),
            source_json(post),
            q(cat),
            q(&name),
            q(if cat == "stage" { &grp_name } else { "" }),
            targets.iter().map(|t| q(t)).collect::<Vec<_>>().join(", "),
            files_json.join(", ")
        );
        files.push(("mod.json".into(), json.into_bytes().into()));
        let put = put_dir(mods, &mod_id, &files, env.gate);
        drop(locked); // the checks below take a while
        if let Err(e) = put {
            log(format!("install {}: {mod_id}: {e}", post.id));
            first_err = e;
            continue;
        }
        for t in targets.iter().filter(|_| cat == "stage") {
            let v = crate::stage_check::verdict(mods, t, &mods.join(&mod_id).join("files").join(t), env.reference);
            log(format!("install {}: {t}: {}", post.id, v.why.unwrap_or("it changes only the look")));
        }
        installed += 1;
        ids.push(mod_id.clone());
        if let Some(p) = sub.iter().find(|p| left_out.is_empty() && !p.looks.is_empty()) {
            // the page has room for one sentence; the log has them all
            left_out = p.note.split_inclusive(". ").next().unwrap_or("").trim_end().into();
        }
        log(format!("install {}: {mod_id}: {} file(s) for {grp_name}", post.id, files.len() - 1));
    }
    if installed == 0 {
        return Err(if first_err.is_empty() { "Nothing in this post could be installed.".into() } else { first_err });
    }
    // on for the next boot
    let put_on = || {
        let _lock = lock(mods);
        // the versions an earlier install had more of
        let all_here = post.whole && plans.len() == input.len() && installed == wanted;
        for old in subdirs(mods).iter().filter(|n| all_here && live_mods::post(n) == post.id && !has(&ids, n)) {
            if groups.iter().any(|g| live_mods::group(old) == Some(&g.0)) && (env.gate)(old).is_ok() {
                enabled_edit(mods, &[], std::slice::from_ref(old))?;
                rmtree(&mods.join(old));
            }
        }
        turn_on_all(mods, &ids)
    };
    let off = put_on().map_err(|e| io_reason(&e))?;
    let note = if off.is_empty() { left_out } else { turned_off(&off) };
    let set = melee_data::modreg::ModSet::load(mods, false);
    let when = |id: &String| {
        let m = &set.mods[set.find(id.as_bytes())?];
        live_mods::kind(m).map(|k| if live_mods::hidden(m) { live_mods::HIDDEN } else { live_mods::when(k) })
    };
    let when = match ids.iter().map(when).collect::<Option<Vec<_>>>() {
        Some(w) if w.iter().all(|x| *x == w[0]) => w[0],
        Some(_) => "No restart needed.",
        None if installed == 1 => "Restart the game to use it.",
        None => "Restart the game to use them.",
    };
    let msg = format!("Installed {installed} mod{}. {when} {note}", if installed == 1 { "" } else { "s" });
    Ok(Done { msg: msg.trim_end().into(), note, good: installed, bad: input.len() - plans.len() + wanted - installed })
}

// ---------------------------------------------------------------- GD mod zips

/// A path inside a mod folder that may be written: relative, no `..`, no drive / stream / absolute part.
fn rel_ok(rel: &str) -> bool {
    !rel.is_empty() && !rel.starts_with(['/', '\\']) && !rel.contains(':') && rel.split(['/', '\\']).all(|c| !c.is_empty() && c != ".." && c != ".")
}
/// The files a GD mod zip may install: mod data the game reads (security audit L10: an allow-list, where a deny-list of
/// `.exe .py .sha256 .zip` let `.dll .bat .ps1 .lnk` through). Anything else in the zip is skipped.
const BUNDLE_EXTS: [&str; 14] = [".json", ".wasm", ".dat", ".usd", ".png", ".txt", ".md", ".bin", ".ssm", ".hps", ".gxtex", ".words", ".genoasm", ".lua"];
fn bundle_writable(rel: &str) -> bool {
    BUNDLE_EXTS.iter().any(|e| has_ext(rel, e)) && !rel.rsplit(['/', '\\']).next().unwrap_or(rel).starts_with('.')
}

pub fn install_bundle(mods: &Path, post: &Post, zip: crate::cosmetics_import::Zip, env: &mut Env, log: &mut dyn FnMut(String)) -> Result<Done, String> {
    let mut ids: Vec<String> = Vec::new();
    for e in &zip.entries {
        if let Some((id, rel)) = e.name.strip_prefix("mods/").and_then(|r| r.split_once('/')) {
            if rel == "mod.json" && catalog::bundle_id_ok(id) && !ids.iter().any(|x| x.eq_ignore_ascii_case(id)) {
                ids.push(id.to_string());
            }
        }
    }
    if ids.is_empty() {
        return Err("This zip has no mods/<name>/mod.json folder, so there is nothing to install.".into());
    }
    if ids.len() > 8 {
        return Err("This zip carries more than 8 mods. Install them as separate packages.".into());
    }
    let tag = format!("post:{}", post.id);
    let (mut done, mut kept, mut off) = (Vec::new(), Vec::new(), Vec::new());
    let mut total = 0usize;
    let _lock = lock(mods);
    for id in &ids {
        let dest = mods.join(id);
        if dest.is_dir() {
            let old = std::fs::read_to_string(dest.join(".nucleus-bundle")).unwrap_or_default();
            if old.lines().next() != Some(tag.as_str()) {
                log(format!("bundle: mods/{id} is already installed and was not installed from this post; kept"));
                kept.push(id.clone());
                continue;
            }
        }
        let mut files: Files = vec![(".nucleus-bundle".into(), tag.as_bytes().into())];
        let pre = format!("mods/{id}/");
        for e in zip.entries.iter().filter(|e| e.name.len() > pre.len() && e.name.get(..pre.len()).is_some_and(|p| p.eq_ignore_ascii_case(&pre))) {
            let rel = &e.name[pre.len()..];
            if rel.ends_with('/') || !bundle_writable(rel) {
                continue;
            }
            if !rel_ok(rel) {
                return Err(format!("The zip has an unsafe path ({}).", e.name));
            }
            let data = zip.read(e).map_err(|err| format!("Could not unpack {}: {err}.", e.name))?;
            total += data.len();
            if total > 512 << 20 {
                return Err("This zip is too big to install at once.".into());
            }
            files.push((rel.into(), data.into()));
        }
        put_dir(mods, id, &files, env.gate)?;
        off.extend(turn_on(mods, id, conflicts(mods, id)).map_err(|e| io_reason(&e))?);
        log(format!("bundle: mods/{id}: {} files", files.len() - 1));
        done.push(id.clone());
    }
    if done.is_empty() {
        return Err(format!("Nothing new to install: {} {} already in your mods folder from somewhere else.", kept[0], if kept.len() > 1 { "and the others are" } else { "is" }));
    }
    let mut msg = format!("Installed {} mod{} ({}). Restart the game to use {}.", done.len(), if done.len() == 1 { "" } else { "s" }, done.join(", "), if done.len() == 1 { "it" } else { "them" });
    for k in &kept {
        msg += &format!(" Kept your own {k}.");
    }
    Ok(Done { msg, note: turned_off(&off), good: done.len(), bad: kept.len() })
}

/// A crash mid-install leaves `.staging-*` folders: removed at the next start. The old copy goes back where the crash
/// came between the two renames of [`swap_dir`]. The caller holds [`lock`].
pub fn clean_staging(mods: &Path) -> usize {
    let mut n = 0;
    if let Ok(rd) = std::fs::read_dir(mods) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(".staging-") && e.path().is_dir() {
                match name.strip_prefix(".staging-old-").map(|id| mods.join(id)).filter(|to| !to.exists()) {
                    None => rmtree(&e.path()),
                    // the only copy: it stays until a launch can put it back
                    Some(to) => {
                        if let Err(err) = std::fs::rename(e.path(), &to) {
                            eprintln!("mods: {name} could not be put back yet: {err}");
                            continue;
                        }
                    }
                }
                n += 1;
            }
        }
    }
    n
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::stage_check::tests::Stage;
    use std::path::PathBuf;
    pub fn dat(syms: &[&str]) -> Vec<u8> {
        // header, no data, no relocs, n public roots, string table
        let mut strings = Vec::new();
        let mut roots = Vec::new();
        for s in syms {
            roots.extend_from_slice(&0u32.to_be_bytes());
            roots.extend_from_slice(&(strings.len() as u32).to_be_bytes());
            strings.extend_from_slice(s.as_bytes());
            strings.push(0);
        }
        let size = 0x20 + roots.len() + strings.len();
        let mut b = Vec::new();
        for v in [size as u32, 0, 0, syms.len() as u32, 0, 0, 0, 0] {
            b.extend_from_slice(&v.to_be_bytes());
        }
        b.extend(roots);
        b.extend(strings);
        b
    }
    #[test]
    fn costume_symbol_types_the_slot() {
        let (f, tok, col) = dat_costume(&dat(&["PlyFox5KGr_Share_joint", "PlyFox5KGr_Share_matanim_joint"])).unwrap();
        assert_eq!((FIGHTERS[f].pl, tok.as_str(), col.as_str()), ("Fx", "Fox", "Gr"));
        assert!(dat_costume(&dat(&["map_head"])).is_err());
    }
    #[test]
    fn loose_stage_is_typed_by_content_and_enabled() {
        let t = super::super::installed::tests::Tmp::new("loose");
        t.put("enabled.txt", "");
        // Dream Land, Battlefield and one that the game does not have: each has another number of lights
        let [land, field, other] = [0, 1, 2].map(|lights| {
            let mut s = Stage::new();
            s.put("head", 0x1C, lights);
            s.put("head", 0x2C, 1);
            s
        });
        let mut reference = |p: &str| match p {
            "GrOp.dat" => Some(land.dat()),
            "GrNBa.dat" => Some(field.dat()),
            _ => None,
        };
        let mut env = Env { reference: &mut reference, gate: &|_| Ok(()) };
        let mut install = |id, data: Vec<u8>| {
            let file = LooseIn { file_id: 1, cat: FC_STAGE, filename: "Pumpkin - GrOp.dat".into(), stem: "GrOp.dat".into(), data };
            install_loose(&t.0, &post(id), &[file], &mut env, &mut |_| {}).map(|_| ())
        };
        assert_eq!(install(7, land.dat()), Ok(()));
        let edited = |edit: fn(&mut Stage)| {
            let mut s = land.clone();
            edit(&mut s);
            s.dat()
        };
        assert_eq!(install(7, edited(|s| s.put("head", 0x2C, 0))), Ok(()), "no shadow materials");
        // under another stage's name, and its tool left out the pictures' names
        let mut bare = field.clone();
        bare.names.retain(|n| !is_tex(n.0));
        assert_eq!(install(8, bare.dat()), Ok(()));
        // the second has joints in other models, as Stadium's shapes
        for file in [other.dat(), edited(|s| s.cut("models", 0x34)), edited(|s| s.put("head", 0x2C, 2))] {
            assert_eq!(install(9, file), Err("This is not a look for Dream Land.".into()));
        }
        for file in [vec![0; 64], edited(|s| s.names.retain(|n| n.0 != "yakumono_param"))] {
            assert_eq!(install(9, file), Err("This file is not a stage the game can load.".into()));
        }
        assert_eq!(t.on(), ["nucleus-7-stage-grop", "nucleus-8-stage-grnba"]);
        assert!(["nucleus-7-stage-grop/files/GrOp.dat", "nucleus-8-stage-grnba/files/GrNBa.dat"].iter().all(|f| t.0.join(f).is_file()));
    }
    /// Install these files of post 7, by their names and what makes each its own. The game has each of them.
    fn versions(t: &Path, title: &str, cat: usize, names: &[&str]) -> Done {
        let game = if cat == FC_STAGE { Stage::new().dat() } else { dat(&["effDataTable"]) };
        let stem = |n: &str| {
            let at = n.find(if cat == FC_STAGE { "Gr" } else { "Ef" }).unwrap();
            format!("{}.{}", n[at..].split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap(), n.rsplit('.').next().unwrap())
        };
        // the archive's version, which nothing reads
        let numbered = |n: u8| [&game[..0x14], &[n], &game[0x15..]].concat();
        let data = |i: usize| if names[i].contains("bad") { vec![0; 64] } else { numbered(i as u8) };
        let input: Vec<_> = names.iter().enumerate().map(|(i, n)| LooseIn { file_id: i as i64, cat, filename: n.to_string(), stem: stem(n), data: data(i) }).collect();
        let mut reference = |_: &str| Some(game.clone());
        install_loose(t, &Post { title, ..post(7) }, &input, &mut Env { reference: &mut reference, gate: &|_| Ok(()) }, &mut |_| {}).unwrap()
    }
    /// Every folder of the post, with its name, the files in it and whether it is on.
    fn folders(t: &Path) -> Vec<(String, String, Vec<String>, bool)> {
        let name = |n: &str| meta(t, n).unwrap().get("name").unwrap().str().unwrap().to_string();
        subdirs(t).into_iter().map(|n| (n.clone(), name(&n), files_of(&t.join(&n).join("files")), enabled_query(t, &n).unwrap())).collect()
    }
    #[test]
    fn each_version_of_a_stage_is_a_look() {
        let t = super::super::installed::tests::Tmp::new("versions");
        let names = ["GrNBa_blue.dat", "GrNBa-Bowser Sky.dat", "Dust II AM/GrNBa.dat", "void red GrNBa.dat", "GrNBa.dat", "GrNBa (6).dat", "a/GrNBa green.dat", "b/GrNBa green.dat", "GrNBa_\u{30b9}.dat"];
        assert_eq!(versions(&t.0, "Void Battlefield Colours", FC_STAGE, &names).good, 9);
        let f = folders(&t.0);
        assert_eq!(f.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["nucleus-7-stage-grnba".to_string()].into_iter().chain((2..=9).map(|n| format!("nucleus-7-stage-grnba-{n}"))).collect::<Vec<_>>());
        assert!(f.iter().all(|f| f.3 && live_mods::is_look(&f.0) && f.2 == ["GrNBa.dat"]));
        let shown: Vec<_> = f.iter().map(|f| f.1.strip_suffix(" (Battlefield)").unwrap_or(&f.1)).collect();
        assert_eq!(shown, ["Void Battle... blue", "Void... Bowser Sky", "Void... Dust II AM", "Void Battlef... red", "Void Battlefie... 5", "Void Battlefie... 6", "Void Battl... green", "Void Bat... green 8", "Void Battlefie... 9"]);
        // the word that tells them apart is at the end of long names
        versions(&t.0, "Void", FC_STAGE, &["Void Battlefield Colour Blue GrNBa.dat", "Void Battlefield Colour Red GrNBa.dat"]);
        assert_eq!(folders(&t.0).iter().map(|f| f.1.as_str()).collect::<Vec<_>>(), ["Void Blue (Battlefield)", "Void Red (Battlefield)"]);
        // one alone keeps its post's name
        assert!(versions(&t.0, "Void", FC_STAGE, &names[..1]).good == 1 && folders(&t.0).len() == 1 && folders(&t.0)[0].1 == "Void (Battlefield)");
    }
    #[test]
    fn a_stages_files_stay_together() {
        let t = super::super::installed::tests::Tmp::new("versions-stadium");
        let set = ["GrPs.usd", "GrPs1.usd", "GrPs2.usd", "GrPs3.usd", "GrPs4.usd"];
        let names: Vec<String> = ["Night", "Day"].iter().flat_map(|v| set.map(|f| format!("{v}/{f}"))).collect();
        versions(&t.0, "Arena", FC_STAGE, &names.iter().map(String::as_str).collect::<Vec<_>>());
        let f = folders(&t.0);
        assert!(f.len() == 2 && f.iter().all(|f| f.2 == set));
        assert_eq!([&f[0].1, &f[1].1], ["Arena Night (Pokemon Stadium)", "Arena Day (Pokemon Stadium)"]);
        // only the second has another shape: it stays with it
        versions(&t.0, "Arena", FC_STAGE, &["Night/GrPs.usd", "Day/GrPs.usd", "Day/GrPs1.usd"]);
        assert_eq!(folders(&t.0).into_iter().map(|f| f.2).collect::<Vec<_>>(), [vec!["GrPs.usd"], vec!["GrPs.usd", "GrPs1.usd"]]);
    }
    #[test]
    fn an_update_replaces_every_version() {
        let t = super::super::installed::tests::Tmp::new("versions-update");
        versions(&t.0, "Sky", FC_STAGE, &["GrNBa dawn.dat", "GrNBa noon.dat", "GrNBa dusk.dat"]);
        t.put("nucleus-8-stage-grnba-3/files/GrNBa.dat", "another post's");
        versions(&t.0, "Sky", FC_STAGE, &["GrNBa day.dat", "GrNBa night.dat"]);
        assert_eq!(subdirs(&t.0), ["nucleus-7-stage-grnba", "nucleus-7-stage-grnba-2", "nucleus-8-stage-grnba-3"]);
        assert_eq!(meta(&t.0, "nucleus-7-stage-grnba-2").unwrap().get("name").unwrap().str(), Some("Sky night (Battlefield)"));
    }
    /// Only one effects file of a name can be on: the first version, and it says nothing about the others.
    #[test]
    fn versions_that_exclude_each_other() {
        let t = super::super::installed::tests::Tmp::new("versions-fx");
        let on = |ids: &[&str]| assert_eq!(folders(&t.0).into_iter().filter(|f| f.3).map(|f| f.0).collect::<Vec<_>>(), ids);
        assert_eq!(versions(&t.0, "Lasers", FC_EFFECT, &["EfFxData_red.dat", "EfFxData_blue.dat"]).note, "");
        on(&["nucleus-7-fx"]);
        let mut both = ["nucleus-7-fx", "nucleus-7-fx-2"].map(String::from);
        enabled_edit(&t.0, &both[1..], &both[..1]).unwrap();
        on(&["nucleus-7-fx-2"]);
        super::super::installed::set_on(&t.0, &both, false).unwrap();
        // removed and installed again: neither goes at the next launch
        super::super::installed::mark_removed(&t.0, &both).unwrap();
        versions(&t.0, "Lasers", FC_EFFECT, &["EfFxData_red.dat", "EfFxData_blue.dat"]);
        assert!(pending(&t.0).is_empty());
        on(&["nucleus-7-fx"]);
        super::super::installed::set_on(&t.0, &both, false).unwrap();
        both.reverse();
        assert_eq!(super::super::installed::set_on(&t.0, &both, true).unwrap(), "");
        on(&["nucleus-7-fx-2"]);
    }
    /// Loose, as a zip: whatever replaced the same file goes off and is named by its title.
    #[test]
    fn newest_wins_for_every_install() {
        let t = super::super::installed::tests::Tmp::new("install-newest");
        let tune = || [&b" HALPST"[..], &[0; 40]].concat();
        let mut reference = |p: &str| (p == "audio/x.hps").then(Vec::new);
        let mut env = Env { reference: &mut reference, gate: &|_| Ok(()) };
        let mut loose = |id, title| {
            let input = [LooseIn { file_id: 1, cat: FC_AUDIO, filename: "x.hps".into(), stem: String::new(), data: tune() }];
            install_loose(&t.0, &Post { id, title, author: "a", page: "", updated: "", installed_at: String::new(), whole: true }, &input, &mut env, &mut |_| {}).unwrap().note
        };
        assert_eq!((loose(1, "Slow Waltz"), loose(2, "Fast Waltz")), (String::new(), "Turned off Slow Waltz: it replaces the same file.".to_string()));
        assert!(!enabled_query(&t.0, "nucleus-1-audio").unwrap() && enabled_query(&t.0, "nucleus-2-audio").unwrap());
        let zip = crate::cosmetics_import::tests::zip(&[("mods/pack/mod.json", b"{}"), ("mods/pack/files/audio/x.hps", &tune())]);
        let r = install_bundle(&t.0, &post(3), crate::cosmetics_import::Zip::parse(zip).unwrap(), &mut env, &mut |_| {}).unwrap();
        assert_eq!((r.note.as_str(), r.good), ("Turned off Fast Waltz: it replaces the same file.", 1));
        assert!(!enabled_query(&t.0, "nucleus-2-audio").unwrap() && enabled_query(&t.0, "pack").unwrap());
    }
    #[test]
    fn stage_looks_stay_on_together() {
        let t = super::super::installed::tests::Tmp::new("looks");
        let game = Stage::new().dat();
        let look = |id| install_loose(&t.0, &post(id), &[LooseIn { file_id: 1, cat: FC_STAGE, filename: "GrOp.dat".into(), stem: "GrOp.dat".into(), data: game.clone() }], &mut Env { reference: &mut |p| (p == "GrOp.dat").then(|| game.clone()), gate: &|_| Ok(()) }, &mut |_| {}).unwrap();
        // one from an older install names the other as a conflict; one is mounted by hand
        t.put("by-hand/files/GrOp.dat", "x");
        t.put("nucleus-1-stage-grop/mod.json", r#"{"kind":"stage","conflicts":["nucleus-2-stage-grop"],"nucleus":{"id":1}}"#);
        t.put("nucleus-1-stage-grop/files/GrOp.dat", "x");
        t.put("enabled.txt", "by-hand\nnucleus-1-stage-grop\n");
        assert_eq!((look(2).note, look(3).msg.contains("Restart")), (String::new(), false));
        for id in ["nucleus-1-stage-grop", "nucleus-3-stage-grop", "by-hand"] {
            assert!(turn_on(&t.0, id, conflicts(&t.0, id)).unwrap().is_empty());
        }
        assert_eq!(t.on(), ["by-hand", "nucleus-1-stage-grop", "nucleus-2-stage-grop", "nucleus-3-stage-grop"]);
    }
    use parts::tests::fighter as marth;
    fn install_marths(mods: &Path, id: i64, files: Vec<Vec<u8>>, log: &mut dyn FnMut(String)) -> Result<Done, String> {
        let input: Vec<_> = files.into_iter().zip(70..).map(|(data, file_id)| LooseIn { file_id, cat: FC_FIGHTER, filename: format!("PlMs {file_id}.dat"), stem: "PlMs.dat".into(), data }).collect();
        install_loose(mods, &post(id), &input, &mut Env { reference: &mut |p| (p == "PlMs.dat").then(|| marth(|_, _| {})), gate: &|_| Ok(()) }, log)
    }
    fn files_of(dir: &Path) -> Vec<String> {
        let mut v = Vec::new();
        list_files(dir, "", 0, &mut v);
        v.sort();
        v
    }
    #[test]
    fn a_fighter_file_gives_only_its_looks() {
        let t = super::super::installed::tests::Tmp::new("fighter-looks");
        let changed = |extra: bool| {
            marth(|b, at| {
                b.put_u8(at.picture[1], 7);
                if extra {
                    b.put_u8(at.attack, 9);
                    b.put_u8(at.script[1], 9);
                    b.put_u8(at.common[1], 9);
                }
            })
        };
        let mut logs = Vec::new();
        let r = install_marths(&t.0, 1, vec![changed(true)], &mut |l| logs.push(l)).unwrap();
        assert_eq!((r.msg.as_str(), r.note.as_str(), r.good, r.bad), ("Installed 1 mod. Choose it on the character select. Its attack data is left out.", "Its attack data is left out.", 1, 0));
        assert!(logs.iter().any(|l| l.contains("Its attack data is left out.")));
        // a second post for the same part: both stay on, and the attack data made no difference to the file
        assert_eq!(install_marths(&t.0, 2, vec![changed(false)], &mut |_| {}).unwrap().note, "");
        let (a, b) = (t.0.join("nucleus-1-looks"), t.0.join("nucleus-2-looks"));
        assert_eq!((files_of(&a), files_of(&b)), (vec!["looks/Ms-1-70.dat".to_string(), "mod.json".into()], vec!["looks/Ms-1-70.dat".to_string(), "mod.json".into()]));
        let look = std::fs::read(a.join("looks/Ms-1-70.dat")).unwrap();
        assert!(look == std::fs::read(b.join("looks/Ms-1-70.dat")).unwrap() && melee_engine::part_looks::load(&look).is_ok());
        let ids = ["nucleus-1-looks".to_string(), "nucleus-2-looks".into()];
        assert_eq!(super::super::installed::set_on(&t.0, &ids, true).unwrap(), "");
        let on = || live_mods::on(&melee_data::modreg::ModSet::load(&t.0, false), Kind::Part).map(|m| m.id_str()).collect::<Vec<_>>();
        assert_eq!(on(), ["nucleus-2-looks", "nucleus-1-looks"]);
        // nothing of it is mounted, whatever its folder holds
        t.put("nucleus-1-looks/files/PlMs.dat", "x");
        let m = crate::mods::Mods::open(&t.0, None).unwrap();
        assert!(m.active.is_empty() && m.lookup("PlMs.dat").is_none() && m.lookup("Ms-1-70.dat").is_none());
        // removed: gone at once, and its folder at the next launch
        super::super::installed::mark_removed(&t.0, &ids[..1]).unwrap();
        assert_eq!(on(), ["nucleus-2-looks"]);
        crate::nucleus::installed::at_launch(&t.0);
        assert!(!a.exists() && b.exists());
    }
    #[test]
    fn a_refused_fighter_file_says_why() {
        let t = super::super::installed::tests::Tmp::new("fighter-refused");
        let refused = |file: Vec<u8>| install_marths(&t.0, 1, vec![file], &mut |_| {}).unwrap_err();
        let bones = marth(|b, at| {
            b.put_f32(at.child[0] + 0x2C, 5.0);
            b.put_u8(at.picture[0], 7);
        });
        assert_eq!(refused(bones), "Part 0: its model has different bones.");
        assert_eq!(refused(marth(|b, at| b.put_u8(at.attack, 9))), "It only changes attack data, which is left out.");
        assert_eq!(refused(marth(|_, _| {})), "It is the same as the disc's file.");
        assert_eq!(refused(dat(&["ftDataMars"])), "The game could not read this fighter file.");
        // another fighter's
        let mut fox = marth(|b, at| b.put_u8(at.picture[0], 7));
        let at = fox.windows(10).position(|w| w == b"ftDataMars").unwrap();
        fox[at..at + 10].copy_from_slice(b"ftDataFox\0");
        assert_eq!(refused(fox), "The game could not read this fighter file.");
        assert!(subdirs(&t.0).is_empty());
    }
    #[test]
    fn a_post_can_have_a_fighter_in_several_colours() {
        let t = super::super::installed::tests::Tmp::new("fighter-colours");
        let file = |one: u8, two: u8| {
            marth(|b, at| {
                b.put_u8(at.picture[0], one);
                b.put_u8(at.picture[1], two);
            })
        };
        let r = install_marths(&t.0, 1, vec![file(1, 7), file(2, 0), marth(|_, _| {})], &mut |_| {}).unwrap();
        assert_eq!((r.good, r.bad, r.note.as_str()), (1, 1, "Marth: It is the same as the disc's file."));
        let looks = t.0.join("nucleus-1-looks/looks");
        assert_eq!(files_of(&looks), ["Ms-0-70.dat", "Ms-0-71.dat", "Ms-1-70.dat"]);
        // a new version of the post has one of them: the others go
        let r = install_marths(&t.0, 1, vec![file(3, 0)], &mut |_| {}).unwrap();
        assert_eq!((r.note.as_str(), files_of(&looks)), ("", vec!["Ms-0-70.dat".to_string()]));
    }
    #[test]
    fn a_crash_between_renames_loses_nothing() {
        let t = super::super::installed::tests::Tmp::new("crash");
        t.put(".staging-old-x/files/a", "the only copy");
        t.put(".staging-x/files/a", "half");
        t.put(".staging-old-y/files/a", "old");
        t.put("y/files/a", "new");
        clean_staging(&t.0);
        assert_eq!(subdirs(&t.0), ["x", "y"]);
        assert_eq!((std::fs::read(t.0.join("x/files/a")).unwrap(), std::fs::read(t.0.join("y/files/a")).unwrap()), (b"the only copy".to_vec(), b"new".to_vec()));
        assert!(std::fs::read_dir(&t.0).unwrap().count() == 2);
        // the only copy cannot be put back now: it waits
        #[cfg(windows)]
        {
            t.put(".staging-old-z/files/a", "the only copy");
            let held = std::fs::File::open(t.0.join(".staging-old-z/files/a")).unwrap();
            assert_eq!(clean_staging(&t.0), 0);
            drop(held);
            assert_eq!((clean_staging(&t.0), std::fs::read(t.0.join("z/files/a")).unwrap()), (1, b"the only copy".to_vec()));
        }
    }
    /// The game ends while a mod called old-x is written: half of it does not become x.
    #[test]
    fn a_half_written_folder_is_not_put_back() {
        let t = super::super::installed::tests::Tmp::new("half");
        let next_launch = |_: &str| {
            clean_staging(&t.0);
            Ok(())
        };
        assert!(put_dir(&t.0, "old-x", &vec![("a".into(), b"a"[..].into())], &next_launch).is_err());
        assert!(subdirs(&t.0).is_empty());
    }
    /// A virus scanner has a new file open: it is waited for a moment, and no old copy is blamed.
    #[cfg(windows)]
    #[test]
    fn a_held_up_rename_is_tried_again() {
        let t = super::super::installed::tests::Tmp::new("held-up");
        for (id, ms, want) in [("x", 5000, Err(NO_WRITE.to_string())), ("y", 200, Ok(()))] {
            let scan = |_: &str| {
                if let Ok(f) = std::fs::File::open(t.0.join(format!(".staging-new-{id}/a"))) {
                    std::thread::spawn(move || (std::thread::sleep(std::time::Duration::from_millis(ms)), drop(f)));
                }
                Ok(())
            };
            assert_eq!(put_dir(&t.0, id, &vec![("a".into(), b"a"[..].into())], &scan), want);
        }
    }
    /// A new version that only drops a file; and the same version again, which is left alone.
    #[test]
    fn a_dropped_file_goes() {
        let t = super::super::installed::tests::Tmp::new("dropped");
        let put = |files: &[(&str, &[u8])], gate: Gate| {
            let zip = crate::cosmetics_import::Zip::parse(crate::cosmetics_import::tests::zip(files)).unwrap();
            install_bundle(&t.0, &post(3), zip, &mut Env { reference: &mut |_| None, gate }, &mut |_| {})
        };
        let v1: [(&str, &[u8]); 3] = [("mods/p/mod.json", b"{}"), ("mods/p/files/a.dat", b"a"), ("mods/p/files/b.dat", b"b")];
        put(&v1, &|_| Ok(())).unwrap();
        put(&v1[..2], &|_| Ok(())).unwrap();
        assert!(t.0.join("p/files/a.dat").is_file() && !t.0.join("p/files/b.dat").exists());
        assert!(put(&v1[..2], &|_| Err("closed".into())).is_ok());
    }
    /// The player's own file: a byte order mark, comments and spaces, as the mount reads it.
    #[test]
    fn enabled_txt_is_the_players() {
        let t = super::super::installed::tests::Tmp::new("enabled");
        let (one, two) = (["one".to_string()], ["two".to_string()]);
        let text = "\u{feff}one\r\n# my mods\r\n  Two  # the good one\r\n";
        t.put("enabled.txt", text);
        assert!(enabled_query(&t.0, "one").unwrap() && enabled_query(&t.0, "two").unwrap() && !enabled_query(&t.0, "# my mods").unwrap());
        enabled_edit(&t.0, &[one, two.clone()].concat(), &[]).unwrap();
        assert_eq!(t.on(), text.lines().collect::<Vec<_>>());
        enabled_edit(&t.0, &["three".to_string()], &two).unwrap();
        assert_eq!(t.on(), ["\u{feff}one", "# my mods", "# the good one", "three"]);
        // unreadable is not "no file"
        let bad = b"one\n\xff\xfe\n";
        std::fs::write(t.0.join("enabled.txt"), bad).unwrap();
        assert!(enabled_edit(&t.0, &two, &[]).is_err() && enabled_query(&t.0, "one").is_err());
        assert_eq!(std::fs::read(t.0.join("enabled.txt")).unwrap(), bad);
    }
    /// The gate is asked for every part of a post, and once more when it is written.
    #[test]
    fn a_closed_gate_leaves_the_folder_alone() {
        let t = super::super::installed::tests::Tmp::new("gate");
        let two = || vec![cin(1, &["PlyFox5K_Share_joint"]), cin(2, &["PlyFox5KGr_Share_joint"])];
        for (open, in_place) in [(0, 0), (1, 0), (2, 1), (3, 1), (4, 2)] {
            let left = std::cell::Cell::new(open);
            let gate = |_: &str| if left.replace(left.get() - 1) > 0 { Ok(()) } else { Err("closed".to_string()) };
            let r = install_costumes(&t.0, &post(1), two(), &gate, &mut |_| {});
            assert_eq!((r.map_or(0, |d| d.good), subdirs(&t.0).len()), (in_place, in_place), "{open}");
            subdirs(&t.0).iter().for_each(|d| rmtree(&t.0.join(d)));
            assert!(!std::fs::read_dir(&t.0).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".staging-")));
        }
    }
    /// Two installers on one skin at once: the second waits and finds it done.
    #[test]
    fn two_installers_of_one_skin_do_not_meet() {
        let t = super::super::installed::tests::Tmp::new("race");
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(|| (0..5).for_each(|_| assert_eq!(install_costumes(&t.0, &post(1), vec![cin(1, &["PlyFox5K_Share_joint"])], &|_| Ok(()), &mut |_| {}).unwrap().bad, 0)));
            }
        });
        assert_eq!(subdirs(&t.0).len(), 1);
        assert!(!std::fs::read_dir(&t.0).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".staging-")));
    }
    #[test]
    fn some_of_a_post_is_counted() {
        let t = super::super::installed::tests::Tmp::new("some");
        let files = vec![cin(1, &["PlyFox5K_Share_joint"]), cin(2, &["PlyFox5KGr_Share_joint"]), cin(3, &["nothing"])];
        let r = install_costumes(&t.0, &post(1), files, &|_| Ok(()), &mut |_| {}).unwrap();
        assert_eq!((r.good, r.bad), (2, 1));
    }
    #[test]
    fn a_full_disk_says_so() {
        assert_eq!(io_reason(&std::io::ErrorKind::StorageFull.into()), DISK_FULL);
        // a mods folder that is a file
        let t = super::super::installed::tests::Tmp::new("full");
        t.put("mods", "");
        let r = install_costumes(&t.0.join("mods"), &post(1), vec![cin(1, &["PlyFox5K_Share_joint"])], &|_| Ok(()), &mut |_| {});
        assert_eq!(r.unwrap_err(), NO_WRITE);
    }
    #[test]
    fn a_blocked_skin_is_not_installed() {
        let t = super::super::installed::tests::Tmp::new("blocked");
        let bad = cin(1, &["PlyFox5K_Share_joint", "blocked"]);
        assert_eq!(melee_engine::skins_host::hex32(&melee_data::sysfiles::sha256(&bad.data)), crate::skin_exchange::BLOCKED.last().unwrap().0);
        assert_eq!(install_costumes(&t.0, &post(1), vec![bad], &|_| Ok(()), &mut |_| {}).unwrap_err(), "This skin is blocked.");
        assert!(subdirs(&t.0).is_empty());
    }
    #[test]
    fn paths_are_checked() {
        assert!(rel_ok("files/GrOp.dat"));
        assert!(!rel_ok("../x"));
        assert!(!rel_ok("C:/x"));
        assert!(!bundle_writable("melee-pc.exe"));
        // an allow-list (security audit L10)
        for ok in ["mod.json", "files/GrOp.dat", "files/GrOp.usd", "a.wasm", "art/x.PNG", "moves/a.genoasm", "README.md", "s.bin"] {
            assert!(bundle_writable(ok), "{ok}");
        }
        for bad in ["x.dll", "run.bat", "a.ps1", "b.lnk", "c.cmd", "d.vbs", "e.js", "f.scr", "x.exe", "g.zip", "h.py", "noext", "files/.nucleus-bundle", "a.json.exe"] {
            assert!(!bundle_writable(bad), "{bad}");
        }
        // a multi-byte character across the extension cut: no match, no panic
        for odd in ["a\u{1f600}12345", "\u{e9}\u{e9}\u{e9}\u{e9}", "x\u{e9}son"] {
            assert!(!bundle_writable(odd), "{odd}");
        }
    }

    fn post(id: i64) -> Post<'static> {
        Post { id, title: "Jessie - Princess Peach", author: "SSBM Textures", page: "https://ssbmnucleus.net/post/12816/x", updated: "", installed_at: String::new(), whole: true }
    }
    fn cin(file_id: i64, syms: &[&str]) -> CostumeIn {
        CostumeIn { file_id, filename: format!("f{file_id}.dat"), color: "Default".into(), data: dat(syms), csp: None, stock: None }
    }
    fn tmp_mods(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nc_costume_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn mods_in(d: &Path) -> Vec<String> {
        subdirs(d)
    }

    #[test]
    fn nucleus_costume_installs_additive() {
        let mods = tmp_mods("peach");
        let mut log = Vec::new();
        let f = cin(7271, &["PlyPeach5K_Share_joint", "PlyPeach5K_Share_matanim_joint"]);
        let sha = melee_data::sysfiles::sha256(&f.data);
        let r = install_costumes(&mods, &post(12816), vec![f], &|_| Ok(()), &mut |l| log.push(l));
        assert!(r.as_ref().is_ok_and(|d| d.msg.starts_with("Installed 1 skin (") && d.bad == 0), "{r:?} {log:?}");
        let id = format!("skins-nucleus-{}", &melee_engine::skins_host::hex32(&sha)[..16]);
        assert_eq!(mods_in(&mods), vec![id.clone()]);
        let j = std::fs::read_to_string(mods.join(&id).join("mod.json")).unwrap();
        assert!(j.contains("\"like\": 0") && j.contains("\"nucleus_file\": 7271") && j.contains("\"nucleus_mod\": 12816") && j.contains("\"retail\": \"peach\""), "{j}");
        // nothing in a Cosmetics catalog: only the one mod folder (and enabled.txt) in the mods dir
        assert!(!mods.join("skins").exists());
        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn nucleus_costume_carries_its_portrait_and_stock_icon() {
        let mods = tmp_mods("peach_art");
        let mut log = Vec::new();
        let mut f = cin(7272, &["PlyPeach5K_Share_joint"]);
        f.csp = Some(crate::skin_art::test_png(136, 188, &|_, _| [250, 120, 200, 255]));
        f.stock = Some(b"not a png".to_vec());
        let r = install_costumes(&mods, &post(12816), vec![f], &|_| Ok(()), &mut |l| log.push(l));
        assert!(r.is_ok(), "{r:?} {log:?}");
        let id = mods_in(&mods).remove(0);
        let j = std::fs::read_to_string(mods.join(&id).join("mod.json")).unwrap();
        let key = id.trim_start_matches("skins-nucleus-");
        // the portrait is carried; the stock icon that is no picture is left out (default art), not fatal
        assert!(j.contains(&format!("\"csp\": \"skins/{key}/csp.gxtex\"")) && !j.contains("\"stock\""), "{j}");
        let g = std::fs::read(mods.join(&id).join(format!("files/skins/{key}/csp.gxtex"))).unwrap();
        assert_eq!((&g[..4], g.len()), (&b"GXTX"[..], 64 + 136 * 188 * 2));
        assert!(!log.iter().any(|l| l.contains("not carried to additive skins")), "{log:?}");
        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn nucleus_ice_climbers_need_their_nana() {
        let mods = tmp_mods("ic");
        let mut log = Vec::new();
        // Popo orange (colour 2) with Nana aqua (colour 2): one skin with its partner
        let r = install_costumes(&mods, &post(1), vec![cin(1, &["PlyPopo5KOr_Share_joint"]), cin(2, &["PlyNana5KAq_Share_joint"])], &|_| Ok(()), &mut |l| log.push(l));
        assert!(r.is_ok(), "{r:?} {log:?}");
        let m = mods_in(&mods);
        assert_eq!(m.len(), 1);
        let j = std::fs::read_to_string(mods.join(&m[0]).join("mod.json")).unwrap();
        assert!(j.contains("\"partner_file\": 2") && j.contains("PlyNana5KAq_Share_joint"), "{j}");
        // Zelda with her Sheik of the same colour: one skin with its partner
        let z = tmp_mods("zelda");
        let r = install_costumes(&z, &post(3), vec![cin(8, &["PlyZelda5KRe_Share_joint"]), cin(9, &["PlySeak5KRe_Share_joint"])], &|_| Ok(()), &mut |l| log.push(l));
        assert!(r.is_ok() && mods_in(&z).len() == 1, "{r:?} {log:?}");
        let _ = std::fs::remove_dir_all(&z);
        // Popo alone, Popo with a Nana of another colour, Nana alone: nothing installed
        for files in [
            vec![cin(3, &["PlyPopo5KGr_Share_joint"])],
            vec![cin(4, &["PlyPopo5KRe_Share_joint"]), cin(5, &["PlyNana5KYe_Share_joint"])],
            vec![cin(6, &["PlyNana5KWh_Share_joint"])],
            vec![cin(7, &["PlySeak5K_Share_joint"])],
        ] {
            let d = tmp_mods("ic_bad");
            let mut log = Vec::new();
            assert!(install_costumes(&d, &post(2), files, &|_| Ok(()), &mut |l| log.push(l)).is_err());
            assert!(mods_in(&d).is_empty(), "{log:?}");
            let _ = std::fs::remove_dir_all(&d);
        }
        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn nucleus_partner_pairing_never_guesses() {
        assert_eq!((name_stem("PlPpOr Jessie.dat"), name_stem("PlNnAq_Jessie.DAT.dat"), name_stem("Plume.dat")), ("jessie".to_string(), "jessie".to_string(), "plume".to_string()));
        let named = |id: i64, name: &str, sym: &str| CostumeIn { filename: name.into(), ..cin(id, &[sym]) };
        // two Nana aqua files: the one with Popo's stem pairs
        let d = tmp_mods("ic_stem");
        let mut log = Vec::new();
        let r = install_costumes(&d, &post(4), vec![named(1, "PlPpOr Ice.dat", "PlyPopo5KOr_Share_joint"), named(2, "PlNnAq Fire.dat", "PlyNana5KAq_Share_joint"), named(3, "PlNnAq Ice.dat", "PlyNana5KAq_Share_joint")], &|_| Ok(()), &mut |l| log.push(l));
        assert!(r.is_ok(), "{r:?} {log:?}");
        let m = mods_in(&d);
        assert_eq!(m.len(), 1);
        assert!(std::fs::read_to_string(d.join(&m[0]).join("mod.json")).unwrap().contains("\"partner_file\": 3"));
        let _ = std::fs::remove_dir_all(&d);
        // two Nana aqua files and no stem match: nothing, logged as ambiguous
        let d = tmp_mods("ic_amb");
        let mut log = Vec::new();
        let r = install_costumes(&d, &post(5), vec![named(1, "PlPpOr Ice.dat", "PlyPopo5KOr_Share_joint"), named(2, "PlNnAq Fire.dat", "PlyNana5KAq_Share_joint"), named(3, "PlNnAq Wind.dat", "PlyNana5KAq_Share_joint")], &|_| Ok(()), &mut |l| log.push(l));
        assert!(r.is_err() && mods_in(&d).is_empty());
        assert!(log.iter().any(|l| l.contains("stays retail: partner ambiguous")), "{log:?}");
        let _ = std::fs::remove_dir_all(&d);
        // two Popo orange and one Nana: only the Popo whose stem matches gets her; the other is ambiguous, not guessed
        let d = tmp_mods("ic_two_mains");
        let mut log = Vec::new();
        let r = install_costumes(&d, &post(6), vec![named(1, "PlPpOr Ice.dat", "PlyPopo5KOr_Share_joint"), named(2, "PlPpOr Fire.dat", "PlyPopo5KOr_Share_joint"), named(3, "PlNnAq Fire.dat", "PlyNana5KAq_Share_joint")], &|_| Ok(()), &mut |l| log.push(l));
        assert!(r.is_ok(), "{r:?} {log:?}");
        let m = mods_in(&d);
        assert_eq!(m.len(), 1);
        let j = std::fs::read_to_string(d.join(&m[0]).join("mod.json")).unwrap();
        assert!(j.contains("\"nucleus_file\": 2") && j.contains("\"partner_file\": 3"), "{j}");
        assert!(log.iter().any(|l| l.contains("file 1") && l.contains("partner ambiguous")), "{log:?}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
