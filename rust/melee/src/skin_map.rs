//! The render map (skins everywhere, plan Task 6): `--skins FILE` (alias `--skin-map FILE`) on `clip` and
//! `play --replay` shows a Nucleus skin on chosen ports of a replay, through skins_host's per-port presentation
//! override. Presentation only: the replay's hashes are the same with and without it (Task 3's proof).
//!
//! The document (the site's render map):
//! `{"v":1,"ports":[{"port":1..4,"nucleus_mod":i64,"nucleus_file":i64,"sha256":"hex","partner_file":i64|null,
//! "partner_sha256":"hex"|null,"character":u8,"colour":u8,"why":"player"|"default"}]}` (partner_file and
//! partner_sha256: the desktop's amendment of Dec 12, together or neither). A port that is missing means retail.
//! `character` is the Slippi external character id (plan-overview.md:74) and `colour` the costume, both as the
//! replay's Game Start has them: an entry that does not match is ignored. Every port that stays retail logs one line
//! with the reason (`skins: pN stays retail: ...`); nothing is shown on screen.
use crate::cosmetics_import::Json;
use melee_engine::skins_host::{self, SkinSource};
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct MapEntry {
    pub source: SkinSource,
    pub character: u8,
    pub colour: u8,
    pub why: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkinMap {
    pub ports: [Option<MapEntry>; 4],
}

/// Parse a render map; any malformed entry fails the whole map (a box job should not half-apply a bad file).
pub fn parse(text: &str) -> Result<SkinMap, String> {
    let j = Json::parse(text)?;
    match j.get("v") {
        Some(Json::Num(n)) if *n == 1.0 => {}
        _ => return Err("render map: \"v\" must be 1".into()),
    }
    let Some(Json::Arr(ports)) = j.get("ports") else { return Err("render map: \"ports\" must be an array".into()) };
    let mut m = SkinMap::default();
    for (i, e) in ports.iter().enumerate() {
        let num = |k: &str, lo: f64, hi: f64| -> Result<f64, String> {
            match e.get(k) {
                Some(Json::Num(n)) if *n >= lo && *n <= hi && n.fract() == 0.0 => Ok(*n),
                _ => Err(format!("render map: ports[{i}].{k} must be a whole number {lo}..{hi}")),
            }
        };
        let port = num("port", 1.0, 4.0)? as usize;
        let sha256 = e.get("sha256").and_then(Json::str).and_then(SkinSource::parse_hex).ok_or_else(|| format!("render map: ports[{i}].sha256 must be 64 hex digits"))?;
        let partner_sha256 = match e.get("partner_sha256") {
            None | Some(Json::Null) => None,
            Some(v) => Some(v.str().and_then(SkinSource::parse_hex).ok_or_else(|| format!("render map: ports[{i}].partner_sha256 must be 64 hex digits or null"))?),
        };
        let partner_file = match e.get("partner_file") {
            None | Some(Json::Null) => None,
            Some(_) => Some(num("partner_file", 1.0, 9.0e15)? as i64),
        };
        let partner = match (partner_file, partner_sha256) {
            (Some(f), Some(h)) => Some(skins_host::PartnerSource { nucleus_file: f, sha256: h }),
            (None, None) => None,
            _ => return Err(format!("render map: ports[{i}].partner_file and partner_sha256 go together")),
        };
        let entry = MapEntry {
            source: SkinSource { nucleus_mod: num("nucleus_mod", 1.0, 9.0e15)? as i64, nucleus_file: num("nucleus_file", 1.0, 9.0e15)? as i64, sha256, partner },
            character: num("character", 0.0, 255.0)? as u8,
            colour: num("colour", 0.0, 255.0)? as u8,
            why: e.get("why").and_then(Json::str).unwrap_or("player").to_string(),
        };
        if m.ports[port - 1].replace(entry).is_some() {
            return Err(format!("render map: port {port} is listed twice"));
        }
    }
    Ok(m)
}

/// Read and parse `path`.
pub fn load(path: &Path) -> Result<SkinMap, String> {
    let b = melee_core::inlimits::read_capped(path, 1 << 20).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&String::from_utf8_lossy(&b))
}

/// The overrides `map` gives a replay whose Game Start has `chars` (external ids, None = empty port). `install(src,
/// fetch)` makes the skin present (skin_store; fetching only when `fetch`); an entry that fails is logged and left
/// retail.
pub fn resolve(map: &SkinMap, players: [Option<(u8, u8)>; 4], fetch: bool, install: &mut dyn FnMut(&SkinSource, bool) -> Result<(), String>) -> [Option<SkinSource>; 4] {
    let mut ov = [None; 4];
    for (i, e) in map.ports.iter().enumerate() {
        let Some(e) = e else { continue };
        let why = match players[i] {
            None => Err("no player in that port".to_string()),
            Some((c, _)) if c != e.character => Err(format!("character mismatch (the map says {}, the replay has {c})", e.character)),
            Some((_, k)) if k != e.colour => Err(format!("colour mismatch (the map says {}, the replay has {k})", e.colour)),
            Some(_) => install(&e.source, fetch),
        };
        match why {
            Ok(()) => ov[i] = Some(e.source),
            Err(er) => eprintln!("skins: p{} stays retail: {er} ({})", i + 1, e.source.short()),
        }
    }
    ov
}

/// `--skins FILE` / `--skin-map FILE` for a replay at `replay`: install the mapped skins into the mods folder (before
/// the mods are mounted), return the mod ids to mount, and set the per-port override. Call before
/// `set_engine_mods`. None: no map given.
pub fn apply_args(args: &[String], replay: &str, fetch: bool) -> Option<Result<Vec<String>, String>> {
    apply_args_or_metadata(args, replay, fetch, false)
}

/// [`apply_args`], and with `from_metadata` (a local replay played without `--skins`, plan Task 7): the replay's own
/// metadata `skins` key as the map, never fetched (shown only when the skin is installed; nothing is written for it). What
/// goes wrong with that is logged, and the replay plays in the game's own colours; only a map the caller gave can fail the run.
pub fn apply_args_or_metadata(args: &[String], replay: &str, fetch: bool, from_metadata: bool) -> Option<Result<Vec<String>, String>> {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let path = get("--skins").or_else(|| get("--skin-map"));
    let data = melee_data::slp::read_replay(replay).ok();
    let (meta, mixes) = match (&path, from_metadata, &data) {
        (None, true, Some(d)) => (crate::slp_export::skins_of(d), crate::slp_export::mixes_of(d)),
        _ => Default::default(),
    };
    let mods = get("--mods").map(std::path::PathBuf::from).or_else(crate::skin_store::player_mods_dir);
    if path.is_none() && (mods.is_none() || meta.is_empty() && mixes.is_empty()) {
        return None;
    }
    let fetch = fetch && path.is_some();
    let r: Result<Vec<String>, String> = (|| {
        let data = data.ok_or("the replay cannot be read")?;
        let slp = melee_data::slp::parse(&data, false)?;
        let info = slp.info.as_ref().ok_or("the replay has no Game Start")?;
        let players: [Option<(u8, u8)>; 4] = std::array::from_fn(|i| {
            let p = info.player(i);
            (p.ptype != 3).then_some((p.ckind, p.costume))
        });
        let map = match &path {
            Some(p) => load(Path::new(p))?,
            None => {
                eprintln!("skins: the replay's metadata names {} skin(s) (shown only if installed)", meta.len());
                let mut m = SkinMap::default();
                for (port, src) in &meta {
                    let i = *port as usize - 1;
                    if let Some((c, k)) = players[i] {
                        m.ports[i] = Some(MapEntry { source: *src, character: c, colour: k, why: "replay".into() });
                    }
                }
                m
            }
        };
        let mods = get("--mods").map(std::path::PathBuf::from).or_else(crate::skin_store::player_mods_dir).ok_or("--skins needs a mods folder: set MELEE_MODS_DIR")?;
        let store = crate::skin_store::Store::from_env(Some(mods.clone()));
        let mut ids = Vec::new();
        let explicit = get("--enable").is_some();
        let mut ov = resolve(&map, players, fetch, &mut |src, fetch| {
            let id = crate::skin_store::mod_id(src);
            if !mods.join(&id).join("mod.json").is_file() {
                if !fetch {
                    // a replay's own skins: one that the player removed may still be in the cache, and stays removed
                    return Err("not installed".into());
                }
                store.install(src)?;
            } else if !explicit && !crate::nucleus::install::enabled_query(&mods, &id).unwrap_or(false) {
                return Err("mod disabled".into());
            }
            ids.push(id);
            Ok(())
        });
        let mut disc = crate::stage_looks::disc_of(crate::iso_path(args).ok().as_deref());
        for (port, posts) in mixes {
            let (i, port) = (port as usize - 1, port as usize);
            let Some((ck, _)) = players[i] else { continue };
            match crate::wardrobe::replayed(&mods, port, ck as i32, posts, &mut disc) {
                Ok(src) => {
                    ids.push(crate::wardrobe::folder(&src));
                    ov[i] = Some(src);
                }
                Err(e) => eprintln!("skins: p{port} stays retail: {e}"),
            }
        }
        for (i, o) in ov.iter().enumerate() {
            if let Some(s) = o {
                eprintln!("skins: p{} map {}", i + 1, s.short());
            }
        }
        skins_host::set_port_override(ov);
        Ok(ids)
    })();
    match r {
        Err(e) if path.is_none() => {
            eprintln!("skins: the replay's skins are left out: {e}");
            None
        }
        r => Some(r),
    }
}

/// A mods folder made for one `--skins` run when none is set (no `--mods`, no `mods_dir=` / `MELEE_MODS_DIR`): removed
/// when this is dropped (the clip / replay ends).
pub struct TempMods(pub std::path::PathBuf);
impl Drop for TempMods {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Before [`apply_args`]: with `--skins` / `--skin-map` and no mods folder, `args` with `--mods <a fresh temp folder>`
/// (logged) and the guard that removes it; otherwise `args` unchanged.
pub fn ensure_mods_dir(args: &[String]) -> (Vec<String>, Option<TempMods>) {
    let has = |k: &str| args.iter().any(|a| a == k);
    if !(has("--skins") || has("--skin-map")) || has("--mods") || crate::skin_store::mods_dir().is_some() {
        return (args.to_vec(), None);
    }
    let dir = std::env::temp_dir().join(format!("melee-skins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("skins: no mods folder set and none could be made ({e}): set MELEE_MODS_DIR");
        return (args.to_vec(), None);
    }
    eprintln!("skins: no mods folder set (MELEE_MODS_DIR / mods_dir=): using {} for this run, removed at its end", dir.display());
    let mut a = args.to_vec();
    a.extend(["--mods".to_string(), dir.to_string_lossy().into_owned()]);
    (a, Some(TempMods(dir)))
}

/// `args` with `--enable` extended by `ids` (an explicit enable list would leave a freshly installed skin unmounted).
pub fn with_enabled(args: &[String], ids: &[String]) -> Vec<String> {
    let mut a = args.to_vec();
    if let Some(i) = a.iter().position(|x| x == "--enable") {
        if let Some(v) = a.get_mut(i + 1) {
            for id in ids {
                if !v.split(',').any(|x| x.eq_ignore_ascii_case(id)) {
                    v.push(',');
                    v.push_str(id);
                }
            }
        }
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    const HA: &str = "08f1967e63c6ce97aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const HB: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// The shape in the engine plan's Task 6 (overview section 2 itself was not available to this lane).
    fn example() -> String {
        format!(
            r#"{{"v":1,"ports":[{{"port":1,"nucleus_mod":12816,"nucleus_file":7271,"sha256":"{HA}","partner_file":null,"partner_sha256":null,"character":2,"colour":0,"why":"player"}},{{"port":4,"nucleus_mod":12816,"nucleus_file":7272,"sha256":"{HB}","partner_file":7273,"partner_sha256":"{HA}","character":14,"colour":1,"why":"default"}}]}}"#
        )
    }

    #[test]
    fn parses_overview_example() {
        let m = parse(&example()).unwrap();
        let p1 = m.ports[0].as_ref().unwrap();
        assert_eq!((p1.source.nucleus_mod, p1.source.nucleus_file, p1.source.short().as_str(), p1.source.partner, p1.character, p1.why.as_str()), (12816, 7271, "sk1-08f1967e63c6ce97", None, 2, "player"));
        let p4 = m.ports[3].as_ref().unwrap();
        assert_eq!((p4.source.partner.map(|p| p.nucleus_file), p4.colour, p4.why.as_str()), (Some(7273), 1, "default"));
        assert!(m.ports[1].is_none() && m.ports[2].is_none());
    }

    #[test]
    fn port_out_of_range_rejected() {
        for p in ["0", "5", "1.5", "\"1\""] {
            assert!(parse(&example().replacen("\"port\":1", &format!("\"port\":{p}"), 1)).is_err(), "{p}");
        }
        assert!(parse(&example().replacen("\"port\":4", "\"port\":1", 1)).unwrap_err().contains("twice"));
        assert!(parse(&example().replacen(HA, "abc", 1)).is_err());
        // the partner pair goes together
        assert!(parse(&example().replacen("\"partner_file\":7273", "\"partner_file\":null", 1)).unwrap_err().contains("together"));
        assert!(parse(&example().replacen("\"partner_file\":null", "\"partner_file\":5", 1)).unwrap_err().contains("together"));
    }

    #[test]
    fn unknown_v_rejected() {
        assert!(parse(&example().replacen("\"v\":1", "\"v\":2", 1)).is_err());
        assert!(parse(r#"{"ports":[]}"#).is_err());
        assert_eq!(parse(r#"{"v":1,"ports":[]}"#), Ok(SkinMap::default()));
    }

    #[test]
    fn character_mismatch_with_game_start_is_ignored() {
        let m = parse(&example()).unwrap();
        let mut asked = Vec::new();
        // port 1 is Falco (20) in this replay, not Fox (2); port 4 matches
        let ov = resolve(&m, [Some((20, 0)), None, None, Some((14, 1))], false, &mut |s, f| {
            asked.push((s.nucleus_file, f));
            Ok(())
        });
        assert_eq!((ov[0], ov[3].map(|s| s.nucleus_file)), (None, Some(7272)));
        assert_eq!(asked, vec![(7272, false)]);
        // an install that fails (offline, or a partner that cannot be had: one unit) leaves the port retail
        let ov = resolve(&m, [Some((2, 0)), None, None, Some((14, 1))], true, &mut |s, _| if s.nucleus_file == 7271 { Err("offline".into()) } else { Err("partner missing".into()) });
        assert_eq!((ov[0], ov[3]), (None, None));
        // the replay's colour is not the map's, and an empty port
        let ov = resolve(&m, [Some((2, 3)), None, None, None], true, &mut |_, _| Ok(()));
        assert_eq!(ov, [None; 4]);
    }

    #[test]
    fn enable_list_extended() {
        let a: Vec<String> = ["clip", "--enable", "a,b", "--out", "x"].iter().map(|s| s.to_string()).collect();
        assert_eq!(with_enabled(&a, &["c".into(), "A".into()])[2], "a,b,c");
        let b: Vec<String> = vec!["clip".into()];
        assert_eq!(with_enabled(&b, &["c".into()]), b);
    }

    #[test]
    fn a_temp_mods_dir_when_none_is_set() {
        let a: Vec<String> = ["clip", "--skins", "m.json"].iter().map(|s| s.to_string()).collect();
        if crate::skin_store::mods_dir().is_some() {
            return; // a developer machine with mods_dir set: the default does not apply
        }
        let (b, g) = ensure_mods_dir(&a);
        let dir = g.as_ref().unwrap().0.clone();
        assert!(dir.is_dir() && b.ends_with(&["--mods".to_string(), dir.to_string_lossy().into_owned()]));
        drop(g);
        assert!(!dir.exists(), "removed when the run ends");
        // an explicit --mods, or no --skins: untouched
        let c: Vec<String> = ["clip", "--skins", "m.json", "--mods", "/x"].iter().map(|s| s.to_string()).collect();
        assert!(ensure_mods_dir(&c).1.is_none());
        assert!(ensure_mods_dir(&["clip".to_string()]).1.is_none());
    }
}
