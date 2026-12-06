//! The ladder in the game (docs/rust-port/notes/ladder-client.md, parts 2 and 4): one background thread owns every
//! ladder network call: the sign-in (ladder_auth.rs), token refresh, `GET /ladder/api/me`, joining and leaving the
//! queue, and the status polls. The game thread never waits on it: it sends a [`Cmd`] over a channel and reads the
//! last [`View`] with `try_lock` (a busy lock skips that frame's read).
//!
//! Polls: every [`POLL_QUEUED`] while queued, every [`POLL_MATCHED`] while matched, none while idle, signed out or in
//! a match ([`Cmd::InMatch`]); the account is looked up once at start and after a sign-in.
//!
//! On a pairing the view carries a [`Connect`] once per set: the game thread takes it in the menus and picks Slippi
//! Direct with the opponent's code (browser.rs `ladder_connect`), as if the player had typed it.
//!
//! The player's Slippi connect code is linked on the site automatically on the first Queue when the account has none
//! (the `connectCode` field of the Slippi login file the game already plays with; no other field is read).
//!
//! Games reach the site by the direct report (part 3; site `ladder/upload.rs`): at the first sign-in the thread makes
//! this install's Ed25519 key (ladder_auth.rs `InstallKey`) and registers its public half; after each game of a ladder
//! set the game thread hands over the finished .slp ([`game_over`]) and the thread uploads it, signed over the file's
//! SHA-256, the set, the game number, the time, a nonce, the opponent as Slippi's matchmaking showed them, and how the
//! game ended. Sign out revokes the key on the site and deletes it.
use crate::ladder_api::{self, Base};
use crate::ladder_auth::{self as auth, Account, Oidc, TokenErr};
use melee_net::slippi_mm::Json;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub const POLL_QUEUED: Duration = Duration::from_secs(3);
pub const POLL_MATCHED: Duration = Duration::from_secs(5);
/// With nothing to poll the thread still wakes this often (token upkeep).
const IDLE_WAKE: Duration = Duration::from_secs(60);

fn log(m: &str) {
    eprintln!("ladder: {m}");
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    SignIn,
    SignOut,
    Join,
    Leave,
    /// A match is on (true) or over (false): no polls while it is on.
    InMatch(bool),
    /// Offer the current set's connect again (the Queue row while matched: `Connect`).
    Connect,
    /// A ladder game ended: upload what [`game_over`] queued.
    Upload,
}

/// A finished ladder game waiting for its upload.
struct Job {
    set_id: i64,
    slp: Vec<u8>,
    opp_uid: String,
    opp_code: String,
    /// `game`, `left` (the opponent disconnected) or `desync`
    end: &'static str,
    tries: u32,
}

/// A host static off the rollback image (SysStatic): the game thread pushes, the ladder thread drains.
static JOBS: melee_engine::arena::SysStatic<Vec<Job>> = melee_engine::arena::SysStatic::new(Vec::new);
/// The set the game connected for (0: none): its games are uploaded.
static IN_SET: AtomicI64 = AtomicI64::new(0);

/// A ladder set's game is being played (slp_export keeps the finished match for the upload).
pub fn in_set() -> bool {
    IN_SET.load(Ordering::Relaxed) != 0
}

/// The game thread, when a Slippi online game ends (play_net.rs): `end` is `game`, `left` or `desync`, `remote_port`
/// the opponent's port (0-based). Takes the match slp_export kept and queues the upload; no network here.
pub fn game_over(end: &'static str, remote_port: usize) {
    let _s = melee_engine::arena::SysScope::enter();
    let set_id = IN_SET.load(Ordering::Relaxed);
    if set_id == 0 {
        return;
    }
    let Some(slp) = crate::slp_export::take_ladder_match() else {
        log("a ladder game ended with no recording: not uploaded");
        return;
    };
    // the opponent as matchmaking gave them (MELEE_SLIPPI_IDS: port order, `name\x1Fcode\x1Fuid`)
    let ids = std::env::var("MELEE_SLIPPI_IDS").or_else(|_| std::env::var("MELEE_SLIPPI_MM_IDS")).unwrap_or_default();
    let opp = ids.split('\t').nth(remote_port).unwrap_or("");
    let mut f = opp.split('\u{1F}');
    let (_, opp_code, opp_uid) = (f.next(), f.next().unwrap_or("").to_string(), f.next().unwrap_or("").to_string());
    JOBS.with(|j| j.push(Job { set_id, slp, opp_uid, opp_code, end, tries: 0 }));
    send(Cmd::Upload);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Acct {
    /// No issuer / client id configured in this build.
    NotSetUp,
    SignedOut,
    SigningIn,
    SignedIn { name: String, code: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ruleset {
    pub best_of: u8,
    pub stocks: u8,
    pub timer_secs: u32,
    pub legal_stages: Vec<u16>,
}

impl Ruleset {
    /// What Slippi Direct plays: 4 stocks, 8 minutes (the online ruleset). Anything else cannot be set up by us.
    pub fn direct_can_play(&self) -> bool {
        self.stocks == 4 && self.timer_secs == 480 && !self.legal_stages.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Matched {
    pub set_id: i64,
    pub opponent: String,
    pub opponent_code: String,
    pub best_of: u8,
    /// `[me, opponent]`
    pub wins: [i64; 2],
    pub ruleset: Option<Ruleset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Queue {
    Idle,
    Queued { joined_at: i64 },
    Matched(Matched),
    Cooldown { until: i64 },
}

/// A pairing to connect to: Slippi Direct with `code`, the stage pick limited to `stages`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connect {
    pub set_id: i64,
    pub code: String,
    pub stages: Vec<u16>,
}

/// What the game shows. Labels only (the on-screen words are listed in the design note).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub acct: Acct,
    pub queue: Queue,
    /// The last refusal or failure, as a label (`Members only`, `No code`, `In set`, `Cooldown`, `Ruleset`,
    /// `Offline`, `Error`); cleared by the next success.
    pub error: Option<&'static str>,
    pub connect: Option<Connect>,
}

impl Default for View {
    fn default() -> Self {
        View { acct: Acct::SignedOut, queue: Queue::Idle, error: None, connect: None }
    }
}

/// `{"state": ...}` of `GET /ladder/api/queue` (and `me.queue`).
pub fn parse_queue(j: &Json) -> Option<Queue> {
    let i = |k: &str| j.get(k).and_then(Json::num).map(|n| n as i64);
    Some(match j.get("state")?.str()? {
        "idle" => Queue::Idle,
        "queued" => Queue::Queued { joined_at: i("joined_at").unwrap_or(0) },
        "cooldown" => Queue::Cooldown { until: i("until").unwrap_or(0) },
        "matched" => {
            let wins = match j.get("wins") {
                Some(Json::Arr(a)) if a.len() == 2 => [a[0].num().unwrap_or(0.0) as i64, a[1].num().unwrap_or(0.0) as i64],
                _ => [0, 0],
            };
            let ruleset = j.get("ruleset").map(|r| Ruleset {
                best_of: r.get("best_of").and_then(Json::num).unwrap_or(3.0) as u8,
                stocks: r.get("stocks").and_then(Json::num).unwrap_or(0.0) as u8,
                timer_secs: r.get("timer_secs").and_then(Json::num).unwrap_or(0.0) as u32,
                legal_stages: match r.get("legal_stages") {
                    Some(Json::Arr(a)) => a.iter().filter_map(Json::num).filter(|n| (0.0..=255.0).contains(n)).map(|n| n as u16).collect(),
                    _ => Vec::new(),
                },
            });
            let s = |k: &str| j.get(k).and_then(Json::str).map(|s| ladder_api::clean(s, 24)).unwrap_or_default();
            Queue::Matched(Matched {
                set_id: i("set_id")?,
                opponent: s("opponent"),
                opponent_code: j.get("opponent_code").and_then(Json::str).filter(|c| code_ok(c))?.to_string(),
                best_of: j.get("best_of").and_then(Json::num).unwrap_or(3.0) as u8,
                wins,
                ruleset,
            })
        }
        _ => return None,
    })
}

/// A Slippi connect code as the online code screen takes it: 2-4 letters / digits... `TAG#123`, at most 8 characters.
pub fn code_ok(c: &str) -> bool {
    let Some((tag, num)) = c.split_once('#') else { return false };
    c.len() <= melee_modes::tu::slippi_online::CODE_MAX && (1..=4).contains(&tag.len()) && tag.bytes().all(|b| b.is_ascii_alphanumeric()) && !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit())
}

/// The label of a refusal `code` from the site.
fn refusal_label(code: Option<&str>) -> &'static str {
    match code {
        Some("not_member") => "Members only",
        Some("no_code") | Some("bad_code") => "No code",
        Some("in_set") => "In set",
        Some("cooldown") => "Cooldown",
        Some("code_in_use") => "Code in use",
        _ => "Error",
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The handle the game holds

struct Handle {
    tx: Mutex<Sender<Cmd>>,
    view: Arc<Mutex<View>>,
    cancel: Arc<AtomicBool>,
}

static HANDLE: OnceLock<Handle> = OnceLock::new();

/// Start the thread (first call); later calls do nothing. Cheap: no network on the caller's thread.
pub fn start() {
    HANDLE.get_or_init(|| {
        let (tx, rx) = channel();
        let view = Arc::new(Mutex::new(View::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (v, c) = (view.clone(), cancel.clone());
        let _ = std::thread::Builder::new().name("ladder".into()).spawn(move || Worker::new(v, c).run(rx));
        Handle { tx: Mutex::new(tx), view, cancel }
    });
}

/// Send a command (never blocks the caller beyond the channel's lock).
pub fn send(c: Cmd) {
    start();
    let h = HANDLE.get().unwrap();
    if c == Cmd::SignOut {
        h.cancel.store(true, Ordering::SeqCst);
    }
    if let Ok(tx) = h.tx.try_lock() {
        let _ = tx.send(c);
    }
}

/// The last view, if the lock is free this instant (the game thread never waits).
pub fn view_now() -> Option<View> {
    HANDLE.get()?.view.try_lock().ok().map(|v| v.clone())
}

/// A pairing to connect to, once per set.
pub fn take_connect() -> Option<Connect> {
    let c = HANDLE.get()?.view.try_lock().ok()?.connect.take()?;
    IN_SET.store(c.set_id, Ordering::Relaxed);
    Some(c)
}

// ---------------------------------------------------------------------------------------------------------------
// The worker

struct Worker {
    view: Arc<Mutex<View>>,
    cancel: Arc<AtomicBool>,
    oidc: Option<Oidc>,
    acc: Option<Account>,
    base: Base,
    in_match: bool,
    /// Sets already offered for a connect.
    offered: Vec<i64>,
    /// Games uploaded per set (the next one's signed game number).
    uploaded: std::collections::HashMap<i64, i64>,
}

impl Worker {
    fn new(view: Arc<Mutex<View>>, cancel: Arc<AtomicBool>) -> Worker {
        Worker { view, cancel, oidc: None, acc: None, base: ladder_api::base(), in_match: false, offered: Vec::new(), uploaded: Default::default() }
    }

    fn set(&self, f: impl FnOnce(&mut View)) {
        let mut v = self.view.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut v);
    }

    fn get(&self) -> View {
        self.view.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn run(mut self, rx: std::sync::mpsc::Receiver<Cmd>) {
        match Oidc::configured() {
            Ok(o) => self.oidc = Some(o),
            Err(e) => {
                log(&format!("off: {e}"));
                self.set(|v| v.acct = Acct::NotSetUp);
            }
        }
        if self.oidc.is_some() {
            self.acc = auth::load();
            if self.acc.is_some() {
                log("a stored sign-in was found");
                self.fetch_me();
            }
        }
        loop {
            let wait = match (self.in_match, &self.get().queue) {
                (true, _) => IDLE_WAKE,
                (false, Queue::Queued { .. }) => POLL_QUEUED,
                (false, Queue::Matched(_)) => POLL_MATCHED,
                _ => IDLE_WAKE,
            };
            match rx.recv_timeout(wait) {
                Ok(c) => self.handle(c),
                Err(RecvTimeoutError::Timeout) => self.tick(),
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn signed_in(&self) -> bool {
        matches!(self.get().acct, Acct::SignedIn { .. })
    }

    fn handle(&mut self, c: Cmd) {
        log(&format!("{c:?}"));
        match c {
            Cmd::SignIn => self.sign_in(),
            Cmd::SignOut => {
                if self.signed_in() && matches!(self.get().queue, Queue::Queued { .. }) {
                    let _ = self.api("DELETE", "/ladder/api/queue", None);
                }
                // the install key goes with the sign-in: revoked on the site, then deleted here
                if let Some(id) = auth::load_key().and_then(|k| k.id) {
                    match self.api("DELETE", &format!("/ladder/api/keys/{id}"), None) {
                        Ok((204 | 404, _)) => log("the install key is revoked"),
                        Ok((s, _)) => log(&format!("revoking the install key: HTTP {s}")),
                        Err(e) => log(&format!("revoking the install key: {e}")),
                    }
                }
                auth::forget_key();
                IN_SET.store(0, Ordering::Relaxed);
                auth::forget();
                self.acc = None;
                self.cancel.store(false, Ordering::SeqCst);
                let acct = if self.oidc.is_some() { Acct::SignedOut } else { Acct::NotSetUp };
                self.set(|v| *v = View { acct, ..View::default() });
            }
            Cmd::Join => self.join(),
            Cmd::Leave => {
                match self.api("DELETE", "/ladder/api/queue", None) {
                    Ok((204, _)) => self.set(|v| v.error = None),
                    Ok((s, j)) => self.refused(s, j.as_ref()),
                    Err(e) => self.offline(&e),
                }
                self.poll();
            }
            Cmd::InMatch(on) => self.in_match = on,
            Cmd::Upload => self.upload_all(),
            Cmd::Connect => {
                if let Queue::Matched(m) = self.get().queue {
                    self.offered.retain(|&s| s != m.set_id);
                    self.apply(Queue::Matched(m));
                }
            }
        }
    }

    /// The timed wake: a poll when queued or matched (never in a match).
    fn tick(&mut self) {
        if !self.in_match && JOBS.with(|j| !j.is_empty()) {
            self.upload_all();
        }
        if !self.in_match && self.signed_in() && matches!(self.get().queue, Queue::Queued { .. } | Queue::Matched(_)) {
            self.poll();
        }
    }

    fn sign_in(&mut self) {
        let Some(oidc) = self.oidc.clone() else {
            self.set(|v| v.error = Some("Offline"));
            return;
        };
        self.cancel.store(false, Ordering::SeqCst);
        self.set(|v| {
            v.acct = Acct::SigningIn;
            v.error = None;
        });
        let r = (|| {
            let p = auth::begin(&oidc)?;
            auth::open_browser(&p.url)?;
            log("the browser is open for the sign-in");
            if let Ok(f) = std::env::var("MELEE_LADDER_AUTH_URL_FILE") {
                // tests: the fake browser reads the authorize URL from here (never set in a player's run)
                let _ = std::fs::write(f, &p.url);
            }
            let cancel = self.cancel.clone();
            let code = p.wait(auth::SIGN_IN_WITHIN, &move || cancel.load(Ordering::SeqCst))?;
            p.finish(&oidc, &code)
        })();
        match r {
            Ok(acc) => {
                if let Err(e) = auth::save(&acc) {
                    log(&format!("the sign-in is not kept: {e}"));
                }
                self.acc = Some(acc);
                log("signed in");
                self.fetch_me();
                self.install_key();
            }
            Err(e) => {
                log(&format!("sign-in: {e}"));
                self.set(|v| {
                    v.acct = Acct::SignedOut;
                    v.error = Some("Error");
                });
            }
        }
    }

    /// The bearer token, refreshed when due. `None`: signed out (the view says so).
    fn token(&mut self) -> Option<String> {
        let oidc = self.oidc.clone()?;
        let acc = self.acc.clone()?;
        if acc.needs_refresh(auth::now_unix()) {
            match auth::refresh(&oidc, &acc) {
                Ok(n) => {
                    let _ = auth::save(&n);
                    self.acc = Some(n);
                }
                Err(TokenErr::Revoked) => {
                    log("the stored sign-in was revoked: signed out");
                    auth::forget();
                    self.acc = None;
                    self.set(|v| *v = View::default());
                    return None;
                }
                Err(TokenErr::Failed(e)) => {
                    log(&format!("refresh: {e}"));
                    self.set(|v| v.error = Some("Offline"));
                    // an unexpired token may still work
                    if acc.expires_at <= auth::now_unix() {
                        return None;
                    }
                }
            }
        }
        self.acc.as_ref()?.bearer().map(str::to_string)
    }

    /// One API call with the token; a 401 refreshes once and tries again.
    fn api(&mut self, method: &str, path: &str, body: Option<&str>) -> Result<(u16, Option<Json>), String> {
        let t = self.token().ok_or("signed out")?;
        let r = ladder_api::call(&self.base, method, path, &t, body)?;
        if r.0 != 401 {
            return Ok(r);
        }
        if let Some(a) = self.acc.as_mut() {
            a.expires_at = 0;
        }
        let t = self.token().ok_or("signed out")?;
        ladder_api::call(&self.base, method, path, &t, body)
    }

    fn offline(&self, e: &str) {
        log(&format!("network: {e}"));
        self.set(|v| v.error = Some("Offline"));
    }

    fn refused(&self, status: u16, j: Option<&Json>) {
        let code = j.and_then(|j| j.get("code")).and_then(Json::str);
        log(&format!("refused: HTTP {status} {}", code.unwrap_or("-")));
        let label = refusal_label(code);
        self.set(|v| v.error = Some(label));
        if status == 401 {
            self.set(|v| v.acct = Acct::SignedOut);
        }
    }

    fn fetch_me(&mut self) {
        match self.api("GET", "/ladder/api/me", None) {
            Ok((200, Some(j))) if j.get("account_id").and_then(Json::num).is_some() => {
                let name = j.get("name").and_then(Json::str).map(|s| ladder_api::clean(s, 24)).unwrap_or_default();
                let code = j.get("code").and_then(Json::str).map(str::to_string);
                let q = j.get("queue").and_then(parse_queue).unwrap_or(Queue::Idle);
                log(&format!("signed in as account {}", j.get("account_id").and_then(Json::num).unwrap_or(0.0)));
                self.set(|v| {
                    v.acct = Acct::SignedIn { name, code };
                    v.error = None;
                });
                self.apply(q);
            }
            Ok((200, _)) | Ok((401, _)) => {
                log("the site does not know this sign-in");
                self.set(|v| {
                    v.acct = Acct::SignedOut;
                    v.error = Some("Error");
                });
            }
            Ok((s, j)) => self.refused(s, j.as_ref()),
            Err(e) => {
                self.offline(&e);
                // the stored account is still ours: show it signed in, the next call tries again
                if self.acc.is_some() {
                    self.set(|v| v.acct = Acct::SignedIn { name: String::new(), code: None });
                }
            }
        }
    }

    /// This install's key, registered with the account (made and registered on first use).
    fn install_key(&mut self) -> Option<auth::InstallKey> {
        let mut k = match auth::load_key() {
            Some(k) => k,
            None => auth::InstallKey::generate().map_err(|e| log(&format!("install key: {e}"))).ok()?,
        };
        if k.id.is_none() {
            let body = format!("{{\"public_key\":\"{}\",\"label\":\"melee-rs\"}}", k.public_hex());
            match self.api("POST", "/ladder/api/keys", Some(&body)) {
                Ok((200, Some(j))) => k.id = j.get("id").and_then(Json::num).map(|n| n as i64),
                Ok((s, j)) => {
                    log(&format!("registering the install key: HTTP {s} {}", j.as_ref().and_then(|j| j.get("code")).and_then(Json::str).unwrap_or("-")));
                    return None;
                }
                Err(e) => {
                    log(&format!("registering the install key: {e}"));
                    return None;
                }
            }
            if let Err(e) = auth::save_key(&k) {
                log(&format!("the install key is not kept: {e}"));
            }
            log("the install key is registered");
        }
        Some(k)
    }

    /// Upload every queued game (never during a match: they wait for the menus).
    fn upload_all(&mut self) {
        if self.in_match {
            return;
        }
        let jobs: Vec<Job> = JOBS.with(std::mem::take);
        let mut again = Vec::new();
        for mut job in jobs {
            match self.upload(&job) {
                Ok(()) => {}
                Err(retry) if retry && job.tries < 5 => {
                    job.tries += 1;
                    again.push(job);
                }
                Err(_) => log(&format!("set {}: a game is not uploaded", job.set_id)),
            }
        }
        JOBS.with(|j| j.extend(again));
    }

    /// One signed upload. `Err(true)`: try again later (offline); `Err(false)`: refused.
    fn upload(&mut self, job: &Job) -> Result<(), bool> {
        let key = self.install_key().ok_or(true)?;
        let key_id = key.id.ok_or(true)?;
        let game_no = self.uploaded.get(&job.set_id).copied().unwrap_or(0) + 1;
        let sha = auth::hex(ring::digest::digest(&ring::digest::SHA256, &job.slp).as_ref());
        let time = auth::now_unix();
        let nonce = auth::nonce().map_err(|_| true)?;
        let msg = auth::upload_message(&sha, job.set_id, game_no, time, &nonce, &job.opp_uid, &job.opp_code, job.end);
        let headers = [
            ("X-Ladder-Key", key_id.to_string()),
            ("X-Ladder-Set", job.set_id.to_string()),
            ("X-Ladder-Game", game_no.to_string()),
            ("X-Ladder-Time", time.to_string()),
            ("X-Ladder-Nonce", nonce),
            ("X-Ladder-Opponent-Uid", job.opp_uid.clone()),
            ("X-Ladder-Opponent-Code", job.opp_code.clone()),
            ("X-Ladder-End", job.end.to_string()),
            ("X-Ladder-Signature", key.sign_hex(msg.as_bytes())),
        ];
        let t = self.token().ok_or(true)?;
        let r = ladder_api::call_raw(&self.base, "POST", "/ladder/api/games", &t, "application/octet-stream", &headers, &job.slp);
        match r {
            Ok((200, j)) => {
                self.uploaded.insert(job.set_id, game_no);
                let get = |k: &str| j.as_ref().and_then(|j| j.get(k)).map(|v| format!("{v:?}")).unwrap_or_default();
                log(&format!("set {}: game {game_no} ({}) uploaded: state {} held {}", job.set_id, job.end, get("state"), get("held")));
                Ok(())
            }
            Ok((s, j)) => {
                let code = j.as_ref().and_then(|j| j.get("code")).and_then(Json::str).unwrap_or("-").to_string();
                log(&format!("set {}: game {game_no} upload refused: HTTP {s} {code}", job.set_id));
                if code == "unknown_key" || code == "revoked_key" {
                    // the site no longer knows this key: a new one next time
                    auth::forget_key();
                    return Err(true);
                }
                Err(s == 401 && code == "-")
            }
            Err(e) => {
                log(&format!("set {}: upload: {e}", job.set_id));
                Err(true)
            }
        }
    }

    /// The player's Slippi connect code, from the login file the game plays Slippi with (only `connectCode` is read),
    /// or the tests' `MELEE_SLIPPI_TEST_CODE`.
    fn slippi_code() -> Option<String> {
        let from_file = std::env::var("YOUGAME_SLIPPI_USER_JSON").ok().filter(|p| !p.is_empty()).and_then(|p| {
            let t = melee_core::inlimits::read_json_file(&p).ok()?;
            Json::parse(&t)?.get("connectCode")?.str().map(str::to_string)
        });
        from_file.or_else(|| std::env::var("MELEE_SLIPPI_TEST_CODE").ok()).filter(|c| code_ok(c))
    }

    fn join(&mut self) {
        if !self.signed_in() {
            self.set(|v| v.error = Some("Error"));
            return;
        }
        if let Acct::SignedIn { code: None, .. } = self.get().acct {
            if let Some(c) = Self::slippi_code() {
                let body = format!("{{\"code\":{}}}", melee_net::slippi_mm::quote(&c));
                match self.api("POST", "/ladder/api/link", Some(&body)) {
                    Ok((204, _)) => {
                        log("the Slippi connect code is linked");
                        self.set(|v| {
                            if let Acct::SignedIn { code, .. } = &mut v.acct {
                                *code = Some(c.clone());
                            }
                        });
                    }
                    Ok((s, j)) => return self.refused(s, j.as_ref()),
                    Err(e) => return self.offline(&e),
                }
            }
        }
        match self.api("POST", "/ladder/api/queue", None) {
            Ok((204, _)) => {
                log("queued");
                self.set(|v| v.error = None);
                self.poll();
            }
            Ok((s, j)) => self.refused(s, j.as_ref()),
            Err(e) => self.offline(&e),
        }
    }

    fn poll(&mut self) {
        match self.api("GET", "/ladder/api/queue", None) {
            Ok((200, Some(j))) => match parse_queue(&j) {
                Some(q) => self.apply(q),
                None => log("the queue answer is not understood"),
            },
            Ok((s, j)) => self.refused(s, j.as_ref()),
            Err(e) => self.offline(&e),
        }
    }

    /// A new queue state; a set seen for the first time is offered for the connect.
    fn apply(&mut self, q: Queue) {
        let before = self.get().queue;
        if before != q {
            match &q {
                Queue::Matched(m) => log(&format!("matched: set {} vs {} {} ({}-{})", m.set_id, m.opponent, m.opponent_code, m.wins[0], m.wins[1])),
                q => log(&format!("queue: {q:?}")),
            }
        }
        let mut connect = None;
        let mut error = None;
        if let Queue::Matched(m) = &q {
            if !self.offered.contains(&m.set_id) {
                self.offered.push(m.set_id);
                match &m.ruleset {
                    Some(r) if !r.direct_can_play() => {
                        log(&format!("set {}: the site's ruleset ({} stocks, {} s) is not Slippi Direct's: no auto-connect", m.set_id, r.stocks, r.timer_secs));
                        error = Some("Ruleset");
                    }
                    r => {
                        let stages = r.as_ref().map_or_else(|| melee_modes::tu::slippi_css::ONLINE_STAGES.to_vec(), |r| r.legal_stages.clone());
                        connect = Some(Connect { set_id: m.set_id, code: m.opponent_code.clone(), stages });
                    }
                }
            }
        }
        self.set(|v| {
            v.queue = q;
            if connect.is_some() {
                v.connect = connect;
            }
            if error.is_some() {
                v.error = error;
            }
        });
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The game thread's side: the LADDER rows, the strip, the match flag (retail_flow.rs, once per tick)

thread_local! {
    /// The last view this thread read (the rows' actions decide from it when the lock is busy).
    static LAST: std::cell::RefCell<(View, bool)> = std::cell::RefCell::new((View { acct: Acct::NotSetUp, ..View::default() }, false));
}

/// Once per tick on the game thread. `in_match`: a fight is on (only the match flag is sent then: no reads, no text).
pub fn ui_tick(o: &mut crate::settings_overlay::Overlay, in_match: bool) {
    // `LAST` and the view's strings live on the system heap, never in the game arena a load rewinds
    let _s = melee_engine::arena::SysScope::enter();
    use crate::settings_overlay::{LADDER_ACCOUNT, LADDER_QUEUE};
    start();
    let was = LAST.with(|l| l.borrow().1);
    if was != in_match {
        LAST.with(|l| l.borrow_mut().1 = in_match);
        send(Cmd::InMatch(in_match));
    }
    if in_match {
        o.ticker = None;
        return;
    }
    let Some(v) = view_now() else { return };
    let prev_matched = LAST.with(|l| matches!(l.borrow().0.queue, Queue::Matched(_)));
    if prev_matched && !matches!(v.queue, Queue::Matched(_)) {
        // the set is over: the stage pick is the online set's again, and games are no longer uploaded
        melee_modes::tu::slippi_css::set_ladder_stages(&[]);
        IN_SET.store(0, Ordering::Relaxed);
    }
    let text = status_text(&v, auth::now_unix());
    o.set_label(LADDER_ACCOUNT, match v.acct {
        Acct::SignedIn { .. } | Acct::SigningIn => "Sign out",
        _ => "Sign in",
    });
    o.set_help(LADDER_ACCOUNT, &match &v.acct {
        Acct::SignedIn { name, code } => format!("{name} {}", code.as_deref().unwrap_or("")).trim().to_string(),
        _ => String::new(),
    });
    o.set_label(LADDER_QUEUE, match v.queue {
        Queue::Queued { .. } => "Leave queue",
        Queue::Matched(_) => "Connect",
        _ => "Queue",
    });
    o.set_help(LADDER_QUEUE, &text);
    o.ticker = match (&v.acct, &v.queue) {
        (Acct::SignedIn { .. }, Queue::Queued { .. } | Queue::Matched(_)) => Some(text),
        _ => None,
    };
    LAST.with(|l| l.borrow_mut().0 = v);
}

/// The LADDER page's account row: sign in, or sign out (also cancels a sign-in waiting for the browser).
pub fn account_action() {
    let _s = melee_engine::arena::SysScope::enter();
    match LAST.with(|l| l.borrow().0.acct.clone()) {
        Acct::SignedIn { .. } | Acct::SigningIn => send(Cmd::SignOut),
        _ => send(Cmd::SignIn),
    }
}

/// The LADDER page's queue row: join, leave, or (matched) connect again.
pub fn queue_action() {
    let _s = melee_engine::arena::SysScope::enter();
    match LAST.with(|l| l.borrow().0.queue.clone()) {
        Queue::Queued { .. } => send(Cmd::Leave),
        Queue::Matched(_) => send(Cmd::Connect),
        _ => send(Cmd::Join),
    }
}

/// The status as shown: a label and numbers (`Searching 0:42`, `Matched`, `Cooldown 12:00`).
pub fn status_text(v: &View, now: i64) -> String {
    let mmss = |s: i64| format!("{}:{:02}", s.max(0) / 60, s.max(0) % 60);
    let base = match (&v.acct, &v.queue) {
        (Acct::NotSetUp, _) => "Offline".to_string(),
        (Acct::SignedOut, _) => "Signed out".to_string(),
        (Acct::SigningIn, _) => "Signing in".to_string(),
        (_, Queue::Idle) => "Idle".to_string(),
        (_, Queue::Queued { joined_at }) => format!("Searching {}", mmss(now - joined_at)),
        (_, Queue::Matched(m)) => format!("{} {} {}-{}", m.opponent, m.opponent_code, m.wins[0], m.wins[1]),
        (_, Queue::Cooldown { until }) => format!("Cooldown {}", mmss(until - now)),
    };
    match v.error {
        Some(e) => format!("{base}  {e}"),
        None => base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_answers() {
        let j = Json::parse(r#"{"state":"matched","set_id":7,"opponent":"Zest","opponent_code":"ZEST#2","best_of":3,"wins":[1,0],"opponent_main":null,"ruleset":{"best_of":3,"stocks":4,"timer_secs":480,"legal_stages":[2,3,8,28,31,32]}}"#).unwrap();
        let Some(Queue::Matched(m)) = parse_queue(&j) else { panic!() };
        assert_eq!((m.set_id, m.opponent_code.as_str(), m.wins), (7, "ZEST#2", [1, 0]));
        assert!(m.ruleset.as_ref().unwrap().direct_can_play());
        assert_eq!(parse_queue(&Json::parse(r#"{"state":"queued","joined_at":100,"window":50}"#).unwrap()), Some(Queue::Queued { joined_at: 100 }));
        assert_eq!(parse_queue(&Json::parse(r#"{"state":"idle"}"#).unwrap()), Some(Queue::Idle));
        // an opponent code the code screen could not take is refused
        assert_eq!(parse_queue(&Json::parse(r#"{"state":"matched","set_id":1,"opponent_code":"TOOLONGTAG#1"}"#).unwrap()), None);
        let r = Ruleset { best_of: 3, stocks: 3, timer_secs: 480, legal_stages: vec![31] };
        assert!(!r.direct_can_play());
    }

    #[test]
    fn codes_and_status() {
        assert!(code_ok("ZEST#2") && code_ok("AB#1234") && !code_ok("ZEST2") && !code_ok("ABCDE#1") && !code_ok("AB#") && !code_ok("A B#1"));
        let mut v = View { acct: Acct::SignedIn { name: "Maple".into(), code: None }, queue: Queue::Queued { joined_at: 100 }, error: None, connect: None };
        assert_eq!(status_text(&v, 142), "Searching 0:42");
        v.queue = Queue::Matched(Matched { set_id: 1, opponent: "Zest".into(), opponent_code: "ZEST#2".into(), best_of: 3, wins: [1, 0], ruleset: None });
        assert_eq!(status_text(&v, 0), "Zest ZEST#2 1-0");
        v.error = Some("Offline");
        assert_eq!(status_text(&v, 0), "Zest ZEST#2 1-0  Offline");
        assert_eq!(refusal_label(Some("not_member")), "Members only");
    }
}
