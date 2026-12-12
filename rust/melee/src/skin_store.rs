//! The Nucleus skin store (skins everywhere, Task 4): fetch a skin by its identity (Nucleus mod and file ids plus the
//! SHA-256 of the costume DAT), keep it in a SHA-256-verified cache, and install it as an additive skins_host skin.
//!
//! * Cache: `MELEE_SKIN_CACHE`, else `<mods>/.skins/cache`. `<cache>/<sha hex[0..2]>/<sha hex>.dat` and `.json` (the
//!   provenance: `{nucleus_mod, nucleus_file, title, author, page_url, character, colour, fetched_at}`). A cache hit is
//!   hashed again on every use; bytes that do not match are deleted and fetched once more. Nothing is mounted from a
//!   file that has not just matched its hash. The cache keeps `MELEE_SKIN_CACHE_MB` (default 500) MB, least recently
//!   used first out, never a file an installed `skins-nucleus-*` mod was made from.
//! * Fetch: `GET {api}/mods/{m}` (the file record's `size` / `sha256` are a pre-check only: a different `sha256` is a
//!   mismatch without a download), then the counted download (`/mods/{m}/download?file={f}`) once per machine, GET only,
//!   the User-Agent `nucleus::http::user_agent()`. 404 / 410 = removed; 429 / 5xx = busy (no retry loop here: the caller
//!   tries again later, after `retry_after`); no answer = offline. A download that is a ZIP is searched for the member
//!   with the hash. `MELEE_NUCLEUS_API` names a loopback fixture for tests (nucleus::http's allow-list).
//! * Install: `<mods>/skins-nucleus-<sha16>/mod.json` (kind `skin`, one costume, `like` = the colour the DAT's own
//!   `Ply<Fighter>5K<Colour>_Share_joint` names, `source` set) and `files/skin.dat`, enabled in enabled.txt; then the
//!   registry is dropped for a rebuild between matches (refused in a match or a rollback session). The new mod's files
//!   are mounted by the next `set_engine_mods` (the replay / clip paths install before it). Installing the same hash
//!   twice is one mod. Only the main costume file is fetched: a partner file (Nana, Sheik) has no Nucleus file id in
//!   a `SkinSource`, so such a skin installs without one (the partner row keeps the partner's own costume).
//! * CLI (the GPU box and agents only; players get the in-game paths): `melee skins info M F`,
//!   `melee skins fetch M F SHA`, `melee skins list`.
//!
//! Never on the game thread and never during a match (nucleus/mod.rs): the callers are the CLI, replay/clip setup
//! before the engine boots, and worker threads.
use crate::cosmetics_import::Json;
use crate::nucleus::{catalog, http};
use melee_core::inlimits::{HttpCaps, HTTP_NUCLEUS_API, HTTP_NUCLEUS_FILE};
use melee_engine::skins_host::{hex32, SkinSource};
use std::path::{Path, PathBuf};

/// What the Nucleus API says about one file of a post.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NucleusFile {
    pub title: String,
    pub author: String,
    pub page_url: String,
    pub filename: String,
    pub character: String,
    pub colour: String,
    pub size: Option<u64>,
    pub sha256: Option<[u8; 32]>,
    pub csp_url: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FetchError {
    /// No answer (no network, refused address, timeout).
    Offline(String),
    /// 404 / 410: the post or file is gone.
    Removed,
    /// The bytes (or the API's declared hash) are not the identity's.
    Mismatch(String),
    /// Over `HTTP_NUCLEUS_FILE`'s cap.
    TooBig,
    /// 429 / 5xx: try again after this many seconds (0: unspecified).
    Busy(u32),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Offline(e) => write!(f, "offline ({e})"),
            FetchError::Removed => write!(f, "removed from Nucleus"),
            FetchError::Mismatch(e) => write!(f, "mismatch: {e}"),
            FetchError::TooBig => write!(f, "too big"),
            FetchError::Busy(s) => write!(f, "busy (retry after {s} s)"),
        }
    }
}

/// Where things go: the API base, the cache, the mods folder.
#[derive(Clone, Debug)]
pub struct Store {
    pub api: String,
    pub cache: PathBuf,
    pub mods: Option<PathBuf>,
    pub cache_mb: u64,
}

/// The mods folder (`MELEE_MODS_DIR` / `mods_dir=`), None when unset.
pub fn mods_dir() -> Option<PathBuf> {
    crate::cfg::text("mods_dir").map(PathBuf::from)
}

/// `MELEE_SKIN_CACHE`, else `<mods>/.skins/cache` (else `.skins/cache` beside the executable).
pub fn cache_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("MELEE_SKIN_CACHE").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let base = mods_dir().unwrap_or_else(|| std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default());
    base.join(".skins").join("cache")
}

impl Store {
    /// From the environment and settings.
    pub fn from_env(mods: Option<PathBuf>) -> Store {
        let api = std::env::var("MELEE_NUCLEUS_API").ok().filter(|s| !s.is_empty() && s.len() < 200).unwrap_or_else(|| catalog::API_BASE.to_string());
        if api != catalog::API_BASE {
            http::set_override(&api);
        }
        let mods = mods.or_else(mods_dir);
        let cache = match std::env::var_os("MELEE_SKIN_CACHE").filter(|d| !d.is_empty()) {
            Some(d) => PathBuf::from(d),
            None => mods.clone().map_or_else(cache_dir, |m| m.join(".skins").join("cache")),
        };
        let cache_mb = std::env::var("MELEE_SKIN_CACHE_MB").ok().and_then(|v| v.parse().ok()).unwrap_or(500);
        Store { api: api.trim_end_matches('/').to_string(), cache, mods, cache_mb }
    }

    /// `<cache>/<hex[0..2]>/<hex>.dat`.
    pub fn cached(&self, sha: &[u8; 32]) -> PathBuf {
        let h = hex32(sha);
        self.cache.join(&h[..2]).join(format!("{h}.dat"))
    }

    fn get(&self, url: &str, caps: &HttpCaps) -> http::Resp {
        http::get(url, caps, &mut |_, _| false)
    }

    /// `GET {api}/mods/{m}`: file `f`'s record.
    pub fn info(&self, m: i64, f: i64) -> Result<NucleusFile, FetchError> {
        let r = self.get(&format!("{}/mods/{m}", self.api), &HTTP_NUCLEUS_API);
        status(&r)?;
        let j = Json::parse(&String::from_utf8_lossy(&r.body)).map_err(|e| FetchError::Offline(format!("bad answer: {e}")))?;
        // the post itself, or wrapped as {"data": {...}}
        let post = match j.get("data") {
            Some(d @ Json::Obj(_)) => d,
            _ => &j,
        };
        let s = |v: &Json, k: &str| v.get(k).and_then(Json::str).unwrap_or("").to_string();
        let Some(Json::Arr(files)) = post.get("files") else { return Err(FetchError::Removed) };
        let file = files.iter().find(|e| matches!(e.get("id"), Some(Json::Num(n)) if *n == f as f64)).ok_or(FetchError::Removed)?;
        Ok(NucleusFile {
            title: s(post, "title"),
            author: s(post, "author"),
            page_url: s(post, "page_url"),
            filename: s(file, "filename"),
            character: s(file, "character"),
            colour: s(file, "color"),
            size: match file.get("size") {
                Some(Json::Num(n)) if *n >= 0.0 => Some(*n as u64),
                _ => None,
            },
            sha256: file.get("sha256").and_then(Json::str).and_then(SkinSource::parse_hex),
            csp_url: s(file, "csp_url"),
        })
    }

    /// The skin's DAT in the cache, fetched when missing or bad (once). The path returned has just matched the hash.
    pub fn fetch(&self, src: &SkinSource) -> Result<PathBuf, FetchError> {
        let p = self.cached(&src.sha256);
        if let Ok(b) = melee_core::inlimits::read_capped(&p, HTTP_NUCLEUS_FILE.max_body) {
            if melee_data::sysfiles::sha256(&b) == src.sha256 {
                touch(&p);
                return Ok(p);
            }
            eprintln!("skins: {} cached file does not match its hash - fetched again", src.short());
            let _ = std::fs::remove_file(&p);
        }
        let info = self.info(src.nucleus_mod, src.nucleus_file)?;
        if let Some(h) = info.sha256.filter(|h| *h != src.sha256) {
            return Err(FetchError::Mismatch(format!("Nucleus lists sha256 {} for file {}", hex32(&h), src.nucleus_file)));
        }
        if info.size.is_some_and(|n| n > HTTP_NUCLEUS_FILE.max_body as u64) {
            return Err(FetchError::TooBig);
        }
        let r = self.get(&catalog::download_url(&self.api, src.nucleus_mod, src.nucleus_file), &HTTP_NUCLEUS_FILE);
        status(&r)?;
        let dat = pick(r.body, &src.sha256).ok_or_else(|| FetchError::Mismatch("the download does not hash to the skin's sha256".into()))?;
        write_atomic(&p, &dat).map_err(FetchError::Offline)?;
        let prov = format!(
            "{{\"nucleus_mod\": {}, \"nucleus_file\": {}, \"title\": {}, \"author\": {}, \"page_url\": {}, \"character\": {}, \"colour\": {}, \"fetched_at\": {}}}\n",
            src.nucleus_mod,
            src.nucleus_file,
            catalog::q(&info.title),
            catalog::q(&info.author),
            catalog::q(&info.page_url),
            catalog::q(&info.character),
            catalog::q(&info.colour),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
        );
        let _ = write_atomic(&p.with_extension("json"), prov.as_bytes());
        self.trim();
        Ok(p)
    }

    /// Fetch (or find) the skin and install it as `<mods>/skins-nucleus-<sha16>`, enabled. Returns (fighter kind,
    /// like colour). Idempotent by hash.
    pub fn install(&self, src: &SkinSource) -> Result<(i32, i32), String> {
        let mods = self.mods.clone().ok_or("no mods folder (mods_dir= / MELEE_MODS_DIR / --mods)")?;
        let p = self.fetch(src).map_err(|e| format!("{}: {e}", src.short()))?;
        let dat = std::fs::read(&p).map_err(|e| e.to_string())?;
        let prov = std::fs::read(p.with_extension("json")).ok().and_then(|b| Json::parse(&String::from_utf8_lossy(&b)).ok());
        let pstr = |k: &str| prov.as_ref().and_then(|j| j.get(k)).and_then(Json::str).unwrap_or("").to_string();
        let prov = Provenance { title: pstr("title"), author: pstr("author"), page_url: pstr("page_url") };
        let (_, fk, like) = write_mod(&mods, src, &prov, &dat)?;
        let _ = melee_engine::skins_host::rebuild_between_matches();
        Ok((fk, like))
    }

    /// Trim the cache to `cache_mb`, least recently used first, keeping what installed mods were made from.
    pub fn trim(&self) {
        let keep: std::collections::HashSet<String> = self.mods.as_deref().map(installed_hashes).unwrap_or_default();
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
        for d in std::fs::read_dir(&self.cache).into_iter().flatten().flatten() {
            for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
                let p = f.path();
                if p.extension().is_some_and(|e| e == "dat") {
                    if let Ok(m) = f.metadata() {
                        files.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), p));
                    }
                }
            }
        }
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        let cap = self.cache_mb << 20;
        files.sort();
        for (_, len, p) in files {
            if total <= cap {
                break;
            }
            let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            if keep.contains(&stem) {
                continue;
            }
            let _ = std::fs::remove_file(&p);
            let _ = std::fs::remove_file(p.with_extension("json"));
            total -= len;
        }
    }
}

/// The credit a skin carries into its mod.json.
#[derive(Clone, Debug, Default)]
pub struct Provenance {
    pub title: String,
    pub author: String,
    pub page_url: String,
}

fn status(r: &http::Resp) -> Result<(), FetchError> {
    match r.status {
        0 => Err(FetchError::Offline(r.err.clone())),
        200..=299 => Ok(()),
        404 | 410 => Err(FetchError::Removed),
        413 => Err(FetchError::TooBig),
        429 | 500..=599 => Err(FetchError::Busy(r.retry_after)),
        s => Err(FetchError::Offline(format!("HTTP {s}"))),
    }
}

/// The bytes that hash to `sha`: the body itself, or a ZIP member.
fn pick(body: Vec<u8>, sha: &[u8; 32]) -> Option<Vec<u8>> {
    if melee_data::sysfiles::sha256(&body) == *sha {
        return Some(body);
    }
    if !body.starts_with(b"PK\x03\x04") {
        return None;
    }
    let z = crate::cosmetics_import::Zip::parse(body).ok()?;
    z.entries.iter().filter_map(|e| z.read(e).ok()).find(|b| melee_data::sysfiles::sha256(b) == *sha)
}

fn touch(p: &Path) {
    if let Ok(f) = std::fs::File::options().append(true).open(p) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

fn write_atomic(p: &Path, b: &[u8]) -> Result<(), String> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    crate::nucleus::queue::write_atomic(p, b).map_err(|e| format!("{}: {e}", p.display()))
}

/// The hashes installed `skins-nucleus-*` mods were made from (their mod.json `source.sha256`).
fn installed_hashes(mods: &Path) -> std::collections::HashSet<String> {
    let mut s = std::collections::HashSet::new();
    for e in std::fs::read_dir(mods).into_iter().flatten().flatten() {
        if !e.file_name().to_string_lossy().starts_with("skins-nucleus-") {
            continue;
        }
        let Ok(b) = std::fs::read(e.path().join("mod.json")) else { continue };
        let Ok(j) = Json::parse(&String::from_utf8_lossy(&b)) else { continue };
        if let Some(Json::Arr(c)) = j.get("skin").and_then(|k| k.get("costumes")) {
            for c in c {
                if let Some(h) = c.get("source").and_then(|x| x.get("sha256")).and_then(Json::str) {
                    s.insert(h.to_ascii_lowercase());
                }
            }
        }
    }
    s
}

/// The mod id a skin installs as.
pub fn mod_id(src: &SkinSource) -> String {
    format!("skins-nucleus-{}", &src.hex()[..16])
}

/// Write `<mods>/skins-nucleus-<sha16>/{mod.json, files/skin.dat}` (staged, then swapped in) and enable it. The
/// fighter and colour are the DAT's own (`Ply<Fighter>5K<Colour>_Share_joint`). Returns (mod folder, fk, like).
pub fn write_mod(mods: &Path, src: &SkinSource, prov: &Provenance, dat: &[u8]) -> Result<(PathBuf, i32, i32), String> {
    if melee_data::sysfiles::sha256(dat) != src.sha256 {
        return Err(format!("{}: the bytes do not hash to the skin's sha256", src.short()));
    }
    let (fk, _tok, col) = crate::nucleus::install::dat_costume(dat)?;
    let f = &catalog::FIGHTERS[fk];
    let col = if col.is_empty() { "Nr".to_string() } else { col };
    let like = f.colours.split(',').position(|c| c.eq_ignore_ascii_case(&col)).ok_or_else(|| format!("{} has no colour {col}", f.label))?;
    let joint = crate::nucleus::install::dat_symbols(dat)?.into_iter().find(|s| s.starts_with("Ply") && s.ends_with("_Share_joint")).ok_or("no costume joint")?;
    let matanim = crate::cosmetics::root_names(dat).into_iter().find(|s| s.ends_with("_Share_matanim_joint"));
    let id = mod_id(src);
    let dir = mods.join(&id);
    let name: String = prov.title.chars().filter(|c| (' '..='~').contains(c)).take(23).collect();
    let name = if name.trim().is_empty() { src.short() } else { name.trim().to_string() };
    let mut cos = format!(
        "{{\"name\": {}, \"file\": \"skins/skin.dat\", \"joint\": {}, \"like\": {like}",
        catalog::q(&name),
        catalog::q(&joint)
    );
    if let Some(m) = matanim {
        cos += &format!(", \"matanim\": {}", catalog::q(&m));
    }
    cos += &format!(", \"source\": {{\"nucleus_mod\": {}, \"nucleus_file\": {}, \"sha256\": \"{}\"}}}}", src.nucleus_mod, src.nucleus_file, src.hex());
    let target = melee_script::geno::registry::VANILLA.iter().find(|v| v.0 == f.pl).map(|v| v.1).ok_or_else(|| format!("{} is not a skin target", f.label))?;
    let json = format!(
        "{{\"kind\": \"skin\", \"name\": {}, \"version\": \"{}\", \"author\": {}, \"homepage\": {},\n \"skin\": {{\"format\": 1, \"target\": {{\"retail\": {}}}, \"costumes\": [{cos}]}}}}\n",
        catalog::q(&name),
        src.short(),
        catalog::q(&prov.author),
        catalog::q(&prov.page_url),
        catalog::q(target)
    );
    let stage = mods.join(format!(".staging-{id}"));
    let _ = std::fs::remove_dir_all(&stage);
    write_atomic(&stage.join("files/skins/skin.dat"), dat)?;
    write_atomic(&stage.join("mod.json"), json.as_bytes())?;
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&stage, &dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    crate::nucleus::install::enabled_edit(mods, &id, true, &[]);
    Ok((dir, fk as i32, like as i32))
}

/// `melee skins info M F | fetch M F SHA | list` (the GPU box and agents).
pub fn cli(args: &[String]) -> std::process::ExitCode {
    use std::process::ExitCode;
    let n = |i: usize| args.get(i).and_then(|s| s.parse::<i64>().ok());
    let st = Store::from_env(None);
    match args.first().map(String::as_str) {
        Some("info") => match (n(1), n(2)) {
            (Some(m), Some(f)) => match st.info(m, f) {
                Ok(i) => {
                    println!(
                        "{{\"title\": {}, \"author\": {}, \"page_url\": {}, \"filename\": {}, \"character\": {}, \"colour\": {}, \"size\": {}, \"sha256\": {}, \"csp_url\": {}}}",
                        catalog::q(&i.title),
                        catalog::q(&i.author),
                        catalog::q(&i.page_url),
                        catalog::q(&i.filename),
                        catalog::q(&i.character),
                        catalog::q(&i.colour),
                        i.size.map_or("null".into(), |s| s.to_string()),
                        i.sha256.map_or("null".into(), |h| format!("\"{}\"", hex32(&h))),
                        catalog::q(&i.csp_url)
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("skins info: {e}");
                    ExitCode::FAILURE
                }
            },
            _ => usage(),
        },
        Some("fetch") => match (n(1), n(2), args.get(3).and_then(|h| SkinSource::parse_hex(h))) {
            (Some(m), Some(f), Some(sha256)) => match st.fetch(&SkinSource { nucleus_mod: m, nucleus_file: f, sha256 }) {
                Ok(p) => {
                    println!("{}", p.display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("skins fetch: {e}");
                    ExitCode::FAILURE
                }
            },
            _ => usage(),
        },
        Some("list") => {
            let mut v: Vec<String> = Vec::new();
            for d in std::fs::read_dir(&st.cache).into_iter().flatten().flatten() {
                for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
                    let p = f.path();
                    if p.extension().is_some_and(|e| e == "dat") {
                        let prov = std::fs::read_to_string(p.with_extension("json")).unwrap_or_default().replace('\n', "");
                        v.push(format!("{}\t{}\t{prov}", p.file_stem().unwrap_or_default().to_string_lossy(), f.metadata().map_or(0, |m| m.len())));
                    }
                }
            }
            v.sort();
            for l in v {
                println!("{l}");
            }
            ExitCode::SUCCESS
        }
        _ => usage(),
    }
}

fn usage() -> std::process::ExitCode {
    eprintln!("usage: melee skins info MOD FILE | fetch MOD FILE SHA256 | list   (cache: MELEE_SKIN_CACHE, else <mods>/.skins/cache; MELEE_NUCLEUS_API: a loopback fixture)");
    std::process::ExitCode::from(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    /// A loopback Nucleus API: path -> (status, body); every request's path is recorded. 127.0.0.1 only.
    struct Mock {
        base: String,
        routes: Arc<Mutex<Vec<(String, u32, Vec<u8>)>>>,
        seen: Arc<Mutex<Vec<String>>>,
    }
    impl Mock {
        fn start() -> Mock {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://127.0.0.1:{}/api/public/v1", l.local_addr().unwrap().port());
            let routes: Arc<Mutex<Vec<(String, u32, Vec<u8>)>>> = Default::default();
            let seen: Arc<Mutex<Vec<String>>> = Default::default();
            let (r, s) = (routes.clone(), seen.clone());
            std::thread::spawn(move || {
                for c in l.incoming().flatten() {
                    let mut c = c;
                    c.set_read_timeout(Some(std::time::Duration::from_secs(5))).ok();
                    let mut req = Vec::new();
                    let mut b = [0u8; 2048];
                    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                        match c.read(&mut b) {
                            Ok(n) if n > 0 => req.extend_from_slice(&b[..n]),
                            _ => break,
                        }
                    }
                    let line = String::from_utf8_lossy(&req).lines().next().unwrap_or("").to_string();
                    let path = line.split(' ').nth(1).unwrap_or("").to_string();
                    s.lock().unwrap().push(path.clone());
                    let (st, body) = r.lock().unwrap().iter().find(|x| x.0 == path).map_or((404, b"{}".to_vec()), |x| (x.1, x.2.clone()));
                    let _ = c.write_all(format!("HTTP/1.1 {st} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
                    let _ = c.write_all(&body);
                }
            });
            http::set_override(&base);
            Mock { base, routes, seen }
        }
        fn route(&self, path: &str, status: u32, body: &[u8]) {
            let mut r = self.routes.lock().unwrap();
            r.retain(|x| x.0 != path);
            r.push((path.to_string(), status, body.to_vec()));
        }
        fn count(&self, path: &str) -> usize {
            self.seen.lock().unwrap().iter().filter(|p| *p == path).count()
        }
    }

    /// A synthetic Fox costume: an HSD archive whose root is `PlyFox5K<col>_Share_joint` (one joint), `tex` filler.
    fn costume(col: &str, tex: u8) -> Vec<u8> {
        let mut body = vec![0u8; 0x40];
        body[4..8].copy_from_slice(&1u32.to_be_bytes());
        body.extend_from_slice(&[tex; 16]);
        let name = format!("PlyFox5K{col}_Share_joint\0");
        let mut f = vec![0u8; 0x20];
        let total = 0x20 + body.len() + 8 + name.len();
        f[0..4].copy_from_slice(&(total as u32).to_be_bytes());
        f[4..8].copy_from_slice(&(body.len() as u32).to_be_bytes());
        f[12..16].copy_from_slice(&1u32.to_be_bytes());
        f.extend_from_slice(&body);
        f.extend_from_slice(&[0; 8]);
        f.extend_from_slice(name.as_bytes());
        f
    }

    fn post(m: i64, f: i64, sha: Option<&[u8; 32]>, size: usize) -> Vec<u8> {
        let sha = sha.map_or("null".to_string(), |h| format!("\"{}\"", hex32(h)));
        format!(
            r#"{{"id":{m},"title":"Test Fox","author":"Fixture","page_url":"https://ssbmnucleus.net/post/{m}/x","files":[{{"id":{f},"filename":"PlFxGr test.dat","file_type":"character_dat","character":"Fox","color":"Green","size":{size},"sha256":{sha},"csp_url":null}}]}}"#
        )
        .into_bytes()
    }

    fn store(tag: &str, mock: &Mock) -> Store {
        let root = std::env::temp_dir().join(format!("skin_store_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("mods")).unwrap();
        Store { api: mock.base.clone(), cache: root.join("cache"), mods: Some(root.join("mods")), cache_mb: 500 }
    }

    fn src(m: i64, f: i64, dat: &[u8]) -> SkinSource {
        SkinSource { nucleus_mod: m, nucleus_file: f, sha256: melee_data::sysfiles::sha256(dat) }
    }
    fn dl(m: i64, f: i64) -> String {
        format!("/api/public/v1/mods/{m}/download?file={f}")
    }

    #[test]
    fn fetch_verifies_and_caches() {
        let mock = Mock::start();
        let st = store("cache", &mock);
        let dat = costume("Gr", 1);
        let s = src(5001, 1, &dat);
        mock.route("/api/public/v1/mods/5001", 200, &post(5001, 1, Some(&s.sha256), dat.len()));
        mock.route(&dl(5001, 1), 200, &dat);
        let p = st.fetch(&s).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), dat);
        assert!(p.ends_with(format!("{}/{}.dat", &s.hex()[..2], s.hex())));
        assert!(std::fs::read_to_string(p.with_extension("json")).unwrap().contains("\"nucleus_file\": 1"));
        assert_eq!(st.fetch(&s).unwrap(), p);
        assert_eq!((mock.count(&dl(5001, 1)), mock.count("/api/public/v1/mods/5001")), (1, 1));
        let i = st.info(5001, 1).unwrap();
        assert_eq!((i.title.as_str(), i.colour.as_str(), i.size, i.sha256), ("Test Fox", "Green", Some(dat.len() as u64), Some(s.sha256)));
    }

    #[test]
    fn api_sha_differs_from_expected_is_mismatch_without_download() {
        let mock = Mock::start();
        let st = store("apisha", &mock);
        let dat = costume("Gr", 2);
        let s = src(5002, 1, &dat);
        mock.route("/api/public/v1/mods/5002", 200, &post(5002, 1, Some(&[7; 32]), dat.len()));
        mock.route(&dl(5002, 1), 200, &dat);
        assert!(matches!(st.fetch(&s), Err(FetchError::Mismatch(_))));
        assert_eq!(mock.count(&dl(5002, 1)), 0);
    }

    #[test]
    fn downloaded_bytes_differ_is_mismatch_and_nothing_kept() {
        let mock = Mock::start();
        let st = store("dlbad", &mock);
        let dat = costume("Gr", 3);
        let s = src(5003, 1, &dat);
        mock.route("/api/public/v1/mods/5003", 200, &post(5003, 1, None, dat.len()));
        mock.route(&dl(5003, 1), 200, &costume("Gr", 4));
        assert!(matches!(st.fetch(&s), Err(FetchError::Mismatch(_))));
        assert!(!st.cached(&s.sha256).exists());
    }

    #[test]
    fn cache_hit_with_wrong_bytes_is_refetched_once() {
        let mock = Mock::start();
        let st = store("bad_cache", &mock);
        let dat = costume("Gr", 5);
        let s = src(5004, 1, &dat);
        mock.route("/api/public/v1/mods/5004", 200, &post(5004, 1, Some(&s.sha256), dat.len()));
        mock.route(&dl(5004, 1), 200, &dat);
        let p = st.fetch(&s).unwrap();
        // the file goes bad on disk: hashed on use, deleted, fetched once more
        std::fs::write(&p, b"truncated").unwrap();
        assert_eq!(st.fetch(&s).unwrap(), p);
        assert_eq!((std::fs::read(&p).unwrap() == dat, mock.count(&dl(5004, 1))), (true, 2));
        // bad again, and the server now serves bad bytes too: one more download, a mismatch, and no cache file
        std::fs::write(&p, b"edited").unwrap();
        mock.route(&dl(5004, 1), 200, b"swapped");
        assert!(matches!(st.fetch(&s), Err(FetchError::Mismatch(_))));
        assert_eq!(mock.count(&dl(5004, 1)), 3);
        assert!(!p.exists());
    }

    #[test]
    fn removed_404_410_is_removed() {
        let mock = Mock::start();
        let st = store("gone", &mock);
        let dat = costume("Gr", 6);
        // no route: 404
        assert_eq!(st.fetch(&src(5005, 1, &dat)), Err(FetchError::Removed));
        mock.route("/api/public/v1/mods/5006", 410, b"{}");
        assert_eq!(st.fetch(&src(5006, 1, &dat)), Err(FetchError::Removed));
        // the post is there, the file id is not
        mock.route("/api/public/v1/mods/5007", 200, &post(5007, 9, None, 1));
        assert_eq!(st.fetch(&src(5007, 1, &dat)), Err(FetchError::Removed));
        // the record is there, the download is gone
        mock.route("/api/public/v1/mods/5008", 200, &post(5008, 1, None, 1));
        mock.route(&dl(5008, 1), 410, b"");
        assert_eq!(st.fetch(&src(5008, 1, &dat)), Err(FetchError::Removed));
    }

    #[test]
    fn busy_429_is_busy_no_retry_loop() {
        let mock = Mock::start();
        let st = store("busy", &mock);
        let dat = costume("Gr", 7);
        mock.route("/api/public/v1/mods/5009", 429, b"{}");
        assert!(matches!(st.fetch(&src(5009, 1, &dat)), Err(FetchError::Busy(_))));
        assert_eq!(mock.count("/api/public/v1/mods/5009"), 1);
        mock.route("/api/public/v1/mods/5010", 503, b"{}");
        assert!(matches!(st.fetch(&src(5010, 1, &dat)), Err(FetchError::Busy(_))));
        assert_eq!(mock.count("/api/public/v1/mods/5010"), 1);
    }

    #[test]
    fn too_big_by_declared_size() {
        let mock = Mock::start();
        let st = store("big", &mock);
        let dat = costume("Gr", 8);
        mock.route("/api/public/v1/mods/5011", 200, &post(5011, 1, None, HTTP_NUCLEUS_FILE.max_body + 1));
        assert_eq!(st.fetch(&src(5011, 1, &dat)), Err(FetchError::TooBig));
        assert_eq!(mock.count(&dl(5011, 1)), 0);
    }

    #[test]
    fn install_is_idempotent_by_hash() {
        let mock = Mock::start();
        let st = store("install", &mock);
        let dat = costume("Gr", 9);
        let s = src(5012, 1, &dat);
        mock.route("/api/public/v1/mods/5012", 200, &post(5012, 1, Some(&s.sha256), dat.len()));
        mock.route(&dl(5012, 1), 200, &dat);
        let mods = st.mods.clone().unwrap();
        // an explicit enabled set (with none, every mod is on and enabled.txt is left alone)
        std::fs::write(mods.join("enabled.txt"), "someone-else\n").unwrap();
        assert_eq!(st.install(&s), Ok((1, 3)));
        assert_eq!(st.install(&s), Ok((1, 3)));
        let ids: Vec<String> = std::fs::read_dir(&mods).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with('.') && n != "enabled.txt").collect();
        assert_eq!(ids, vec![mod_id(&s)]);
        let j = std::fs::read_to_string(mods.join(mod_id(&s)).join("mod.json")).unwrap();
        assert!(j.contains("\"like\": 3") && j.contains(&s.hex()) && j.contains("\"retail\": \"fox\""), "{j}");
        assert_eq!(std::fs::read(mods.join(mod_id(&s)).join("files/skins/skin.dat")).unwrap(), dat);
        assert_eq!(std::fs::read_to_string(mods.join("enabled.txt")).unwrap().lines().filter(|l| *l == mod_id(&s)).count(), 1);
        assert_eq!(mock.count(&dl(5012, 1)), 1);
        // the mod.json reads back through skins_host with its source checked
        let mut reg = melee_engine::skins_host::Reg::default();
        struct T;
        impl melee_engine::skins_host::Targets for T {
            fn define_resolve(&self, _: &str) -> i32 { -1 }
            fn define_base_kind(&self, _: i32) -> i32 { -1 }
            fn define_costume_count_native(&self, _: i32) -> i32 { 0 }
            fn kind_for_file(&self, pl: &str) -> i32 { melee_script::geno::Registry::kind_for_file(pl, &melee_script::geno::NoEnv) }
        }
        let took = melee_engine::skins_host::read_text(&mut reg, &mod_id(&s), &mods.join(mod_id(&s)).join("files"), j.as_bytes(), &T);
        assert_eq!(took, 1, "{:?}", reg.log);
        assert_eq!(reg.c[0].source, Some(s));
    }

    #[test]
    fn trim_keeps_installed_and_drops_oldest() {
        let mock = Mock::start();
        let mut st = store("trim", &mock);
        st.cache_mb = 0;
        let (a, b) = (costume("Gr", 10), costume("Gr", 11));
        let (sa, sb) = (src(1, 1, &a), src(1, 2, &b));
        for (s, d) in [(&sa, &a), (&sb, &b)] {
            write_atomic(&st.cached(&s.sha256), d).unwrap();
        }
        write_mod(st.mods.as_deref().unwrap(), &sa, &Provenance::default(), &a).unwrap();
        st.trim();
        assert!(st.cached(&sa.sha256).exists());
        assert!(!st.cached(&sb.sha256).exists());
    }
}
