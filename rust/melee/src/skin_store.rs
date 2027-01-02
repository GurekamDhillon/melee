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
//!   with the hash. A file without a download of its own comes out of the post's archive, which stays in the cache
//!   (`<cache>/posts/<m>.dat`). `MELEE_NUCLEUS_API` names a loopback fixture for tests (nucleus::http's allow-list).
//! * Partner (the desktop's amendment, Dec 12): a skin may name a partner file (`partner_file` + `partner_sha256`:
//!   Ice Climbers' Nana, Zelda's Sheik). The two are ONE unit: fetched, verified and installed together, or not at
//!   all. Popo and Zelda skins without one are refused; a partner on any other fighter is refused.
//! * Install: `<mods>/skins-nucleus-<sha16>/mod.json` (kind `skin`, one costume, `like` = the colour the DAT's own
//!   `Ply<Fighter>5K<Colour>_Share_joint` names, `source` set) and `files/skins/<sha16>/skin.dat` (+ `partner.dat`;
//!   each skin its own folder, since the payload is mounted over the disc by path), enabled in enabled.txt. Install
//!   only STAGES and queues (`skins_host::queue_session_skin`); the game thread drains the queue between matches
//!   (`drain_pending`), and in a running game the skin shows from the next start (the costume descriptors are fixed
//!   for the process). Installing the same hash twice is one mod.
//! * CLI (the GPU box and agents only; players get the in-game paths): `melee skins info M F`,
//!   `melee skins fetch M F SHA [--partner F2 SHA2]`, `melee skins install M F SHA [--partner F2 SHA2]` (Store::install:
//!   staged and queued, one unit with its partner), `melee skins list`.
//! * Art: an install carries the file's portrait and stock icon (the API's `csp_url` / `stock_url`, fetched from the
//!   Nucleus media host only) into the skin as `.gxtex` files (skin_art.rs); a picture that cannot be had leaves the
//!   default art.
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
    /// The stock icon's picture (the post's `stock_url`), "" for none.
    pub stock_url: String,
    /// The file is in the post's public `files` list, with a download of its own. Some posts list only part of their
    /// archive there (the GPU box's Dec 12 finds: 16054/12127, 16284/12665 and /12669, 16421/13008, 16969/14731), and a
    /// pack's files (ours: 17732 to 17740) have no address there; such a file id answers 404 on its own download and is
    /// taken from the post's archive by its hash ([`Store::fetch`]).
    pub listed: bool,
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
    /// Asked while something is read from the network: true stops that.
    pub stop: fn() -> bool,
}

/// The mods folder (`MELEE_MODS_DIR` / `mods_dir=`), None when unset.
pub fn mods_dir() -> Option<PathBuf> {
    crate::cfg::text("mods_dir").map(PathBuf::from)
}

/// The player's mods folder: [`mods_dir`], else `<exe dir>/mods` (a fresh release install sets nothing:
/// the first install makes it and mods.rs mounts it from the next launch). None with `MELEE_MODS=0`.
pub fn player_mods_dir() -> Option<PathBuf> {
    if !crate::cfg::flag("mods", true) {
        return None;
    }
    mods_dir().or_else(exe_mods_dir)
}

/// `<exe dir>/mods` (the Nucleus engine's default too, nucleus/mod.rs).
pub fn exe_mods_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("mods")))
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
        Store { api: api.trim_end_matches('/').to_string(), cache, mods, cache_mb, stop: || false }
    }

    /// `<cache>/<hex[0..2]>/<hex>.dat`.
    pub fn cached(&self, sha: &[u8; 32]) -> PathBuf {
        let h = hex32(sha);
        self.cache.join(&h[..2]).join(format!("{h}.dat"))
    }

    fn get(&self, url: &str, caps: &HttpCaps) -> http::Resp {
        http::get(url, caps, &mut |_, _| (self.stop)())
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
        let none = Vec::new();
        let files = match post.get("files") {
            Some(Json::Arr(a)) => a,
            _ => &none,
        };
        let Some(file) = files.iter().find(|e| matches!(e.get("id"), Some(Json::Num(n)) if *n == f as f64)) else {
            // the post is there and this id is not in its public list: not "removed" (the site shows it); the bytes
            // come from the post's archive, matched by hash
            return Ok(NucleusFile { title: s(post, "title"), author: s(post, "author"), page_url: s(post, "page_url"), listed: false, ..Default::default() });
        };
        Ok(NucleusFile {
            listed: !catalog::zip_only(file),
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
            stock_url: s(file, "stock_url"),
        })
    }

    /// One file of a post in the cache (content-addressed by `sha`), fetched when missing or bad (once). The path
    /// returned has just matched the hash.
    fn fetch_file(&self, m: i64, f: i64, sha: &[u8; 32], label: &str) -> Result<PathBuf, FetchError> {
        let p = self.cached(sha);
        if let Ok(b) = melee_core::inlimits::read_capped(&p, HTTP_NUCLEUS_FILE.max_body) {
            if melee_data::sysfiles::sha256(&b) == *sha {
                touch(&p);
                return Ok(p);
            }
            eprintln!("skins: {label} cached file does not match its hash - fetched again");
            let _ = std::fs::remove_file(&p);
        }
        if m == melee_engine::skins_host::OURS {
            return Err(FetchError::Removed); // from our own mods: no post to ask for
        }
        let info = self.info(m, f)?;
        if let Some(h) = info.sha256.filter(|h| h != sha) {
            return Err(FetchError::Mismatch(format!("Nucleus lists sha256 {} for file {f}", hex32(&h))));
        }
        if info.size.is_some_and(|n| n > HTTP_NUCLEUS_FILE.max_body as u64) {
            return Err(FetchError::TooBig);
        }
        // a listed file: its own counted download; any other: the member with the hash out of the post's archive (one
        // counted download of the post, kept for its other files)
        let archive = self.cache.join("posts").join(format!("{m}.dat"));
        let kept = || pick(melee_core::inlimits::read_capped(&archive, HTTP_NUCLEUS_FILE.max_body).ok()?, sha);
        let dat = match (!info.listed).then(kept).flatten() {
            Some(dat) => {
                touch(&archive);
                dat
            }
            None => {
                let r = self.get(&catalog::download_url(&self.api, m, if info.listed { f } else { 0 }), &HTTP_NUCLEUS_FILE);
                status(&r)?;
                if !info.listed {
                    eprintln!("skins: {label}: file {f} has no download of its own: taken from the archive of post {m}");
                    write_atomic(&archive, &r.body).map_err(FetchError::Offline)?;
                }
                pick(r.body, sha).ok_or_else(|| FetchError::Mismatch(format!("the download of file {f} does not hash to its sha256")))?
            }
        };
        write_atomic(&p, &dat).map_err(FetchError::Offline)?;
        let prov = format!(
            "{{\"nucleus_mod\": {m}, \"nucleus_file\": {f}, \"title\": {}, \"author\": {}, \"page_url\": {}, \"character\": {}, \"colour\": {}, \"csp_url\": {}, \"stock_url\": {}, \"fetched_at\": {}}}\n",
            catalog::q(&info.title),
            catalog::q(&info.author),
            catalog::q(&info.page_url),
            catalog::q(&info.character),
            catalog::q(&info.colour),
            catalog::q(&info.csp_url),
            catalog::q(&info.stock_url),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
        );
        let _ = write_atomic(&p.with_extension("json"), prov.as_bytes());
        self.trim();
        Ok(p)
    }

    /// The skin in the cache: its DAT and, when it names one, its partner file, fetched and verified as one unit (a
    /// partner that cannot be had fails the whole skin).
    pub fn fetch(&self, src: &SkinSource) -> Result<Fetched, FetchError> {
        let dat = self.fetch_file(src.nucleus_mod, src.nucleus_file, &src.sha256, &src.short())?;
        let partner = match src.partner {
            None => None,
            Some(p) => Some(self.fetch_file(src.nucleus_mod, p.nucleus_file, &p.sha256, &format!("{} partner", src.short()))?),
        };
        Ok(Fetched { dat, partner })
    }

    /// Fetch (or find) the skin and STAGE it as `<mods>/skins-nucleus-<sha16>`, enabled, and queue it
    /// (skins_host::queue_session_skin); never a registry rebuild here. Returns
    /// (fighter kind, like colour). Idempotent by hash.
    pub fn install(&self, src: &SkinSource) -> Result<(i32, i32), String> {
        let mods = self.mods.clone().ok_or("no mods folder (mods_dir= / MELEE_MODS_DIR / --mods)")?;
        let got = self.fetch(src).map_err(|e| format!("{}: {e}", src.short()))?;
        let dat = std::fs::read(&got.dat).map_err(|e| e.to_string())?;
        let partner = match &got.partner {
            Some(p) => Some(std::fs::read(p).map_err(|e| e.to_string())?),
            None => None,
        };
        let prov = std::fs::read(got.dat.with_extension("json")).ok().and_then(|b| Json::parse(&String::from_utf8_lossy(&b)).ok());
        let pstr = |k: &str| prov.as_ref().and_then(|j| j.get(k)).and_then(Json::str).unwrap_or("").to_string();
        let num = |k: &str| match prov.as_ref().and_then(|j| j.get(k)) {
            Some(Json::Num(n)) => *n as i64,
            _ => 0,
        };
        // the cache is by hash: the same bytes fetched for another post carry that post's addresses, not this one's
        let ours = num("nucleus_mod") == src.nucleus_mod && num("nucleus_file") == src.nucleus_file;
        let urls = match (prov.as_ref().and_then(|j| j.get("csp_url")).filter(|_| ours), prov.as_ref().and_then(|j| j.get("stock_url")).filter(|_| ours)) {
            // a cache entry from before the art was carried (or another post's): ask the API once for the addresses
            (None, None) => self.info(src.nucleus_mod, src.nucleus_file).map(|i| (i.csp_url, i.stock_url)).unwrap_or_default(),
            _ => (pstr("csp_url"), pstr("stock_url")),
        };
        let prov = Provenance { title: pstr("title"), author: pstr("author"), page_url: pstr("page_url"), ..Default::default() };
        let (csp, stock) = (self.art(&urls.0, &src.short(), "portrait"), self.art(&urls.1, &src.short(), "stock icon"));
        if (self.stop)() {
            return Err("stopped before it had its pictures".into());
        }
        let (dir, fk, like) = write_mod(&mods, src, &prov, &dat, partner.as_deref(), csp.as_deref(), stock.as_deref(), &|_| Ok(()))?;
        melee_engine::skins_host::queue_session_skin(melee_engine::skins_host::SkinMod { id: mod_id(src), payload: dir.join("files"), dir });
        Ok((fk, like))
    }

    /// A skin's picture (its portrait or stock icon PNG) from the Nucleus media host, None when it has none or it
    /// cannot be had (the skin then shows the default art). Only `https://media.ssbmnucleus.net/` is asked (a loopback
    /// fixture's own address in tests); GET only, the picture cap.
    pub fn art(&self, url: &str, label: &str, what: &str) -> Option<Vec<u8>> {
        if url.is_empty() {
            return None;
        }
        // the API may give a media-relative path (catalog::media_full)
        let url = &catalog::media_full(url);
        if !self.media_ok(url) {
            eprintln!("skins: {label}: the {what} is not on the Nucleus media host - default art");
            return None;
        }
        let r = self.get(url, &melee_core::inlimits::HTTP_NUCLEUS_PIC.body(crate::skin_art::ART_MAX_BYTES));
        if r.status != 200 {
            eprintln!("skins: {label}: the {what} could not be fetched ({}) - default art", if r.status == 0 { r.err.clone() } else { format!("HTTP {}", r.status) });
            return None;
        }
        Some(r.body)
    }

    /// The art host rule: `https://media.ssbmnucleus.net/<path>` (no `..`, no query tricks), or, against a loopback
    /// API fixture, that fixture's own origin.
    pub fn media_ok(&self, url: &str) -> bool {
        let tail_ok = |t: &str| !t.is_empty() && !t.contains("..") && !t.contains('@') && !t.contains('\\') && t.chars().all(|c| c.is_ascii_graphic());
        if let Some(t) = url.strip_prefix(catalog::MEDIA_BASE) {
            return tail_ok(t);
        }
        let loopback = ["http://127.0.0.1:", "http://localhost:"].iter().any(|p| self.api.starts_with(p));
        if loopback {
            let origin_end = self.api[7..].find('/').map_or(self.api.len(), |i| i + 7);
            if let Some(t) = url.strip_prefix(&self.api[..origin_end]) {
                return t.starts_with('/') && tail_ok(t);
            }
        }
        false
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

/// A fetched skin's verified files in the cache.
#[derive(Clone, Debug, PartialEq)]
pub struct Fetched {
    pub dat: PathBuf,
    pub partner: Option<PathBuf>,
}

/// The credit a skin carries into its mod.json.
#[derive(Clone, Debug, Default)]
pub struct Provenance {
    pub title: String,
    pub author: String,
    pub page_url: String,
    /// What a wardrobe mix is made of (wardrobe/mod.rs), empty for any other skin.
    pub mix: String,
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
    if let (true, Ok(f)) = (crate::data_home::may_write(p), std::fs::File::options().append(true).open(p)) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

fn write_atomic(p: &Path, b: &[u8]) -> Result<(), String> {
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

/// Every sourced skin costume in the mods folder's skin mods (their mod.json `source` keys): what this install has on
/// disk before the registry is built (the online match's setup, skin_exchange.rs). The registry still checks each one's
/// bytes when it is built; a row that fails is not shown.
pub fn installed_sources(mods: &Path) -> Vec<SkinSource> {
    let dirs = std::fs::read_dir(mods).into_iter().flatten().flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.'));
    dirs.flat_map(|e| costume_sources(&e.path())).flatten().collect()
}

/// The `source` of each costume in the skin mod at `dir` (None: a costume without a well-formed one).
pub(crate) fn costume_sources(dir: &Path) -> Vec<Option<SkinSource>> {
    let Ok(b) = melee_core::inlimits::read_capped(&dir.join("mod.json"), 1 << 20) else { return Vec::new() };
    let Ok(j) = Json::parse(&String::from_utf8_lossy(&b)) else { return Vec::new() };
    let Some(Json::Arr(c)) = j.get("skin").and_then(|k| k.get("costumes")) else { return Vec::new() };
    c.iter().map(costume_source).collect()
}

/// A mod.json costume's `source`, by the registry's rules: [`SkinSource::ids_ok`], and the partner's file and hash both
/// or neither.
pub(crate) fn costume_source(costume: &Json) -> Option<SkinSource> {
    let src = costume.get("source")?;
    let n = |k: &str| match src.get(k) {
        Some(Json::Num(x)) if *x >= 0.0 && x.fract() == 0.0 => Some(*x as i64),
        _ => None,
    };
    let h = |k: &str| src.get(k).and_then(Json::str).and_then(SkinSource::parse_hex);
    let partner = match (n("partner_file"), h("partner_sha256")) {
        (Some(nucleus_file), Some(sha256)) => Some(melee_engine::skins_host::PartnerSource { nucleus_file, sha256 }),
        (None, None) => None,
        _ => return None,
    };
    Some(SkinSource { nucleus_mod: n("nucleus_mod")?, nucleus_file: n("nucleus_file")?, sha256: h("sha256")?, partner }).filter(SkinSource::ids_ok)
}

/// The mod id a skin installs as.
pub fn mod_id(src: &SkinSource) -> String {
    format!("skins-{}-{}", if src.is_local() { "local" } else { "nucleus" }, install_key(src))
}

/// The 16 hex digits an install is keyed on (its mod folder and its payload folder): the main file's SHA-256 alone,
/// or, with a partner, SHA-256 over the raw 64 bytes `main sha256 || partner sha256`, so the same main file with
/// another partner file is its own install instead of replacing the first (amendment A5).
pub fn install_key(src: &SkinSource) -> String {
    match src.partner {
        None => src.hex()[..16].to_string(),
        Some(p) => {
            let mut b = [0u8; 64];
            b[..32].copy_from_slice(&src.sha256);
            b[32..].copy_from_slice(&p.sha256);
            hex32(&melee_data::sysfiles::sha256(&b))[..16].to_string()
        }
    }
}

/// Popo -> Nana, Zelda -> Sheik (catalog FIGHTERS order).
pub(crate) fn partner_of(f: usize) -> Option<usize> {
    match f {
        10 => Some(11),
        19 => Some(7),
        _ => None,
    }
}

/// Write `<mods>/skins-nucleus-<sha16>/{mod.json, files/skins/skin.dat [, files/skins/partner.dat]}` (staged, then
/// swapped in) and enable it. The fighter and colour are the DAT's own (`Ply<Fighter>5K<Colour>_Share_joint`).
/// One unit: Popo and Zelda skins need their partner file (Nana / Sheik, the same colour slot), named in `src` and
/// matching its hash; a partner on any other fighter is refused. `csp` / `stock`: the skin's portrait and stock icon
/// as the Nucleus media host serves them (PNG); each is fitted and encoded as a `.gxtex` (skin_art.rs) beside the DAT
/// and named by the costume's `csp` / `stock` keys (a `.gxtex` is taken as it is). A picture that cannot be converted is
/// left out (default art, one log line); it never fails the install. A wardrobe mix has a folder name of its own.
/// Returns (mod folder, fk, like).
pub fn write_mod(mods: &Path, src: &SkinSource, prov: &Provenance, dat: &[u8], partner: Option<&[u8]>, csp: Option<&[u8]>, stock: Option<&[u8]>, gate: crate::nucleus::install::Gate) -> Result<(PathBuf, i32, i32), String> {
    if melee_data::sysfiles::sha256(dat) != src.sha256 {
        return Err(format!("{}: the bytes do not hash to the skin's sha256", src.short()));
    }
    let (fk, _tok, col) = crate::nucleus::install::dat_costume(dat)?;
    let f = &catalog::FIGHTERS[fk];
    let col = if col.is_empty() { "Nr".to_string() } else { col };
    let like = f.colours.split(',').position(|c| c.eq_ignore_ascii_case(&col)).ok_or_else(|| format!("{} has no colour {col}", f.label))?;
    let joints = |d: &[u8]| -> Result<(String, Option<String>), String> {
        let j = crate::nucleus::install::dat_symbols(d)?.into_iter().find(|s| s.starts_with("Ply") && s.ends_with("_Share_joint")).ok_or("no costume joint")?;
        Ok((j, crate::cosmetics::root_names(d).into_iter().find(|s| s.ends_with("_Share_matanim_joint"))))
    };
    let (joint, matanim) = joints(dat)?;
    let pjson = match (partner_of(fk), src.partner, partner) {
        (None, None, None) => String::new(),
        (None, _, _) => return Err(format!("{}: a partner file on {}, which has none", src.short(), f.label)),
        (Some(pf), Some(ps), Some(pd)) => {
            if melee_data::sysfiles::sha256(pd) != ps.sha256 {
                return Err(format!("{}: the partner bytes do not hash to partner_sha256", src.short()));
            }
            let (pk, _, pcol) = crate::nucleus::install::dat_costume(pd)?;
            let pcol = if pcol.is_empty() { "Nr".to_string() } else { pcol };
            let pi = catalog::FIGHTERS[pf].colours.split(',').position(|c| c.eq_ignore_ascii_case(&pcol));
            if pk != pf || pi != Some(like) {
                return Err(format!("{}: the partner file is not {}'s colour {like} costume", src.short(), catalog::FIGHTERS[pf].label));
            }
            let (pj, pm) = joints(pd)?;
            let mut o = format!(", \"partner\": {{\"file\": \"skins/partner.dat\", \"joint\": {}", catalog::q(&pj));
            if let Some(m) = pm {
                o += &format!(", \"matanim\": {}", catalog::q(&m));
            }
            o + "}"
        }
        (Some(pf), _, _) => return Err(format!("{}: {} skins come with their {} file (one unit)", src.short(), f.label, catalog::FIGHTERS[pf].label)),
    };
    // the payload paths are mounted over the disc by path: each skin's own folder, so two skins never collide
    let key = install_key(src);
    let id = if prov.mix.is_empty() { mod_id(src) } else { crate::wardrobe::folder(src) };
    let dir = mods.join(&id);
    let rel = format!("skins/{key}/skin.dat");
    let prel = format!("skins/{key}/partner.dat");
    let pjson = pjson.replace("skins/partner.dat", &prel);
    let name: String = prov.title.chars().filter(|c| (' '..='~').contains(c)).take(23).collect();
    let name = if name.trim().is_empty() { src.short() } else { name.trim().to_string() };
    let mut cos = format!("{{\"name\": {}, \"file\": {}, \"joint\": {}, \"like\": {like}", catalog::q(&name), catalog::q(&rel), catalog::q(&joint));
    if let Some(m) = matanim {
        cos += &format!(", \"matanim\": {}", catalog::q(&m));
    }
    cos += &pjson;
    // the portrait and the stock icon, each its own .gxtex in the skin's folder
    let mut art: Vec<(String, Vec<u8>)> = Vec::new();
    for (key, png, size, what) in [("csp", csp, crate::skin_art::CSP_SIZE, "portrait"), ("stock", stock, crate::skin_art::STOCK_SIZE, "stock icon")] {
        let rel = format!("skins/{key_}/{key}.gxtex", key_ = install_key(src));
        let made = match png.map(|p| if p.starts_with(b"GXTX") { Ok(p.to_vec()) } else { crate::skin_art::png_to_gxtex(p, size) }) {
            Some(Ok(g)) => Some(g),
            Some(Err(e)) => {
                eprintln!("skins: {}: the {what} is not carried ({e})", src.short());
                None
            }
            None => None,
        };
        // a reinstall whose picture could not be had this time keeps the one the skin already carries
        let kept = || std::fs::read(dir.join("files").join(&rel)).ok().filter(|g| g.len() >= 64 && g.starts_with(b"GXTX"));
        match made.or_else(kept) {
            Some(g) => {
                cos += &format!(", \"{key}\": {}", catalog::q(&rel));
                art.push((rel, g));
            }
            None if png.is_some() => eprintln!("skins: {}: the {what}: default art", src.short()),
            None => {}
        }
    }
    cos += &format!(", \"source\": {{\"nucleus_mod\": {}, \"nucleus_file\": {}, \"sha256\": \"{}\"", src.nucleus_mod, src.nucleus_file, src.hex());
    if let Some(p) = src.partner {
        cos += &format!(", \"partner_file\": {}, \"partner_sha256\": \"{}\"", p.nucleus_file, hex32(&p.sha256));
    }
    cos += "}}";
    let target = melee_script::geno::registry::VANILLA.iter().find(|v| v.0 == f.pl).map(|v| v.1).ok_or_else(|| format!("{} is not a skin target", f.label))?;
    let mix = if prov.mix.is_empty() { String::new() } else { format!(" \"mix\": {},", catalog::q(&prov.mix)) };
    let json = format!(
        "{{\"kind\": \"skin\", \"name\": {}, \"version\": \"{}\", \"author\": {}, \"homepage\": {},{mix}\n \"skin\": {{\"format\": 1, \"target\": {{\"retail\": {}}}, \"costumes\": [{cos}]}}}}\n",
        catalog::q(&name),
        src.short(),
        catalog::q(&prov.author),
        catalog::q(&prov.page_url),
        catalog::q(target)
    );
    let mut files: install::Files = vec![(format!("files/{rel}"), dat.into()), ("mod.json".into(), json.into_bytes().into())];
    files.extend(partner.filter(|_| !pjson.is_empty()).map(|pd| (format!("files/{prel}"), pd.into())));
    files.extend(art.into_iter().map(|(rel, g)| (format!("files/{rel}"), g.into())));
    use crate::nucleus::install;
    // the seeds, the Nucleus page, the looks lists and another game may want the same skin at once: the second one waits
    // here, and then finds it done
    let lock = install::lock(mods);
    // on before it is there: stopped in between, it is made again, never left off
    install::enabled_edit(mods, &[id.clone()], &[]).map_err(|e| install::io_reason(&e))?;
    install::put_dir(mods, &id, &files, gate)?;
    drop(lock);
    crate::stage_looks::changed(mods); // whoever looked before now missed it
    // the same skin from Nucleus and as a local slot (cosmetics_convert.rs), whichever came last: the local one goes at
    // the next launch
    let [site, local] = ["nucleus", "local"].map(|from| format!("skins-{from}-{key}"));
    if mods.join(site).is_dir() && mods.join(&local).is_dir() {
        let _ = crate::nucleus::installed::mark_removed(mods, &[local]);
    }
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
                        "{{\"title\": {}, \"author\": {}, \"page_url\": {}, \"filename\": {}, \"character\": {}, \"colour\": {}, \"size\": {}, \"sha256\": {}, \"csp_url\": {}, \"listed\": {}}}",
                        catalog::q(&i.title),
                        catalog::q(&i.author),
                        catalog::q(&i.page_url),
                        catalog::q(&i.filename),
                        catalog::q(&i.character),
                        catalog::q(&i.colour),
                        i.size.map_or("null".into(), |s| s.to_string()),
                        i.sha256.map_or("null".into(), |h| format!("\"{}\"", hex32(&h))),
                        catalog::q(&i.csp_url),
                        i.listed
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
        Some("fetch") => match (n(1), n(2), args.get(3).and_then(|h| SkinSource::parse_hex(h)), partner_arg(args)) {
            (Some(m), Some(f), Some(sha256), Ok(partner)) => match st.fetch(&SkinSource { nucleus_mod: m, nucleus_file: f, sha256, partner }) {
                Ok(got) => {
                    println!("{}", got.dat.display());
                    if let Some(p) = got.partner {
                        println!("{}", p.display());
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("skins fetch: {e}");
                    ExitCode::FAILURE
                }
            },
            _ => usage(),
        },
        Some("install") => match source_args(args) {
            Ok(src) => match install_line(&st, &src) {
                Ok(line) => {
                    println!("{line}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("skins install: {e}");
                    ExitCode::FAILURE
                }
            },
            Err(()) => usage(),
        },
        Some("judge") => match args.get(1) {
            Some(main) => {
                let partner = args.iter().position(|a| a == "--partner").and_then(|i| args.get(i + 1));
                let v = judge_files(args, std::path::Path::new(main), partner.map(std::path::Path::new));
                println!("{v}");
                ExitCode::SUCCESS
            }
            None => usage(),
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

/// `melee skins judge FILE [--partner FILE2]` (the box, agents): the netplay-safety judge on local costume files, as
/// the engine judges an installed skin (skin_share: the DAT's own fighter and colour, the skeleton rule against that
/// colour's vanilla costume from the disc, Popo / Zelda only as one unit with a same-slot Nana / Sheik). One JSON line:
/// `{"ok", "note", "fk", "character" (external id), "like", "sha256", "partner_sha256"}`.
fn judge_files(args: &[String], main: &Path, partner: Option<&Path>) -> String {
    let r = (|| -> Result<(usize, usize, [u8; 32], Option<[u8; 32]>, String), (String, Option<(usize, usize)>)> {
        let d = std::fs::read(main).map_err(|e| (e.to_string(), None))?;
        let sha = melee_data::sysfiles::sha256(&d);
        let (fk, _, col) = crate::nucleus::install::dat_costume(&d).map_err(|e| (e, None))?;
        let col = if col.is_empty() { "Nr".to_string() } else { col };
        let like = catalog::colour_index(fk, &col).ok_or_else(|| (format!("colour {col} is not a retail slot"), None))?;
        let at = Some((fk, like));
        let iso = crate::iso_path(args).map_err(|e| (e, at))?;
        let mut disc = melee_engine::gcm::Gcm::open(&iso).map_err(|_| ("cannot open the disc image".to_string(), at))?;
        let mut vanilla = |f: &str| disc.read(f).ok();
        let slot = crate::skin_share::slot_file(fk as i32, like as i32).ok_or_else(|| ("not a retail fighter's costume".to_string(), at))?;
        let v = vanilla(&slot).ok_or_else(|| (format!("{slot} is not on the disc"), at))?;
        let mut joints = crate::cosmetics::check(&v, &d).map_err(|e| (e, at))?;
        let psha = match (partner_of(fk), partner) {
            (None, None) => None,
            (None, Some(_)) => return Err(("a partner file on a fighter without a partner".into(), at)),
            (Some(pf), None) => return Err((format!("no partner file ({} of the same colour slot)", catalog::FIGHTERS[pf].label), at)),
            (Some(pf), Some(pp)) => {
                let pd = std::fs::read(pp).map_err(|e| (e.to_string(), at))?;
                let (pk, _, pcol) = crate::nucleus::install::dat_costume(&pd).map_err(|e| (format!("partner: {e}"), at))?;
                let pcol = if pcol.is_empty() { "Nr".to_string() } else { pcol };
                if pk != pf || catalog::colour_index(pk, &pcol) != Some(like) {
                    return Err((format!("the partner is not {}'s colour {like} costume", catalog::FIGHTERS[pf].label), at));
                }
                let pslot = crate::skin_share::slot_file(pf as i32, like as i32).ok_or_else(|| ("no partner slot".to_string(), at))?;
                let pv = vanilla(&pslot).ok_or_else(|| (format!("{pslot} is not on the disc"), at))?;
                joints += crate::cosmetics::check(&pv, &pd).map_err(|e| (format!("partner: {e}"), at))?;
                Some(melee_data::sysfiles::sha256(&pd))
            }
        };
        Ok((fk, like, sha, psha, format!("{joints} joints match")))
    })();
    let ext = |fk: usize| (0..0x21).find(|&ck| melee_engine::skins_host::ck_to_fk(ck) == fk as i32).map_or("null".to_string(), |c| c.to_string());
    match r {
        Ok((fk, like, sha, psha, note)) => format!(
            "{{\"ok\": true, \"note\": {}, \"fk\": {fk}, \"character\": {}, \"like\": {like}, \"sha256\": \"{}\", \"partner_sha256\": {}}}",
            catalog::q(&note),
            ext(fk),
            hex32(&sha),
            psha.map_or("null".to_string(), |h| format!("\"{}\"", hex32(&h)))
        ),
        Err((note, at)) => format!(
            "{{\"ok\": false, \"note\": {}, \"fk\": {}, \"character\": {}, \"like\": {}}}",
            catalog::q(&note),
            at.map_or("null".to_string(), |a| a.0.to_string()),
            at.map_or("null".to_string(), |a| ext(a.0)),
            at.map_or("null".to_string(), |a| a.1.to_string())
        ),
    }
}

/// `MOD FILE SHA256 [--partner FILE2 SHA256_2]` after the verb (`fetch`, `install`): the skin's identity.
fn source_args(args: &[String]) -> Result<SkinSource, ()> {
    let n = |i: usize| args.get(i).and_then(|s| s.parse::<i64>().ok()).filter(|v| *v >= 1);
    match (n(1), n(2), args.get(3).and_then(|h| SkinSource::parse_hex(h)), partner_arg(args)) {
        (Some(nucleus_mod), Some(nucleus_file), Some(sha256), Ok(partner)) => Ok(SkinSource { nucleus_mod, nucleus_file, sha256, partner }),
        _ => Err(()),
    }
}

/// `melee skins install MOD FILE SHA [--partner F S]` (the box, agents; players install in game): Store::install, so
/// the same rules as every other install: fetched and verified (main and partner as one unit, or nothing), staged
/// and queued (A2: it joins the registry at the next between-matches point; a running game shows it from the next
/// start). One JSON line: `{"mod", "fk", "like", "sha256", "partner_sha256", "csp", "stock"}`.
fn install_line(st: &Store, src: &SkinSource) -> Result<String, String> {
    let (fk, like) = st.install(src)?;
    let id = mod_id(src);
    let dir = st.mods.as_deref().map(|m| m.join(&id).join("files").join("skins").join(install_key(src))).unwrap_or_default();
    Ok(format!(
        "{{\"mod\": {}, \"fk\": {fk}, \"like\": {like}, \"sha256\": \"{}\", \"partner_sha256\": {}, \"csp\": {}, \"stock\": {}}}",
        catalog::q(&id),
        src.hex(),
        src.partner.map_or("null".to_string(), |p| format!("\"{}\"", hex32(&p.sha256))),
        dir.join("csp.gxtex").is_file(),
        dir.join("stock.gxtex").is_file()
    ))
}

/// `--partner FILE SHA256` (absent: None; malformed: Err).
fn partner_arg(args: &[String]) -> Result<Option<melee_engine::skins_host::PartnerSource>, ()> {
    let Some(i) = args.iter().position(|a| a == "--partner") else { return Ok(None) };
    let f = args.get(i + 1).and_then(|s| s.parse::<i64>().ok()).filter(|f| *f >= 1).ok_or(())?;
    let sha256 = args.get(i + 2).and_then(|h| SkinSource::parse_hex(h)).ok_or(())?;
    Ok(Some(melee_engine::skins_host::PartnerSource { nucleus_file: f, sha256 }))
}

fn usage() -> std::process::ExitCode {
    eprintln!("usage: melee skins info MOD FILE | fetch MOD FILE SHA256 [--partner FILE2 SHA256_2] | install MOD FILE SHA256 [--partner FILE2 SHA256_2] | judge DAT [--partner DAT2] | list   (cache: MELEE_SKIN_CACHE, else <mods>/.skins/cache; MELEE_NUCLEUS_API: a loopback fixture)");
    std::process::ExitCode::from(2)
}

#[cfg(test)]
pub(crate) mod tests {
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
        costume_of("Fox", col, tex)
    }
    pub(crate) fn costume_of(tok: &str, col: &str, tex: u8) -> Vec<u8> {
        let mut body = vec![0u8; 0x40];
        body[4..8].copy_from_slice(&1u32.to_be_bytes());
        body.extend_from_slice(&[tex; 16]);
        let name = format!("Ply{tok}5K{col}_Share_joint\0");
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
        Store { api: mock.base.clone(), cache: root.join("cache"), mods: Some(root.join("mods")), cache_mb: 500, stop: || false }
    }

    fn src(m: i64, f: i64, dat: &[u8]) -> SkinSource {
        SkinSource { nucleus_mod: m, nucleus_file: f, sha256: melee_data::sysfiles::sha256(dat), partner: None }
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
        let p = st.fetch(&s).unwrap().dat;
        assert_eq!(std::fs::read(&p).unwrap(), dat);
        assert!(p.ends_with(format!("{}/{}.dat", &s.hex()[..2], s.hex())));
        assert!(std::fs::read_to_string(p.with_extension("json")).unwrap().contains("\"nucleus_file\": 1"));
        assert_eq!(st.fetch(&s).unwrap().dat, p);
        assert_eq!((mock.count(&dl(5001, 1)), mock.count("/api/public/v1/mods/5001")), (1, 1));
        let i = st.info(5001, 1).unwrap();
        assert_eq!((i.title.as_str(), i.colour.as_str(), i.size, i.sha256), ("Test Fox", "Green", Some(dat.len() as u64), Some(s.sha256)));
        assert_eq!(Store { stop: || true, ..st }.info(5001, 1).err(), Some(FetchError::Offline("stopped".into())));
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
        let p = st.fetch(&s).unwrap().dat;
        // the file goes bad on disk: hashed on use, deleted, fetched once more
        std::fs::write(&p, b"truncated").unwrap();
        assert_eq!(st.fetch(&s).unwrap().dat, p);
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
        assert_eq!(std::fs::read(mods.join(mod_id(&s)).join(format!("files/skins/{}/skin.dat", &s.hex()[..16]))).unwrap(), dat);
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

    /// The post record with the file's portrait and stock icon addresses.
    fn post_art(m: i64, f: i64, sha: &[u8; 32], size: usize, csp: &str, stock: &str) -> Vec<u8> {
        let q = |u: &str| if u.is_empty() { "null".to_string() } else { format!("\"{u}\"") };
        format!(
            r#"{{"id":{m},"title":"Art Fox","author":"Fixture","page_url":"https://ssbmnucleus.net/post/{m}/x","files":[{{"id":{f},"filename":"PlFxGr art.dat","file_type":"character_dat","character":"Fox","color":"Green","size":{size},"sha256":"{}","csp_url":{},"stock_url":{}}}]}}"#,
            hex32(sha),
            q(csp),
            q(stock)
        )
        .into_bytes()
    }
    fn origin(mock: &Mock) -> String {
        mock.base.trim_end_matches("/api/public/v1").to_string()
    }
    fn be(b: &[u8], o: usize) -> u32 {
        u32::from_be_bytes(b[o..o + 4].try_into().unwrap())
    }

    #[test]
    fn install_carries_portrait_and_stock_icon() {
        let mock = Mock::start();
        let st = store("art", &mock);
        let dat = costume("Gr", 40);
        let s = src(5040, 1, &dat);
        let o = origin(&mock);
        mock.route("/api/public/v1/mods/5040", 200, &post_art(5040, 1, &s.sha256, dat.len(), &format!("{o}/media/csp.png"), &format!("{o}/media/stock.png")));
        mock.route(&dl(5040, 1), 200, &dat);
        mock.route("/media/csp.png", 200, &crate::skin_art::test_png(136, 188, &|x, y| [x as u8, y as u8, 0, 255]));
        mock.route("/media/stock.png", 200, &crate::skin_art::test_png(64, 64, &|_, _| [0, 200, 0, 255]));
        let line = install_line(&st, &s).unwrap();
        assert!(line.contains("\"csp\": true") && line.contains("\"stock\": true") && line.contains("\"like\": 3"), "{line}");
        let mods = st.mods.clone().unwrap();
        let key = install_key(&s);
        let skin = mods.join(mod_id(&s)).join("files/skins").join(&key);
        let (c, k) = (std::fs::read(skin.join("csp.gxtex")).unwrap(), std::fs::read(skin.join("stock.gxtex")).unwrap());
        assert_eq!((&c[..4], be(&c, 8), be(&c, 12), be(&c, 16)), (&b"GXTX"[..], 5, 136, 188));
        assert_eq!((be(&k, 12), be(&k, 16)), (24, 24));
        let j = std::fs::read_to_string(mods.join(mod_id(&s)).join("mod.json")).unwrap();
        assert!(j.contains(&format!("\"csp\": \"skins/{key}/csp.gxtex\"")) && j.contains(&format!("\"stock\": \"skins/{key}/stock.gxtex\"")), "{j}");
        // the art reaches skins_host's row (its csp / stock keys resolve to the files)
        let mut reg = melee_engine::skins_host::Reg::default();
        let took = melee_engine::skins_host::read_text(&mut reg, &mod_id(&s), &mods.join(mod_id(&s)).join("files"), j.as_bytes(), &RegT);
        assert_eq!(took, 1, "{:?}", reg.log);
        assert_eq!((&reg.c[0].csp.as_ref().unwrap().1, &reg.c[0].stock.as_ref().unwrap().1), (&c, &k));
        // the cached provenance keeps the addresses: a second install asks the API nothing more
        let api = mock.count("/api/public/v1/mods/5040");
        st.install(&s).unwrap();
        assert_eq!(mock.count("/api/public/v1/mods/5040"), api);
        // a reinstall whose pictures cannot be had this time keeps the ones the skin carries
        mock.route("/media/csp.png", 503, b"");
        mock.route("/media/stock.png", 404, b"");
        let line = install_line(&st, &s).unwrap();
        assert!(line.contains("\"csp\": true") && line.contains("\"stock\": true"), "{line}");
        assert_eq!(std::fs::read(skin.join("csp.gxtex")).unwrap(), c);
    }

    #[test]
    fn art_only_from_the_media_host_and_never_fatal() {
        let mock = Mock::start();
        let st = store("art_host", &mock);
        let o = origin(&mock);
        // the rule itself
        assert!(st.media_ok("https://media.ssbmnucleus.net/posts/2023/01/post_16284/Falco/csp_PlFc_Agent.png"));
        for bad in [
            "https://ssbmnucleus.net/x.png",
            "https://media.ssbmnucleus.net.evil.example/x.png",
            "http://media.ssbmnucleus.net/x.png",
            "https://media.ssbmnucleus.net/../x.png",
            "https://media.ssbmnucleus.net/a b.png",
            "https://evil.example/media.ssbmnucleus.net/x.png",
            "http://127.0.0.1:1/x.png",
        ] {
            assert!(!st.media_ok(bad), "{bad}");
        }
        assert!(st.media_ok(&format!("{o}/media/x.png")));
        // a portrait on another host is never asked for; a stock icon that 404s or is not a PNG: default art, installed
        let dat = costume("Gr", 41);
        let s = src(5041, 1, &dat);
        mock.route("/api/public/v1/mods/5041", 200, &post_art(5041, 1, &s.sha256, dat.len(), "https://evil.example/csp.png", &format!("{o}/media/gone.png")));
        mock.route(&dl(5041, 1), 200, &dat);
        let line = install_line(&st, &s).unwrap();
        assert!(line.contains("\"csp\": false") && line.contains("\"stock\": false"), "{line}");
        assert_eq!(mock.count("/media/gone.png"), 1);
        let j = std::fs::read_to_string(st.mods.clone().unwrap().join(mod_id(&s)).join("mod.json")).unwrap();
        assert!(!j.contains("\"csp\"") && !j.contains("\"stock\""), "{j}");
        let dat2 = costume("Gr", 42);
        let s2 = src(5042, 1, &dat2);
        mock.route("/api/public/v1/mods/5042", 200, &post_art(5042, 1, &s2.sha256, dat2.len(), &format!("{o}/media/junk.png"), ""));
        mock.route(&dl(5042, 1), 200, &dat2);
        mock.route("/media/junk.png", 200, b"not a picture");
        assert!(install_line(&st, &s2).unwrap().contains("\"csp\": false"));
    }

    #[test]
    fn cli_install_args_and_the_one_unit_rule() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let h = "ab".repeat(32);
        assert!(source_args(&a(&["install", "12816", "7271", &h])).is_ok_and(|s| s.partner.is_none() && s.nucleus_file == 7271));
        assert!(source_args(&a(&["install", "12816", "7271", &h, "--partner", "7272", &h])).is_ok_and(|s| s.partner.is_some_and(|p| p.nucleus_file == 7272)));
        for bad in [&["install", "12816", "7271"][..], &["install", "x", "7271", &h], &["install", "12816", "7271", "abc"], &["install", "12816", "7271", &h, "--partner", "7272"], &["install", "0", "7271", &h]] {
            assert!(source_args(&a(bad)).is_err(), "{bad:?}");
        }
        // Popo without his Nana: refused, nothing installed (the DAT may sit in the cache, never a mod)
        let mock = Mock::start();
        let st = store("cli_unit", &mock);
        let popo = costume_of("Popo", "Or", 43);
        let s = src(5043, 1, &popo);
        mock.route("/api/public/v1/mods/5043", 200, &post(5043, 1, Some(&s.sha256), popo.len()));
        mock.route(&dl(5043, 1), 200, &popo);
        assert!(install_line(&st, &s).unwrap_err().contains("one unit"));
        let mods = st.mods.clone().unwrap();
        assert!(!mods.join(mod_id(&s)).exists());
        // with a partner that cannot be had (404): nothing either
        let nana = costume_of("Nana", "Aq", 44);
        let sp = SkinSource { partner: Some(melee_engine::skins_host::PartnerSource { nucleus_file: 2, sha256: melee_data::sysfiles::sha256(&nana) }), ..s };
        assert!(install_line(&st, &sp).is_err());
        assert!(!mods.join(mod_id(&sp)).exists());
    }

    struct RegT;
    impl melee_engine::skins_host::Targets for RegT {
        fn define_resolve(&self, _: &str) -> i32 { -1 }
        fn define_base_kind(&self, _: i32) -> i32 { -1 }
        fn define_costume_count_native(&self, _: i32) -> i32 { 0 }
        fn kind_for_file(&self, pl: &str) -> i32 { melee_script::geno::Registry::kind_for_file(pl, &melee_script::geno::NoEnv) }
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
        write_mod(st.mods.as_deref().unwrap(), &sa, &Provenance::default(), &a, None, None, None, &|_| Ok(())).unwrap();
        st.trim();
        assert!(st.cached(&sa.sha256).exists());
        assert!(!st.cached(&sb.sha256).exists());
    }

    // ---- the partner contract (the desktop's amendment, Dec 12): one unit, all or nothing ----

    fn ic_post(m: i64) -> Vec<u8> {
        format!(r#"{{"id":{m},"title":"Test IC","author":"Fixture","page_url":"x","files":[{{"id":1,"filename":"PlPpOr.dat","character":"Ice Climbers","color":"Orange"}},{{"id":2,"filename":"PlNnAq.dat","character":"Ice Climbers","color":"Orange"}}]}}"#).into_bytes()
    }
    fn ic_src(m: i64, popo: &[u8], nana: &[u8]) -> SkinSource {
        SkinSource { partner: Some(melee_engine::skins_host::PartnerSource { nucleus_file: 2, sha256: melee_data::sysfiles::sha256(nana) }), ..src(m, 1, popo) }
    }
    fn installed(st: &Store) -> Vec<String> {
        std::fs::read_dir(st.mods.as_deref().unwrap()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with("skins-nucleus-")).collect()
    }

    #[test]
    fn partner_fetched_and_installed_as_one_unit() {
        let mock = Mock::start();
        let st = store("ic_unit", &mock);
        let (popo, nana) = (costume_of("Popo", "Or", 1), costume_of("Nana", "Aq", 2));
        let s = ic_src(5101, &popo, &nana);
        mock.route("/api/public/v1/mods/5101", 200, &ic_post(5101));
        mock.route(&dl(5101, 1), 200, &popo);
        mock.route(&dl(5101, 2), 200, &nana);
        let got = st.fetch(&s).unwrap();
        assert_eq!(std::fs::read(got.partner.as_ref().unwrap()).unwrap(), nana);
        assert_eq!(st.install(&s), Ok((10, 2)));
        let dir = st.mods.as_deref().unwrap().join(mod_id(&s));
        let j = std::fs::read_to_string(dir.join("mod.json")).unwrap();
        assert!(j.contains("\"partner_file\": 2") && j.contains("partner.dat") && j.contains("PlyNana5KAq_Share_joint") && j.contains("\"retail\": \"popo\""), "{j}");
        assert_eq!(std::fs::read(dir.join(format!("files/skins/{}/partner.dat", install_key(&s)))).unwrap(), nana);
        // queued for the game thread, not rebuilt here
        assert!(melee_engine::skins_host::pending_skins() >= 1);
    }

    #[test]
    fn partner_missing_installs_nothing() {
        let mock = Mock::start();
        let st = store("ic_404", &mock);
        let (popo, nana) = (costume_of("Popo", "Or", 3), costume_of("Nana", "Aq", 4));
        let s = ic_src(5102, &popo, &nana);
        mock.route("/api/public/v1/mods/5102", 200, &ic_post(5102));
        mock.route(&dl(5102, 1), 200, &popo);
        mock.route(&dl(5102, 2), 404, b"");
        assert_eq!(st.fetch(&s), Err(FetchError::Removed));
        assert!(st.install(&s).is_err());
        assert!(installed(&st).is_empty());
    }

    #[test]
    fn partner_bad_bytes_installs_nothing() {
        let mock = Mock::start();
        let st = store("ic_bad", &mock);
        let (popo, nana) = (costume_of("Popo", "Or", 5), costume_of("Nana", "Aq", 6));
        let s = ic_src(5103, &popo, &nana);
        mock.route("/api/public/v1/mods/5103", 200, &ic_post(5103));
        mock.route(&dl(5103, 1), 200, &popo);
        mock.route(&dl(5103, 2), 200, &costume_of("Nana", "Aq", 7));
        assert!(matches!(st.fetch(&s), Err(FetchError::Mismatch(_))));
        assert!(st.install(&s).is_err());
        assert!(installed(&st).is_empty() && !st.cached(&s.partner.unwrap().sha256).exists());
    }

    #[test]
    fn partner_rules_in_write_mod() {
        let mock = Mock::start();
        let st = store("ic_rules", &mock);
        let mods = st.mods.clone().unwrap();
        let (popo, nana) = (costume_of("Popo", "Or", 8), costume_of("Nana", "Aq", 9));
        let p = Provenance::default();
        // Popo without its Nana: refused (never a skinned Popo with a retail Nana)
        assert!(write_mod(&mods, &src(1, 1, &popo), &p, &popo, None, None, None, &|_| Ok(())).unwrap_err().contains("one unit"));
        // the partner named but its bytes not given, or not matching
        assert!(write_mod(&mods, &ic_src(1, &popo, &nana), &p, &popo, None, None, None, &|_| Ok(())).is_err());
        assert!(write_mod(&mods, &ic_src(1, &popo, &nana), &p, &popo, Some(&costume_of("Nana", "Aq", 10)), None, None, &|_| Ok(())).unwrap_err().contains("partner_sha256"));
        // a partner of another colour slot (Nana's Ye is colour 1, the Popo is colour 2)
        let ye = costume_of("Nana", "Ye", 11);
        assert!(write_mod(&mods, &ic_src(1, &popo, &ye), &p, &popo, Some(&ye), None, None, &|_| Ok(())).unwrap_err().contains("colour 2"));
        // a partner on Fox
        let fox = costume("Gr", 12);
        assert!(write_mod(&mods, &ic_src(1, &fox, &nana), &p, &fox, Some(&nana), None, None, &|_| Ok(())).unwrap_err().contains("has none"));
        assert!(installed(&st).is_empty());
        // and the unit itself is fine
        assert!(write_mod(&mods, &ic_src(1, &popo, &nana), &p, &popo, Some(&nana), None, None, &|_| Ok(())).is_ok());
    }

    #[test]
    fn install_key_covers_both_halves() {
        assert_eq!(mod_id(&SkinSource::local([0xAB; 32], None)), "skins-local-abababababababab");
        let mock = Mock::start();
        let st = store("ic_key", &mock);
        let mods = st.mods.clone().unwrap();
        let (popo, n1, n2) = (costume_of("Popo", "Or", 20), costume_of("Nana", "Aq", 21), costume_of("Nana", "Aq", 22));
        let (a, b) = (ic_src(1, &popo, &n1), ic_src(1, &popo, &n2));
        // the exact encoding: SHA-256 over main sha || partner sha (raw bytes), first 16 hex digits
        let mut raw = a.sha256.to_vec();
        raw.extend_from_slice(&a.partner.unwrap().sha256);
        assert_eq!(mod_id(&a), format!("skins-nucleus-{}", &hex32(&melee_data::sysfiles::sha256(&raw))[..16]));
        assert_ne!(mod_id(&a), mod_id(&b));
        // without a partner: the main file's own sha16, as before
        let fox = costume("Gr", 23);
        assert_eq!(mod_id(&src(1, 1, &fox)), format!("skins-nucleus-{}", &src(1, 1, &fox).hex()[..16]));
        // the same Popo with another Nana is a second install, not a replacement
        write_mod(&mods, &a, &Provenance::default(), &popo, Some(&n1), None, None, &|_| Ok(())).unwrap();
        write_mod(&mods, &b, &Provenance::default(), &popo, Some(&n2), None, None, &|_| Ok(())).unwrap();
        let mut got = installed(&st);
        got.sort();
        let mut want = vec![mod_id(&a), mod_id(&b)];
        want.sort();
        assert_eq!(got, want);
        assert_eq!(std::fs::read(mods.join(mod_id(&a)).join(format!("files/skins/{}/partner.dat", install_key(&a)))).unwrap(), n1);
        assert_eq!(std::fs::read(mods.join(mod_id(&b)).join(format!("files/skins/{}/partner.dat", install_key(&b)))).unwrap(), n2);
    }

    #[test]
    fn a_wardrobe_mix_has_a_folder_of_its_own() {
        let mock = Mock::start();
        let mods = store("mix", &mock).mods.unwrap();
        let fox = costume("Gr", 24);
        let s = SkinSource::local(melee_data::sysfiles::sha256(&fox), None);
        let p = Provenance { mix: "1 Fx - - kings - -".into(), ..Provenance::default() };
        let icon = [&b"GXTX"[..], &[7; 60]].concat();
        let (dir, ..) = write_mod(&mods, &s, &p, &fox, None, None, Some(&icon), &|_| Ok(())).unwrap();
        let key = install_key(&s);
        assert_eq!(dir, mods.join(format!("skins-mix-{key}")));
        assert_eq!(std::fs::read(dir.join(format!("files/skins/{key}/stock.gxtex"))).unwrap(), icon, "as it is");
        assert_eq!(costume_sources(&dir), [Some(s)]);
        let j = std::fs::read_to_string(dir.join("mod.json")).unwrap();
        assert!(j.contains(r#""mix": "1 Fx - - kings - -""#), "{j}");
    }

    /// The GPU box's Dec 12 find: post 16284 (the real API answer, trimmed: tests/fixtures/nucleus) lists files 12663
    /// and 12667 only; 12665 (Falco Default) is in its archive and the site's page, and its own download answers 404.
    /// It is not "removed": it comes from the post's archive, by its hash.
    #[test]
    fn unlisted_file_comes_from_the_posts_archive() {
        let mock = Mock::start();
        let st = store("unlisted", &mock);
        mock.route("/api/public/v1/mods/16284", 200, include_str!("../tests/fixtures/nucleus/mods_16284.json").as_bytes());
        // a synthetic stand-in for the archive member (no real skin file in the repo)
        let falco = costume_of("Falco", "", 30);
        let other = costume_of("Falco", "Bu", 31);
        mock.route("/api/public/v1/mods/16284/download", 200, &crate::cosmetics_import::zip(&[("Falco/PlFcBu_Agent.dat", &other), ("Falco/PlFcNr_Agent.dat", &falco)]));
        mock.route(&dl(16284, 12663), 200, &other);
        let i = st.info(16284, 12665).unwrap();
        assert!(!i.listed && i.title == "Agent Spacies", "{i:?}");
        assert!(st.info(16284, 12663).unwrap().listed);
        let s = src(16284, 12665, &falco);
        let p = st.fetch(&s).unwrap().dat;
        assert_eq!(std::fs::read(&p).unwrap(), falco);
        assert_eq!((mock.count("/api/public/v1/mods/16284/download"), mock.count(&dl(16284, 12665))), (1, 0));
        // a listed file's own record carries the real file's sha256: synthetic bytes under that id are a mismatch,
        // found before any download
        assert!(matches!(st.fetch(&src(16284, 12663, &other)), Err(FetchError::Mismatch(_))));
        assert_eq!(mock.count(&dl(16284, 12663)), 0);
        // a pack lists its files without an address of their own: one download of it gives them all, a pair too
        let (popo, nana, marth) = (costume_of("Popo", "", 32), costume_of("Nana", "", 33), costume_of("Mars", "", 34));
        let files = [1, 2, 3].map(|f| format!(r#"{{"id":{f},"filename":"A/{f}.dat","download_url":null,"file_url":null,"sha256":null,"csp_url":"a/{f}.png"}}"#));
        mock.route("/api/public/v1/mods/17733", 200, format!(r#"{{"data":{{"id":17733,"title":"Static Hearts","files":[{}]}}}}"#, files.join(",")).as_bytes());
        mock.route("/api/public/v1/mods/17733/download", 200, &crate::cosmetics_import::zip(&[("A/1.dat", &popo), ("A/2.dat", &nana), ("B/3.dat", &marth)]));
        let got = st.fetch(&ic_src(17733, &popo, &nana)).unwrap();
        let more = st.fetch(&src(17733, 3, &marth)).unwrap();
        assert_eq!([got.dat, got.partner.unwrap(), more.dat].map(|p| std::fs::read(p).unwrap()), [popo, nana, marth]);
        assert_eq!((mock.count("/api/public/v1/mods/17733/download"), st.info(17733, 1).unwrap().csp_url.as_str()), (1, "a/1.png"));
        // every fixture post parses, and the ids the box saw fail are the unlisted ones
        for (m, f, listed) in [(16054, 12127, false), (16054, 12125, true), (16054, 12122, true), (16284, 12669, false), (16421, 13008, false), (16969, 14731, false), (17331, 15902, true)] {
            let body = match m {
                16054 => include_str!("../tests/fixtures/nucleus/mods_16054.json"),
                16284 => include_str!("../tests/fixtures/nucleus/mods_16284.json"),
                16421 => include_str!("../tests/fixtures/nucleus/mods_16421.json"),
                16969 => include_str!("../tests/fixtures/nucleus/mods_16969.json"),
                _ => include_str!("../tests/fixtures/nucleus/mods_17331.json"),
            };
            mock.route(&format!("/api/public/v1/mods/{m}"), 200, body.as_bytes());
            assert_eq!(st.info(m, f).map(|i| i.listed), Ok(listed), "{m}/{f}");
        }
    }
}
