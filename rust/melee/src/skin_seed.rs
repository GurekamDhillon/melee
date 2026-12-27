//! First-launch install of the site's approved seed skins (skins everywhere, plan Task 10; the list is amendment A7
//! §4): on a background thread after the game starts, every `seed: true` entry of the approved list not installed yet
//! is fetched (skin_store) and staged, at most 64 skins and 100 MB a run, one download every 2 s. A marker
//! `<mods>/.skins/seeded.json` (`{"list_version": N, "done": ["<sha hex>", ...]}`) records what was done: the same list
//! again installs nothing, a higher `list_version` installs only the new seeds, and a run that could not reach the
//! list or Nucleus is simply tried again at the next launch. A skin Nucleus has removed is skipped, never fatal.
//!
//! The list comes through the same interface as the exchange's (skin_exchange.rs): `GET /ladder/api/skins/approved`
//! with the cached / bundled list as fallback when the route returns 404. On by default (`MELEE_SKIN_SEEDS=0` opts out).
use crate::skin_exchange::ApprovedList;
use melee_engine::skins_host::{hex32, SkinSource};
use std::path::Path;
use std::time::Duration;

/// The list built into the exe (data only: ids, fighters, colours, hashes).
const BUILTIN: &str = include_str!("../../../tools/rust-port/skins/alpha-seed.json");

pub const MAX_SKINS: usize = 256;
pub const MAX_BYTES: u64 = 100 << 20;
pub const PACE: Duration = Duration::from_millis(350);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SeedResult {
    pub installed: usize,
    pub failed: usize,
    pub skipped: usize,
    /// the list could not be had (offline, the site's error): nothing was done, the next launch tries again
    pub offline: bool,
}

/// Why one install did not happen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeedErr {
    /// the network, Nucleus busy: stop this run, try again at the next launch
    Offline,
    /// gone from Nucleus: skipped for good
    Removed,
    /// anything else (a mismatch, a refused file): counted as failed, tried again at the next launch
    Other(String),
}

/// `<mods>/.skins/seeded.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marker {
    pub list_version: i64,
    pub done: Vec<String>,
}

impl Marker {
    pub fn load(p: &Path) -> Marker {
        let Ok(t) = std::fs::read_to_string(p) else { return Marker::default() };
        let Ok(j) = crate::cosmetics_import::Json::parse(&t) else { return Marker::default() };
        use crate::cosmetics_import::Json;
        let list_version = match j.get("list_version") {
            Some(Json::Num(n)) => *n as i64,
            _ => 0,
        };
        let done = match j.get("done") {
            Some(Json::Arr(a)) => a.iter().filter_map(|v| v.str().map(str::to_string)).collect(),
            _ => Vec::new(),
        };
        Marker { list_version, done }
    }
    pub fn save(&self, p: &Path) {
        let t = format!("{{\"list_version\": {}, \"done\": [{}]}}\n", self.list_version, self.done.iter().map(|h| format!("\"{h}\"")).collect::<Vec<_>>().join(", "));
        let _ = crate::nucleus::queue::write_atomic(p, t.as_bytes());
    }
}

/// The key a seed is recorded under: the main file's hash, plus the partner's when there is one.
fn key(s: &SkinSource) -> String {
    match s.partner {
        None => s.hex(),
        Some(p) => format!("{}+{}", s.hex(), hex32(&p.sha256)),
    }
}

/// One run. `list`: the approved list (Err: not reachable). `installed`: already on this install. `install`: fetch and
/// stage one skin, its size in bytes. `pace`: called between downloads (2 s in the game; nothing in tests).
pub fn seed_skins(marker_path: &Path, list: Result<ApprovedList, String>, installed: &dyn Fn(&SkinSource) -> bool, install: &mut dyn FnMut(&SkinSource) -> Result<u64, SeedErr>, pace: &mut dyn FnMut()) -> SeedResult {
    let mut r = SeedResult::default();
    let list = match list {
        Ok(l) => l,
        Err(e) => {
            eprintln!("skins: seed list not reachable ({e}): tried again at the next launch");
            r.offline = true;
            return r;
        }
    };
    let mut m = Marker::load(marker_path);
    let seeds: Vec<&SkinSource> = list.skins.iter().filter(|e| e.seed).map(|e| &e.source).collect();
    let todo: Vec<&SkinSource> = seeds.iter().copied().filter(|s| !m.done.contains(&key(s))).collect();
    if todo.is_empty() {
        m.list_version = m.list_version.max(list.list_version);
        m.save(marker_path);
        return r;
    }
    let (mut bytes, mut downloads, mut left) = (0u64, 0usize, false);
    for s in todo {
        // blocked (skin_exchange::BLOCKED): not installed, not recorded (a later run takes it once it is unblocked)
        if let Some(why) = crate::skin_exchange::blocked(s) {
            eprintln!("skins: seed {} blocked: {why}", s.short());
            r.skipped += 1;
            left = true;
            continue;
        }
        if installed(s) {
            r.skipped += 1;
            m.done.push(key(s));
            continue;
        }
        if downloads >= MAX_SKINS || bytes >= MAX_BYTES {
            left = true;
            break;
        }
        if downloads > 0 {
            pace();
        }
        downloads += 1;
        match install(s) {
            Ok(n) => {
                bytes += n;
                r.installed += 1;
                m.done.push(key(s));
            }
            Err(SeedErr::Removed) => {
                eprintln!("skins: seed {} is gone from Nucleus: skipped", s.short());
                r.skipped += 1;
                m.done.push(key(s));
            }
            Err(SeedErr::Offline) => {
                eprintln!("skins: seed {}: offline, the rest at the next launch", s.short());
                r.failed += 1;
                left = true;
                break;
            }
            Err(SeedErr::Other(e)) => {
                eprintln!("skins: seed {} not installed: {e}", s.short());
                r.failed += 1;
                left = true;
            }
        }
    }
    // the list version is taken only once every seed of it is done
    if !left {
        m.list_version = m.list_version.max(list.list_version);
    }
    m.save(marker_path);
    eprintln!("skins: seeds: {} installed, {} skipped, {} failed (list version {})", r.installed, r.skipped, r.failed, list.list_version);
    r
}

/// The built-in list, parsed (a bad file is a build bug: the unit test parses it).
pub fn builtin() -> ApprovedList {
    ApprovedList::parse(BUILTIN).unwrap_or_default()
}

/// The list as the §4 document (the cached copy).
pub fn to_json(l: &ApprovedList) -> String {
    use crate::nucleus::catalog::q;
    let h = hex32;
    let es: Vec<String> = l
        .skins
        .iter()
        .map(|e| {
            let (pf, ps) = match e.source.partner {
                Some(p) => (p.nucleus_file.to_string(), q(&h(&p.sha256))),
                None => ("null".into(), "null".into()),
            };
            format!(
                "{{\"nucleus_mod\": {}, \"nucleus_file\": {}, \"sha256\": {}, \"partner_file\": {pf}, \"partner_sha256\": {ps}, \"character\": {}, \"colour\": {}, \"title\": {}, \"author\": {}, \"page_url\": {}, \"seed\": {}}}",
                e.source.nucleus_mod,
                e.source.nucleus_file,
                q(&h(&e.source.sha256)),
                e.character,
                e.colour,
                q(&e.title),
                q(&e.author),
                q(&e.page_url),
                e.seed
            )
        })
        .collect();
    format!("{{\"v\": 1, \"list_version\": {}, \"skins\": [\n{}\n]}}\n", l.list_version, es.join(",\n"))
}

/// Resolve the approved list for seeding: live site list (saved to `<mods>/.skins/approved.json`), or cached /
/// bundled list when the site returns HTTP 404. Offline or non-404 errors keep retrying on the next launch.
pub(crate) fn resolve_seed_list(mods: &Path, site: Result<ApprovedList, String>) -> Result<ApprovedList, String> {
    let cache = mods.join(".skins").join("approved.json");
    match site {
        Ok(l) => {
            let _ = crate::nucleus::queue::write_atomic(&cache, to_json(&l).as_bytes());
            Ok(l)
        }
        Err(e) if e.contains("HTTP 404") => Ok(saved_list(mods)),
        Err(e) => Err(e),
    }
}

/// The site's last answer, else the bundled list.
pub(crate) fn saved_list(mods: &Path) -> ApprovedList {
    let saved = std::fs::read_to_string(mods.join(".skins").join("approved.json")).ok().and_then(|t| ApprovedList::parse(&t).ok());
    saved.unwrap_or_else(builtin)
}

/// The launch's background run (on by default; `MELEE_SKIN_SEEDS=0` or `skin_seeds=0` disables): fetches the approved
/// list from the site (falling back to cached/bundled on 404), installs missing seeds through skin_store, staged for
/// the next start (A2). Runs at most once per process and never on the game thread.
pub fn start_at_launch(mods: Option<std::path::PathBuf>) {
    if !crate::cfg::flag("skin_seeds", true) {
        return;
    }
    let Some(mods) = mods.or_else(crate::skin_store::player_mods_dir).filter(|m| crate::data_home::may_write(m)) else { return };
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(move || {
        let _ = std::thread::Builder::new().name("skin seeds".into()).spawn(move || {
            if !crate::skin_exchange::wait_out_netplay(Duration::from_secs(24 * 3600)) {
                return;
            }
            let _s = melee_engine::arena::SysScope::enter();
            let st = crate::skin_store::Store::from_env(Some(mods.clone()));
            let on_disk = crate::skin_store::installed_sources(&mods);
            let list = resolve_seed_list(&mods, crate::skin_exchange::fetch_approved(&crate::ladder_api::base()));
            seed_skins(
                &mods.join(".skins").join("seeded.json"),
                list,
                // a local copy does not count: other players cannot be shown it
                &|s| on_disk.iter().any(|d| !d.is_local() && d.sha256 == s.sha256 && d.partner == s.partner),
                &mut |s| {
                    use crate::skin_store::FetchError as F;
                    st.fetch(s).map_err(|e| match e {
                        F::Removed => SeedErr::Removed,
                        F::Offline(_) | F::Busy(_) => SeedErr::Offline,
                        e => SeedErr::Other(e.to_string()),
                    })?;
                    let n = std::fs::metadata(st.cached(&s.sha256)).map_or(0, |m| m.len());
                    st.install(s).map_err(SeedErr::Other)?;
                    Ok(n)
                },
                // between downloads; and never during a netplay session (nucleus/mod.rs): a match waits it out
                &mut || {
                    std::thread::sleep(PACE);
                    crate::skin_exchange::wait_out_netplay(Duration::from_secs(24 * 3600));
                },
            );
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin_exchange::ApprovedEntry;

    fn e(n: u8, seed: bool) -> ApprovedEntry {
        ApprovedEntry {
            source: SkinSource { nucleus_mod: 1, nucleus_file: n as i64, sha256: [n; 32], partner: None },
            character: 2,
            colour: 0,
            title: String::new(),
            author: String::new(),
            page_url: String::new(),
            seed,
        }
    }
    fn list(v: i64, es: Vec<ApprovedEntry>) -> Result<ApprovedList, String> {
        Ok(ApprovedList { list_version: v, skins: es })
    }
    fn marker(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("skin_seed_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join(".skins").join("seeded.json")
    }

    #[test]
    fn builtin_list_is_the_owners_seven_posts() {
        let l = builtin();
        assert_eq!(l.list_version, 1);
        // 137 entries, 137 distinct hashes (as of 652ad4761)
        assert_eq!(l.skins.len(), 137);
        let mut posts: Vec<i64> = l.skins.iter().map(|e| e.source.nucleus_mod).collect();
        posts.sort();
        posts.dedup();
        assert_eq!(posts, [16054, 16086, 16284, 16421, 16967, 16969, 17331]);
        assert_eq!(l.skins.iter().filter(|e| e.source.partner.is_some()).count(), 5);
        // data only: no skin bytes in the repo's list
        assert!(BUILTIN.len() < 200_000 && !BUILTIN.contains("base64"));
    }

    #[test]
    fn cached_copy_round_trips() {
        let mut paired = e(4, true);
        paired.source.partner = Some(melee_engine::skins_host::PartnerSource { nucleus_file: 99, sha256: [7; 32] });
        paired.title = "Quote \" and \\ back".into();
        let l = list(3, vec![paired, e(5, false)]).unwrap();
        assert_eq!(ApprovedList::parse(&to_json(&l)).unwrap(), l);
    }

    #[test]
    fn first_launch_installs_seeds_once() {
        let m = marker("once");
        let mut got = Vec::new();
        let mut paced = 0;
        let r = seed_skins(&m, list(7, vec![e(1, true), e(2, false), e(3, true)]), &|_| false, &mut |s| {
            got.push(s.nucleus_file);
            Ok(10)
        }, &mut || paced += 1);
        assert_eq!((r.installed, r.skipped, r.failed, got, paced), (2, 0, 0, vec![1, 3], 1));
        assert_eq!(Marker::load(&m).list_version, 7);
        // the next launch: nothing
        let r = seed_skins(&m, list(7, vec![e(1, true), e(2, false), e(3, true)]), &|_| false, &mut |_| panic!("no install"), &mut || {});
        assert_eq!(r, SeedResult::default());
    }

    #[test]
    fn first_launch_offline_retries_next_launch() {
        let m = marker("offline");
        // the list cannot be had: nothing done, nothing recorded
        let r = seed_skins(&m, Err("offline".into()), &|_| false, &mut |_| panic!("no install"), &mut || {});
        assert!(r.offline);
        assert_eq!(Marker::load(&m), Marker::default());
        // Nucleus offline after the first: the run stops, the rest at the next launch, the version not taken
        let mut n = 0;
        let r = seed_skins(&m, list(3, vec![e(1, true), e(2, true), e(3, true)]), &|_| false, &mut |_| {
            n += 1;
            if n == 1 { Ok(5) } else { Err(SeedErr::Offline) }
        }, &mut || {});
        assert_eq!((r.installed, r.failed), (1, 1));
        assert_eq!(Marker::load(&m).list_version, 0);
        let mut got = Vec::new();
        let r = seed_skins(&m, list(3, vec![e(1, true), e(2, true), e(3, true)]), &|_| false, &mut |s| {
            got.push(s.nucleus_file);
            Ok(5)
        }, &mut || {});
        assert_eq!((r.installed, got), (2, vec![2, 3]));
        assert_eq!(Marker::load(&m).list_version, 3);
    }

    #[test]
    fn new_list_version_installs_only_new() {
        let m = marker("bump");
        seed_skins(&m, list(1, vec![e(1, true)]), &|_| false, &mut |_| Ok(1), &mut || {});
        let mut got = Vec::new();
        let r = seed_skins(&m, list(2, vec![e(1, true), e(4, true), e(5, false)]), &|_| false, &mut |s| {
            got.push(s.nucleus_file);
            Ok(1)
        }, &mut || {});
        assert_eq!((r.installed, got), (1, vec![4]));
        assert_eq!(Marker::load(&m).list_version, 2);
        // already installed some other way: recorded, not fetched
        let r = seed_skins(&m, list(3, vec![e(6, true)]), &|s| s.nucleus_file == 6, &mut |_| panic!("no install"), &mut || {});
        assert_eq!(r.skipped, 1);
    }

    #[test]
    fn removed_skin_is_skipped_not_fatal() {
        let m = marker("removed");
        let mut got = Vec::new();
        let r = seed_skins(&m, list(1, vec![e(1, true), e(2, true)]), &|_| false, &mut |s| {
            got.push(s.nucleus_file);
            if s.nucleus_file == 1 { Err(SeedErr::Removed) } else { Ok(1) }
        }, &mut || {});
        assert_eq!((r.installed, r.skipped, r.failed, got), (1, 1, 0, vec![1, 2]));
        // never asked for again
        let r = seed_skins(&m, list(1, vec![e(1, true), e(2, true)]), &|_| false, &mut |_| panic!("no install"), &mut || {});
        assert_eq!(r, SeedResult::default());
    }

    #[test]
    fn blocked_seed_is_skipped_and_not_recorded() {
        let m = marker("blocked");
        let mut bad = e(9, true);
        bad.source.sha256 = SkinSource::parse_hex(crate::skin_exchange::BLOCKED[0].0).unwrap();
        let mut got = Vec::new();
        let r = seed_skins(&m, list(1, vec![bad.clone(), e(2, true)]), &|_| false, &mut |s| {
            got.push(s.nucleus_file);
            Ok(1)
        }, &mut || {});
        assert_eq!((r.installed, r.skipped, got), (1, 1, vec![2]));
        let mk = Marker::load(&m);
        assert!(!mk.done.contains(&bad.source.hex()));
        assert_eq!(mk.list_version, 0, "the version waits for the blocked one");
    }

    #[test]
    fn caps_per_run() {
        let m = marker("caps");
        let es: Vec<ApprovedEntry> = (0..MAX_SKINS + 6)
            .map(|n| {
                let mut row = e(0, true);
                row.source.nucleus_file = n as i64 + 1;
                row.source.sha256[0] = (n & 0xFF) as u8;
                row.source.sha256[1] = (n >> 8) as u8;
                row
            })
            .collect();
        let mut n = 0;
        let r = seed_skins(&m, list(1, es.clone()), &|_| false, &mut |_| {
            n += 1;
            Ok(1)
        }, &mut || {});
        assert_eq!((r.installed, n), (MAX_SKINS, MAX_SKINS));
        assert_eq!(Marker::load(&m).list_version, 0, "not all done: the version waits");
        // 100 MB: two 60 MB skins, the second goes over and the third waits
        let m = marker("bytes");
        let r = seed_skins(&m, list(1, vec![e(1, true), e(2, true), e(3, true)]), &|_| false, &mut |_| Ok(60 << 20), &mut || {});
        assert_eq!(r.installed, 2);
    }

    #[test]
    fn resolve_seed_list_falls_back_on_404_only() {
        let d = std::env::temp_dir().join(format!("skin_seed_res_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        // 404 without cache falls back to bundled list
        let got = resolve_seed_list(&d, Err("approved list: HTTP 404".into())).unwrap();
        assert_eq!(got.skins.len(), builtin().skins.len());
        // live site answer writes cache and wins
        let site = ApprovedList { list_version: 9, skins: vec![e(7, true)] };
        let got = resolve_seed_list(&d, Ok(site.clone())).unwrap();
        assert_eq!(got, site);
        // 404 with cache uses cached copy
        let got = resolve_seed_list(&d, Err("approved list: HTTP 404".into())).unwrap();
        assert_eq!(got, site);
        // offline error stays Err so the next launch retries
        assert!(resolve_seed_list(&d, Err("connection refused".into())).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
