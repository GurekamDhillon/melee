//! The SSBM Nucleus mod browser's engine (port of pc/platform/gw_nucleus_engine.inc): worker threads, the catalog and
//! its cache, the download queue, pictures and installs, and the catalogs the in-game browser reads (browser.rs fills
//! the gd-ui lists from [`Engine::view`] and passes its requests here).
//!
//! NO NETWORK OR DISK WORK RUNS ON THE GAME THREAD, AND NONE STARTS DURING A NETPLAY SESSION. (The skin fetches outside
//! this engine, skin_exchange.rs and skin_seed.rs, keep the same rule: their threads wait while a rollback game is alive.) The game thread only
//! `try_lock`s the shared state (a worker holding it costs the browser one stale frame, never a wait), copies small
//! finished records out, and sets flags. Threads, started the first time the Nucleus view opens, kept for the process:
//!   catalog : the sync (`catalog::sync_run`: a full keyset page-through once, then `updated_since` + the removed feed,
//!             at most one poll per 10 minutes, back-off on 429 / 5xx / offline), and the cache saves;
//!   files   : the DOWNLOAD QUEUE (one install after another, never online) and the queue saves;
//!   view    : the search (filter + sort over the catalog) into the records the browser shows; the menu page's on, off
//!             and remove, and the look at the mods folder after each change;
//!   pictures: two threads that fetch, cache and decode the pictures of the rows in view.
//! Nothing here is a static or lives in the arena: the engine is a field of the play flow (`browser::State`), its
//! threads allocate on the system heap (`mark_foreign_thread`), so no rollback or savestate can touch it (the statics
//! rule, notes/net.md). Workers never log directly: they queue lines the game thread prints (`pump`).
//!
//! Where things live: mods dir = `--mods` / `mods_dir=` / `MELEE_MODS_DIR`, else `<exe dir>/mods`; cache =
//! `<mods>/.nucleus` (a dot folder: the mods scanner skips it) or `MELEE_NUCLEUS_DIR`: catalog.jsonl + state.json (the
//! catalog and the sync), queue.json (the queue, atomic after every change), thumbs/<fnv64>.img (pictures as served,
//! trimmed to `MELEE_NUCLEUS_CACHE_MB`, default 200), dl/<fnv64>.bin (downloads, so a retry does not count another
//! download; trimmed to 400 MB). Costumes install as additive skins_host skins (`<mods>/skins-nucleus-<sha16>`), the
//! rest into the mods dir too (install.rs). The record shapes are the C client's, so one cache folder serves both builds.
pub mod catalog;
pub mod http;
pub mod install;
pub mod installed;
pub mod parts;
pub mod picture;
pub mod queue;

use catalog::{Catalog, NcMod, Query, SyncState};
use installed::{Installed, Loaded};
use melee_data::modreg;
use melee_modes::tu::nucleus_page::{Act, Row, State, Status};
use queue::{Queue, St};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError};

/// Pictures: fitted inside a fixed canvas (aspect kept, centred, transparent around): what the page's card holds.
pub const PIC_W: u32 = melee_modes::tu::nucleus_page::PIC_W as u32;
pub const PIC_H: u32 = melee_modes::tu::nucleus_page::PIC_H as u32;
use melee_core::inlimits::{HttpCaps, HTTP_NUCLEUS_API, HTTP_NUCLEUS_FILE, HTTP_NUCLEUS_PIC};
const PICS: usize = 64;
const WANT_TICKS: u64 = 180;
const DL_CAP: u64 = 400 << 20;
const ONLINE: &str = "Mods can't be changed while you are online.";
/// Records the browser can hold of a search (its list is 64 rows of 256 bytes).
pub const VIEW_MAX: usize = 60;

#[derive(Default)]
struct Pic {
    url: String,
    state: u8, // 0 want, 1 busy, 2 ready, 3 failed
    last: u64,
    rgba: Option<Arc<Vec<u8>>>,
    retry_at: i64,
    sent: bool,
}

#[derive(Default)]
struct Inner {
    cat: Catalog,
    sync: SyncState,
    loaded: bool,
    cache_stale: bool,
    sync_want: u8,
    syncing: bool,
    /// The site did not answer the last list request, or the last sync failed; a sync that was skipped or stopped keeps it.
    sync_failed: bool,
    sync_ok: bool,
    sync_what: String,
    sync_done: usize,
    sync_total: i64,
    sync_msg: String,
    dq: Queue,
    dq_dirty: bool,
    cur_id: i64,
    interrupt: bool,
    job: String,
    job_bad: bool,
    restart: bool,
    installed: u64,
    /// The mods folder, and what the running game uses of it.
    mods: Vec<Installed>,
    loaded_mods: Loaded,
    /// The mods folder is to be read again.
    rescan: bool,
    /// Changes on every change of `mods` or `note`.
    mods_ver: u64,
    /// The page's presses on installed mods, for the view thread.
    acts: Vec<Act>,
    /// What the last press or install led to, where that needs saying, on that post's row. The next one replaces it.
    note: Option<(i64, String)>,
    /// A mod's mode is to start: it is on now, and the game has to restart.
    start: bool,
    states: Arc<HashMap<i64, Status>>,
    query: Query,
    query_ver: u64,
    view_built: (ViewKey, u64),
    view: Vec<Vec<u8>>,
    /// The question `view` and `all` answer.
    view_query: Query,
    all: Arc<Vec<Row>>,
    /// The catalog places of `all`'s rows, and what both were built from.
    idx: Vec<usize>,
    list_built: ViewKey,
    /// Replaced lists the game thread may still hold: the view thread frees them.
    old: Vec<Arc<Vec<Row>>>,
    /// The picture address of every row in `all`.
    pic_urls: HashMap<u32, String>,
    pics: HashMap<u32, Pic>,
    tick: u64,
    logq: Vec<String>,
}

/// The versions of the question, the catalog and the installed mods.
type ViewKey = (u64, u64, u64);
/// How requests are made: the address, its limits, and the progress call that can stop it.
type Get = Box<dyn Fn(&Shared, &str, &HttpCaps, &mut dyn FnMut(usize, usize) -> bool) -> http::Resp + Send + Sync>;

struct Shared {
    st: Mutex<Inner>,
    /// Wakes the view thread: a new question, or the end.
    wake: Condvar,
    /// The sync's and the installs' transport, and the sync's waits (the tests' own there).
    get: Get,
    sleep: fn(&Shared, u64),
    ver: AtomicU64,
    quit: AtomicBool,
    online: AtomicBool,
    /// The running install is to stop: its entry left the queue.
    cancel: AtomicBool,
    /// One look at the mods folder at a time, so the last one stands.
    scan: Mutex<()>,
    dir: PathBuf,
    mods: PathBuf,
    iso: String,
    api: String,
    cache_cap: u64,
}

impl Inner {
    /// What the panel's records and the page's states depend on.
    fn view_key(&self) -> (ViewKey, u64) {
        ((self.query_ver, self.cat.version, self.mods_ver), self.dq.ver)
    }
    /// What the list of matches depends on.
    fn list_key(&self) -> ViewKey {
        (self.query_ver, self.cat.version, if self.query.tab == Some(catalog::TAB_INSTALLED) { self.mods_ver } else { 0 })
    }
    /// The last session's sync state: its failure still counts while the wait after it is not over. A stop is none.
    fn saved_state(&mut self, s: &SyncState) {
        self.sync = s.clone();
        self.sync_failed = catalog::now() < s.next_ok && !s.stopped;
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn log(&self, s: String) {
        let mut g = self.lock();
        if g.logq.len() < 64 {
            g.logq.push(s);
        }
    }
    fn bump(&self) {
        self.ver.fetch_add(1, Relaxed);
    }
    fn p(&self, n: &str) -> PathBuf {
        self.dir.join(n)
    }
    fn stopped(&self) -> bool {
        self.quit.load(Relaxed) || self.online.load(Relaxed)
    }
    /// The menu page's A and X, and the looks list's A, see [`Engine::act`].
    fn act(&self, a: Act) -> bool {
        let Ok(mut g) = self.st.try_lock() else { return false };
        let g = &mut *g;
        let _s = melee_engine::arena::SysScope::enter();
        let id = a.id();
        g.note = None;
        g.mods_ver += 1;
        let queued = g.dq.find(id).map(|at| g.dq.it[at].state);
        if self.online.load(Relaxed) {
            g.note = Some((id, ONLINE.into()));
        } else if matches!(queued, Some(St::Queued | St::Running)) {
            if matches!(a, Act::Press(_)) {
                // out of the queue at once; a running install sees `cancel`, and puts nothing back
                g.dq.remove(id);
                self.cancel.fetch_or(queued == Some(St::Running), Relaxed);
            }
        } else if !matches!(a, Act::Get(_)) && g.mods.iter().any(|m| m.post == id) {
            g.dq.remove(id);
            g.acts.push(a);
        } else if let (Act::Press(_) | Act::Get(_), Some(at)) = (a, g.cat.find(id)) {
            let m = &g.cat.m[at];
            if catalog::why_not(m).is_empty() {
                g.dq.toggle(id, &m.title, &m.author, catalog::now());
                g.dq.processing = true;
            }
        }
        g.dq_dirty = true;
        self.wake.notify_one();
        true
    }
    /// The running install is to end here.
    fn halted(&self) -> bool {
        self.stopped() || self.cancel.load(Relaxed)
    }
}

/// What the browser shows, copied out under the lock (the game thread).
pub struct View {
    pub results: Vec<Vec<u8>>,
    pub queue: Vec<Vec<u8>>,
    pub state: Vec<u8>,
    pub installed: u64,
    /// What `results` and `all` answer.
    pub query: Query,
    /// Every match, for the menu page.
    pub all: Arc<Vec<Row>>,
    /// The page's word on every mod that is installed or on its way.
    pub states: Arc<HashMap<i64, Status>>,
    /// The saved catalog was read (and listed).
    pub loaded: bool,
    /// A sync is running or about to.
    pub syncing: bool,
    pub sync_failed: bool,
}

pub struct Engine {
    sh: Arc<Shared>,
    network: bool,
    seen_ver: u64,
    seen_installed: u64,
}

fn rec(f: &[&str]) -> Vec<u8> {
    let mut v = f.join("\0").into_bytes();
    if v.len() > 255 {
        // the browser's record buffer is 256 bytes: cut the last field (the description) at a character boundary
        let mut n = 255;
        while n > 0 && (v[n] & 0xC0) == 0x80 {
            n -= 1;
        }
        v.truncate(n);
    }
    v
}

pub fn fnv32(s: &str) -> u32 {
    s.bytes().fold(2166136261u32, |h, c| (h ^ c as u32).wrapping_mul(16777619)).max(1)
}
fn fnv64(s: &str) -> u64 {
    s.bytes().fold(1469598103934665603u64, |h, c| (h ^ c as u64).wrapping_mul(1099511628211))
}

/// The picture of a mod's row: a costume's portrait, else its first screenshot (the API's own thumbnails are WebP).
fn pic_url(m: &NcMod) -> String {
    let s = m.files.iter().find(|f| f.costume && !f.csp.is_empty()).map(|f| f.csp.as_str()).or(m.shots.first().map(|s| s.as_str())).unwrap_or("");
    catalog::media_full(s)
}

impl Engine {
    /// Paths and the saved queue; no thread yet (`open` starts them).
    pub fn new(mods: Option<String>, iso: String) -> Engine {
        let mods = mods.map(PathBuf::from).unwrap_or_else(|| std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("mods"))).unwrap_or_else(|| PathBuf::from("mods")));
        let dir = std::env::var("MELEE_NUCLEUS_DIR").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| mods.join(".nucleus"));
        let api = std::env::var("MELEE_NUCLEUS_API").ok().filter(|s| !s.is_empty() && s.len() < 200).unwrap_or_else(|| catalog::API_BASE.to_string());
        if api != catalog::API_BASE {
            http::set_override(&api);
        }
        let cache_cap = std::env::var("MELEE_NUCLEUS_CACHE_MB").ok().and_then(|v| v.parse::<u64>().ok()).filter(|&v| v > 0).unwrap_or(200) << 20;
        let sh = Arc::new(Shared { st: Mutex::new(Inner::default()), wake: Condvar::new(), get: Box::new(|_, u, c, p| http::get(u, c, p)), sleep: sleep_unless, ver: AtomicU64::new(1), quit: AtomicBool::new(false), online: AtomicBool::new(false), cancel: AtomicBool::new(false), scan: Mutex::new(()), dir, mods, iso, api, cache_cap });
        // known before a saved queue starts
        sh.lock().loaded_mods.boot = melee_engine::geno_host::boot_mods().to_vec();
        Engine { sh, network: false, seen_ver: 0, seen_installed: 0 }
    }

    /// The Nucleus view opened (the game thread): start the threads once and ask for a sync (it keeps the 10-minute rule).
    /// False: `ask_sync` did not get through.
    pub fn open(&mut self) -> bool {
        if !self.network {
            self.network = true;
            let sh = self.sh.clone();
            if !crate::data_home::may_write(&sh.mods) {
                sh.log(format!("not started: {}", crate::data_home::READS_ONLY));
                return true;
            }
            sh.log(format!("browser started; cache {}, api {}, user agent {}", sh.dir.display(), sh.api, http::user_agent()));
            for (name, f) in [("nucleus-sync", sync_thread as fn(Arc<Shared>)), ("nucleus-files", files_thread), ("nucleus-view", view_thread), ("nucleus-pic0", pic_thread), ("nucleus-pic1", pic_thread)] {
                let s = sh.clone();
                let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
                    melee_engine::arena::mark_foreign_thread();
                    for d in ["thumbs", "dl", "art"] {
                        let _ = std::fs::create_dir_all(s.p(d));
                    }
                    f(s)
                });
            }
        }
        self.ask_sync()
    }

    /// Ask for a sync, unless one is on its way (or the player is online). False: a worker holds the lock, call again.
    fn ask_sync(&mut self) -> bool {
        if self.sh.online.load(Relaxed) {
            return true;
        }
        let Ok(mut g) = self.sh.st.try_lock() else { return false };
        if g.sync_want == 0 && !g.syncing {
            g.sync_want = 1;
        }
        true
    }

    /// Online (a netplay / spectate session): nothing starts and a running download stops (its entry stays queued).
    pub fn set_online(&mut self, on: bool) {
        self.sh.online.store(on, Relaxed);
    }

    /// The game thread, once per tick: the queued log lines (never blocks; an empty Vec when a worker holds the lock).
    pub fn pump(&mut self) -> Vec<String> {
        match self.sh.st.try_lock() {
            Ok(mut g) => {
                g.tick += 1;
                std::mem::take(&mut g.logq)
            }
            Err(_) => Vec::new(),
        }
    }

    /// The records when something changed since the last call (None: unchanged, or a worker holds the lock).
    pub fn view(&mut self) -> Option<View> {
        let v = self.sh.ver.load(Relaxed);
        if v == self.seen_ver {
            return None;
        }
        let g = match self.sh.st.try_lock() {
            Ok(g) => g,
            Err(TryLockError::WouldBlock) => return None,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
        };
        self.seen_ver = v;
        let queue = g.dq.it.iter().map(|t| rec(&[&t.id.to_string(), t.state.name(), &t.pct.to_string(), &t.title, &t.reason])).collect();
        let sync = if g.syncing {
            if g.sync_total > 0 { format!("{} {}/{}", g.sync_what, g.sync_done, g.sync_total) } else { format!("{}...", g.sync_what) }
        } else if !g.sync_msg.is_empty() {
            g.sync_msg.clone()
        } else if !g.loaded {
            "Loading the saved catalog...".into()
        } else if g.sync_ok || g.sync.full {
            format!("{} mods from SSBM Nucleus", g.cat.m.len())
        } else {
            "Contacting SSBM Nucleus...".into()
        };
        let state = rec(&[
            &sync,
            &g.cat.m.len().to_string(),
            if g.dq.processing { "1" } else { "0" },
            &g.dq.pending().to_string(),
            &g.job,
            if g.restart { "1" } else { "0" },
            if self.sh.online.load(Relaxed) { "1" } else { "0" },
            if g.job_bad { "1" } else { "0" },
            catalog::SITE,
        ]);
        let installed = g.installed;
        // a list not built yet from what was loaded is not an empty catalog
        let loaded = g.loaded && !(g.all.is_empty() && g.list_built != g.list_key());
        // a saved failure is told with the saved list, not before it
        let (syncing, sync_failed) = (g.syncing || g.sync_want != 0, g.sync_failed && loaded);
        Some(View { results: g.view.clone(), queue, state, installed, query: g.view_query.clone(), all: g.all.clone(), states: g.states.clone(), loaded, syncing, sync_failed })
    }

    /// The next `view` hands the records out even if nothing changed: a browser that asked again needs its answer.
    pub fn resend(&mut self) {
        self.seen_ver = 0;
    }

    /// True once after an install finished (the browser reloads the mods and skins lists).
    pub fn take_installed(&mut self, v: &View) -> bool {
        let ch = v.installed != self.seen_installed;
        self.seen_installed = v.installed;
        ch
    }

    /// False: a worker holds the lock, call again.
    pub fn try_search(&mut self, q: &Query) -> bool {
        let Ok(mut g) = self.sh.st.try_lock() else { return false };
        if g.query != *q {
            let _s = melee_engine::arena::SysScope::enter();
            g.query = q.clone();
            g.query_ver += 1;
            drop(g);
            self.sh.wake.notify_one();
        }
        true
    }

    /// What the running game uses, when that changed. False: a worker holds the lock, call again.
    pub fn set_loaded(&mut self, l: Loaded) -> bool {
        let Ok(mut g) = self.sh.st.try_lock() else { return false };
        (g.loaded_mods, g.rescan) = (l, true);
        drop(g);
        self.sh.wake.notify_one();
        true
    }

    /// The menu page's A and X. False: a worker holds the lock, call again.
    pub fn act(&mut self, a: Act) -> bool {
        self.sh.act(a)
    }

    /// The game is to restart, for a mod's mode; said once.
    pub fn take_start(&self) -> bool {
        self.sh.st.try_lock().is_ok_and(|mut g| std::mem::take(&mut g.start))
    }

    /// A on a mod: queue it, or take it out again.
    pub fn toggle(&mut self, id: i64) -> String {
        if self.sh.online.load(Relaxed) {
            return "Mods cannot be installed while you are online.".into();
        }
        let mut g = self.sh.lock();
        let (title, author, why) = match g.cat.find(id) {
            Some(at) => (g.cat.m[at].title.clone(), g.cat.m[at].author.clone(), catalog::why_not(&g.cat.m[at])),
            None => (String::new(), String::new(), ""),
        };
        if !why.is_empty() && g.dq.find(id).is_none() {
            return why.to_string();
        }
        let r = g.dq.toggle(id, &title, &author, catalog::now());
        g.dq_dirty = true;
        drop(g);
        self.sh.bump();
        match r {
            1 => format!("Queued {title}. Start installs the queue."),
            -1 => format!("Took {title} out of the queue."),
            _ => "That mod is being installed right now.".into(),
        }
    }

    pub fn set_processing(&mut self, on: bool) -> String {
        let mut g = self.sh.lock();
        g.dq.processing = on && g.dq.pending() > 0;
        g.dq.ver += 1;
        g.dq_dirty = true;
        let msg = if !on { "Paused the queue.".into() } else if g.dq.processing { format!("Installing {} queued mod(s)...", g.dq.pending()) } else { "The queue is empty.".into() };
        drop(g);
        self.sh.bump();
        msg
    }

    pub fn refresh(&mut self) {
        let mut g = self.sh.lock();
        if !g.syncing {
            g.sync_want = 2;
        }
    }

    /// The browser wants these pictures (keys from the records): renewed every frame a row is on screen.
    pub fn want_pics(&mut self, keys: &[u32]) {
        if keys.is_empty() {
            return;
        }
        let Ok(mut g) = self.sh.st.try_lock() else { return };
        let (t, now) = (g.tick, catalog::now());
        for &k in keys {
            if !g.pics.contains_key(&k) {
                // a row past the first VIEW_MAX, or a picture dropped since
                let Some(url) = g.pic_urls.get(&k).cloned() else { continue };
                g.pics.insert(k, Pic { url, state: 4, ..Default::default() });
            }
            if let Some(p) = g.pics.get_mut(&k) {
                p.last = t;
                if p.state == 3 && now >= p.retry_at {
                    p.state = 0;
                }
                if p.state == 4 {
                    p.state = 0;
                }
                if p.state == 2 && p.sent {
                    p.sent = false; // the host evicted it and asks again
                }
            }
        }
    }

    /// Decoded pictures not yet handed to the host (at most `n`, the freshest wants first).
    pub fn ready_pics(&mut self, n: usize) -> Vec<(u32, Arc<Vec<u8>>)> {
        let Ok(mut g) = self.sh.st.try_lock() else { return Vec::new() };
        let t = g.tick;
        let mut v: Vec<(u64, u32)> = g.pics.iter().filter(|(_, p)| p.state == 2 && !p.sent && t.saturating_sub(p.last) < WANT_TICKS).map(|(k, p)| (p.last, *k)).collect();
        v.sort_by(|a, b| b.cmp(a));
        v.truncate(n);
        v.into_iter()
            .filter_map(|(_, k)| {
                let p = g.pics.get_mut(&k)?;
                p.sent = true;
                Some((k, p.rgba.clone()?))
            })
            .collect()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.sh.quit.store(true, Relaxed);
        self.sh.wake.notify_one();
        if self.network {
            save_queue(&self.sh, true);
        }
    }
}

// ---------------------------------------------------------------- persistence

fn save_queue(sh: &Shared, force: bool) {
    let text = {
        let mut g = sh.lock();
        if !g.dq_dirty && !force {
            return;
        }
        g.dq_dirty = false;
        g.dq.to_json()
    };
    if queue::write_atomic(&sh.p("queue.json"), text.as_bytes()).is_err() {
        sh.log(format!("queue: could not write {}", sh.p("queue.json").display()));
        sh.lock().dq_dirty = true;
    }
}

fn save_catalog(sh: &Shared) {
    let (cat, st) = {
        let g = sh.lock();
        (g.cat.save_text(), g.sync.to_json())
    };
    let _ = queue::write_atomic(&sh.p("catalog.jsonl"), cat.as_bytes());
    let _ = queue::write_atomic(&sh.p("state.json"), st.as_bytes());
}

/// Keep a cache folder under `cap` bytes, least recently used (modified) first.
fn trim(dir: &Path, cap: u64) {
    let mut v: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter_map(|e| e.metadata().ok().filter(|m| m.is_file()).map(|m| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path()))).collect())
        .unwrap_or_default();
    let mut total: u64 = v.iter().map(|e| e.1).sum();
    v.sort();
    for (_, n, p) in v {
        if total <= cap {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total -= n;
        }
    }
}

fn sleep_unless(sh: &Shared, ms: u64) {
    let mut w = 0;
    while w < ms && !sh.quit.load(Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(100.min(ms - w)));
        w += 100;
    }
}

// ---------------------------------------------------------------- the catalog thread

fn site_get(sh: &Shared, url: &str) -> http::Resp {
    let r = (sh.get)(sh, url, &HTTP_NUCLEUS_API, &mut |_, _| sh.stopped());
    if r.status == 0 {
        sh.log(format!("net: {}", if r.err.is_empty() { "no answer" } else { &r.err }));
    }
    r
}

struct Io<'a>(&'a Shared);
impl catalog::SyncIo for Io<'_> {
    fn fetch(&self, url: &str) -> http::Resp {
        site_get(self.0, url)
    }
    /// Told at once: the retries can take minutes.
    fn reached(&self, ok: bool) {
        if std::mem::replace(&mut self.0.lock().sync_failed, !ok) == ok {
            self.0.bump();
        }
    }
    fn now(&self) -> i64 {
        catalog::now()
    }
    fn sleep_ms(&self, ms: u64) {
        (self.0.sleep)(self.0, ms)
    }
    fn stop(&self) -> bool {
        self.0.stopped()
    }
    fn progress(&self, what: &str, done: usize, total: i64) {
        let mut g = self.0.lock();
        g.sync_what = what.into();
        g.sync_done = done;
        g.sync_total = total;
        drop(g);
        self.0.bump();
    }
    fn checkpoint(&self, s: &SyncState) {
        self.0.lock().sync = s.clone();
        save_catalog(self.0);
    }
    fn with_cat<R>(&self, f: impl FnOnce(&mut Catalog) -> R) -> R {
        let r = f(&mut self.0.lock().cat);
        self.0.bump();
        r
    }
}

fn sync_thread(sh: Arc<Shared>) {
    // what the last session saved; a cache from an older schema (or with no state beside it) is discarded and synced again
    let st = melee_core::inlimits::read_json_file(&sh.p("state.json")).ok();
    let state = st.as_deref().map(SyncState::from_json);
    let stale = state.as_ref().is_none_or(|s| s.stale);
    let mut cat = None;
    rescan(&sh); // before the first list, which shows what is installed
    if stale {
        if std::fs::remove_file(sh.p("catalog.jsonl")).is_ok() {
            sh.log("catalog: the cache is from an older version and was discarded; syncing again".into());
        }
    } else if let Ok(t) = melee_core::inlimits::read_capped(&sh.p("catalog.jsonl"), 4 * melee_core::inlimits::JSON_MAX_BYTES).map(|b| String::from_utf8_lossy(&b).into_owned()) {
        cat = Some(Catalog::load_text(&t));
    }
    {
        let mut g = sh.lock();
        if let Some(s) = &state {
            g.saved_state(s);
        }
        g.cache_stale = stale || !state.as_ref().is_some_and(|s| s.full);
        if let Some(c) = cat {
            g.logq.push(format!("catalog: {} mods from the cache", c.m.len()));
            g.cat = c;
        }
        g.loaded = true;
        g.query_ver += 1; // the view thread lists it now, as for a new question
    }
    sh.wake.notify_one();
    sh.bump();
    trim(&sh.p("thumbs"), sh.cache_cap);
    trim(&sh.p("dl"), DL_CAP);
    while !sh.quit.load(Relaxed) {
        let want = {
            let mut g = sh.lock();
            let w = if sh.online.load(Relaxed) { 0 } else { std::mem::take(&mut g.sync_want) };
            if w > 0 {
                g.syncing = true;
                g.sync_msg.clear();
                g.sync_what = "Contacting SSBM Nucleus".into();
                g.sync_done = 0;
                g.sync_total = 0;
            }
            w
        };
        if want > 0 {
            sync_once(&sh, want == 2);
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
}

fn sync_once(sh: &Shared, force: bool) {
    sh.bump();
    let mut s = sh.lock().sync.clone();
    let rc = catalog::sync_run(&mut s, &Io(sh), &sh.api, force);
    let n = {
        let mut g = sh.lock();
        g.syncing = false;
        g.sync_msg = if rc == Ok(true) { String::new() } else { s.msg.clone() };
        match rc {
            Ok(true) => (g.sync_ok, g.sync_failed) = (true, false),
            Err(()) if !s.stopped => g.sync_failed = true,
            _ => {} // skipped or stopped: the last outcome stands
        }
        if rc.is_ok() && s.full {
            g.cache_stale = false;
        }
        g.sync = s.clone();
        g.cat.m.len()
    };
    sh.bump();
    sh.log(format!("sync {}: {n} mods{}{}", match rc { Ok(true) => "done", Ok(false) => "skipped", Err(()) => "failed" }, if s.msg.is_empty() { "" } else { " - " }, s.msg));
    if rc.is_ok() {
        save_catalog(sh);
    }
}

// ---------------------------------------------------------------- the view thread (search)

fn view_thread(sh: Arc<Shared>) {
    while !sh.quit.load(Relaxed) {
        run_acts(&sh);
        build_view(&sh);
        // a cooldown: a sync that changes the catalog every page re-filters at most 4 times a second; a new question
        // or press does not wait for it
        let until = std::time::Instant::now() + std::time::Duration::from_millis(250);
        let mut g = sh.lock();
        while (g.view_built.0 .0, g.view_built.0 .2, g.view_built.1) == (g.query_ver, g.mods_ver, g.dq.ver) && g.acts.is_empty() && !g.rescan && !sh.quit.load(Relaxed) {
            let left = until.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                break;
            }
            g = sh.wake.wait_timeout(g, left).map_or_else(|e| e.into_inner().0, |r| r.0);
        }
    }
}

/// Read the mods folder again.
fn rescan(sh: &Shared) {
    let _one = sh.scan.lock();
    let loaded = sh.lock().loaded_mods.clone();
    let mods = installed::scan(&sh.mods, &loaded, &sh.iso);
    let mut g = sh.lock();
    if g.mods != mods {
        g.mods = mods;
        g.mods_ver += 1;
        sh.wake.notify_one();
    }
}

/// The page's presses on installed mods, in their order: each acts on what the one before it left.
fn run_acts(sh: &Shared) {
    let acts = {
        let mut g = sh.lock();
        if !sh.online.load(Relaxed) && g.note.as_ref().is_some_and(|n| n.1 == ONLINE) {
            g.note = None;
            g.mods_ver += 1;
        }
        if !std::mem::take(&mut g.rescan) && g.acts.is_empty() {
            return;
        }
        std::mem::take(&mut g.acts)
    };
    if acts.is_empty() {
        return rescan(sh);
    }
    for a in acts {
        let id = a.id();
        let Some(m) = sh.lock().mods.iter().find(|m| m.post == id).cloned() else { continue };
        let r = match a {
            _ if sh.online.load(Relaxed) => Err(ONLINE.into()),
            Act::Remove(_) => installed::mark_removed(&sh.mods, &m.ids).map(|_| String::new()),
            Act::Start(_) => installed::set_on(&sh.mods, &m.ids, true),
            _ if m.removing => installed::take_back(&sh.mods, &m.ids),
            // one that is in use but blocked from the next launch reads "A: keep on."
            _ => installed::set_on(&sh.mods, &m.ids, !m.on || (m.now && m.refused.is_some())),
        };
        rescan(sh);
        let mut g = sh.lock();
        // not for a mod the game would refuse, nor for one that another press has turned off again
        g.start = matches!(a, Act::Start(_)) && r.is_ok() && g.mods.iter().any(|m| m.post == id && m.on && m.refused.is_none());
        let (Ok(note) | Err(note)) = r;
        g.note = Some((id, note)).filter(|n| !n.1.is_empty());
        g.mods_ver += 1;
    }
}

/// The page's word on every mod that is installed or on its way.
fn states_of(g: &Inner) -> HashMap<i64, Status> {
    let queued = |id| g.dq.find(id).map(|at| &g.dq.it[at]);
    let mut all: HashMap<i64, Status> = g.mods.iter().filter_map(|m| Some((m.post, installed::status(queued(m.post), Some(m))?))).collect();
    for t in &g.dq.it {
        if let Some(s) = installed::status(Some(t), None) {
            all.entry(t.id).or_insert(s);
        }
    }
    if let Some((id, note)) = &g.note {
        all.entry(*id).or_insert(Status { state: State::Failed, note: String::new(), mode: false }).note = note.clone();
    }
    all
}

/// Filter, sort and write out the list if the question or the catalog changed, and the panel's records if the queue did.
fn build_view(sh: &Shared) -> bool {
    let _freed: Vec<_>; // dropped after the lock
    // under the lock (the game thread only try_locks: it skips a frame, never waits)
    let mut g = sh.lock();
    let g = &mut *g;
    _freed = g.old.extract_if(.., |o| Arc::strong_count(o) == 1).collect();
    let key = g.view_key();
    if g.view_built == key {
        return false;
    }
    if g.list_built != g.list_key() {
        build_list(g);
    }
    let mut recs = Vec::new();
    for (r, &i) in g.all.iter().zip(&g.idx).take(VIEW_MAX) {
        let m = &g.cat.m[i];
        let (qs, pct) = match g.dq.find(m.id) {
            Some(a) => (g.dq.it[a].state.name(), g.dq.it[a].pct),
            None => ("", 0),
        };
        let why = catalog::why_not(m);
        recs.push(rec(&[&m.id.to_string(), &m.title, &m.author, &r.kind, qs, &pct.to_string(), &r.pic.to_string(), if why.is_empty() { "1" } else { "0" }, why, &m.downloads.to_string(), &m.desc]));
    }
    if g.idx.len() > VIEW_MAX {
        recs.push(rec(&["0", &format!("... {} more: type more words to narrow it", g.idx.len() - VIEW_MAX), "", "", "", "0", "0", "0", "", "0", ""]));
    }
    g.view = recs;
    g.states = Arc::new(states_of(g));
    g.view_built = key;
    sh.bump();
    true
}

/// Every match, and the pictures of the first ones.
fn build_list(g: &mut Inner) {
    if g.query.tab == Some(catalog::TAB_INSTALLED) {
        return build_installed(g);
    }
    let idx = g.cat.filter(&g.query);
    let mut all = Vec::with_capacity(idx.len());
    let mut urls = HashMap::with_capacity(idx.len());
    for (n, &i) in idx.iter().enumerate() {
        let (r, url) = row_of(&g.cat.m[i]);
        let pic = r.pic;
        if pic != 0 {
            if n < VIEW_MAX {
                g.pics.entry(pic).or_insert_with(|| Pic { url: url.clone(), state: 4, ..Default::default() });
            }
            urls.insert(pic, url);
        }
        all.push(r);
    }
    set_list(g, all, idx, urls);
}

/// A post's row, and the address of its picture.
fn row_of(m: &NcMod) -> (Row, String) {
    let url = pic_url(m);
    let pic = if url.is_empty() { 0 } else { fnv32(&url) };
    let what = if m.typ == catalog::T_COSTUME { m.files.iter().find_map(|f| f.fighter.filter(|_| f.costume)).map_or("Costume", |f| catalog::FIGHTERS[f].label) } else { catalog::TYPE_LABEL[m.typ] };
    // a bundle's zip is a mod of its own, not costumes
    let costumes = if m.typ == catalog::T_COSTUME && m.bundle.is_empty() { catalog::costume_files(m) } else { Vec::new() };
    let fighters = costumes.iter().filter_map(|f| f.fighter).fold(0, |mask, f| mask | 1 << f);
    let files = costumes.iter().map(|f| f.id).collect();
    let of = |cat| m.files.iter().enumerate().filter(move |(i, f)| m.bundle.is_empty() && f.cat == cat && catalog::usable(m, *i)).map(|(_, f)| f.stem.as_str());
    let stages = of(catalog::FC_STAGE).filter_map(|n| modreg::RETAIL.get(modreg::skin_file_retail(n.as_bytes()) as usize)).fold(0, |mask, s| mask | 1 << s.0);
    let parts = of(catalog::FC_FIGHTER).filter_map(|n| catalog::fighter_by_pl(n.get(2..4)?)).fold(0, |mask, f| mask | 1 << f);
    let banks = (0..catalog::FIGHTERS.len()).filter(|&f| of(catalog::FC_EFFECT).any(|n| crate::part_choice::is_bank(f, n))).fold(0, |mask, f| mask | 1 << f);
    (Row { id: m.id, title: m.title.clone(), author: m.author.clone(), kind: what.into(), downloads: m.downloads.clamp(0, u32::MAX as i64) as u32, pic, why: catalog::why_not(m), fighters, files, stages, parts, banks }, url)
}

/// The installed mods by title, as the site describes them where it does. Only the search narrows them.
fn build_installed(g: &mut Inner) {
    let (mut all, mut urls) = (Vec::new(), HashMap::new());
    for m in &g.mods {
        let r = match g.cat.find(m.post) {
            Some(at) => {
                let (r, url) = row_of(&g.cat.m[at]);
                urls.insert(r.pic, url);
                r
            }
            None => Row { id: m.post, title: m.name.clone(), author: m.author.clone(), kind: m.kind.into(), ..Row::default() },
        };
        let hay = format!("{} {}", r.title, r.author).to_ascii_lowercase();
        if g.query.text.to_ascii_lowercase().split(' ').all(|w| hay.contains(w)) {
            all.push(r);
        }
    }
    all.sort_by_key(|r| (r.title.to_ascii_lowercase(), r.id));
    urls.remove(&0);
    set_list(g, all, Vec::new(), urls);
}

fn set_list(g: &mut Inner, all: Vec<Row>, idx: Vec<usize>, urls: HashMap<u32, String>) {
    // the same rows again (a sync that brought nothing new) stay the same list
    if all != *g.all {
        g.old.push(std::mem::replace(&mut g.all, Arc::new(all)));
    }
    g.idx = idx;
    g.pic_urls = urls;
    g.view_query = g.query.clone();
    g.list_built = g.list_key();
}

// ---------------------------------------------------------------- pictures

/// Fit RGBA `w`x`h` inside PIC_W x PIC_H (aspect kept, centred, box-filtered).
fn fit(src: &[u8], w: u32, h: u32) -> Vec<u8> {
    let s = (PIC_W as f32 / w as f32).min(PIC_H as f32 / h as f32);
    let (dw, dh) = (((w as f32 * s) as u32).clamp(1, PIC_W), ((h as f32 * s) as u32).clamp(1, PIC_H));
    let (ox, oy) = ((PIC_W - dw) / 2, (PIC_H - dh) / 2);
    let mut out = vec![0u8; (PIC_W * PIC_H * 4) as usize];
    for y in 0..dh {
        let (y0, y1) = (y * h / dh, ((y + 1) * h / dh).max(y * h / dh + 1).min(h));
        for x in 0..dw {
            let (x0, x1) = (x * w / dw, ((x + 1) * w / dw).max(x * w / dw + 1).min(w));
            let mut acc = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let o = ((sy * w + sx) * 4) as usize;
                    let a = src[o + 3] as u32;
                    for c in 0..3 {
                        acc[c] += src[o + c] as u32 * a;
                    }
                    acc[3] += a;
                }
            }
            let n = (y1 - y0) * (x1 - x0);
            let o = (((y + oy) * PIC_W + x + ox) * 4) as usize;
            if acc[3] > 0 {
                for c in 0..3 {
                    out[o + c] = (acc[c] / acc[3]) as u8;
                }
            }
            out[o + 3] = (acc[3] / n) as u8;
        }
    }
    out
}

fn pic_thread(sh: Arc<Shared>) {
    while !sh.quit.load(Relaxed) {
        let pick = {
            let mut g = sh.lock();
            let t = g.tick;
            // wants not renewed for 3 s (the row scrolled away) go back to idle; the freshest want goes first
            for p in g.pics.values_mut() {
                if p.state == 0 && t.saturating_sub(p.last) > WANT_TICKS {
                    p.state = 4;
                }
            }
            let k = g.pics.iter().filter(|(_, p)| p.state == 0).max_by_key(|(_, p)| p.last).map(|(k, _)| *k);
            if g.pics.len() > PICS {
                let mut old: Vec<(u64, u32)> = g.pics.iter().filter(|(_, p)| p.state != 1).map(|(k, p)| (p.last, *k)).collect();
                old.sort();
                for (_, k) in old.into_iter().take(g.pics.len() - PICS) {
                    g.pics.remove(&k);
                }
            }
            k.and_then(|k| {
                let p = g.pics.get_mut(&k)?;
                p.state = 1;
                Some((k, p.url.clone()))
            })
        };
        let Some((key, url)) = pick else {
            std::thread::sleep(std::time::Duration::from_millis(40));
            continue;
        };
        let path = sh.p("thumbs").join(format!("{:016x}.img", fnv64(&url)));
        let (bytes, from_disk, status) = match std::fs::read(&path) {
            Ok(b) => (Some(b), true, 200),
            Err(_) if sh.stopped() => (None, false, 1),
            Err(_) => {
                let r = http::get(&url, &HTTP_NUCLEUS_PIC, &mut |_, _| sh.stopped());
                ((r.status == 200 && r.body.len() >= 16).then_some(r.body), false, r.status)
            }
        };
        let card = bytes.as_ref().map(|b| picture::card(b));
        match (&card, from_disk) {
            (Some(Ok(_)), false) => {
                let _ = queue::write_atomic(&path, bytes.as_deref().unwrap_or_default());
            }
            (Some(Err(_)), true) => {
                let _ = std::fs::remove_file(&path);
            }
            _ => {}
        }
        let had = card.is_some();
        let mut g = sh.lock();
        let ok = match card {
            Some(Ok(px)) => Some(Arc::new(px)),
            Some(Err(e)) => {
                g.logq.push(format!("picture {url}: {e}"));
                None
            }
            None => None,
        };
        if let Some(p) = g.pics.get_mut(&key) {
            match ok {
                Some(px) => {
                    p.rgba = Some(px);
                    p.state = 2;
                    p.sent = false;
                }
                None => {
                    p.state = 3;
                    p.retry_at = catalog::now() + if status == 1 { 20 } else if status == 404 || had { 3600 } else { 120 };
                }
            }
        }
        drop(g);
        sh.bump();
    }
}

// ---------------------------------------------------------------- the files thread (the queue)

fn files_thread(sh: Arc<Shared>) {
    let loaded = match melee_core::inlimits::read_json_file(&sh.p("queue.json")) {
        Ok(t) => match Queue::from_json(&t) {
            Some(q) => Some(q),
            None => {
                let _ = std::fs::rename(sh.p("queue.json"), sh.p("queue.json.bad"));
                None
            }
        },
        Err(_) => Some(Queue::default()),
    };
    {
        let mut g = sh.lock();
        let bad = loaded.is_none();
        g.dq = loaded.unwrap_or_default();
        let (cnt, resume) = (g.dq.it.len(), g.dq.processing && g.dq.pending() > 0);
        g.logq.push(format!(
            "queue: {cnt} entr{} restored{}{}",
            if cnt == 1 { "y" } else { "ies" },
            if bad { " (queue.json was unreadable and was set aside as queue.json.bad)" } else { "" },
            if resume { "; downloads were running and resume now" } else { "" }
        ));
    }
    sh.bump();
    let mut disc: Option<melee_engine::gcm::Gcm> = None;
    while !sh.quit.load(Relaxed) {
        save_queue(&sh, false);
        if queue_step(&sh, &mut disc) {
            continue;
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    save_queue(&sh, false);
}

fn item_pct(sh: &Shared, pct: u32) {
    let mut g = sh.lock();
    let id = g.cur_id;
    let v = g.dq.ver;
    g.dq.progress(id, pct);
    if g.dq.ver != v {
        drop(g);
        sh.bump();
    }
}

/// GET for an install, kept in the dl cache under `tag` (a retry or a re-install of the same version does not download,
/// and so count, again). Stops when the player goes online or cancels (interrupt).
fn dl(sh: &Shared, url: &str, max: usize, tag: &str, pct: (u32, u32)) -> Result<Vec<u8>, u32> {
    let path = dl_path(sh, tag);
    if let Ok(b) = std::fs::read(&path) {
        return Ok(b);
    }
    let r = (sh.get)(sh, url, &HTTP_NUCLEUS_FILE.body(max), &mut |got, exp| {
        if sh.halted() {
            sh.lock().interrupt = true;
            return true;
        }
        if exp > 0 {
            item_pct(sh, pct.0 + ((pct.1 - pct.0) as u64 * got as u64 / exp as u64) as u32);
        }
        false
    });
    if r.status != 200 {
        if r.status == 0 {
            sh.log(format!("download {url}: {}", r.err));
        }
        return Err(r.status);
    }
    if r.body.len() <= 48 << 20 {
        let _ = queue::write_atomic(&path, &r.body);
    }
    Ok(r.body)
}

fn dl_path(sh: &Shared, tag: &str) -> PathBuf {
    sh.p("dl").join(format!("{:016x}.bin", fnv64(tag)))
}
fn zip_tag(m: &NcMod) -> String {
    format!("z{}_{}", m.id, m.updated)
}
fn file_tag(m: &NcMod, f: &catalog::NcFile) -> String {
    format!("f{}_{}_{}", m.id, f.id, m.updated)
}
/// A part of this post did not go in: its downloads may be broken, and the next try fetches them again.
fn drop_downloads(sh: &Shared, m: &NcMod) {
    for tag in m.files.iter().map(|f| file_tag(m, f)).chain([zip_tag(m)]) {
        let _ = std::fs::remove_file(dl_path(sh, &tag));
    }
}

fn queue_step(sh: &Shared, disc: &mut Option<melee_engine::gcm::Gcm>) -> bool {
    if sh.stopped() {
        return false;
    }
    let (id, title, have) = {
        let mut g = sh.lock();
        if !g.dq.processing || !g.loaded {
            return false;
        }
        let Some(i) = g.dq.next() else {
            if g.dq.pending() == 0 {
                g.dq.processing = false;
                g.dq_dirty = true;
                drop(g);
                sh.bump();
            }
            return false;
        };
        let (id, title) = (g.dq.it[i].id, g.dq.it[i].title.clone());
        let have = g.cat.find(id).map(|a| !g.cat.m[a].files.is_empty() || !g.cat.m[a].bundle.is_empty()).unwrap_or(false) && !g.cache_stale;
        g.dq.mark_running(id);
        g.cur_id = id;
        g.interrupt = false;
        sh.cancel.store(false, Relaxed);
        g.dq_dirty = true;
        (id, title, have)
    };
    sh.bump();
    save_queue(sh, false);
    // the record: the catalog's, else (missing, an older cache, or the bulk list's empty early copy) straight from the API
    let (mut msg, mut note, mut count) = (String::new(), String::new(), String::new());
    let mut ok = false;
    if !have {
        let r = (sh.get)(sh, &format!("{}/mods/{id}", sh.api), &HTTP_NUCLEUS_API, &mut |_, _| sh.halted());
        if r.status == 200 {
            catalog::apply_one(&Io(sh), &r.body);
        } else if sh.lock().cat.find(id).is_none() {
            msg = match r.status {
                404 => "It is not on SSBM Nucleus any more.".into(),
                0 => "SSBM Nucleus could not be reached. Check the connection and retry.".into(),
                s => catalog::http_reason(s).into(),
            };
        }
    }
    let m = {
        let g = sh.lock();
        g.cat.find(id).map(|a| g.cat.m[a].clone())
    };
    if msg.is_empty() {
        match m {
            None => msg = "That mod is not in the catalog.".into(),
            Some(m) => match install_mod(sh, &m, disc) {
                Ok(d) => {
                    ok = true;
                    if d.bad > 0 {
                        count = format!("{} of {} installed.", d.good, d.good + d.bad);
                    }
                    (msg, note) = (d.msg, d.note);
                }
                Err(s) => {
                    msg = s;
                    if !sh.halted() {
                        drop_downloads(sh, &m);
                    }
                }
            },
        }
    }
    // the page goes from its percent straight to what is there now, also after a post that went in only in part
    rescan(sh);
    let mut g = sh.lock();
    g.cur_id = 0;
    if !ok && sh.cancel.load(Relaxed) {
        // its entry is gone already; one that is there now is a new press, and its turn comes
        g.logq.push(format!("queue: {id} ({title}) cancelled"));
        return true;
    }
    if !ok && (g.interrupt || sh.stopped()) {
        // the player went online or the game is closing: back in line, nothing failed
        g.dq.requeue(id);
        g.dq_dirty = true;
        g.logq.push(format!("queue: {id} ({title}) paused: {}", if sh.quit.load(Relaxed) { "closing" } else { "online" }));
        drop(g);
        sh.bump();
        return false;
    }
    g.dq.finish(id, ok, if ok { &count } else { &msg });
    if ok {
        g.note = Some((id, note)).filter(|n| !n.1.is_empty());
        g.mods_ver += 1;
        g.restart |= msg.contains("Restart");
        g.installed += 1;
    }
    if g.dq.next().is_none() {
        g.dq.processing = false; // the run is over (failed entries stay for a retry)
    }
    g.dq_dirty = true;
    g.job = if ok { format!("{title}: {msg}") } else { format!("{title} failed: {msg}") };
    g.job_bad = !ok;
    g.logq.push(format!("queue: {id} ({title}) {}: {msg}", if ok { "installed" } else { "failed" }));
    drop(g);
    sh.bump();
    save_queue(sh, false);
    true
}

/// Which entry of a post's zip is the file `name`: by its path; else by its name, the k-th version when the site lists it for the
/// k-th time (`before`: the files listed before it).
fn in_zip(entries: &[&str], before: &[&str], name: &str) -> Option<usize> {
    let same = |n: &&str| catalog::basename(n) == catalog::basename(name);
    let nth = before.iter().filter(|n| same(n)).count();
    let by_path = entries.iter().position(|e| *e == name).filter(|_| nth == 0 || name.contains('/'));
    let all: Vec<usize> = (0..entries.len()).filter(|&i| same(&entries[i])).collect();
    by_path.or(all.get(nth).copied()).or(all.first().copied())
}

fn install_mod(sh: &Shared, m: &NcMod, disc: &mut Option<melee_engine::gcm::Gcm>) -> Result<install::Done, String> {
    let why = catalog::why_not(m);
    if !why.is_empty() {
        return Err(why.into());
    }
    install::room(&sh.mods)?;
    // the running game reads a mounted mod from its folder
    let gate = |id: &str| match () {
        _ if sh.halted() => Err("Stopped.".to_string()),
        _ if sh.lock().loaded_mods.boot.iter().any(|b| b.eq_ignore_ascii_case(id)) => Err("The game is using it. Turn it off and restart first.".into()),
        _ => Ok(()),
    };
    let mut post = install::Post { whole: true, id: m.id, title: &m.title, author: &m.author, page: &m.page, updated: &m.updated, installed_at: catalog::iso(catalog::now()) };
    let mut log = |s: String| sh.log(s);
    let paused = || Err("Paused.".into());
    let mut zip: Option<crate::cosmetics_import::Zip> = None;
    let mut zip_status: Option<u32> = None;
    // the post's own zip (GET /mods/{id}/download), fetched once for every zip-only file
    let get_zip = |zip: &mut Option<crate::cosmetics_import::Zip>, zip_status: &mut Option<u32>| -> bool {
        if zip.is_none() && zip_status.is_none() {
            match dl(sh, &catalog::download_url(&sh.api, m.id, 0), 160 << 20, &zip_tag(m), (5, 80)) {
                Ok(b) => match crate::cosmetics_import::Zip::parse(b) {
                    Ok(z) => *zip = Some(z),
                    Err(e) => {
                        sh.log(format!("install {}: the post's zip: {e}", m.id));
                        *zip_status = Some(1)
                    }
                },
                Err(s) => *zip_status = Some(s),
            }
        }
        zip.is_some()
    };
    if !m.bundle.is_empty() {
        if !get_zip(&mut zip, &mut zip_status) {
            return if sh.lock().interrupt { paused() } else { Err(catalog::http_reason(zip_status.unwrap_or(0)).into()) };
        }
        item_pct(sh, 85);
        let mut reference = |_: &str| None;
        let mut env = install::Env { reference: &mut reference, gate: &gate };
        return install::install_bundle(&sh.mods, &post, zip.take().unwrap(), &mut env, &mut log);
    }
    // the files: per-file download, else (a zip-only post, or the per-file address failed) an entry of the post's zip
    let usable: Vec<&catalog::NcFile> = m
        .files
        .iter()
        .enumerate()
        .filter(|(i, _)| catalog::usable(m, *i))
        .map(|(_, f)| f)
        .collect();
    let total = usable.len() as u32;
    let mut got: Vec<(&catalog::NcFile, Vec<u8>)> = Vec::new();
    let mut first_err = String::new();
    for (k, f) in usable.iter().enumerate() {
        let span = (k as u32 * 80 / total.max(1), (k as u32 + 1) * 80 / total.max(1));
        item_pct(sh, span.0);
        let cap = if f.cat == catalog::FC_AUDIO { 64 << 20 } else { 32 << 20 };
        let mut data = None;
        if !f.zip {
            match dl(sh, &catalog::download_url(&sh.api, m.id, f.id), cap, &file_tag(m, f), span) {
                Ok(b) => data = Some(b),
                Err(s) => {
                    if sh.lock().interrupt {
                        return paused();
                    }
                    sh.log(format!("install {}: file {}: download failed (HTTP {s})", m.id, f.id));
                }
            }
        }
        if data.is_none() {
            if !get_zip(&mut zip, &mut zip_status) {
                if sh.lock().interrupt {
                    return paused();
                }
                if first_err.is_empty() {
                    first_err = catalog::http_reason(zip_status.unwrap_or(0)).into();
                }
                continue;
            }
            let z = zip.as_ref().unwrap();
            let names: Vec<&str> = z.entries.iter().map(|e| e.name.as_str()).collect();
            let before: Vec<&str> = usable[..k].iter().map(|o| o.filename.as_str()).collect();
            match in_zip(&names, &before, &f.filename).map(|at| &z.entries[at]) {
                Some(e) => match z.read(e) {
                    Ok(b) => data = Some(b),
                    Err(e) if first_err.is_empty() => first_err = format!("Could not unpack the post's zip: {e}."),
                    Err(_) => {}
                },
                None if first_err.is_empty() => first_err = format!("Could not unpack the post's zip: {} is not in it.", f.filename),
                None => {}
            }
        }
        if let Some(d) = data {
            got.push((f, d));
        }
    }
    if sh.halted() {
        return paused();
    }
    item_pct(sh, 90);
    let missing = total as usize - got.len();
    post.whole = missing == 0;
    if got.is_empty() {
        return Err(if first_err.is_empty() { "Nothing in this post could be downloaded.".into() } else { first_err });
    }
    let r = if m.typ == catalog::T_COSTUME {
        let mut input = Vec::new();
        for (f, d) in got {
            // the portrait, then the stock icon: art that cannot be had just leaves the default
            let art = |u: &str, kind: &str| -> Option<Vec<u8>> {
                if u.is_empty() {
                    return None;
                }
                // the skin carries it (skin_store::write_mod): only the Nucleus media host's pictures
                if !catalog::media_full(u).starts_with(catalog::MEDIA_BASE) {
                    return None;
                }
                let path = sh.p("art").join(format!("{}_{kind}.png", f.id));
                if let Ok(b) = std::fs::read(&path) {
                    return Some(b);
                }
                let r = (sh.get)(sh, &catalog::media_full(u), &HTTP_NUCLEUS_PIC.body(PIC_MAX_BODY_ART), &mut |_, _| sh.halted());
                (r.status == 200).then(|| {
                    let _ = queue::write_atomic(&path, &r.body);
                    r.body
                })
            };
            let (csp, stock) = (art(&f.csp, "csp"), art(&f.stock, "stock"));
            input.push(install::CostumeIn { file_id: f.id, filename: f.filename.clone(), color: f.color.clone(), data: d, csp, stock });
        }
        // a stop or pause during the pictures' fetch installs nothing (as during the downloads)
        if sh.halted() {
            return paused();
        }
        install::install_costumes(&sh.mods, &post, input, &gate, &mut log)
    } else {
        let input: Vec<install::LooseIn> = got.into_iter().map(|(f, d)| install::LooseIn { file_id: f.id, cat: f.cat, filename: f.filename.clone(), stem: f.stem.clone(), data: d }).collect();
        if disc.is_none() {
            *disc = melee_engine::gcm::Gcm::open(&sh.iso).ok();
        }
        let mut reference = |p: &str| disc.as_mut().and_then(|d| d.read_vanilla(p).ok());
        let mut env = install::Env { reference: &mut reference, gate: &gate };
        install::install_loose(&sh.mods, &post, &input, &mut env, &mut log)
    };
    // stopped between two parts: the rest goes in when its turn comes again
    if sh.halted() && r.as_ref().map_or(true, |d| d.bad > 0) {
        return paused();
    }
    let mut d = r.map_err(|e| if first_err.is_empty() { e } else { format!("{e} ({first_err})") })?;
    d.bad += missing;
    if d.bad > 0 {
        drop_downloads(sh, m);
    }
    Ok(d)
}

const PIC_MAX_BODY_ART: usize = 4 << 20;

#[cfg(test)]
impl Engine {
    /// An engine without threads or files: these mods (API JSON records), loaded and not syncing. `build_view` stands in
    /// for the view thread.
    pub fn for_test(mods: &[String]) -> Engine {
        let sh = Shared {
            st: Mutex::new(Inner { loaded: true, ..Default::default() }),
            wake: Condvar::new(),
            get: Box::new(|_, _, _, _| http::Resp::default()),
            sleep: |_, _| {},
            ver: AtomicU64::new(1),
            quit: AtomicBool::new(false),
            online: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            scan: Mutex::new(()),
            dir: std::env::temp_dir().join("no-such-nucleus-folder"), // nothing is saved
            mods: PathBuf::new(),
            iso: String::new(),
            api: String::new(),
            cache_cap: 0,
        };
        let e = Engine { sh: Arc::new(sh), network: true, seen_ver: 0, seen_installed: 0 };
        e.add_mods(mods);
        e
    }

    pub fn add_mods(&self, mods: &[String]) {
        for m in mods {
            assert!(self.sh.lock().cat.apply(&crate::cosmetics_import::Json::parse(m).unwrap()));
        }
        build_view(&self.sh);
    }

    pub fn built(&self) -> bool {
        build_view(&self.sh)
    }

    pub fn view_now(&mut self) -> View {
        self.resend();
        self.view().unwrap()
    }

    pub fn has_pic(&self, key: u32) {
        let mut g = self.sh.lock();
        let p = g.pics.get_mut(&key).expect("the picture was asked for");
        (p.state, p.rgba) = (2, Some(Arc::new(vec![key as u8])));
    }
}

#[cfg(test)]
pub fn test_mod(id: i64, typ: &str, title: &str, files: &str) -> String {
    format!(r#"{{"id":{id},"type":"{typ}","title":"{title}","author":"Ann","download_count":7,"screenshots":["{}posts/{id}.png"],"files":[{files}]}}"#, catalog::MEDIA_BASE)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOX: &str = r#"{"id":1,"filename":"PlFxNr.dat","file_type":"character_dat","character":"Fox"}"#;

    fn fields(r: &[u8]) -> Vec<String> {
        r.split(|&b| b == 0).map(|f| String::from_utf8(f.to_vec()).unwrap()).collect()
    }

    #[test]
    fn the_right_file_of_a_zip() {
        let zip = ["GrNBa.dat", "v2/GrNBa.dat", "readme.txt"];
        assert_eq!(in_zip(&zip, &[], "v2/GrNBa.dat"), Some(1));
        assert_eq!(in_zip(&zip, &["GrNBa.dat"], "GrNBa.dat"), Some(1), "listed twice without folders");
        assert_eq!(in_zip(&zip, &["a/GrNBa.dat", "b/GrNBa.dat"], "c/GrNBa.dat"), Some(0));
        assert_eq!(in_zip(&zip, &[], "GrOp.dat"), None);
    }
    #[test]
    fn rows_carry_every_match() {
        let mut e = Engine::for_test(&(1..=200).map(|i| test_mod(i, "costume", "Red Fox", FOX)).collect::<Vec<_>>());
        let v = e.view().unwrap();
        assert_eq!(v.all.len(), 200);
        assert_eq!(v.results.len(), VIEW_MAX + 1);
        assert!(fields(&v.results[VIEW_MAX])[1].starts_with("... 140 more"));
    }

    #[test]
    fn row_fields() {
        let mut e = Engine::for_test(&[test_mod(5, "costume", "Red Fox", FOX)]);
        let v = e.view().unwrap();
        let r = &v.all[0];
        assert_eq!((r.id, r.title.as_str(), r.author.as_str(), r.kind.as_str(), r.downloads), (5, "Red Fox", "Ann", "Fox", 7));
        assert!(r.pic != 0);
        assert_eq!(r.pic.to_string(), fields(&v.results[0])[6]);
    }

    #[test]
    fn rows_name_their_costume_files() {
        let file = |id, name: &str, who: &str| format!(r#"{{"id":{id},"filename":"{name}","file_type":"character_dat","character":"{who}"}}"#);
        let (popo, nana, sheik) = (file(1, "PlPpOr.dat", "Ice Climbers"), file(2, "PlNnAq.dat", "Nana"), file(4, "PlSkRe.dat", "Sheik"));
        let (zelda, marth, animelee) = (file(3, "PlZdRe.dat", "Zelda"), file(5, "PlMsNr.dat", "Marth"), file(6, "PlMsNr Animelee.dat", "Marth"));
        let bundle = format!(r#"{{"id":9,"type":"costume","title":"Pack","bundle":"pack","files":[{FOX}]}}"#);
        for (post, fighters, files) in [
            (test_mod(1, "costume", "Climbers", &format!("{popo},{nana}")), 1 << 10 | 1 << 11, &[1, 2][..]),
            (test_mod(1, "costume", "Zelda", &format!("{zelda},{sheik}")), 1 << 19 | 1 << 7, &[3, 4]),
            (test_mod(1, "costume", "Two", &format!("{marth},{animelee},{sheik}")), 1 << 18, &[5]),
            (test_mod(1, "effects", "Lasers", r#"{"id":1,"filename":"EfFxData.dat","file_type":"effect_dat"}"#), 0, &[]),
            (bundle, 0, &[]),
        ] {
            let v = Engine::for_test(&[post]).view().unwrap();
            assert_eq!((v.all[0].fighters, &*v.all[0].files), (fighters, files), "{}", v.all[0].title);
        }
        // Battlefield is 31, Pokemon Stadium 3 with all its forms
        let stage = |id, name: &str| format!(r#"{{"id":{id},"filename":"{name}","file_type":"stage_dat"}}"#);
        for (post, stages) in [
            (test_mod(1, "stage_skin", "Two", &format!("{},{},{}", stage(1, "Night GrNBa.dat"), stage(2, "GrPs.usd"), stage(3, "GrPs2.dat"))), 1 << 31 | 1 << 3),
            (test_mod(1, "stage_skin", "Who knows", &stage(1, "night.dat")), 0),
            (test_mod(1, "costume", "Climbers", &format!("{popo},{}", stage(5, "GrNBa.dat"))), 0),
        ] {
            assert_eq!(Engine::for_test(&[post]).view().unwrap().all[0].stages, stages);
        }
        // Falco has Fox's effects file
        let fx = r#"{"id":1,"filename":"Neon PlFx.dat","file_type":"other"},{"id":2,"filename":"EfFxData.dat","file_type":"effect_dat"},{"id":3,"filename":"PlSk.dat","file_type":"other"}"#;
        let r = &Engine::for_test(&[test_mod(1, "effects", "Neon", fx)]).view().unwrap().all[0];
        assert_eq!((r.parts, r.banks, r.fighters, r.stages), (1 << 1 | 1 << 7, 1 << 1 | 1 << 22, 0, 0));
    }

    #[test]
    fn fighter_filter_finds_effects() {
        let fox = catalog::fighter_by_pl("Fx");
        for (typ, file) in [
            ("effects", r#"{"id":1,"filename":"PlFx.dat","file_type":"effect_dat"}"#),
            ("effects", r#"{"id":1,"filename":"lasers.dat","file_type":"effect_dat","character":"Fox"}"#),
            ("effects", r#"{"id":1,"filename":"EfFxData.dat","file_type":"effect_dat"}"#),
            ("effects", r#"{"id":1,"filename":"EfFxData.dat","file_type":"other"}"#),
            ("other", r#"{"id":1,"filename":"EfFxData.dat","file_type":"other"}"#),
        ] {
            let mut e = Engine::for_test(&[test_mod(1, typ, "Green lasers", file)]);
            assert!(e.try_search(&Query { fighter: fox, ..Default::default() }));
            e.built();
            assert_eq!(e.view().unwrap().all.len(), 1, "{file}");
            assert!(e.try_search(&Query { fighter: catalog::fighter_by_pl("Ms"), ..Default::default() }));
            e.built();
            assert_eq!(e.view().unwrap().all.len(), 0, "{file}");
        }
    }

    #[test]
    fn try_search_never_blocks() {
        let mut e = Engine::for_test(&[]);
        let q = Query { text: "fox".into(), ..Default::default() };
        let (sh, (held, is_held), (done, wait)) = (e.sh.clone(), std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let t = std::thread::spawn(move || {
            let _g = sh.lock();
            held.send(()).unwrap();
            let _ = wait.recv();
        });
        is_held.recv().unwrap();
        assert!(!e.try_search(&q) && !e.ask_sync());
        done.send(()).unwrap();
        t.join().unwrap();
        assert!(e.try_search(&q));
        assert_eq!(e.sh.lock().query, q);
    }

    #[test]
    fn view_names_its_query() {
        let mut e = Engine::for_test(&[test_mod(1, "costume", "Red Fox", FOX)]);
        let q = Query { text: "zzz".into(), ..Default::default() };
        assert!(e.try_search(&q));
        // not built for the new question yet
        let v = e.view().unwrap();
        assert_eq!((v.query, v.all.len()), (Query::default(), 1));
        assert!(e.built());
        let v = e.view().unwrap();
        assert_eq!((v.query, v.all.len()), (q, 0));
    }

    /// Asking the question the engine already answered still gets an answer.
    #[test]
    fn resend_gives_the_same_view_again() {
        let mut e = Engine::for_test(&[test_mod(1, "costume", "Red Fox", FOX)]);
        assert!(e.view().is_some() && e.view().is_none());
        e.resend();
        assert_eq!(e.view().unwrap().all.len(), 1);
    }

    /// Any match's picture can be asked for, not only the first VIEW_MAX.
    #[test]
    fn a_late_rows_picture_is_fetched() {
        let mut e = Engine::for_test(&(1..=200).map(|i| test_mod(i, "costume", "Red Fox", FOX)).collect::<Vec<_>>());
        let key = e.view().unwrap().all[199].pic;
        assert!(!e.sh.lock().pics.contains_key(&key));
        e.want_pics(&[key]);
        let g = e.sh.lock();
        assert_eq!((g.pics[&key].state, g.pics[&key].url.as_str()), (0, "https://media.ssbmnucleus.net/posts/200.png"));
    }

    /// The site for a sync: `status` answers each address, and the flag is noted as each request goes out.
    fn site(e: &mut Engine, status: impl Fn(&str) -> u32 + Send + Sync + 'static) -> Arc<Mutex<Vec<(String, bool)>>> {
        let seen: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
        let (s, new) = (seen.clone(), catalog::iso(catalog::now()));
        let sh = Arc::get_mut(&mut e.sh).unwrap();
        sh.sleep = |_, _| {};
        sh.get = Box::new(move |sh, url, _, _| {
            s.lock().unwrap().push((url.into(), sh.lock().sync_failed));
            // a new post without files, which the sync asks for again by itself
            let list = !url.contains("updated_since") && !url.contains("/removed");
            let data = if list { format!(r#"{{"id":9,"type":"costume","title":"New","created_at":"{new}","files":[]}}"#) } else { String::new() };
            http::Resp { status: status(url), body: format!(r#"{{"data":[{data}],"next_cursor":null}}"#).into_bytes(), retry_after: 0, err: String::new() }
        });
        seen
    }

    fn sync_later(e: &mut Engine) -> bool {
        let mut g = e.sh.lock();
        (g.sync.last_poll, g.sync.next_ok) = (g.sync.last_poll.min(1), 0);
        drop(g);
        sync_once(&e.sh, false);
        e.resend();
        e.view().unwrap().sync_failed
    }

    #[test]
    fn one_mod_failing_is_not_the_site_failing() {
        let mut e = Engine::for_test(&[]);
        let seen = site(&mut e, |u| if u.contains("/mods/9") { 500 } else { 200 });
        assert!(!sync_later(&mut e));
        let n = seen.lock().unwrap().len();
        assert!(seen.lock().unwrap().iter().filter(|s| s.0.ends_with("/mods/9")).count() == 5 && seen.lock().unwrap().iter().all(|s| !s.1));
        // opened again within the ten minutes: nothing is asked, nothing changes
        sync_once(&e.sh, false);
        assert_eq!((seen.lock().unwrap().len(), e.sh.lock().sync_failed), (n, false));
    }

    #[test]
    fn a_silent_site_is_told_at_once_and_until_it_answers() {
        let mut e = Engine::for_test(&[]);
        let seen = site(&mut e, |_| 0);
        assert!(sync_later(&mut e));
        assert_eq!(seen.lock().unwrap().iter().map(|s| s.1).collect::<Vec<_>>(), [false, true, true, true, true]);
        sync_once(&e.sh, false); // too soon to ask again: still the last outcome
        assert_eq!((seen.lock().unwrap().len(), e.sh.lock().sync_failed), (5, true));
        let seen = site(&mut e, |_| 200);
        assert!(!sync_later(&mut e));
        assert_eq!(seen.lock().unwrap().iter().map(|s| s.1).collect::<Vec<_>>()[..2], [true, false]);
        // the player went online: the sync stopped, the site did not fail
        e.set_online(true);
        assert!(!sync_later(&mut e));
    }

    /// Closed and started again while the wait after a failure is not over.
    #[test]
    fn a_saved_failure_is_still_one() {
        let mut g = Inner::default();
        g.saved_state(&SyncState { next_ok: catalog::now() + 300, ..Default::default() });
        assert!(g.sync_failed);
        g.saved_state(&SyncState::default());
        assert!(!g.sync_failed);
    }

    /// A saved failure waits for the saved list: a frame before it is built is still loading.
    #[test]
    fn a_saved_failure_waits_for_the_saved_list() {
        let mut e = Engine::for_test(&[]);
        let failed = SyncState { next_ok: catalog::now() + 300, ..Default::default() };
        e.sh.lock().saved_state(&failed);
        e.sh.lock().cat.apply(&crate::cosmetics_import::Json::parse(&test_mod(1, "costume", "Red Fox", FOX)).unwrap());
        let v = e.view().unwrap();
        assert!(!v.loaded && !v.sync_failed);
        e.built();
        let v = e.view().unwrap();
        assert!(v.loaded && v.sync_failed && v.all.len() == 1);
        // nothing was ever saved: that is told
        let mut e = Engine::for_test(&[]);
        e.sh.lock().saved_state(&failed);
        let v = e.view().unwrap();
        assert!(v.loaded && v.sync_failed && v.all.is_empty());
    }

    /// Going online stops a sync. That is no failure after a restart, but the ten minutes still count.
    #[test]
    fn a_stopped_sync_is_not_a_saved_failure() {
        let after_restart = |e: &Engine| {
            let mut g = Inner::default();
            g.saved_state(&SyncState::from_json(&e.sh.lock().sync.to_json()));
            (g.sync_failed, g.sync.next_ok > catalog::now() + 500)
        };
        // before a request
        let mut e = Engine::for_test(&[]);
        let seen = site(&mut e, |_| 200);
        e.set_online(true);
        assert!(!sync_later(&mut e) && seen.lock().unwrap().is_empty());
        assert_eq!(after_restart(&e), (false, true));
        e.set_online(false);
        sync_once(&e.sh, false);
        assert!(seen.lock().unwrap().is_empty(), "still too soon");
        // the request itself was cut short
        let mut e = Engine::for_test(&[]);
        Arc::get_mut(&mut e.sh).unwrap().get = Box::new(|sh, _, _, _| {
            sh.online.store(true, Relaxed);
            http::Resp::default()
        });
        assert!(!sync_later(&mut e));
        assert_eq!(after_restart(&e), (false, true));
        // the site had already failed when the player went online: that stands
        let mut e = Engine::for_test(&[]);
        site(&mut e, |_| 503);
        Arc::get_mut(&mut e.sh).unwrap().sleep = |sh, _| sh.online.store(true, Relaxed);
        assert!(sync_later(&mut e));
        assert_eq!(after_restart(&e), (true, true));
    }

    /// A download moving on is news for the panel's records, not a new list; neither is a sync that brought the same.
    #[test]
    fn the_same_rows_stay_the_same_list() {
        let mods = [test_mod(1, "costume", "Red Fox", FOX), test_mod(2, "costume", "Blue Fox", FOX)];
        let mut e = Engine::for_test(&mods);
        let all = e.view().unwrap().all;
        e.toggle(1);
        assert!(e.built());
        let v = e.view().unwrap();
        assert!(Arc::ptr_eq(&all, &v.all));
        assert_eq!(fields(&v.results[0])[4], "queued");
        e.add_mods(&mods);
        assert!(Arc::ptr_eq(&all, &e.view().unwrap().all));
        e.add_mods(&[test_mod(1, "costume", "Redder Fox", FOX)]);
        assert!(!Arc::ptr_eq(&all, &e.view().unwrap().all));
    }

    // ---- the page's A and X, with the worker's steps made by hand

    use installed::tests::Tmp;

    /// An engine on a mods folder of its own, with a site that serves `zip` for every download and counts them.
    fn installer(t: &Tmp, zip: Vec<u8>) -> (Engine, Arc<Mutex<Vec<String>>>) {
        let bundle = |i: i64| format!(r#"{{"id":{i},"type":"other","title":"Pack {i}","author":"Ann","bundle":"pack{i}","updated_at":"u","files":[{{"id":1,"filename":"a.zip","file_type":"other"}}]}}"#);
        let mut e = Engine::for_test(&[bundle(1), bundle(2), test_mod(3, "patch", "Patch", "")]);
        let sh = Arc::get_mut(&mut e.sh).unwrap();
        (sh.mods, sh.dir) = (t.0.join("mods"), t.0.join("nuc"));
        std::fs::create_dir_all(sh.dir.join("dl")).unwrap();
        let (seen, zip) = (Arc::<Mutex<Vec<String>>>::default(), Mutex::new(zip));
        let s = seen.clone();
        sh.get = Box::new(move |_, url, _, p| {
            s.lock().unwrap().push(url.into());
            if p(1, 2) {
                return http::Resp::default();
            }
            http::Resp { status: 200, body: zip.lock().unwrap().clone(), retry_after: 0, err: String::new() }
        });
        (e, seen)
    }
    fn pack() -> Vec<u8> {
        crate::cosmetics_import::tests::zip(&[("mods/pack1/mod.json", br#"{"name":"Pack 1"}"#), ("mods/pack1/files/x.dat", b"x")])
    }
    fn state(e: &mut Engine, id: i64) -> Option<(State, String)> {
        run_acts(&e.sh);
        e.built();
        let g = e.sh.lock();
        g.states.get(&id).map(|s| (s.state, s.note.clone()))
    }
    const NEXT: Option<(State, String)> = Some((State::OnNext, String::new()));

    #[test]
    fn press_walks_the_states() {
        let t = Tmp::new("press");
        let (mut e, seen) = installer(&t, pack());
        assert!(e.act(Act::Press(3)) && state(&mut e, 3).is_none(), "cannot be installed");
        // two presses before the worker runs: nothing; three: once
        for (n, want) in [(2, 0), (3, 1)] {
            (0..n).for_each(|_| assert!(e.act(Act::Press(1))));
            assert_eq!(e.sh.lock().dq.it.len(), want);
        }
        assert_eq!(state(&mut e, 1).unwrap().0, State::Waiting);
        assert!(queue_step(&e.sh, &mut None) && state(&mut e, 1) == NEXT);
        // installed: a press is on and off, and never a download
        let n = seen.lock().unwrap().len();
        for want in [State::Off, State::OnNext] {
            e.act(Act::Press(1));
            assert_eq!(state(&mut e, 1).unwrap().0, want);
        }
        e.set_loaded(Loaded { boot: vec!["pack1".into()], ..Default::default() });
        assert_eq!(state(&mut e, 1).unwrap().0, State::On);
        // two at once act one after the other
        (e.act(Act::Press(1)), e.act(Act::Press(1)));
        assert_eq!(state(&mut e, 1).unwrap().0, State::On);
        for (a, want) in [(Act::Press(1), State::OffNext), (Act::Remove(1), State::Removing), (Act::Press(1), State::OffNext), (Act::Remove(1), State::Removing)] {
            e.act(a);
            assert_eq!(state(&mut e, 1).unwrap().0, want);
        }
        assert!(t.0.join("mods/pack1/files/x.dat").is_file());
        // the looks list: installed again, and once however often it is asked, from the kept download
        (e.act(Act::Get(1)), e.act(Act::Get(1)));
        assert_eq!(state(&mut e, 1).unwrap().0, State::Waiting);
        assert!(queue_step(&e.sh, &mut None));
        assert_eq!(state(&mut e, 1).unwrap().0, State::On);
        assert!(!queue_step(&e.sh, &mut None) && seen.lock().unwrap().len() == n);
    }

    #[test]
    fn cancel_stops_a_running_install() {
        let t = Tmp::new("cancel");
        let (mut e, _) = installer(&t, pack());
        let during = Arc::new(AtomicU64::new(0));
        let (d, get) = (during.clone(), std::mem::replace(&mut Arc::get_mut(&mut e.sh).unwrap().get, Box::new(|_, _, _, _| http::Resp::default())));
        Arc::get_mut(&mut e.sh).unwrap().get = Box::new(move |sh, u, c, p| {
            (0..d.swap(0, Relaxed)).for_each(|_| assert!(sh.act(Act::Press(1))));
            get(sh, u, c, p)
        });
        // pressed during the download, once or twice: the old install leaves nothing, and a new entry waits its turn
        for presses in [1, 2] {
            e.act(Act::Press(1));
            during.store(presses, Relaxed);
            assert!(queue_step(&e.sh, &mut None));
            assert_eq!(state(&mut e, 1).map(|s| s.0), (presses == 2).then_some(State::Waiting));
            assert!(install::subdirs(&e.sh.mods).is_empty());
        }
        assert!(queue_step(&e.sh, &mut None) && state(&mut e, 1) == NEXT);
    }

    #[test]
    fn a_bad_download_is_fetched_again() {
        let t = Tmp::new("bad");
        let (mut e, seen) = installer(&t, pack()[..60].to_vec());
        for n in 1..=2 {
            e.act(Act::Press(1));
            queue_step(&e.sh, &mut None);
            let (s, why) = state(&mut e, 1).unwrap();
            assert!(s == State::Failed && !why.is_empty());
            assert_eq!(seen.lock().unwrap().iter().filter(|u| u.contains("download")).count(), n);
        }
    }

    /// Ice Climbers and Zelda with their other half: one slot each.
    #[test]
    fn a_pair_from_the_list_is_one_slot() {
        for (main, partner) in [(("PlPpNr.dat", "Popo"), ("PlNnNr.dat", "Nana")), (("PlZdNr.dat", "Zelda"), ("PlSkNr.dat", "Seak"))] {
            let t = Tmp::new(main.1);
            let mut e = Engine::for_test(&[]);
            let sh = Arc::get_mut(&mut e.sh).unwrap();
            (sh.mods, sh.dir) = (t.0.join("mods"), t.0.join("nuc"));
            std::fs::create_dir_all(sh.dir.join("dl")).unwrap();
            sh.get = Box::new(move |_, url, _, _| {
                let who = if url.ends_with("file=1") { main.1 } else { partner.1 };
                http::Resp { status: 200, body: install::tests::dat(&[&format!("Ply{who}5K_Share_joint")]), retry_after: 0, err: String::new() }
            });
            let files = [main, partner].iter().zip(1..).map(|(f, id)| format!(r#"{{"id":{id},"filename":"{}","file_type":"character_dat"}}"#, f.0)).collect::<Vec<_>>().join(",");
            e.add_mods(&[test_mod(1, "costume", "Pair", &files)]);
            e.act(Act::Press(1));
            assert!(queue_step(&e.sh, &mut None));
            assert_eq!(install::subdirs(&e.sh.mods).len(), 1);
            assert_eq!(state(&mut e, 1).unwrap().1, "", "both files went in");
        }
    }

    #[test]
    fn nothing_happens_online() {
        let t = Tmp::new("online");
        let (mut e, seen) = installer(&t, pack());
        t.put("mods/by-hand/files/x.dat", "x");
        rescan(&e.sh);
        let hand = e.sh.lock().mods[0].post;
        e.act(Act::Press(1));
        e.set_online(true);
        assert!(!queue_step(&e.sh, &mut None));
        for a in [Act::Press(2), Act::Press(hand), Act::Remove(hand)] {
            let id = a.id();
            e.act(a);
            assert_eq!(state(&mut e, id).unwrap().1, ONLINE);
        }
        assert_eq!((e.sh.lock().dq.it.len(), seen.lock().unwrap().len()), (1, 0));
        assert!(e.sh.lock().mods[0].on && !t.0.join("mods/enabled.txt").exists());
        // said until the player is offline
        e.act(Act::Press(2));
        e.set_online(false);
        assert!(state(&mut e, 2).is_none());
    }

    /// "Turned off M1" is over once M1 is on again.
    #[test]
    fn a_note_goes_with_the_next_act() {
        let t = Tmp::new("note");
        let (mut e, _) = installer(&t, pack());
        for m in ["m1", "m2"] {
            t.put(&format!("mods/{m}/files/x.dat"), m);
        }
        rescan(&e.sh);
        let id = |m| -(fnv32(m) as i64);
        // installed over both, then one of them turned on again, then the other
        e.act(Act::Press(1));
        queue_step(&e.sh, &mut None);
        assert_eq!(state(&mut e, 1).unwrap(), (State::OnNext, "Turned off 2 mods: not usable with this mod.".into()));
        for (m, over, note) in [("m1", 1, "Turned off Pack 1: not usable with this mod."), ("m2", id("m1"), "Turned off m1: not usable with this mod.")] {
            e.act(Act::Press(id(m)));
            assert_eq!(state(&mut e, id(m)).unwrap(), (State::OnNext, note.into()));
            assert_eq!(state(&mut e, over).unwrap(), (State::Off, String::new()));
        }
    }

    /// How many of its parts went in is a post's own, whatever is pressed on other rows.
    #[test]
    fn a_count_stays_on_its_row() {
        let t = Tmp::new("count");
        let (mut e, _) = installer(&t, crate::cosmetics_import::tests::zip(&[("mods/p/mod.json", b"{}"), ("mods/mine/mod.json", b"{}")]));
        t.put("mods/mine/files/x.dat", "by hand");
        e.act(Act::Press(1));
        queue_step(&e.sh, &mut None);
        for _ in 0..2 {
            assert_eq!(state(&mut e, 1).unwrap(), (State::OnNext, "1 of 2 installed.".into()));
            e.act(Act::Press(-(fnv32("mine") as i64)));
        }
    }

    /// On but blocked: A turns it off and on.
    #[test]
    fn a_blocked_mod_can_be_turned_off() {
        let t = Tmp::new("blocked");
        let (mut e, _) = installer(&t, pack());
        t.put("mods/m/mod.json", r#"{"requires":["gone"]}"#);
        rescan(&e.sh);
        let id = -(fnv32("m") as i64);
        assert_eq!(state(&mut e, id).unwrap(), (State::Refused, "It needs gone, not installed.".into()));
        for want in [State::Off, State::Refused, State::Off] {
            e.act(Act::Press(id));
            assert_eq!(state(&mut e, id).unwrap().0, want);
        }
        // in use, and blocked from the next launch: "A: keep on."
        e.set_loaded(Loaded { boot: vec!["m".into()], ..Default::default() });
        for _ in 0..2 {
            e.act(Act::Press(id));
            assert!(state(&mut e, id).unwrap().0 == State::OffNext && e.sh.lock().mods[0].on);
        }
    }

    #[test]
    fn start_turns_it_on_then_restarts_once() {
        let t = Tmp::new("start-mode");
        let (mut e, _) = installer(&t, pack());
        t.put("mods/m/mod.json", r#"{"kind":"mode"}"#);
        t.put("mods/n/mod.json", r#"{"kind":"mode","requires":["gone"]}"#);
        rescan(&e.sh);
        let id = |m| -(fnv32(m) as i64);
        let mut start = |m| (e.act(Act::Start(id(m))), state(&mut e, id(m)).unwrap(), e.take_start(), e.take_start());
        // a folder in its place: enabled.txt cannot be written
        std::fs::create_dir(t.0.join("mods/enabled.txt")).unwrap();
        assert_eq!(start("m"), (true, (State::OnNext, install::NO_WRITE.into()), false, false));
        std::fs::remove_dir(t.0.join("mods/enabled.txt")).unwrap();
        t.put("mods/enabled.txt", "");
        assert_eq!(start("m"), (true, NEXT.unwrap(), true, false));
        assert_eq!(start("n"), (true, (State::Refused, "It needs gone, not installed.".into()), false, false));
        // turned off again before the game restarts
        e.act(Act::Start(id("m")));
        e.act(Act::Press(id("m")));
        assert_eq!((state(&mut e, id("m")).unwrap().0, e.take_start()), (State::Off, false));
    }

    /// A queued or restored entry never swaps a folder the game reads from.
    #[test]
    fn a_mounted_folder_is_not_replaced() {
        let t = Tmp::new("mounted");
        let (mut e, _) = installer(&t, pack());
        t.put("mods/pack1/.nucleus-bundle", "post:1");
        e.set_loaded(Loaded { boot: vec!["Pack1".into()], ..Default::default() });
        e.toggle(1);
        e.set_processing(true);
        queue_step(&e.sh, &mut None);
        assert!(state(&mut e, 1).unwrap().1.contains("restart") && !t.0.join("mods/pack1/files").exists());
    }

    #[test]
    fn the_257th_mod_is_refused() {
        let t = Tmp::new("many");
        let (mut e, seen) = installer(&t, pack());
        (0..256).for_each(|n| std::fs::create_dir_all(t.0.join(format!("mods/m{n}"))).unwrap());
        e.act(Act::Press(1));
        queue_step(&e.sh, &mut None);
        let (s, why) = state(&mut e, 1).unwrap();
        assert!(s == State::Failed && why.contains("256 mods. Remove") && !seen.lock().unwrap().iter().any(|u| u.contains("download")));
        // one that is being removed is still there until the next launch
        installed::mark_removed(&e.sh.mods, &["m1".into()]).unwrap();
        assert!(install::room(&e.sh.mods).unwrap_err().contains("Restart"));
    }

    #[test]
    fn the_installed_tab() {
        let t = Tmp::new("tab");
        let (mut e, _) = installer(&t, pack());
        t.put("mods/a/mod.json", r#"{"name":"Slow Waltz","nucleus":{"id":70,"author":"Bo"}}"#);
        t.put("mods/b/.nucleus-bundle", "post:2");
        rescan(&e.sh);
        let mut titles = |text: &str| {
            assert!(e.try_search(&Query { tab: Some(catalog::TAB_INSTALLED), text: text.into(), ..Default::default() }));
            e.built();
            e.view().unwrap().all.iter().map(|r| (r.id, r.title.clone())).collect::<Vec<_>>()
        };
        // what the site knows has the site's name; what is gone from it keeps its own
        assert_eq!(titles(""), [(2, "Pack 2".to_string()), (70, "Slow Waltz".to_string())]);
        assert_eq!(titles("wal"), [(70, "Slow Waltz".to_string())]);
        // a percent is no new list
        let v = e.view_now();
        e.act(Act::Press(1));
        e.built();
        let w = e.view_now();
        assert!(Arc::ptr_eq(&v.all, &w.all) && !Arc::ptr_eq(&v.states, &w.states));
    }

    /// The game thread is never the last to let go of a list.
    #[test]
    fn old_lists_are_freed_by_the_worker() {
        let mut e = Engine::for_test(&[test_mod(1, "costume", "Red Fox", FOX)]);
        let v = e.view().unwrap();
        let old = Arc::downgrade(&v.all);
        assert!(e.try_search(&Query { text: "zzz".into(), ..Default::default() }) && e.built());
        e.built();
        drop(v);
        assert!(old.upgrade().is_some());
        e.built();
        assert!(old.upgrade().is_none());
    }

    /// The view thread wakes for a new question instead of finishing its nap.
    #[test]
    fn a_new_question_is_answered_promptly() {
        let mut e = Engine::for_test(&[test_mod(1, "costume", "Red Fox", FOX)]);
        let sh = e.sh.clone();
        let t = std::thread::spawn(move || view_thread(sh));
        let mut waits = Vec::new();
        for i in 0..9 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            let q = Query { text: format!("red{}", " ".repeat(i)), ..Default::default() };
            let t0 = std::time::Instant::now();
            while !e.try_search(&q) {}
            while e.view().is_none_or(|v| v.query != q) {
                std::thread::yield_now();
                assert!(t0.elapsed().as_secs() < 10);
            }
            waits.push(t0.elapsed().as_millis());
        }
        waits.sort();
        assert!(waits[4] < 15, "{waits:?} ms");
        let sh = e.sh.clone();
        drop(e);
        t.join().unwrap();
        assert!(sh.quit.load(Relaxed));
    }

    /// Before the first list is built from a loaded cache, the view does not claim an empty catalogue.
    #[test]
    fn an_unbuilt_list_is_not_loaded() {
        let mut e = Engine::for_test(&[]);
        e.sh.lock().cat.apply(&crate::cosmetics_import::Json::parse(&test_mod(1, "costume", "Red Fox", FOX)).unwrap());
        e.resend();
        assert!(!e.view().unwrap().loaded);
        e.built();
        assert!(e.view().unwrap().loaded);
    }
}
