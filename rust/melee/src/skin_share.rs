//! The skeleton verdict for sourced skins_host skins (skins everywhere, Task 2): only a skin whose joint trees equal
//! its `like` colour's vanilla costume's may leave this machine (reports, the exchange, the .slp key, overrides,
//! renders). The rule is Cosmetics' (`cosmetics::check`: same joint trees and constraints, same transform flags,
//! bit-identical rest pose, a sound archive); a skin that fails stays a local costume, as a Cosmetics skin that fails
//! is never mounted.
//!
//! Verdicts are cached by the skin's SHA-256 in `<mods>/.skins/verdicts.json` (`{rule, entries: {"<sha hex>": {ok,
//! note, slot, partner}}}`); a cache written under another [`SHARE_RULE`] is ignored and every row recomputed.
//!
//! Reference (behaviour only, nothing copied): Melee Unlocked 1.0.0 as forked by Nucleus (GPL-3.0-or-later),
//! `docs/cosmetic-imports.md:201-214` (a skin stays on online only when its skeleton equals the standard costume's)
//! and `port/runtime/host/cosmetic_mods.cpp` (`kOnlineRule`: the saved verdict carries a rule version).
use crate::cosmetics_import::Json;
use melee_engine::skins_host::{hex32, ShareRow, SkinSource};
#[cfg(test)]
use melee_engine::skins_host::PartnerSource;
use std::path::{Path, PathBuf};

/// The verdict rule's version. Bump it when `cosmetics::check` changes what passes: every cached verdict is then redone.
/// 2 (Dec 12): the skinning / classical-scale / dirty joint bits are presentation (cosmetics::RENDER_FLAGS).
/// 3 (Dec 12): in the rest pose, -0.0 equals +0.0 (cosmetics::same_rest); nothing else changes.
/// 4 (Dec 13): the fail-open gaps closed (cosmetics::check): every `*_joint` tree, constraint (RObj) chains, HIDDEN /
/// MTX_DIRTY compared and PTCL refused, the archive's tables, pointers, externs and shared memory, HSD class names;
/// CLASSICAL_SCALE free only on non-root joints of scale exactly 1 (MEP-1's rule, cosmetics::classical_scale_free).
pub const SHARE_RULE: u32 = 6;

/// The oldest verdict rule that may light ONLINE SAFE (owner decision, Dec 12: the skins-judge-v4 rule). Under an older
/// [`SHARE_RULE`] every sourced skin stays local only (OFFLINE ONLY on the select, never announced by the exchange,
/// never a port override); bumping SHARE_RULE to 4 lights it with no other change.
pub const ONLINE_SAFE_RULE: u32 = 4;

/// The verdicts as the game uses them under `rule`: unchanged from [`ONLINE_SAFE_RULE`] on, all local only before.
pub fn clamp(verdicts: Vec<bool>, rule: u32) -> Vec<bool> {
    if rule >= ONLINE_SAFE_RULE {
        return verdicts;
    }
    let n = verdicts.iter().filter(|v| **v).count();
    if n > 0 {
        eprintln!("skins: {n} skin(s) pass the skeleton check under rule {rule}: kept OFFLINE ONLY until rule {ONLINE_SAFE_RULE}");
    }
    vec![false; verdicts.len()]
}

/// The largest costume file judged (as skins_host hashes).
const MAX_DAT: usize = 8 << 20;

/// A retail fighter's costume file for colour `colour` (`PlFxNr.dat`), None outside the retail table.
pub fn slot_file(fk: i32, colour: i32) -> Option<String> {
    let f = crate::nucleus::catalog::FIGHTERS.get(usize::try_from(fk).ok()?)?;
    let c = f.colours.split(',').nth(usize::try_from(colour).ok()?)?;
    Some(format!("Pl{}{}.dat", f.pl, c))
}

/// The verdict of each `(fk, index, skin file, like-colour slot file)`: Ok(joints) or why the skin is local only.
pub fn verdicts(rows: &[(i32, i32, PathBuf, String)], vanilla: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Vec<((i32, i32), Result<usize, String>)> {
    rows.iter()
        .map(|(fk, idx, path, slot)| {
            let r = (|| {
                let skin = melee_core::inlimits::read_capped(path, MAX_DAT).map_err(|e| format!("{}: {e}", path.display()))?;
                let v = vanilla(slot).ok_or_else(|| format!("{slot} is not on the disc"))?;
                crate::cosmetics::check(&v, &skin)
            })();
            ((*fk, *idx), r)
        })
        .collect()
}

/// One cached verdict.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub ok: bool,
    pub note: String,
    /// The vanilla file it was judged against, and the partner's hash (both must match for the entry to apply).
    pub slot: String,
    pub partner: String,
}

/// `<mods>/.skins/verdicts.json`, and `<mods>/.looks/stage-checks.json` (stage_check.rs, which has a rule of its own).
#[derive(Default, Debug)]
pub struct Cache {
    pub entries: std::collections::BTreeMap<String, Entry>,
}

impl Cache {
    /// The cache at `path`; empty when missing, unreadable, or written under another rule.
    pub fn load(path: &Path, rule: u32) -> Cache {
        let mut c = Cache::default();
        let Ok(b) = melee_core::inlimits::read_capped(path, 4 << 20) else { return c };
        let Ok(j) = Json::parse(&String::from_utf8_lossy(&b)) else { return c };
        if !matches!(j.get("rule"), Some(Json::Num(n)) if *n == rule as f64) {
            return c;
        }
        if let Some(Json::Obj(es)) = j.get("entries") {
            for (k, v) in es {
                let s = |key: &str| v.get(key).and_then(Json::str).unwrap_or("").to_string();
                if SkinSource::parse_hex(k).is_some() {
                    c.entries.insert(k.to_ascii_lowercase(), Entry { ok: v.get("ok").is_some_and(Json::truthy), note: s("note"), slot: s("slot"), partner: s("partner") });
                }
            }
        }
        c
    }

    /// Write-then-rename (a failed write leaves the old cache, which is only a cache).
    pub fn save(&self, path: &Path, rule: u32) {
        let esc = |s: &str| s.chars().flat_map(|ch| match ch {
            '"' => vec!['\\', '"'],
            '\\' => vec!['\\', '\\'],
            c if (c as u32) < 0x20 => vec![' '],
            c => vec![c],
        }).collect::<String>();
        let mut t = format!("{{\"rule\": {rule}, \"entries\": {{");
        for (i, (k, e)) in self.entries.iter().enumerate() {
            t += &format!(
                "{}\n  \"{k}\": {{\"ok\": {}, \"note\": \"{}\", \"slot\": \"{}\", \"partner\": \"{}\"}}",
                if i > 0 { "," } else { "" },
                e.ok,
                esc(&e.note),
                esc(&e.slot),
                esc(&e.partner)
            );
        }
        t += "\n}}\n";
        let _ = crate::nucleus::queue::write_atomic(path, t.as_bytes());
    }
}

/// Held from reading the verdicts to writing them: an installer's thread and the netplay check judge at the same time.
static VERDICTS: melee_engine::arena::SysStatic<()> = melee_engine::arena::SysStatic::new(|| ());

/// The judge skins_host runs at build: one verdict per sourced row (main file, and the partner file when there is
/// one: both must pass). Cached verdicts are reused; new ones are written back when `cache` is given. Logs one line
/// per local-only row.
pub fn judge(rows: &[ShareRow], cache: Option<&Path>, vanilla: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Vec<bool> {
    VERDICTS.with(|_| judge_locked(rows, cache, vanilla))
}

fn judge_locked(rows: &[ShareRow], cache: Option<&Path>, vanilla: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Vec<bool> {
    let mut c = cache.map(|p| Cache::load(p, SHARE_RULE)).unwrap_or_default();
    let mut dirty = false;
    let out = rows
        .iter()
        .map(|r| {
            let key = r.source.hex();
            let slot = slot_file(r.fk, r.like).unwrap_or_default();
            let partner = r.source.partner.map(|p| hex32(&p.sha256)).unwrap_or_default();
            let e = match c.entries.get(&key).filter(|e| e.slot == slot && e.partner == partner && !slot.is_empty()) {
                Some(e) => e.clone(),
                None => {
                    let e = decide(r, &slot, vanilla);
                    // a disc that cannot be read is not a verdict on the skin: not cached
                    if !slot.is_empty() && !e.note.contains("is not on the disc") {
                        c.entries.insert(key, e.clone());
                        dirty = true;
                    }
                    e
                }
            };
            if !e.ok {
                eprintln!("skins: {} local only: {}", r.source.short(), e.note);
            }
            e.ok
        })
        .collect();
    if let (true, Some(p)) = (dirty, cache) {
        c.save(p, SHARE_RULE);
    }
    out
}

fn decide(r: &ShareRow, slot: &str, vanilla: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Entry {
    let partner = r.source.partner.map(|p| hex32(&p.sha256)).unwrap_or_default();
    let fail = |note: String| Entry { ok: false, note, slot: slot.to_string(), partner: partner.clone() };
    if slot.is_empty() {
        return fail("not a retail fighter's costume (no vanilla skeleton to compare)".into());
    }
    // a fighter with a partner (Popo, Zelda) shares only as one unit with a named, present partner file
    if r.partner_fk >= 0 && (r.pfile.is_none() || r.source.partner.is_none()) {
        return fail("no partner file (Nana / Sheik) with it".into());
    }
    if r.partner_fk < 0 && (r.pfile.is_some() || r.source.partner.is_some()) {
        return fail("a partner file on a fighter without a partner".into());
    }
    let mut rows = vec![(r.fk, r.index, r.file.clone(), slot.to_string())];
    if let Some(p) = &r.pfile {
        match slot_file(r.partner_fk, r.like) {
            Some(ps) => rows.push((r.partner_fk, r.index, p.clone(), ps)),
            None => return fail("the partner has no vanilla costume to compare".into()),
        }
    }
    let mut joints = 0;
    for ((_, _), v) in verdicts(&rows, vanilla) {
        match v {
            Ok(n) => joints += n,
            Err(e) => return fail(e),
        }
    }
    Entry { ok: true, note: format!("{joints} joints match"), slot: slot.to_string(), partner }
}

/// Point skins_host's judge at the disc at `iso` (the vanilla costumes, read once each when the registry is built) and
/// the verdict cache under `mods`. No disc: every sourced row stays local only.
pub fn install(mods: &Path, iso: Option<String>) {
    let cache = mods.join(".skins").join("verdicts.json");
    melee_engine::skins_host::set_share_judge(Some(Box::new(move |rows: &[ShareRow]| {
        let mut disc = iso.as_deref().and_then(|p| melee_engine::gcm::Gcm::open(p).ok());
        let mut vanilla = |f: &str| disc.as_mut().and_then(|d| d.read(f).ok());
        clamp(judge(rows, Some(&cache), &mut vanilla), SHARE_RULE)
    })));
}

fn safe_rel(p: &str) -> bool {
    !p.is_empty() && !p.starts_with(['/', '\\']) && !p.contains(':') && !p.contains("..")
}

/// Whether every costume in `<mods_dir>/<mod_id>/mod.json` is sourced and passes [`SHARE_RULE`] (>= [`ONLINE_SAFE_RULE`]).
/// Checks `<mods_dir>/.skins/verdicts.json` first; uncached entries are judged against `iso` (when given) and cached.
/// Fail-closed: returns `false` on any missing/unsourced costume, unreadable file, or missing verdict without `iso`.
pub fn mod_is_shareable(mods_dir: &Path, mod_id: &str, iso: Option<&str>) -> bool {
    if SHARE_RULE < ONLINE_SAFE_RULE {
        return false;
    }
    let mod_dir = mods_dir.join(mod_id);
    let Ok(bytes) = melee_core::inlimits::read_capped(&mod_dir.join("mod.json"), 1 << 20) else { return false };
    let Ok(j) = Json::parse(&String::from_utf8_lossy(&bytes)) else { return false };
    let Some(skin) = j.get("skin") else { return false };
    // a costume's own fighter, or the one of them all
    let fighter = |c: &Json| {
        let pl = melee_script::geno::registry::target_file(c.get("target").or(skin.get("target"))?.get("retail")?.str()?);
        melee_script::geno::registry::VANILLA.iter().position(|v| format!("Pl{}.dat", v.0).eq_ignore_ascii_case(&pl))
    };
    let Some(Json::Arr(costumes)) = skin.get("costumes") else { return false };
    if costumes.is_empty() {
        return false;
    }
    let cache_path = mods_dir.join(".skins").join("verdicts.json");
    let cache = VERDICTS.with(|_| Cache::load(&cache_path, SHARE_RULE));
    let payload = mod_dir.join("files");
    let mut missing = Vec::new();
    for (idx, c) in costumes.iter().enumerate() {
        let Some(fk) = fighter(c) else { return false };
        let partner_fk = crate::skin_store::partner_of(fk).map_or(-1, |p| p as i32);
        let fk = fk as i32;
        let Some(rel) = c.get("file").and_then(Json::str).filter(|p| safe_rel(p)) else { return false };
        let like = match c.get("like") {
            None => 0,
            Some(Json::Num(n)) if *n >= 0.0 && *n <= 32.0 && n.fract() == 0.0 => *n as i32,
            _ => return false,
        };
        let Some(source) = crate::skin_store::costume_source(c) else { return false };
        let pfile = match (partner_fk >= 0, c.get("partner"), source.partner) {
            (false, None, None) => None,
            (true, Some(po), Some(_)) => {
                let Some(prel) = po.get("file").and_then(Json::str).filter(|p| safe_rel(p)) else { return false };
                Some(payload.join(prel))
            }
            _ => return false,
        };
        let Some(slot) = slot_file(fk, like) else { return false };
        let sha_hex = source.hex();
        let partner_hex = source.partner.map(|p| hex32(&p.sha256)).unwrap_or_default();
        if let Some(e) = cache.entries.get(&sha_hex).filter(|e| e.slot == slot && e.partner == partner_hex) {
            if !e.ok {
                return false;
            }
            continue;
        }
        missing.push(ShareRow {
            fk,
            index: idx as i32,
            like,
            file: payload.join(rel),
            partner_fk,
            pfile,
            source,
        });
    }
    if missing.is_empty() {
        return true;
    }
    let Some(iso_p) = iso else { return false };
    let mut disc = melee_engine::gcm::Gcm::open(iso_p).ok();
    let mut vanilla = |f: &str| disc.as_mut().and_then(|d| d.read(f).ok());
    clamp(judge(&missing, Some(&cache_path), &mut vanilla), SHARE_RULE).into_iter().all(|ok| ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn online_safe_waits_for_rule_4() {
        assert_eq!(clamp(vec![true, false, true], 3), [false, false, false]);
        assert_eq!(clamp(vec![true, false, true], ONLINE_SAFE_RULE), [true, false, true]);
        assert_eq!(clamp(vec![true], 5), [true]);
        // this build's rule: nothing online safe before skins-judge-v4 bumps it
        let now = clamp(vec![true; 4], SHARE_RULE);
        assert_eq!(now.iter().any(|v| *v), SHARE_RULE >= 4);
    }

    /// A minimal HSD archive: one `<sym>_Share_joint` root over a chain of three joints, the second translated by
    /// `trans`, and `tex` trailing data bytes (a stand-in for texture data, which the rule ignores).
    fn dat(trans: f32, tex: u8) -> Vec<u8> {
        let mut body = Vec::new();
        for i in 0..3usize {
            let mut j = [0u8; 0x40];
            let child = if i + 1 < 3 { (i + 1) * 0x40 } else { 0 };
            j[8..12].copy_from_slice(&(child as u32).to_be_bytes());
            j[4..8].copy_from_slice(&1u32.to_be_bytes());
            j[0x2C..0x30].copy_from_slice(&(trans * i as f32).to_bits().to_be_bytes());
            body.extend_from_slice(&j);
        }
        body.extend_from_slice(&[tex; 32]);
        let name = b"PlyFox5K_Share_joint\0";
        let mut f = vec![0u8; 0x20];
        // the relocation table lists the two child pointers
        let total = 0x20 + body.len() + 8 + 8 + name.len();
        f[0..4].copy_from_slice(&(total as u32).to_be_bytes());
        f[4..8].copy_from_slice(&(body.len() as u32).to_be_bytes());
        f[8..12].copy_from_slice(&2u32.to_be_bytes());
        f[12..16].copy_from_slice(&1u32.to_be_bytes());
        f.extend_from_slice(&body);
        f.extend_from_slice(&8u32.to_be_bytes());
        f.extend_from_slice(&0x48u32.to_be_bytes());
        f.extend_from_slice(&[0; 8]);
        f.extend_from_slice(name);
        f
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("skin_share_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn row(file: PathBuf, bytes: &[u8]) -> ShareRow {
        ShareRow {
            fk: 1,
            index: 4,
            like: 0,
            file,
            partner_fk: -1,
            pfile: None,
            source: SkinSource { nucleus_mod: 1, nucleus_file: 2, sha256: melee_data::sysfiles::sha256(bytes), partner: None },
        }
    }

    #[test]
    fn slot_files() {
        assert_eq!(slot_file(1, 0).as_deref(), Some("PlFxNr.dat"));
        assert_eq!(slot_file(1, 3).as_deref(), Some("PlFxGr.dat"));
        assert_eq!(slot_file(11, 2).as_deref(), Some("PlNnAq.dat"));
        assert_eq!((slot_file(1, 4), slot_file(40, 0), slot_file(-1, 0)), (None, None, None));
    }

    #[test]
    fn identical_skeleton_is_shareable() {
        let d = tmp("same");
        let (v, s) = (dat(1.0, 0x11), dat(1.0, 0x77));
        std::fs::write(d.join("s.dat"), &s).unwrap();
        let mut van = |f: &str| (f == "PlFxNr.dat").then(|| v.clone());
        let r = verdicts(&[(1, 4, d.join("s.dat"), "PlFxNr.dat".into())], &mut van);
        assert_eq!(r, vec![((1, 4), Ok(3))]);
        assert_eq!(judge(&[row(d.join("s.dat"), &s)], None, &mut van), vec![true]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn moved_bone_is_local_only() {
        let d = tmp("moved");
        let (v, s) = (dat(1.0, 0), dat(1.0 + f32::EPSILON, 0));
        std::fs::write(d.join("s.dat"), &s).unwrap();
        let mut van = |_: &str| Some(v.clone());
        let r = verdicts(&[(1, 4, d.join("s.dat"), "PlFxNr.dat".into())], &mut van);
        assert!(r[0].1.as_ref().unwrap_err().contains("rest pose"), "{r:?}");
        assert_eq!(judge(&[row(d.join("s.dat"), &s)], None, &mut van), vec![false]);
        // no disc: local only, and not cached
        let cache = d.join(".skins/verdicts.json");
        assert_eq!(judge(&[row(d.join("s.dat"), &s)], Some(&cache), &mut |_: &str| None), vec![false]);
        assert!(Cache::load(&cache, SHARE_RULE).entries.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn verdict_cache_rule_bump_recomputes() {
        let d = tmp("cache");
        let (v, s) = (dat(1.0, 0), dat(1.0, 9));
        std::fs::write(d.join("s.dat"), &s).unwrap();
        let cache = d.join(".skins/verdicts.json");
        let r = row(d.join("s.dat"), &s);
        let calls = std::cell::Cell::new(0);
        let mut van = |_: &str| {
            calls.set(calls.get() + 1);
            Some(v.clone())
        };
        assert_eq!(judge(&[r.clone()], Some(&cache), &mut van), vec![true]);
        assert_eq!(calls.get(), 1);
        // cached: no disc read
        assert_eq!(judge(&[r.clone()], Some(&cache), &mut van), vec![true]);
        assert_eq!(calls.get(), 1);
        // a cache under another rule (here claiming the opposite verdict) is ignored and rewritten
        let t = format!("{{\"rule\": 2, \"entries\": {{\"{}\": {{\"ok\": false, \"note\": \"old\", \"slot\": \"PlFxNr.dat\", \"partner\": \"\"}}}}}}", r.source.hex());
        std::fs::write(&cache, t).unwrap();
        assert!(Cache::load(&cache, SHARE_RULE).entries.is_empty());
        assert_eq!(judge(&[r.clone()], Some(&cache), &mut van), vec![true]);
        assert_eq!(calls.get(), 2);
        assert!(Cache::load(&cache, SHARE_RULE).entries.get(&r.source.hex()).is_some_and(|e| e.ok));
        // the same hash judged against another colour is recomputed
        let mut other = r.clone();
        other.like = 1;
        judge(&[other], Some(&cache), &mut van);
        assert_eq!(calls.get(), 3);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn two_judges_lose_no_verdict() {
        let d = tmp("two");
        let cache = d.join(".skins/verdicts.json");
        std::thread::scope(|t| {
            for tex in [1, 2] {
                let (d, cache) = (&d, &cache);
                t.spawn(move || {
                    let (v, s, f) = (dat(1.0, 0), dat(1.0, tex), d.join(format!("{tex}.dat")));
                    std::fs::write(&f, &s).unwrap();
                    // slow, so that the other one starts before this one saves
                    let mut van = |_: &str| {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        Some(v.clone())
                    };
                    assert_eq!(judge(&[row(f, &s)], Some(cache), &mut van), [true]);
                });
            }
        });
        assert_eq!(Cache::load(&cache, SHARE_RULE).entries.len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn partner_must_pass_too() {
        let d = tmp("partner");
        let (v, s, bad) = (dat(1.0, 0), dat(1.0, 1), dat(2.0, 1));
        std::fs::write(d.join("s.dat"), &s).unwrap();
        std::fs::write(d.join("n.dat"), &bad).unwrap();
        let mut r = row(d.join("s.dat"), &s);
        r.fk = 10;
        r.partner_fk = 11;
        r.pfile = Some(d.join("n.dat"));
        r.source.partner = Some(PartnerSource { nucleus_file: 3, sha256: melee_data::sysfiles::sha256(&bad) });
        let mut van = |_: &str| Some(v.clone());
        assert_eq!(judge(&[r.clone()], None, &mut van), vec![false]);
        std::fs::write(d.join("n.dat"), &s).unwrap();
        assert_eq!(judge(&[r.clone()], None, &mut van), vec![true]);
        // Popo with no partner file, or no partner named: not shareable
        let mut np = r.clone();
        np.pfile = None;
        assert_eq!(judge(&[np], None, &mut van), vec![false]);
        let mut np = r.clone();
        np.source.partner = None;
        assert_eq!(judge(&[np], None, &mut van), vec![false]);
        // a partner on Fox
        let mut fx = r;
        fx.fk = 1;
        fx.partner_fk = -1;
        assert_eq!(judge(&[fx], None, &mut van), vec![false]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn mod_is_shareable_checks_cached_verdicts_and_fails_closed() {
        let d = tmp("mod_share");
        let s = dat(1.0, 0x22);
        let sha = hex32(&melee_data::sysfiles::sha256(&s));
        let mk_mod = |id: &str, ids: Option<(i64, i64)>| {
            let md = d.join(id);
            std::fs::create_dir_all(md.join("files/skins/abc")).unwrap();
            std::fs::write(md.join("files/skins/abc/skin.dat"), &s).unwrap();
            let src = ids.map_or(String::new(), |(m, f)| format!(", \"source\": {{\"nucleus_mod\": {m}, \"nucleus_file\": {f}, \"sha256\": \"{sha}\"}}"));
            let mj = format!("{{\"kind\": \"skin\", \"skin\": {{\"format\": 1, \"target\": {{\"retail\": \"fox\"}}, \"costumes\": [{{\"file\": \"skins/abc/skin.dat\", \"like\": 0{src}}}]}}}}");
            std::fs::write(md.join("mod.json"), mj).unwrap();
        };
        mk_mod("s_ok", Some((1, 2)));
        mk_mod("s_unsourced", None);
        mk_mod("s_local", Some((0, 0)));
        mk_mod("s_half", Some((0, 2)));
        // uncached without iso -> fail-closed
        assert!(!mod_is_shareable(&d, "s_ok", None));
        // cached ok: true -> true
        let mut cache = Cache::default();
        cache.entries.insert(sha.clone(), Entry { ok: true, note: "3 joints match".into(), slot: "PlFxNr.dat".into(), partner: String::new() });
        cache.save(&d.join(".skins/verdicts.json"), SHARE_RULE);
        assert!(mod_is_shareable(&d, "s_ok", None));
        // a local skin is judged as any other
        assert!(mod_is_shareable(&d, "s_local", None));
        // unsourced, or half local -> false even with cache
        assert!(!mod_is_shareable(&d, "s_unsourced", None) && !mod_is_shareable(&d, "s_half", None));
        // one mod for more than one fighter: every costume has to pass
        let many = |second: &str| {
            let cos = |f: &str| format!(r#"{{"target": {{"retail": "{f}"}}, "file": "skins/abc/skin.dat", "source": {{"nucleus_mod": {}, "nucleus_file": 1, "sha256": "{sha}"}}}}"#, melee_engine::skins_host::OURS);
            std::fs::write(d.join("s_ok/mod.json"), format!(r#"{{"kind": "skin", "skin": {{"costumes": [{}, {}]}}}}"#, cos("fox"), cos(second))).unwrap();
            mod_is_shareable(&d, "s_ok", None)
        };
        assert!(many("fox") && !many("falco") && !many("nobody"));
        mk_mod("s_ok", Some((1, 2)));
        // cached ok: false -> false
        cache.entries.insert(sha, Entry { ok: false, note: "rest pose".into(), slot: "PlFxNr.dat".into(), partner: String::new() });
        cache.save(&d.join(".skins/verdicts.json"), SHARE_RULE);
        assert!(!mod_is_shareable(&d, "s_ok", None));
        let _ = std::fs::remove_dir_all(&d);
    }
}
