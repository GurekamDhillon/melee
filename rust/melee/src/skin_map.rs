//! The render map (skins everywhere, plan Task 6): `--skins FILE` (alias `--skin-map FILE`) on `clip` and
//! `play --replay` shows a Nucleus skin on chosen ports of a replay, through skins_host's per-port presentation
//! override. Presentation only: the replay's hashes are the same with and without it (Task 3's proof).
//!
//! The document (the site's render map):
//! `{"v":1,"ports":[{"port":1..4,"nucleus_mod":i64,"nucleus_file":i64,"sha256":"hex","partner_sha256":"hex"|null,
//! "character":u8,"colour":u8,"why":"player"|"default"}]}`. A port that is missing means retail. `character` is the
//! Slippi external character id (the replay's Game Start); an entry whose character is not the replay's is ignored
//! (that port stays retail, logged). `colour` and `why` are informational here (the skin's own `like` colour decides
//! which retail colour it stands in for).
use crate::cosmetics_import::Json;
use melee_engine::skins_host::{self, SkinSource};
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct MapEntry {
    pub source: SkinSource,
    pub partner_sha256: Option<[u8; 32]>,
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
        let entry = MapEntry {
            source: SkinSource { nucleus_mod: num("nucleus_mod", 1.0, 9.0e15)? as i64, nucleus_file: num("nucleus_file", 1.0, 9.0e15)? as i64, sha256 },
            partner_sha256,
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
pub fn resolve(map: &SkinMap, chars: [Option<u8>; 4], fetch: bool, install: &mut dyn FnMut(&SkinSource, bool) -> Result<(), String>) -> [Option<SkinSource>; 4] {
    let mut ov = [None; 4];
    for (i, e) in map.ports.iter().enumerate() {
        let Some(e) = e else { continue };
        if chars[i] != Some(e.character) {
            eprintln!("skins: p{} map entry {} is for character {} but the replay has {:?} - retail", i + 1, e.source.short(), e.character, chars[i]);
            continue;
        }
        match install(&e.source, fetch) {
            Ok(()) => ov[i] = Some(e.source),
            Err(er) => eprintln!("skins: p{} {} not shown: {er} - retail", i + 1, e.source.short()),
        }
    }
    ov
}

/// `--skins FILE` / `--skin-map FILE` for a replay at `replay`: install the mapped skins into the mods folder (before
/// the mods are mounted), return the mod ids to mount, and set the per-port override. Call before
/// `set_engine_mods`. None: no map given.
pub fn apply_args(args: &[String], replay: &str, fetch: bool) -> Option<Result<Vec<String>, String>> {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let path = get("--skins").or_else(|| get("--skin-map"))?;
    Some((|| {
        let map = load(Path::new(&path))?;
        let slp = melee_data::slp::read_replay(replay).map_err(|e| e.to_string()).and_then(|d| melee_data::slp::parse(&d, false))?;
        let info = slp.info.as_ref().ok_or("the replay has no Game Start")?;
        let chars: [Option<u8>; 4] = std::array::from_fn(|i| {
            let p = info.player(i);
            (p.ptype != 3).then_some(p.ckind)
        });
        let mods = get("--mods").map(std::path::PathBuf::from).or_else(crate::skin_store::mods_dir).ok_or("--skins needs a mods folder (--mods / mods_dir= / MELEE_MODS_DIR)")?;
        let store = crate::skin_store::Store::from_env(Some(mods.clone()));
        let mut ids = Vec::new();
        let ov = resolve(&map, chars, fetch, &mut |src, fetch| {
            let id = crate::skin_store::mod_id(src);
            if !mods.join(&id).join("mod.json").is_file() {
                if fetch {
                    store.install(src)?;
                } else {
                    // not fetched: only a skin already in the cache is installed from it
                    let p = store.cached(&src.sha256);
                    let b = std::fs::read(&p).map_err(|_| "not installed".to_string())?;
                    crate::skin_store::write_mod(&mods, src, &Default::default(), &b)?;
                }
            }
            ids.push(id);
            Ok(())
        });
        for (i, o) in ov.iter().enumerate() {
            if let Some(s) = o {
                eprintln!("skins: p{} map {}", i + 1, s.short());
            }
        }
        skins_host::set_port_override(ov);
        Ok(ids)
    })())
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
            r#"{{"v":1,"ports":[{{"port":1,"nucleus_mod":12816,"nucleus_file":7271,"sha256":"{HA}","partner_sha256":null,"character":2,"colour":0,"why":"player"}},{{"port":4,"nucleus_mod":12816,"nucleus_file":7272,"sha256":"{HB}","partner_sha256":"{HA}","character":14,"colour":1,"why":"default"}}]}}"#
        )
    }

    #[test]
    fn parses_overview_example() {
        let m = parse(&example()).unwrap();
        let p1 = m.ports[0].as_ref().unwrap();
        assert_eq!((p1.source.nucleus_mod, p1.source.nucleus_file, p1.source.short().as_str(), p1.partner_sha256, p1.character, p1.why.as_str()), (12816, 7271, "sk1-08f1967e63c6ce97", None, 2, "player"));
        let p4 = m.ports[3].as_ref().unwrap();
        assert_eq!((p4.partner_sha256.is_some(), p4.colour, p4.why.as_str()), (true, 1, "default"));
        assert!(m.ports[1].is_none() && m.ports[2].is_none());
    }

    #[test]
    fn port_out_of_range_rejected() {
        for p in ["0", "5", "1.5", "\"1\""] {
            assert!(parse(&example().replacen("\"port\":1", &format!("\"port\":{p}"), 1)).is_err(), "{p}");
        }
        assert!(parse(&example().replacen("\"port\":4", "\"port\":1", 1)).unwrap_err().contains("twice"));
        assert!(parse(&example().replacen(HA, "abc", 1)).is_err());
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
        let ov = resolve(&m, [Some(20), None, None, Some(14)], false, &mut |s, f| {
            asked.push((s.nucleus_file, f));
            Ok(())
        });
        assert_eq!((ov[0], ov[3].map(|s| s.nucleus_file)), (None, Some(7272)));
        assert_eq!(asked, vec![(7272, false)]);
        // an install that fails leaves the port retail
        let ov = resolve(&m, [Some(2), None, None, Some(14)], true, &mut |s, _| if s.nucleus_file == 7271 { Err("offline".into()) } else { Ok(()) });
        assert_eq!((ov[0], ov[3].is_some()), (None, true));
    }

    #[test]
    fn enable_list_extended() {
        let a: Vec<String> = ["clip", "--enable", "a,b", "--out", "x"].iter().map(|s| s.to_string()).collect();
        assert_eq!(with_enabled(&a, &["c".into(), "A".into()])[2], "a,b,c");
        let b: Vec<String> = vec!["clip".into()];
        assert_eq!(with_enabled(&b, &["c".into()]), b);
    }
}
