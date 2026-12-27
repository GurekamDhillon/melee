//! The mods folder (gdmods) mounted over the vanilla disc.
//!
//! The resolution and the overlay are `melee_data::modreg`, the port of the C build's
//! pc/platform/gw_mods.c + shim_dvd.c (checked against the shipping C by `mods_oracle`): the
//! `<dir>/<id>/mod.json` metadata, `enabled.txt` (absent = every mod), requirement / conflict /
//! base resolution, mount order, engine-requirement gating, and the disc-path overlay in which a
//! later mod wins a path. This file adapts it to `Disc::read`, which answers by disc path or by
//! bare file name. `MELEE_MODS=0` mounts nothing.
//!
//! Nothing read here is written anywhere: the mods are the user's disc-derived files.

use melee_data::modreg::{ModSet, Overlay, OverlayFile};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct ModInfo {
    pub id: String,
    pub kind: String,
}

/// The mounted set and the disc-path overlay it produces.
#[derive(Default)]
pub struct Mods {
    /// Mounted mods, in mount order.
    pub active: Vec<ModInfo>,
    /// The resolved set (every installed mod, its status, the fingerprint).
    pub set: ModSet,
    overlay: Overlay,
    /// [`name`] -> file on disk (Disc::read looks files up by bare name).
    by_name: HashMap<String, PathBuf>,
    /// The mods folder.
    pub dir: PathBuf,
    /// Mounted files refused by [`Mods::guard_costumes`]: never answered, so the disc's own file loads.
    refused: Vec<PathBuf>,
}

/// `--enable id,id`, instead of enabled.txt.
pub fn enabled_arg(args: &[String]) -> Option<Vec<String>> {
    let at = args.iter().position(|a| a == "--enable")?;
    Some(args.get(at + 1)?.split(',').map(str::to_string).collect())
}

/// A costume's file. The game asks for it by its whole path, and it never replaces one of the disc's.
fn in_skins(f: &OverlayFile) -> bool {
    f.disc.trim_start_matches(['/', '\\']).to_ascii_lowercase().starts_with("skins/")
}

/// The name a mounted file answers to: its bare name, a costume's its whole path. Lowercased.
fn name(f: &OverlayFile) -> String {
    let path = f.disc.to_ascii_lowercase();
    if in_skins(f) { path } else { path.rsplit('/').next().unwrap_or_default().into() }
}

impl Mods {
    /// `MELEE_MODS_DIR` or `mods_dir=` in settings.cfg, else `<exe dir>/mods` when it exists (None when neither, or
    /// `MELEE_MODS=0`).
    pub fn from_env() -> Result<Option<Mods>, String> {
        if !crate::cfg::flag("mods", true) {
            return Ok(None);
        }
        match crate::cfg::text("mods_dir") {
            Some(d) => Mods::open(Path::new(&d), None).map(Some),
            // a release install sets nothing: `<exe dir>/mods` once something (the CSS quick-vault drawer's first
            // install) has made it
            None => match crate::skin_store::exe_mods_dir().filter(|d| d.is_dir()) {
                Some(d) => Mods::open(&d, None).map(Some),
                None => Ok(None),
            },
        }
    }

    /// `--mods DIR [--enable id,id]`, else [`Mods::from_env`].
    pub fn from_args(args: &[String]) -> Result<Option<Mods>, String> {
        let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1));
        match get("--mods") {
            Some(dir) => Mods::open(Path::new(dir), enabled_arg(args).as_deref()).map(Some),
            None => Mods::from_env(),
        }
    }

    /// The sound files of the mounted mods.
    pub fn sounds(&self) -> Vec<(String, PathBuf)> {
        self.overlay.files.iter().filter(|f| f.disc.to_ascii_lowercase().starts_with("audio/")).map(|f| (f.disc.clone(), f.host.clone())).collect()
    }

    /// The stages that a mounted mod replaces, a bit for each row of `modreg::RETAIL`. In a folder too: [`Mods::lookup`].
    pub fn stages(&self) -> u32 {
        let row = |name: &String| melee_data::modreg::skin_file_retail(name.as_bytes());
        self.by_name.keys().map(row).filter(|r| *r >= 0).fold(0, |m, r| m | 1 << r)
    }

    /// Scan `dir`; `enabled` overrides enabled.txt when given.
    pub fn open(dir: &Path, enabled: Option<&[String]>) -> Result<Mods, String> {
        std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut set = ModSet::load_with(dir, false, enabled);
        // the live ones change without a restart: they are never mounted
        set.order.retain(|&i| crate::live_mods::kind(&set.mods[i]).is_none());
        let overlay = Overlay::mount(&mut set);
        let active = set.order.iter().map(|&i| ModInfo { id: set.mods[i].id_str(), kind: set.mods[i].kind_str() }).collect();
        let by_name = overlay.files.iter().map(|f| (name(f), f.host.clone())).collect();
        Ok(Mods { active, set, overlay, by_name, dir: dir.to_path_buf(), refused: Vec::new() })
    }

    /// The mounted file answering disc path `path` ("/PlWf.dat", "audio/us/wolf.ssm") or bare name.
    pub fn lookup(&self, path: &str) -> Option<&Path> {
        let found = if let Some(f) = self.overlay.lookup(path) {
            Some(f.host.as_path())
        } else {
            let p = path.trim_start_matches(['/', '\\']);
            if p.contains(['/', '\\']) {
                return None;
            }
            self.by_name.get(&p.to_ascii_lowercase()).map(|p| p.as_path())
        };
        found.filter(|h| !self.refused.iter().any(|r| r == h))
    }

    /// A mounted file that replaces a retail costume (`PlCaNr.dat`: a costume slot name whose disc file has a
    /// `*_Share_joint` root) must be one the costume load takes: [`melee_engine::archive::check_loadable`] with every
    /// `*_Share_joint` / `*_Share_matanim_joint` root of the disc's file (the symbols ftdata's costume row asks for;
    /// lbarchive.c:87 asserts on a missing one). A replacement that fails is refused: lookups skip it and the disc's
    /// own file loads. `vanilla` reads a disc file by name (None: not on the disc, nothing to check against). The
    /// log lines, one per refusal. Files that are not costume replacements are untouched.
    pub fn guard_costumes(&mut self, vanilla: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Vec<String> {
        let mut log = Vec::new();
        for f in &self.overlay.files {
            let name = f.disc.rsplit('/').next().unwrap_or(&f.disc);
            if in_skins(f) || crate::cosmetics::slot_of(name).is_none() {
                continue;
            }
            let Some(retail) = vanilla(name) else { continue };
            let Ok(dat) = melee_runtime::dat::DatArchive::parse(&retail) else { continue };
            let want: Vec<String> = dat
                .publics
                .iter()
                .map(|p| p.name.clone())
                .filter(|n| n.ends_with("_Share_joint") || n.ends_with("_Share_matanim_joint"))
                .collect();
            if !want.iter().any(|n| n.ends_with("_Share_joint") && !n.ends_with("_Share_matanim_joint")) {
                continue; // not a costume (an animation or data file with a costume-shaped name)
            }
            let syms: Vec<(&str, &str)> =
                want.iter().map(|n| (if n.ends_with("_matanim_joint") { "retail matanim" } else { "retail joint" }, n.as_str())).collect();
            let why = match melee_core::inlimits::read_capped(&f.host, melee_engine::skins_host::COSTUME_FILE_MAX) {
                Err(e) => format!("cannot be read ({e})"),
                Ok(b) => match melee_engine::archive::check_loadable(&b, &syms) {
                    Ok(()) => continue,
                    Err(e) => e,
                },
            };
            log.push(format!("melee: mods: {} (over {name}) {why} - refused, the disc's {name} loads", f.host.strip_prefix(&self.dir).unwrap_or(&f.host).display()));
            self.refused.push(f.host.clone());
        }
        log
    }

    pub fn files(&self) -> usize {
        self.overlay.files.len()
    }

    /// True if every overlay file contributed by mod `mod_index` lives under `skins/` (never replacing a disc file).
    pub fn files_in_skins_only(&self, mod_index: usize) -> bool {
        self.overlay.files.iter().filter(|f| f.mod_index == mod_index).all(in_skins)
    }

    /// Whether mod `i` and one of `others` have a file of one name. The game reads the later mod's.
    pub fn shares_a_name(&self, i: usize, others: &[usize]) -> bool {
        let names = |mods: &[usize]| -> HashSet<String> {
            self.overlay.files.iter().filter(|f| f.prov.iter().any(|p| mods.contains(&p.mod_index))).map(name).collect()
        };
        !names(&[i]).is_disjoint(&names(others))
    }

    /// The file that an entry of `list` names in mod `id`. The players' identities leave out names that start with a dot
    /// and folders that are links (`netid::walk`): the other player's game would not notice such a file. A name with a
    /// `~` can be Windows' short one for it (`HIDDEN~1` for `.hidden`).
    fn own_file(&self, id: &str, list: &str, file: &str) -> Result<PathBuf, String> {
        let dir = self.dir.join(id);
        let path = dir.join(file);
        if file.starts_with(['/', '\\'])
            || file.contains([':', '~'])
            || file.split(['/', '\\']).any(|c| c.starts_with('.'))
            || path.ancestors().skip(1).take_while(|p| *p != dir).any(Path::is_symlink)
        {
            return Err(format!(
                "mod {id}: {list}: \"{file}\" must be a path inside the mod folder, without a linked folder, a `~` or a name that starts with a dot"
            ));
        }
        Ok(path)
    }

    /// TARGET_PC (notes/anim-overrides.md): every mounted mod's `anim_overrides`, in mount order (a later mod wins), each
    /// file read and validated now. Any problem is an error naming the mod and the entry or file: the boot stops before a
    /// match instead of failing inside one.
    pub fn anim_overrides(&self) -> Result<Vec<melee_fighter::anim_override::Entry>, String> {
        use melee_data::modreg::AnimClip;
        use melee_fighter::anim_override as ao;
        let mut out = Vec::new();
        for &i in &self.set.order {
            let m = &self.set.mods[i];
            let id = m.id_str();
            if let Some(e) = m.anim_override_errors.first() {
                return Err(format!("mod {id}: mod.json {e}"));
            }
            for d in &m.anim_overrides {
                let kind = ao::kind_by_name(&d.fighter).ok_or_else(|| format!("mod {id}: anim_overrides: unknown fighter \"{}\"", d.fighter))?;
                let clip = match &d.clip {
                    AnimClip::Symbol(s) => ao::Clip::Symbol(s.as_bytes().to_vec()),
                    AnimClip::Row(r) if *r >= 0 => ao::Clip::Row(*r),
                    AnimClip::Row(r) => return Err(format!("mod {id}: anim_overrides: bad row {r}")),
                };
                let file = self.own_file(&id, "anim_overrides", &d.file)?;
                out.push(ao::load(kind, clip, file, format!("{id}/{}", d.file))?);
            }
        }
        Ok(out)
    }

    /// TARGET_PC (notes/anim-overrides.md): every mounted mod's `script_overrides` (replacement action scripts), in mount
    /// order (a later mod wins), each file read and validated now; an error names the mod and file.
    pub fn script_overrides(&self) -> Result<Vec<melee_fighter::script_override::Entry>, String> {
        use melee_data::modreg::AnimClip;
        use melee_fighter::{anim_override as ao, script_override as so};
        let mut out = Vec::new();
        for &i in &self.set.order {
            let m = &self.set.mods[i];
            let id = m.id_str();
            if let Some(e) = m.script_override_errors.first() {
                return Err(format!("mod {id}: mod.json {e}"));
            }
            for d in &m.script_overrides {
                let kind = ao::kind_by_name(&d.fighter).ok_or_else(|| format!("mod {id}: script_overrides: unknown fighter \"{}\" ({})", d.fighter, d.file))?;
                let clip = match &d.clip {
                    AnimClip::Symbol(s) => ao::Clip::Symbol(s.as_bytes().to_vec()),
                    AnimClip::Row(r) if *r >= 0 => ao::Clip::Row(*r),
                    AnimClip::Row(r) => return Err(format!("mod {id}: script_overrides: bad row {r} ({})", d.file)),
                };
                let file = self.own_file(&id, "script_overrides", &d.file)?;
                out.push(so::load(kind, clip, file, format!("{id}/{}", d.file))?);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nucleus::installed::tests::Tmp;

    /// The players' identities leave a skin mod out: none of its files may stand in for one of the disc's.
    #[test]
    fn a_costumes_file_answers_by_its_whole_path_only() {
        let t = Tmp::new("skin-names");
        t.put("s/mod.json", r#"{"kind":"skin"}"#);
        t.put("s/files/Skins/x/PlFx.dat", "x");
        let m = Mods::open(&t.0, None).unwrap();
        assert!(m.files_in_skins_only(0) && m.lookup("skins/x/PlFx.dat").is_some());
        assert_eq!(m.lookup("PlFx.dat"), None);
    }

    #[test]
    fn an_override_names_a_file_that_the_identity_covers() {
        let t = Tmp::new("override-names");
        t.put("to/in/b.dat", "");
        t.put("m/mod.json", "");
        let (link, to) = (t.0.join("m").join("link"), t.0.join("to"));
        #[cfg(windows)]
        std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).args([&link, &to]).output().unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&to, &link).unwrap();
        for file in ["a/.x/b.dat", "../b.dat", "/b.dat", "C:b.dat", "HIDDEN~1/b.dat", "link/in/b.dat"] {
            let list = format!(r#"[{{"fighter":"marth","clip":{{"row":1}},"file":"{file}"}}]"#);
            t.put("m/mod.json", &format!(r#"{{"anim_overrides":{list},"script_overrides":{list}}}"#));
            let m = Mods::open(&t.0, None).unwrap();
            let errs = [("anim_overrides", m.anim_overrides().err()), ("script_overrides", m.script_overrides().err())];
            for (key, e) in errs {
                let want = format!("mod m: {key}: \"{file}\" must be a path inside the mod folder");
                assert!(e.as_ref().is_some_and(|e| e.starts_with(&want)), "{want}: {e:?}");
            }
        }
    }

    #[test]
    fn resolve_and_overlay() {
        let d = std::env::temp_dir().join(format!("melee-mods-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mk = |id: &str, json: &str, files: &[(&str, &str)]| {
            let r = d.join(id);
            std::fs::create_dir_all(r.join("files/audio/us")).unwrap();
            std::fs::write(r.join("mod.json"), json).unwrap();
            for (p, c) in files {
                std::fs::write(r.join("files").join(p), c).unwrap();
            }
        };
        mk("p-base", r#"{"kind":"base"}"#, &[("PlCo.dat", "base"), ("PlWf.dat", "base")]);
        mk("p-wolf", r#"{"kind":"fighter","requires":["p-base"]}"#, &[("PlWf.dat", "wolf"), ("audio/us/wolf.ssm", "s"), ("audio/us/GrSt.dat", "s")]);
        mk("q-base", r#"{"kind":"base"}"#, &[("PlCo.dat", "q")]);
        mk("orphan", r#"{"kind":"fighter","requires":["nope"]}"#, &[("PlZz.dat", "z")]);
        let m = Mods::open(&d, None).unwrap();
        let ids: Vec<&str> = m.active.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["p-base", "p-wolf"]); // q-base is a second base; orphan misses its dep
        let read = |p: &str| std::fs::read_to_string(m.lookup(p).unwrap()).unwrap();
        assert_eq!(read("/PlWf.dat"), "wolf"); // the later (fighter) mod wins
        assert_eq!(read("plco.dat"), "base");
        assert_eq!(read("audio/us/wolf.ssm"), "s");
        assert_eq!(read("wolf.ssm"), "s");
        assert_eq!(m.stages(), 1 << 6); // Yoshi's Story, by its bare name
        assert!(m.lookup("PlZz.dat").is_none());
        let m = Mods::open(&d, Some(&["p-wolf".into()])).unwrap();
        assert!(m.active.is_empty()); // its requirement is not enabled
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A synthetic archive (no disc data) with one public root per name.
    fn dat(names: &[&str], tag: u8) -> Vec<u8> {
        let mut b = melee_runtime::dat::DatBuilder::new();
        let at = b.alloc(0x40, 4);
        b.put_u8(at + 0x3F, tag);
        for n in names {
            b.public(n, at);
        }
        b.finish()
    }

    /// A mod replacing a retail costume file with one the costume load would abort on (a missing symbol, not an
    /// archive) is refused at mount and the disc's file answers; a good replacement and a non-costume file mount.
    #[test]
    fn retail_costume_replacement_is_checked() {
        let d = std::env::temp_dir().join(format!("melee-mods-costume-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let r = d.join("ca-mod");
        std::fs::create_dir_all(r.join("files/skins/x")).unwrap();
        std::fs::write(r.join("mod.json"), r#"{"kind":"base"}"#).unwrap();
        std::fs::write(r.join("files/skins/x/PlCaNr.dat"), b"a skin's file: skins_host checks it, not this").unwrap();
        let full = ["PlyCaptain5K_Share_joint", "PlyCaptain5K_Share_matanim_joint"];
        std::fs::write(r.join("files/PlCaNr.dat"), dat(&["PlyCaptain5K_Share_joint"], 1)).unwrap(); // no matanim
        std::fs::write(r.join("files/PlCaRe.dat"), b"no archive at all, but long enough for its header").unwrap();
        std::fs::write(r.join("files/PlCaGr.dat"), dat(&["PlyCaptain5KGr_Share_joint", "PlyCaptain5KGr_Share_matanim_joint"], 2)).unwrap();
        std::fs::write(r.join("files/PlCaAJ.dat"), b"animation bytes").unwrap();
        let mut m = Mods::open(&d, None).unwrap();
        let mut vanilla = |name: &str| -> Option<Vec<u8>> {
            Some(match name {
                "PlCaNr.dat" => dat(&full, 0),
                "PlCaRe.dat" => dat(&["PlyCaptain5KRe_Share_joint"], 0),
                "PlCaGr.dat" => dat(&["PlyCaptain5KGr_Share_joint", "PlyCaptain5KGr_Share_matanim_joint"], 0),
                "PlCaAJ.dat" => dat(&["PlyCaptain5K_Share_ACTION_Wait1_figatree"], 0),
                _ => return None,
            })
        };
        let log = m.guard_costumes(&mut vanilla);
        assert_eq!(log.len(), 2, "{log:?}");
        assert!(log.iter().any(|l| l.contains("PlCaNr.dat") && l.contains("has no symbol \"PlyCaptain5K_Share_matanim_joint\" (its retail matanim)") && l.contains("the disc's PlCaNr.dat loads")), "{log:?}");
        assert!(log.iter().any(|l| l.contains("PlCaRe.dat") && l.contains("is not an archive")), "{log:?}");
        assert!(m.lookup("PlCaNr.dat").is_none() && m.lookup("/PlCaRe.dat").is_none(), "refused: the disc answers");
        assert!(m.lookup("PlCaGr.dat").is_some() && m.lookup("PlCaAJ.dat").is_some(), "a good costume and a non-costume file stay");
        assert!(m.lookup("skins/x/PlCaNr.dat").is_some());
        let _ = std::fs::remove_dir_all(&d);
    }
}
