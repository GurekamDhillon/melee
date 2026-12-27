//! Installing a downloaded Nucleus post (ports of gw_nucleus_install.h, gw_nucleus_loose.h and gw_nucleus_bundle.h).
//! Pure file work over what the worker downloaded; no network, no game state. Where each kind goes:
//!
//! * COSTUME: an additive skins_host skin per file (skins everywhere, plan Task 5): `mods/skins-nucleus-<sha16>/`
//!   through `skin_store::write_mod`, its identity the post id, the file id and the SHA-256 of the bytes; the fighter
//!   and colour typed by CONTENT (the archive's `Ply<Fighter>5K<Colour>_Share_joint`), as the C installer does. Ice
//!   Climbers and Zelda take their Nana / Sheik file from the same post as one unit. The Cosmetics catalog is no
//!   longer written (what is in it stays).
//! * STAGE SKIN / EFFECT / MENU / AUDIO (loose overrides): `mods/nucleus-<post>-<group>/{mod.json, files/<disc path>}`,
//!   each file identified by its CONTENT against the game's own copy (HSD public symbols, >= 55% alike, no structural
//!   symbol missing), written through a `.staging-*` folder swapped in whole; other mods replacing the same file are
//!   recorded in `conflicts` and turned off (the newest install wins); enabled for the next boot. The same layout and
//!   mod.json as the C, which `melee_data::modreg`'s overlay mounts.
//! * GD MOD ZIP (a post whose archive carries `mods/<id>/mod.json`): each folder to `mods/<id>/` (never the exe, never
//!   .exe/.py/.sha256/.zip, never a path outside the folder), a `.nucleus-bundle` marker so only this post's own
//!   earlier copy is ever replaced (the player's own folder of the same name is kept).
//! * Custom stages and MexManager fighter zips need the m-ex runtime (parity.md: not ported): refused with a reason.
use super::installed::{keep, turned_off};
use super::catalog::{self, has_ext, basename, stage_name, q, FIGHTERS, FC_AUDIO, FC_EFFECT, FC_MENU, FC_STAGE};
use std::path::Path;

/// The game's own files, read off the game thread (the worker's own disc handle).
pub struct Env<'a> {
    pub reference: &'a mut dyn FnMut(&str) -> Option<Vec<u8>>,
    pub can_commit: &'a dyn Fn() -> bool,
}

pub struct Post<'a> {
    pub id: i64,
    pub title: &'a str,
    pub author: &'a str,
    pub page: &'a str,
    pub updated: &'a str,
    pub installed_at: String,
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

/// Held while the mods folder is changed: one installer at a time, over all threads and all running games. The system
/// lets go of it when a game closes. Not to be taken twice. None: the folder cannot be written, which the change itself
/// then reports.
pub fn lock(mods: &Path) -> Option<std::fs::File> {
    std::fs::create_dir_all(mods).ok()?;
    let f = std::fs::File::options().create(true).truncate(false).write(true).open(mods.join(".write-lock")).ok()?;
    f.lock().ok()?;
    Some(f)
}

pub fn rmtree(p: &Path) {
    let _ = std::fs::remove_dir_all(p);
}

/// Move a finished staging folder over `to` in one rename (the old copy aside first, put back on failure).
pub fn swap_dir(from: &Path, to: &Path) -> bool {
    let had = to.is_dir();
    let old = to.with_file_name(format!(".staging-old-{}", to.file_name().unwrap_or_default().to_string_lossy()));
    if had {
        rmtree(&old);
        if std::fs::rename(to, &old).is_err() {
            return false;
        }
    }
    if std::fs::rename(from, to).is_err() {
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

fn enabled_lines(mods: &Path) -> Option<Vec<String>> {
    std::fs::read_to_string(mods.join("enabled.txt")).ok().map(|t| t.lines().map(|l| l.trim_end_matches([' ', '\r']).to_string()).collect())
}

/// Whether the mod is in the next-boot set (no enabled.txt: every mod is).
pub fn enabled_query(mods: &Path, id: &str) -> bool {
    enabled_lines(mods).is_none_or(|l| l.iter().any(|x| x.eq_ignore_ascii_case(id)))
}

/// Add / remove `id` in enabled.txt; with no enabled.txt everything is on: adding is a no-op, removing writes the
/// file with every other folder (`nc_enabled_edit` / `nc_enabled_materialize`). On also takes back a pending removal.
/// The caller holds [`lock`].
pub fn enabled_edit(mods: &Path, id: &str, on: bool, also_off: &[String]) -> std::io::Result<()> {
    if on {
        keep(mods, id)?;
    }
    let mut lines = match enabled_lines(mods) {
        Some(l) => l,
        None if on && also_off.is_empty() => return Ok(()),
        None => subdirs(mods).into_iter().filter(|n| !n.eq_ignore_ascii_case("targettest")).collect(),
    };
    lines.retain(|l| !l.is_empty() && !also_off.iter().any(|o| o.eq_ignore_ascii_case(l)) && (on || !l.eq_ignore_ascii_case(id)));
    if on && !lines.iter().any(|l| l.eq_ignore_ascii_case(id)) {
        lines.push(id.to_string());
    }
    let mut t = lines.join("\n");
    t.push('\n');
    super::queue::write_atomic(&mods.join("enabled.txt"), t.as_bytes())
}

/// Turn a mod on; what replaces the same files goes off (the newest wins), and those are named. The caller holds
/// [`lock`].
pub fn turn_on(mods: &Path, id: &str) -> std::io::Result<Vec<String>> {
    let (mut targets, own) = json_targets(mods, id);
    if targets.is_empty() {
        list_files(&mods.join(id).join("files"), "", 0, &mut targets);
    }
    let theirs = find_conflicts(mods, id, &targets);
    let off: Vec<String> = subdirs(mods).into_iter().filter(|n| [&own, &theirs].iter().any(|v| v.iter().any(|x| x.eq_ignore_ascii_case(n))) && enabled_query(mods, n)).collect();
    enabled_edit(mods, id, true, &off)?;
    Ok(off.into_iter().map(|o| meta(mods, &o).and_then(|j| Some(j.get("name")?.str()?.to_string())).unwrap_or(o)).collect())
}

fn list_files(dir: &Path, pre: &str, depth: usize, out: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = format!("{pre}{}", e.file_name().to_string_lossy());
        if !e.path().is_dir() {
            out.push(name);
        } else if depth < 8 {
            list_files(&e.path(), &format!("{name}/"), depth + 1, out);
        }
    }
}

/// A mod's mod.json.
pub fn meta(mods: &Path, id: &str) -> Option<crate::cosmetics_import::Json> {
    crate::cosmetics_import::Json::parse(&melee_core::inlimits::read_json_file(&mods.join(id).join("mod.json")).ok()?).ok()
}

fn json_targets(mods: &Path, id: &str) -> (Vec<String>, Vec<String>) {
    let Some(j) = meta(mods, id) else { return (vec![], vec![]) };
    let arr = |v: Option<&crate::cosmetics_import::Json>| -> Vec<String> {
        match v {
            Some(crate::cosmetics_import::Json::Arr(a)) => a.iter().filter_map(|s| s.str().map(|s| s.to_string())).collect(),
            _ => vec![],
        }
    };
    let nu = j.get("nucleus").or_else(|| j.get("local"));
    (arr(nu.and_then(|n| n.get("targets"))), arr(j.get("conflicts")))
}

/// Other mod folders that replace any of `targets` (their mod.json targets, or a files/<target> of their own) or
/// that list `id` as a conflict.
fn find_conflicts(mods: &Path, id: &str, targets: &[String]) -> Vec<String> {
    subdirs(mods)
        .into_iter()
        .filter(|n| !n.eq_ignore_ascii_case(id))
        .filter(|n| {
            let (theirs, conf) = json_targets(mods, n);
            targets.iter().any(|t| theirs.iter().any(|x| x.eq_ignore_ascii_case(t)) || mods.join(n).join("files").join(t).is_file()) || conf.iter().any(|c| c.eq_ignore_ascii_case(id))
        })
        .collect()
}

fn write(p: &Path, b: &[u8]) -> std::io::Result<()> {
    p.parent().map_or(Ok(()), std::fs::create_dir_all)?;
    std::fs::write(p, b)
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

/// Popo -> Nana, Zelda -> Sheik (FIGHTERS order).
fn costume_partner(f: usize) -> Option<usize> {
    match f {
        10 => Some(11),
        19 => Some(7),
        _ => None,
    }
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
pub fn install_costumes(mods: &Path, post: &Post, files: Vec<CostumeIn>, log: &mut dyn FnMut(String)) -> Result<Done, String> {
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
        let t = dat_costume(&f.data).map_err(|e| format!("Not a plain costume file: {e}.")).and_then(|(fighter, tok, col)| {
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
        let partner = match costume_partner(fighter) {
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
            first_err = "This skin crashes the game.".into();
            continue;
        }
        let prov = crate::skin_store::Provenance { title: costume_name(post.title, &f.color, several), author: post.author.to_string(), page_url: post.page.to_string() };
        match crate::skin_store::write_mod(mods, &src, &prov, &f.data, partner.as_ref().map(|p| p.0.data.as_slice()), f.csp.as_deref(), f.stock.as_deref()) {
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
                    // only the disk's trouble is news for the player
                    first_err = [DISK_FULL, NO_WRITE].into_iter().find(|r| *r == e).unwrap_or("Nothing in this post could be installed.").into();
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
}

const SIM_MIN: u32 = 55;
const STAGE_PROBE: [&str; 6] = ["GrNBa", "GrNLa", "GrSt", "GrOp", "GrPs", "GrIz"];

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
        return Ok(Plan { input: 0, group: "audio".into(), kind: "misc", targets: vec![path], what: bn.chars().take(40).collect(), note: String::new() });
    }
    if f.cat != FC_STAGE && f.cat != FC_EFFECT && f.cat != FC_MENU {
        return Err(catalog::cat_why_not(f.cat, false).into());
    }
    let cs = dat_symbols(&f.data).map_err(|e| format!("{bn}: {e}"))?;
    if f.cat == FC_STAGE {
        if !["map_head", "coll_data", "grGroundParam"].iter().all(|s| cs.iter().any(|c| c == s)) {
            return Err(format!("{bn} is not a stage file (no map_head / coll_data / grGroundParam)"));
        }
        let stem = f.stem.split('.').next().unwrap_or("").to_string();
        let ext = if has_ext(&f.stem, ".usd") { ".usd" } else { ".dat" };
        let (mut best, mut bsim, mut hint) = (String::new(), -1i64, -1i64);
        let cands: Vec<&str> = std::iter::once(stem.as_str()).chain(STAGE_PROBE.iter().copied().filter(|c| *c != stem)).filter(|c| !c.is_empty()).collect();
        for (i, cand) in cands.iter().enumerate() {
            let Some(rb) = (env.reference)(&format!("{cand}.dat")) else { continue };
            let Ok(rs) = dat_symbols(&rb) else { continue };
            let (sim, miss) = similarity(&cs, &rs);
            let first = i == 0 && !stem.is_empty();
            if first {
                hint = if miss == 0 { sim as i64 } else { 0 };
            }
            if miss == 0 && sim as i64 > bsim {
                bsim = sim as i64;
                best = cand.to_string();
            }
            if first && miss == 0 && sim >= SIM_MIN {
                break; // the name told the truth
            }
        }
        if bsim < SIM_MIN as i64 {
            return Err(if stem.is_empty() { format!("{bn}: could not tell which stage this is") } else { format!("{bn} does not look like {} (it matches {}% of the game's own file)", stage_name(&stem), hint.max(0)) });
        }
        let note = if !stem.is_empty() && stem != best { format!("{bn} is named {stem} but is really {} - installed as {}", stage_name(&best), stage_name(&best)) } else { String::new() };
        let fam = if best.starts_with("GrPs") && best.len() == 5 { "GrPs".to_string() } else { best.clone() };
        return Ok(Plan { input: 0, group: format!("stage-{}", fam.to_ascii_lowercase()), kind: "stage", targets: vec![format!("{best}{ext}")], what: stage_name(&best).chars().take(47).collect(), note });
    }
    // an effect or a menu file: the game's own copy of the same name exists and has this file's structure
    let target = f.stem.clone();
    if target.is_empty() {
        return Err(format!("{bn}: not a game file name"));
    }
    let rb = (env.reference)(&target).ok_or(format!("this game has no {target} to replace"))?;
    let rs = dat_symbols(&rb).map_err(|_| format!("the game's {target} could not be read"))?;
    let (sim, miss) = similarity(&cs, &rs);
    if miss > 0 {
        return Err(format!("{bn} lacks {miss} part{} the game's own {target} has", if miss == 1 { "" } else { "s" }));
    }
    if sim < SIM_MIN {
        return Err(format!("{bn} does not look like the game's {target} ({sim}% alike)"));
    }
    let note = if f.cat == FC_MENU { format!("menu files are global: only one mod can replace {target}") } else { String::new() };
    Ok(Plan { input: 0, group: if f.cat == FC_EFFECT { "fx" } else { "menu" }.into(), kind: "misc", targets: vec![target.clone()], what: target, note })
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

pub fn install_loose(mods: &Path, post: &Post, input: &[LooseIn], env: &mut Env, log: &mut dyn FnMut(String)) -> Result<Done, String> {
    let mut plans: Vec<Plan> = Vec::new();
    let mut first_err = String::new();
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
                if first_err.is_empty() {
                    first_err = e;
                }
            }
        }
    }
    let mut groups: Vec<String> = Vec::new();
    for p in &plans {
        if !groups.contains(&p.group) {
            groups.push(p.group.clone());
        }
    }
    let (mut installed, mut off, wanted) = (0, Vec::<String>::new(), groups.len());
    for g in groups {
        let mut sub: Vec<&Plan> = plans.iter().filter(|p| p.group == g).take(64).collect();
        // prefix-named stages (GrPs ...) read the .usd on an American disc: the .dat is mirrored there unless the post has one
        let mut extra: Vec<(usize, String)> = Vec::new();
        for (k, p) in sub.iter().enumerate() {
            let t = &p.targets[0];
            if p.kind == "stage" && t.ends_with(".dat") {
                let stem = &t[..t.len() - 4];
                let want = format!("{stem}.usd");
                if catalog::STAGE_USD_STEMS.contains(&stem) && !sub.iter().any(|o| o.targets[0] == want) {
                    extra.push((k, want));
                }
            }
        }
        let cat = if g.starts_with("stage") { "stage" } else { g.as_str() };
        let mod_id = format!("nucleus-{}-{g}", post.id);
        let grp_name = sub[0].what.clone();
        let mut title: String = if post.title.is_empty() { if cat == "stage" { "Stage skin" } else { "Nucleus mod" }.into() } else { post.title.chars().take(60).collect() };
        if cat == "stage" && !title.contains(&grp_name) {
            title += &format!(" ({})", grp_name.chars().take(28).collect::<String>());
        }
        let stage_dir = mods.join(format!(".staging-{mod_id}"));
        let final_dir = mods.join(&mod_id);
        let _lock = lock(mods);
        rmtree(&stage_dir);
        let mut targets: Vec<String> = Vec::new();
        let mut wrote = Ok(());
        let mut nf = 0;
        for (k, p) in sub.iter().enumerate() {
            let data = &input[p.input].data;
            let mut ts = p.targets.clone();
            ts.extend(extra.iter().filter(|e| e.0 == k).map(|e| e.1.clone()));
            for t in ts {
                wrote = wrote.and_then(|_| write(&stage_dir.join("files").join(&t), data));
                nf += 1;
                targets.push(t);
            }
        }
        if let Err(e) = wrote {
            rmtree(&stage_dir);
            if first_err.is_empty() {
                first_err = io_reason(&e).into();
            }
            continue;
        }
        let conf = find_conflicts(mods, &mod_id, &targets);
        let desc = format!(
            "By {}. From SSBM Nucleus: {}/post/{}.{}",
            if post.author.is_empty() { "unknown" } else { post.author },
            catalog::SITE,
            post.id,
            match cat {
                "stage" => " Online, both players need the same skin for the stage to be offered.",
                "menu" => " Menu files are global: one active per file.",
                _ => "",
            }
        );
        let files_json: Vec<String> = sub.iter().map(|p| format!("{{\"id\": {}, \"size\": {}, \"fnv64\": \"{:016x}\"}}", input[p.input].file_id, input[p.input].data.len(), fnv64(&input[p.input].data))).collect();
        let json = format!(
            "{{\n  \"id\": {},\n  \"name\": {},\n  \"version\": {},\n  \"kind\": {},\n  \"authors\": {},\n  \"description\": {},\n  \"conflicts\": [{}]{},\n    \"category\": {},\n    \"stage\": {},\n    \"targets\": [{}],\n    \"files\": [{}]\n  }}\n}}\n",
            q(&mod_id),
            q(&title),
            q(post.updated),
            q(sub[0].kind),
            q(post.author),
            q(&desc),
            conf.iter().take(16).map(|c| q(c)).collect::<Vec<_>>().join(", "),
            source_json(post),
            q(cat),
            q(if cat == "stage" { &grp_name } else { "" }),
            targets.iter().map(|t| q(t)).collect::<Vec<_>>().join(", "),
            files_json.join(", ")
        );
        sub.clear();
        if let Err(e) = write(&stage_dir.join("mod.json"), json.as_bytes()) {
            rmtree(&stage_dir);
            first_err = io_reason(&e).into();
            continue;
        }
        if !(env.can_commit)() {
            rmtree(&stage_dir);
            first_err = "Install stopped: you went online or the game is closing. Try again offline.".into();
            break;
        }
        if !swap_dir(&stage_dir, &final_dir) {
            rmtree(&stage_dir);
            first_err = "The old copy is in use. Restart the game first.".into();
            continue;
        }
        // on for the next boot; whatever else replaces the same files goes off (the newest install wins)
        match turn_on(mods, &mod_id) {
            Ok(names) => off.extend(names),
            Err(e) => log(format!("install {}: could not update enabled.txt: {e}", post.id)),
        }
        installed += 1;
        log(format!("install {}: {mod_id}: {nf} file(s) for {grp_name}", post.id));
    }
    if installed == 0 {
        return Err(if first_err.is_empty() { "Nothing in this post could be installed.".into() } else { first_err });
    }
    let note = off.first().map_or(String::new(), |n| turned_off(n));
    let msg = format!("Installed {installed} mod{}. Restart the game to use {}. {note}", if installed == 1 { "" } else { "s" }, if installed == 1 { "it" } else { "them" });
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
        let stage = mods.join(format!(".staging-{id}"));
        rmtree(&stage);
        let mut n = 0;
        let pre = format!("mods/{id}/");
        for e in zip.entries.iter().filter(|e| e.name.len() > pre.len() && e.name.get(..pre.len()).is_some_and(|p| p.eq_ignore_ascii_case(&pre))) {
            let rel = &e.name[pre.len()..];
            if rel.ends_with('/') || !bundle_writable(rel) {
                continue;
            }
            if !rel_ok(rel) {
                rmtree(&stage);
                return Err(format!("The zip has an unsafe path ({}).", e.name));
            }
            let data = zip.read(e).map_err(|err| {
                rmtree(&stage);
                format!("Could not unpack {}: {err}.", e.name)
            })?;
            total += data.len();
            if total > 512 << 20 {
                rmtree(&stage);
                return Err("This zip is too big to install at once.".into());
            }
            if let Err(e) = write(&stage.join(rel), &data) {
                rmtree(&stage);
                return Err(io_reason(&e).into());
            }
            n += 1;
        }
        if write(&stage.join(".nucleus-bundle"), tag.as_bytes()).is_err() || !(env.can_commit)() {
            rmtree(&stage);
            return Err("Install stopped: you went online or the game is closing. Try again offline.".into());
        }
        if !swap_dir(&stage, &dest) {
            rmtree(&stage);
            return Err(format!("Cannot put {id} in the mods folder."));
        }
        off.extend(turn_on(mods, id).map_err(|_| format!("Installed {id} but could not enable it in enabled.txt."))?);
        log(format!("bundle: mods/{id}: {n} files"));
        done.push(id.clone());
    }
    if done.is_empty() {
        return Err(format!("Nothing new to install: {} {} already in your mods folder from somewhere else.", kept[0], if kept.len() > 1 { "and the others are" } else { "is" }));
    }
    let mut msg = format!("Installed {} mod{} ({}). Restart the game to use {}.", done.len(), if done.len() == 1 { "" } else { "s" }, done.join(", "), if done.len() == 1 { "it" } else { "them" });
    for k in &kept {
        msg += &format!(" Kept your own {k}.");
    }
    Ok(Done { msg, note: off.first().map_or(String::new(), |n| turned_off(n)), good: done.len(), bad: kept.len() })
}

/// A crash mid-install leaves `.staging-*` folders: removed at the next start. The old copy goes back where the crash
/// came between the two renames of [`swap_dir`]. The caller holds [`lock`].
pub fn clean_staging(mods: &Path) -> usize {
    let mut n = 0;
    if let Ok(rd) = std::fs::read_dir(mods) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(".staging-") && e.path().is_dir() {
                let back = name.strip_prefix(".staging-old-").map(|id| mods.join(id)).filter(|to| !to.exists());
                if back.is_none_or(|to| std::fs::rename(e.path(), to).is_err()) {
                    rmtree(&e.path());
                }
                n += 1;
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    fn dat(syms: &[&str]) -> Vec<u8> {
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
        let dir = std::env::temp_dir().join(format!("nc-loose-{}", std::process::id()));
        rmtree(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let game = dat(&["map_head", "coll_data", "grGroundParam", "a_image", "x"]);
        let skin = dat(&["map_head", "coll_data", "grGroundParam", "b_image", "x"]);
        let post = Post { id: 7, title: "Pumpkin", author: "a", page: "p", updated: "u", installed_at: "i".into() };
        let input = [LooseIn { file_id: 1, cat: FC_STAGE, filename: "Pumpkin - GrOp.dat".into(), stem: "GrOp.dat".into(), data: skin }];
        let mut reference = |p: &str| (p == "GrOp.dat").then(|| game.clone());
        let mut env = Env { reference: &mut reference, can_commit: &|| true };
        let mut logs = Vec::new();
        let r = install_loose(&dir, &post, &input, &mut env, &mut |l| logs.push(l));
        assert!(r.is_ok(), "{r:?} {logs:?}");
        assert!(dir.join("nucleus-7-stage-grop/files/GrOp.dat").is_file());
        assert!(dir.join("nucleus-7-stage-grop/mod.json").is_file());
        rmtree(&dir);
    }
    /// Loose, as a zip: whatever replaced the same file goes off and is named by its title.
    #[test]
    fn newest_wins_for_every_install() {
        let t = super::super::installed::tests::Tmp::new("install-newest");
        let tune = || [&b" HALPST"[..], &[0; 40]].concat();
        let mut reference = |p: &str| (p == "audio/x.hps").then(Vec::new);
        let mut env = Env { reference: &mut reference, can_commit: &|| true };
        let mut loose = |id, title| {
            let input = [LooseIn { file_id: 1, cat: FC_AUDIO, filename: "x.hps".into(), stem: String::new(), data: tune() }];
            install_loose(&t.0, &Post { id, title, author: "a", page: "", updated: "", installed_at: String::new() }, &input, &mut env, &mut |_| {}).unwrap().note
        };
        assert_eq!((loose(1, "Slow Waltz"), loose(2, "Fast Waltz")), (String::new(), "Turned off Slow Waltz: it replaces the same file.".to_string()));
        assert!(!enabled_query(&t.0, "nucleus-1-audio") && enabled_query(&t.0, "nucleus-2-audio"));
        let zip = crate::cosmetics_import::tests::zip(&[("mods/pack/mod.json", b"{}"), ("mods/pack/files/audio/x.hps", &tune())]);
        let r = install_bundle(&t.0, &post(3), crate::cosmetics_import::Zip::parse(zip).unwrap(), &mut env, &mut |_| {}).unwrap();
        assert_eq!((r.note.as_str(), r.good), ("Turned off Fast Waltz: it replaces the same file.", 1));
        assert!(!enabled_query(&t.0, "nucleus-2-audio") && enabled_query(&t.0, "pack"));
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
    }
    /// Two installers on one skin at once: the second waits and finds it done.
    #[test]
    fn two_installers_of_one_skin_do_not_meet() {
        let t = super::super::installed::tests::Tmp::new("race");
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(|| (0..5).for_each(|_| assert_eq!(install_costumes(&t.0, &post(1), vec![cin(1, &["PlyFox5K_Share_joint"])], &mut |_| {}).unwrap().bad, 0)));
            }
        });
        assert_eq!(subdirs(&t.0).len(), 1);
        assert!(!std::fs::read_dir(&t.0).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".staging-")));
    }
    #[test]
    fn some_of_a_post_is_counted() {
        let t = super::super::installed::tests::Tmp::new("some");
        let files = vec![cin(1, &["PlyFox5K_Share_joint"]), cin(2, &["PlyFox5KGr_Share_joint"]), cin(3, &["nothing"])];
        let r = install_costumes(&t.0, &post(1), files, &mut |_| {}).unwrap();
        assert_eq!((r.good, r.bad), (2, 1));
    }
    #[test]
    fn a_full_disk_says_so() {
        assert_eq!(io_reason(&std::io::ErrorKind::StorageFull.into()), DISK_FULL);
        // a mods folder that is a file
        let t = super::super::installed::tests::Tmp::new("full");
        t.put("mods", "");
        let r = install_costumes(&t.0.join("mods"), &post(1), vec![cin(1, &["PlyFox5K_Share_joint"])], &mut |_| {});
        assert_eq!(r.unwrap_err(), NO_WRITE);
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
        Post { id, title: "Jessie - Princess Peach", author: "SSBM Textures", page: "https://ssbmnucleus.net/post/12816/x", updated: "", installed_at: String::new() }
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
        let r = install_costumes(&mods, &post(12816), vec![f], &mut |l| log.push(l));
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
        let r = install_costumes(&mods, &post(12816), vec![f], &mut |l| log.push(l));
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
        let r = install_costumes(&mods, &post(1), vec![cin(1, &["PlyPopo5KOr_Share_joint"]), cin(2, &["PlyNana5KAq_Share_joint"])], &mut |l| log.push(l));
        assert!(r.is_ok(), "{r:?} {log:?}");
        let m = mods_in(&mods);
        assert_eq!(m.len(), 1);
        let j = std::fs::read_to_string(mods.join(&m[0]).join("mod.json")).unwrap();
        assert!(j.contains("\"partner_file\": 2") && j.contains("PlyNana5KAq_Share_joint"), "{j}");
        // Zelda with her Sheik of the same colour: one skin with its partner
        let z = tmp_mods("zelda");
        let r = install_costumes(&z, &post(3), vec![cin(8, &["PlyZelda5KRe_Share_joint"]), cin(9, &["PlySeak5KRe_Share_joint"])], &mut |l| log.push(l));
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
            assert!(install_costumes(&d, &post(2), files, &mut |l| log.push(l)).is_err());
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
        let r = install_costumes(&d, &post(4), vec![named(1, "PlPpOr Ice.dat", "PlyPopo5KOr_Share_joint"), named(2, "PlNnAq Fire.dat", "PlyNana5KAq_Share_joint"), named(3, "PlNnAq Ice.dat", "PlyNana5KAq_Share_joint")], &mut |l| log.push(l));
        assert!(r.is_ok(), "{r:?} {log:?}");
        let m = mods_in(&d);
        assert_eq!(m.len(), 1);
        assert!(std::fs::read_to_string(d.join(&m[0]).join("mod.json")).unwrap().contains("\"partner_file\": 3"));
        let _ = std::fs::remove_dir_all(&d);
        // two Nana aqua files and no stem match: nothing, logged as ambiguous
        let d = tmp_mods("ic_amb");
        let mut log = Vec::new();
        let r = install_costumes(&d, &post(5), vec![named(1, "PlPpOr Ice.dat", "PlyPopo5KOr_Share_joint"), named(2, "PlNnAq Fire.dat", "PlyNana5KAq_Share_joint"), named(3, "PlNnAq Wind.dat", "PlyNana5KAq_Share_joint")], &mut |l| log.push(l));
        assert!(r.is_err() && mods_in(&d).is_empty());
        assert!(log.iter().any(|l| l.contains("stays retail: partner ambiguous")), "{log:?}");
        let _ = std::fs::remove_dir_all(&d);
        // two Popo orange and one Nana: only the Popo whose stem matches gets her; the other is ambiguous, not guessed
        let d = tmp_mods("ic_two_mains");
        let mut log = Vec::new();
        let r = install_costumes(&d, &post(6), vec![named(1, "PlPpOr Ice.dat", "PlyPopo5KOr_Share_joint"), named(2, "PlPpOr Fire.dat", "PlyPopo5KOr_Share_joint"), named(3, "PlNnAq Fire.dat", "PlyNana5KAq_Share_joint")], &mut |l| log.push(l));
        assert!(r.is_ok(), "{r:?} {log:?}");
        let m = mods_in(&d);
        assert_eq!(m.len(), 1);
        let j = std::fs::read_to_string(d.join(&m[0]).join("mod.json")).unwrap();
        assert!(j.contains("\"nucleus_file\": 2") && j.contains("\"partner_file\": 3"), "{j}");
        assert!(log.iter().any(|l| l.contains("file 1") && l.contains("partner ambiguous")), "{log:?}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
