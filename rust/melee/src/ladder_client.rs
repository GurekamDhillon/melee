//! The ladder in the game (docs/rust-port/notes/ladder-client.md, parts 2 and 4): one background thread owns every
//! ladder network call: the sign-in (ladder_auth.rs), token refresh, `GET /ladder/api/me`, joining and leaving the
//! queue, and the status polls. The game thread never waits on it: it sends a [`Cmd`] over a channel and reads the
//! last [`View`] with `try_lock` (a busy lock skips that frame's read).
//!
//! Polls: every [`POLL_QUEUED`] while queued or waiting, every [`POLL_MATCHED`] while matched, every [`POLL_IDLE`] while
//! signed in and idle (a bracket set can become ready at any time), none while signed out or in an online fight
//! ([`Cmd::InMatch`]); the account is looked up once at start and after a sign-in. An offline fight (training, a CPU)
//! is polled as the menus are: the queue goes on while the player practises, from this thread only.
//!
//! The ready check (site `ladder/queue.rs`): a pairing waits until both clients are seen, up to the site's
//! `ready_secs` (3 minutes). A poll is the presence; while the player is still in another online game (connected on
//! another mode's select: [`Cmd::Busy`]) the poll says `busy=1` and does not count. The site answers `waiting` (with
//! who was seen) meanwhile, and drops the pairing at the deadline, both players back in the queue.
//!
//! Bracket sets (site `ladder/bracket.rs`): a signed-in player's ready bracket set comes back as `matched` with an
//! `event`, and is connected and uploaded exactly like a ladder set (its id is the site's set row; its ruleset is the
//! event's, so an event Slippi Direct cannot play shows `Ruleset`). The site refuses the ladder queue meanwhile.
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
/// Signed in and idle: often enough to notice a bracket set becoming ready.
pub const POLL_IDLE: Duration = Duration::from_secs(20);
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
    /// An online fight is on (true) or over (false): no polls while it is on.
    InMatch(bool),
    /// The player is in another online game (connected on another mode's select): polls say `busy=1`, so a pairing
    /// waits for them (the site's ready check).
    Busy(bool),
    /// The ladder row picked while signed out: the browser sign-in, then the queue.
    SignInJoin,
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
    /// The game's number in its set, fixed when it was queued (signed as is).
    game_no: i64,
    tries: u32,
}

/// The spool: every queued game is kept on disk until the site took it or refused it for good, so a quit, a crash or
/// an offline spell does not lose it. One file per game (`job-<set>-<game>.slp`: a text header, a blank line, the
/// .slp bytes) in `ladder-spool` beside the account file, and `counts.txt` with the games queued per set.
mod spool {
    use super::Job;
    use std::path::{Path, PathBuf};

    const MAGIC: &str = "MLSPOOL1";
    /// Sets whose game counts are kept.
    const KEEP_SETS: usize = 16;

    pub fn dir() -> Option<PathBuf> {
        Some(crate::ladder_auth::account_path()?.with_file_name("ladder-spool"))
    }

    fn file(dir: &Path, set_id: i64, game_no: i64) -> PathBuf {
        dir.join(format!("job-{set_id}-{game_no}.slp"))
    }

    fn field(s: &str) -> String {
        s.chars().filter(|c| !c.is_control()).collect()
    }

    pub fn write(dir: &Path, j: &Job) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.kind().to_string())?;
        let mut b = format!("{MAGIC}\n{}\n{}\n{}\n{}\n{}\n\n", j.set_id, j.game_no, j.end, field(&j.opp_uid), field(&j.opp_code)).into_bytes();
        b.extend_from_slice(&j.slp);
        let p = file(dir, j.set_id, j.game_no);
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, &b).map_err(|e| e.kind().to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.kind().to_string())
    }

    pub fn remove(dir: &Path, set_id: i64, game_no: i64) {
        let _ = std::fs::remove_file(file(dir, set_id, game_no));
    }

    /// Not used by sign-out any more (the spool survives it); kept for an explicit clean-up.
    #[allow(dead_code)]
    pub fn remove_all(dir: &Path) {
        let _ = std::fs::remove_dir_all(dir);
    }

    fn parse(b: &[u8]) -> Option<Job> {
        let mut at = 0;
        let mut line = || {
            let n = b[at..].iter().position(|&c| c == b'\n')?;
            let l = std::str::from_utf8(&b[at..at + n]).ok()?;
            at += n + 1;
            Some(l)
        };
        if line()? != MAGIC {
            return None;
        }
        let set_id = line()?.parse().ok()?;
        let game_no = line()?.parse().ok()?;
        let end = match line()? {
            "game" => "game",
            "left" => "left",
            "desync" => "desync",
            _ => return None,
        };
        let opp_uid = line()?.to_string();
        let opp_code = line()?.to_string();
        if !line()?.is_empty() {
            return None;
        }
        Some(Job { set_id, slp: b[at..].to_vec(), opp_uid, opp_code, end, game_no, tries: 0 })
    }

    /// Every readable job, oldest set and game first. Damaged files are deleted.
    pub fn load(dir: &Path) -> Vec<Job> {
        let mut v = Vec::new();
        let Ok(rd) = std::fs::read_dir(dir) else { return v };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("slp") {
                continue;
            }
            match std::fs::read(&p).ok().and_then(|b| parse(&b)) {
                Some(j) => v.push(j),
                None => {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
        v.sort_by_key(|j| (j.set_id, j.game_no));
        v
    }

    pub fn load_counts(dir: &Path) -> Vec<(i64, i64)> {
        let t = std::fs::read_to_string(dir.join("counts.txt")).unwrap_or_default();
        t.lines().filter_map(|l| l.split_once(' ')).filter_map(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).collect()
    }

    /// The next game number of `set_id`, counted and kept.
    pub fn next_no(dir: &Path, counts: &mut Vec<(i64, i64)>, set_id: i64) -> i64 {
        let n = match counts.iter_mut().find(|c| c.0 == set_id) {
            Some(c) => {
                c.1 += 1;
                c.1
            }
            None => {
                counts.push((set_id, 1));
                1
            }
        };
        if counts.len() > KEEP_SETS {
            counts.remove(0);
        }
        let t: String = counts.iter().map(|(a, b)| format!("{a} {b}\n")).collect();
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(dir.join("counts.txt"), t);
        n
    }
}

/// Games queued per set (the next one's number), loaded from the spool on first use.
static COUNTS: melee_engine::arena::SysStatic<Option<Vec<(i64, i64)>>> = melee_engine::arena::SysStatic::new(|| None);

fn next_game_no(set_id: i64) -> i64 {
    COUNTS.with(|g| {
        let c = g.get_or_insert_with(|| spool::dir().map(|d| spool::load_counts(&d)).unwrap_or_default());
        match spool::dir() {
            Some(d) => spool::next_no(&d, c, set_id),
            None => match c.iter_mut().find(|x| x.0 == set_id) {
                Some(x) => {
                    x.1 += 1;
                    x.1
                }
                None => {
                    c.push((set_id, 1));
                    1
                }
            },
        }
    })
}

fn spool_done(j: &Job) {
    if let Some(d) = spool::dir() {
        spool::remove(&d, j.set_id, j.game_no);
    }
}

/// Uploads wait only for a fight itself (no network reads then); between the games of a set they go.
fn upload_due(in_match: bool, pending: bool) -> bool {
    !in_match && pending
}

/// A match flag change: does it start an upload (the fight just ended)?
fn match_ended(was: bool, now: bool) -> bool {
    was && !now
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
    let job = Job { set_id, slp, opp_uid, opp_code, end, game_no: next_game_no(set_id), tries: 0 };
    match spool::dir() {
        Some(d) => {
            if let Err(e) = spool::write(&d, &job) {
                log(&format!("set {set_id}: the game is not kept on disk: {e}"));
            }
        }
        None => log("no config dir: the game is not kept on disk"),
    }
    JOBS.with(|j| j.push(job));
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
    /// A bracket set's event name (the site's `event.name`); `None` for a ladder set.
    pub event: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Queue {
    Idle,
    Queued { joined_at: i64 },
    /// Paired, one client not seen yet (the site's ready check): `until` is the deadline, `seen` `[me, opponent]`.
    Waiting(Waiting),
    Matched(Matched),
    Cooldown { until: i64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub set_id: i64,
    pub opponent: String,
    pub opponent_code: String,
    pub until: i64,
    /// `[me, opponent]`: who the site has seen since the pairing.
    pub seen: [bool; 2],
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
        "waiting" => {
            let seen = match j.get("seen") {
                Some(Json::Arr(a)) if a.len() == 2 => [a[0] == Json::Bool(true), a[1] == Json::Bool(true)],
                _ => [false, false],
            };
            Queue::Waiting(Waiting {
                set_id: i("set_id")?,
                opponent: j.get("opponent").and_then(Json::str).map(|s| ladder_api::clean(s, 24)).unwrap_or_default(),
                opponent_code: j.get("opponent_code").and_then(Json::str).filter(|c| code_ok(c))?.to_string(),
                until: i("until").unwrap_or(0),
                seen,
            })
        }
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
            let event = j.get("event").and_then(|e| e.get("name")).and_then(Json::str).map(|n| ladder_api::clean(n, 24)).filter(|n| !n.is_empty());
            Queue::Matched(Matched {
                set_id: i("set_id")?,
                opponent: s("opponent"),
                opponent_code: j.get("opponent_code").and_then(Json::str).filter(|c| code_ok(c))?.to_string(),
                best_of: j.get("best_of").and_then(Json::num).unwrap_or(3.0) as u8,
                wins,
                ruleset,
                event,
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
        Some("in_set") | Some("in_bracket") => "In set",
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
        // the online menu's ladder row label (drawn from our font when the menu is built)
        crate::ladder_label::install();
        let (tx, rx) = channel();
        // TEST ONLY (never in a real-net build): MELEE_LADDER_TEST_VIEW pins the view, no thread and no network
        #[cfg(not(feature = "real-net"))]
        if let Some(v) = std::env::var("MELEE_LADDER_TEST_VIEW").ok().and_then(|s| test_view(&s, auth::now_unix())) {
            drop(rx);
            return Handle { tx: Mutex::new(tx), view: Arc::new(Mutex::new(v)), cancel: Arc::new(AtomicBool::new(false)) };
        }
        let view = Arc::new(Mutex::new(View::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (v, c) = (view.clone(), cancel.clone());
        let _ = std::thread::Builder::new().name("ladder".into()).spawn(move || Worker::new(v, c).run(rx));
        Handle { tx: Mutex::new(tx), view, cancel }
    });
}

/// TEST ONLY: parse `MELEE_LADDER_TEST_VIEW`, `;`-separated `key=value` items, for screenshots of the ladder menus:
/// `acct=signed_out|signing_in|not_set_up|in:<name>:<code>`, `queue=idle|searching:<secs>|matched:<opp>:<code>:<wins>-<losses>[:ruleset|ok[:<event>]]|cooldown:<secs>`,
/// `queue=waiting:<opp>:<code>:<secs left>:me|opp` (`me`: this player was seen and waits on the opponent),
/// `err=<label>`, `connect=1` (offer the matched set's Slippi Direct connect once, as the worker would),
/// `after=<secs>:<queue spec>` (the queue changes to that spec this many seconds after the start: a transition).
#[cfg(not(feature = "real-net"))]
fn test_view(spec: &str, now: i64) -> Option<View> {
    let mut v = View::default();
    let mut want_connect = false;
    for item in spec.split(';').filter(|i| !i.is_empty()) {
        let (k, val) = item.split_once('=')?;
        let p: Vec<&str> = val.split(':').collect();
        match k {
            "acct" => {
                v.acct = match p[0] {
                    "signed_out" => Acct::SignedOut,
                    "signing_in" => Acct::SigningIn,
                    "not_set_up" => Acct::NotSetUp,
                    "in" => Acct::SignedIn { name: ladder_api::clean(p.get(1)?, 24), code: p.get(2).map(|c| c.to_string()) },
                    _ => return None,
                }
            }
            "queue" => {
                v.queue = match p[0] {
                    "idle" => Queue::Idle,
                    "searching" => Queue::Queued { joined_at: now - p.get(1)?.parse::<i64>().ok()? },
                    "cooldown" => Queue::Cooldown { until: now + p.get(1)?.parse::<i64>().ok()? },
                    "waiting" => Queue::Waiting(Waiting {
                        set_id: 1,
                        opponent: ladder_api::clean(p.get(1)?, 24),
                        opponent_code: p.get(2).filter(|c| code_ok(c))?.to_string(),
                        until: now + p.get(3)?.parse::<i64>().ok()?,
                        seen: if p.get(4) == Some(&"me") { [true, false] } else { [false, true] },
                    }),
                    "matched" => {
                        let (a, b) = p.get(3)?.split_once('-')?;
                        let ruleset = if p.get(4) == Some(&"ruleset") { Ruleset { best_of: 3, stocks: 3, timer_secs: 480, legal_stages: vec![31] } } else { Ruleset { best_of: 3, stocks: 4, timer_secs: 480, legal_stages: vec![2, 3, 8, 28, 31, 32] } };
                        Queue::Matched(Matched { set_id: 1, opponent: ladder_api::clean(p.get(1)?, 24), opponent_code: p.get(2).filter(|c| code_ok(c))?.to_string(), best_of: 3, wins: [a.parse().ok()?, b.parse().ok()?], ruleset: Some(ruleset), event: p.get(5).map(|e| ladder_api::clean(e, 24)) })
                    }
                    _ => return None,
                }
            }
            "err" => v.error = Some(["Members only", "No code", "In set", "Cooldown", "Code in use", "Ruleset", "Offline", "Error"].into_iter().find(|l| *l == val)?),
            "connect" => want_connect = val == "1",
            // a later state: checked by `test_view_now` (the worker's poll in a real run)
            "after" => {
                let (secs, spec) = val.split_once(':')?;
                let at = now + secs.parse::<i64>().ok()?;
                let later = test_view(&format!("queue={spec}"), at)?;
                TEST_AFTER.with(|a| *a = Some((at, later.queue)));
            }
            _ => return None,
        }
    }
    if let (true, Queue::Matched(m)) = (want_connect, &v.queue) {
        let stages = m.ruleset.as_ref().map(|r| r.legal_stages.clone()).unwrap_or_default();
        v.connect = Some(Connect { set_id: m.set_id, code: m.opponent_code.clone(), stages });
    }
    Some(v)
}

/// TEST ONLY: the `after=` transition of `MELEE_LADDER_TEST_VIEW` (when, and the queue state then).
#[cfg(not(feature = "real-net"))]
static TEST_AFTER: melee_engine::arena::SysStatic<Option<(i64, Queue)>> = melee_engine::arena::SysStatic::new(|| None);

/// TEST ONLY: apply a due `after=` transition to the pinned view (a matched state offers its connect, as the worker's
/// `apply` would).
#[cfg(not(feature = "real-net"))]
fn test_view_now(v: &mut View) {
    let due = TEST_AFTER.with(|a| if a.as_ref().is_some_and(|(t, _)| auth::now_unix() >= *t) { a.take() } else { None });
    if let Some((_, q)) = due {
        if let Queue::Matched(m) = &q {
            let stages = m.ruleset.as_ref().map(|r| r.legal_stages.clone()).unwrap_or_default();
            v.connect = Some(Connect { set_id: m.set_id, code: m.opponent_code.clone(), stages });
        }
        log(&format!("test view: queue now {q:?}"));
        v.queue = q;
    }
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
    #[allow(unused_mut)]
    let mut g = HANDLE.get()?.view.try_lock().ok()?;
    #[cfg(not(feature = "real-net"))]
    test_view_now(&mut g);
    Some(g.clone())
}

/// A pairing to connect to, once per set. The set's score so far (the site's) starts the local tally.
pub fn take_connect() -> Option<Connect> {
    let mut g = HANDLE.get()?.view.try_lock().ok()?;
    let c = g.connect.take()?;
    let (wins, best_of) = match &g.queue {
        Queue::Matched(m) if m.set_id == c.set_id => (m.wins, m.best_of),
        _ => ([0, 0], 3),
    };
    drop(g);
    IN_SET.store(c.set_id, Ordering::Relaxed);
    tally_start(c.set_id, wins, best_of);
    Some(c)
}

/// A pairing is waiting to be connected (the menus' side decides when: never during another game).
pub fn connect_pending() -> bool {
    HANDLE.get().and_then(|h| h.view.try_lock().ok()).is_some_and(|v| v.connect.is_some())
}

// The set's score and whether it is still on are THE SITE's: its queue answer (`wins`, the set leaving `matched`) and
// its upload answer (`set`: state and wins). Never a local count (Dec 6: a local count ran ahead of a site that had
// stored one game, and the client left a set the site still held open). A game's result is not in until the site says.
static TALLY_SET: AtomicI64 = AtomicI64::new(0);
/// The site said this client's set is no longer active (decided, disputed, cancelled): the set is over here too.
static SITE_OVER: AtomicBool = AtomicBool::new(false);
/// The set the player left (ended here, or the site closed it): the matched strip is not shown for it.
static LEFT_SET: AtomicI64 = AtomicI64::new(0);
static TALLY_ME: AtomicI64 = AtomicI64::new(0);
static TALLY_OPP: AtomicI64 = AtomicI64::new(0);
static TALLY_BEST_OF: AtomicI64 = AtomicI64::new(3);

fn tally_start(set_id: i64, wins: [i64; 2], best_of: u8) {
    TALLY_SET.store(set_id, Ordering::Relaxed);
    TALLY_ME.store(wins[0], Ordering::Relaxed);
    TALLY_OPP.store(wins[1], Ordering::Relaxed);
    TALLY_BEST_OF.store(i64::from(best_of.max(1)), Ordering::Relaxed);
    SITE_OVER.store(false, Ordering::Relaxed);
}

/// The site's word on the set (pure, tested): `wins` `[me, opponent]`, `state` the set's state when the answer carries
/// it. Over when the state is not `active`, else (an answer with no state) when a side has the majority.
pub fn site_over(state: Option<&str>, wins: [i64; 2], best_of: i64) -> bool {
    match state {
        Some(s) => s != "active",
        None => decided(wins, best_of),
    }
}

/// An answer of the site about the current set: its score, and whether it is over (a no-op for another set).
fn site_says(set_id: i64, wins: [i64; 2], state: Option<&str>) {
    if set_id == 0 || set_id != TALLY_SET.load(Ordering::Relaxed) {
        return;
    }
    TALLY_ME.store(wins[0], Ordering::Relaxed);
    TALLY_OPP.store(wins[1], Ordering::Relaxed);
    let over = site_over(state, wins, TALLY_BEST_OF.load(Ordering::Relaxed));
    if over && !SITE_OVER.swap(true, Ordering::Relaxed) {
        log(&format!("set {set_id}: the site says the set is over ({}-{}, {})", wins[0], wins[1], state.unwrap_or("by the score")));
    }
}

/// The `set` object of an upload answer: `{"state": .., "wins": [me, opponent]}`.
fn site_says_from_upload(set_id: i64, j: Option<&Json>) {
    let Some(s) = j.and_then(|j| j.get("set")) else { return };
    let w = s.get("wins").map(Json::arr).unwrap_or(&[]);
    let n = |i: usize| w.get(i).and_then(Json::num).map(|f| f as i64);
    if let (Some(a), Some(b)) = (n(0), n(1)) {
        site_says(set_id, [a, b], s.get("state").and_then(Json::str));
    }
}

/// The current ladder set's score as played here, `[me, opponent]` (None: no ladder set).
pub fn tally() -> Option<[i64; 2]> {
    let s = TALLY_SET.load(Ordering::Relaxed);
    (s != 0 && s == IN_SET.load(Ordering::Relaxed)).then(|| [TALLY_ME.load(Ordering::Relaxed), TALLY_OPP.load(Ordering::Relaxed)])
}

/// A game of the ladder set ended here (play_net.rs): `won` the winning port (-1: none, a desync or a drop, which
/// Slippi replays), `local` this side's port. Only logged: the score and the set's end are the site's (its answer to the
/// upload, `site_says`); this client counts nothing.
pub fn record_game(won: i32, local: i32) {
    let Some(t) = tally() else { return };
    log(&format!("set {}: a game ended (winner port {won}, this side {local}); the site's score is {}-{} until it answers", IN_SET.load(Ordering::Relaxed), t[0], t[1]));
}

/// The set is decided: one side has won the majority of its best-of.
pub fn decided(wins: [i64; 2], best_of: i64) -> bool {
    wins[0].max(wins[1]) > best_of.max(1) / 2
}

/// The ladder set this client is playing is over, as the SITE says (its link is not kept for another game; the select
/// is left). False while the site has not answered about the last game.
pub fn set_decided() -> bool {
    tally().is_some() && SITE_OVER.load(Ordering::Relaxed)
}

/// The ladder set is over here: games are no longer uploaded for it, the stage pick is the online set's again.
pub fn end_set() {
    let was = IN_SET.swap(0, Ordering::Relaxed);
    if was != 0 {
        LEFT_SET.store(was, Ordering::Relaxed);
    }
    SITE_OVER.store(false, Ordering::Relaxed);
    TALLY_SET.store(0, Ordering::Relaxed);
    melee_modes::tu::slippi_css::set_ladder_stages(&[]);
}

/// The ladder set's id (0: none).
pub fn set_id() -> i64 {
    IN_SET.load(Ordering::Relaxed)
}

/// TEST ONLY (screenshots): a set's score as if games had been played (`MELEE_LADDER_TEST_SCORE=1-0`).
#[cfg(not(feature = "real-net"))]
pub fn test_score() {
    if let Some((a, b)) = std::env::var("MELEE_LADDER_TEST_SCORE").ok().and_then(|v| v.split_once('-').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))) {
        TALLY_ME.store(a, Ordering::Relaxed);
        TALLY_OPP.store(b, Ordering::Relaxed);
    }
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
    /// In another online game: polls say `busy=1`.
    busy: bool,
    /// Sets already offered for a connect.
    offered: Vec<i64>,
}

impl Worker {
    fn new(view: Arc<Mutex<View>>, cancel: Arc<AtomicBool>) -> Worker {
        Worker { view, cancel, oidc: None, acc: None, base: ladder_api::base(), in_match: false, busy: false, offered: Vec::new() }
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
                // signed in from the first tick, while the site is asked who it is: the default view says "signed out",
                // and the LADDER tab or row used in that moment started a second browser sign-in (Dec 6)
                self.set(|v| v.acct = Acct::SignedIn { name: String::new(), code: None });
                self.fetch_me();
                self.resume_spool();
            }
        }
        loop {
            let wait = poll_every(self.in_match, self.signed_in(), &self.get().queue);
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
            // a client that holds an account never opens the browser again: only a refresh that fails for good
            // (`token`: invalid_grant) or a sign-out brings the sign-in back
            Cmd::SignIn | Cmd::SignInJoin if self.acc.is_some() && !matches!(self.get().acct, Acct::SigningIn) => {
                log("already signed in: no new browser sign-in");
                if c == Cmd::SignInJoin && matches!(self.get().queue, Queue::Idle) {
                    self.join();
                }
            }
            Cmd::SignIn => self.sign_in(false),
            Cmd::SignInJoin => self.sign_in(true),
            Cmd::Busy(b) => self.busy = b,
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
                // queued games are KEPT (memory and spool): a sign-out, like a revoked or expired sign-in, must not
                // lose games of a set the site still holds; they go up once an account is signed in again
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
            Cmd::InMatch(on) => {
                let was = std::mem::replace(&mut self.in_match, on);
                if match_ended(was, on) {
                    self.upload_all();
                }
            }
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
        if upload_due(self.in_match, JOBS.with(|j| !j.is_empty())) {
            self.upload_all();
        }
        // idle too: a bracket set may have become ready
        if !self.in_match && self.signed_in() {
            self.poll();
        }
    }

    fn sign_in(&mut self, join: bool) {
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
                self.resume_spool();
                // the ladder row picked while signed out: on into the queue
                if join && matches!(self.get().queue, Queue::Idle) {
                    self.join();
                }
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
        // a 401 here is the site refusing a request (api() already refreshed once): the account is kept, only a failed
        // refresh signs it out (`token`)
        if status == 401 && self.acc.is_none() {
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
                // the stored account stays: the player can sign out and in from the same row; no automatic browser
                log("the site does not know this sign-in (kept; Sign out to start over)");
                self.set(|v| v.error = Some("Error"));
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

    /// Games kept on disk by an earlier run (or an earlier sign-in) join the queue, then go up.
    fn resume_spool(&mut self) {
        let Some(d) = spool::dir() else { return };
        let found = spool::load(&d);
        if found.is_empty() {
            return;
        }
        log(&format!("{} game(s) kept on disk are queued again", found.len()));
        JOBS.with(|j| {
            for f in found {
                if !j.iter().any(|x| x.set_id == f.set_id && x.game_no == f.game_no) {
                    j.push(f);
                }
            }
        });
        self.upload_all();
    }

    /// Upload every queued game (not during a fight: no network reads then; between games of a set they go).
    fn upload_all(&mut self) {
        if !upload_due(self.in_match, true) || !self.signed_in() {
            return;
        }
        let jobs: Vec<Job> = JOBS.with(std::mem::take);
        let mut again = Vec::new();
        for mut job in jobs {
            match self.upload(&job) {
                Ok(()) => spool_done(&job),
                Err(true) if job.tries < 5 => {
                    job.tries += 1;
                    again.push(job);
                }
                // out of tries: stays on disk for the next start
                Err(true) => log(&format!("set {}: a game is not uploaded yet (kept)", job.set_id)),
                Err(false) => {
                    log(&format!("set {}: a game is refused for good", job.set_id));
                    spool_done(&job);
                }
            }
        }
        JOBS.with(|j| j.extend(again));
    }

    /// One signed upload. `Err(true)`: try again later (offline); `Err(false)`: refused.
    fn upload(&mut self, job: &Job) -> Result<(), bool> {
        let key = self.install_key().ok_or(true)?;
        let key_id = key.id.ok_or(true)?;
        let game_no = job.game_no;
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
                let get = |k: &str| j.as_ref().and_then(|j| j.get(k)).map(|v| format!("{v:?}")).unwrap_or_default();
                log(&format!("set {}: game {game_no} ({}) uploaded: state {} held {}", job.set_id, job.end, get("state"), get("held")));
                site_says_from_upload(job.set_id, j.as_ref());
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
        let path = if self.busy { "/ladder/api/queue?busy=1" } else { "/ladder/api/queue" };
        match self.api("GET", path, None) {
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
                Queue::Waiting(w) => log(&format!("waiting: set {} vs {} {} (seen {:?}, {} s left)", w.set_id, w.opponent, w.opponent_code, w.seen, w.until - auth::now_unix())),
                Queue::Matched(m) => log(&format!("matched: set {} vs {} {} ({}-{})", m.set_id, m.opponent, m.opponent_code, m.wins[0], m.wins[1])),
                q => log(&format!("queue: {q:?}")),
            }
        }
        let mut connect = None;
        let mut error = None;
        // the site's own count of the set this client is in
        let in_set = IN_SET.load(Ordering::Relaxed);
        match &q {
            Queue::Matched(m) if in_set != 0 && m.set_id == in_set => site_says(in_set, m.wins, Some("active")),
            _ if in_set != 0 && matches!(&before, Queue::Matched(m) if m.set_id == in_set) => {
                // the set left `matched`: decided or closed on the site
                site_says(in_set, tally().unwrap_or_default(), Some("closed"));
            }
            _ => {}
        }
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

/// What the game is doing this tick, for the ladder (retail_flow.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fight {
    /// Menus, select screens, results.
    None,
    /// An online fight: no polls, no reads, no text.
    Online,
    /// An offline fight (training, a CPU): the queue goes on; the ticker shows only a found match's notice.
    Offline,
}

/// Once per tick on the game thread: the match flag for the worker, the LADDER page's rows, the ticker. `notice`: the
/// ladder's notice for an offline fight (ladder_ranked.rs), shown on the ticker there.
pub fn ui_tick(o: &mut crate::settings_overlay::Overlay, fight: Fight, notice: Option<String>) {
    // `LAST` and the view's strings live on the system heap, never in the game arena a load rewinds
    let _s = melee_engine::arena::SysScope::enter();
    use crate::settings_overlay::{LADDER_ACCOUNT, LADDER_STATUS};
    start();
    let in_match = fight == Fight::Online;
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
    if prev_matched && !matches!(v.queue, Queue::Matched(_)) && IN_SET.load(Ordering::Relaxed) != 0 {
        // the set is over on the site: the stage pick is the online set's again, and games are no longer uploaded
        log("the set is over on the site");
        end_set();
    }
    let text = status_text(&v, auth::now_unix());
    o.set_label(LADDER_ACCOUNT, account_label(&v.acct));
    o.set_help(LADDER_ACCOUNT, &match &v.acct {
        Acct::SignedIn { name, code } => format!("{name} {}", code.as_deref().unwrap_or("")).trim().to_string(),
        _ => String::new(),
    });
    o.set_help(LADDER_STATUS, &text);
    o.ticker = ticker_for(fight, &v, notice, text);
    LAST.with(|l| l.borrow_mut().0 = v);
}

/// The LADDER tab's account row: Sign out while an account is held (or being signed in, which it cancels), else Sign in.
pub fn account_label(a: &Acct) -> &'static str {
    match a {
        Acct::SignedIn { .. } | Acct::SigningIn => "Sign out",
        _ => "Sign in",
    }
}

/// The ticker for this tick (pure of the game: tested).
fn ticker_for(fight: Fight, v: &View, notice: Option<String>, text: String) -> Option<String> {
    match (fight, &v.acct, &v.queue) {
        (Fight::Offline, ..) => notice,
        // a set the player left or that ended: no matched strip for it, even while the site still lists it
        (_, _, Queue::Matched(m)) if strip_hidden(m.set_id) => None,
        (_, Acct::SignedIn { .. }, Queue::Queued { .. } | Queue::Waiting(_) | Queue::Matched(_)) => Some(text),
        _ => None,
    }
}

/// The matched strip / ticker is not shown for this set: the player left it, or it ended here.
pub fn strip_hidden(set_id: i64) -> bool {
    set_id != 0 && set_id == LEFT_SET.load(Ordering::Relaxed)
}

/// The player leaves the ladder (Z, sign out): the matched strip of that set goes.
pub fn hide_strip(set_id: i64) {
    if set_id != 0 {
        LEFT_SET.store(set_id, Ordering::Relaxed);
    }
}

/// The view the game thread last read (ladder_ranked.rs decides from it).
pub fn last_view() -> View {
    let _s = melee_engine::arena::SysScope::enter();
    LAST.with(|l| l.borrow().0.clone())
}

/// The LADDER page's account row: sign in, or sign out (also cancels a sign-in waiting for the browser).
pub fn account_action() {
    let _s = melee_engine::arena::SysScope::enter();
    match LAST.with(|l| l.borrow().0.acct.clone()) {
        Acct::SignedIn { .. } | Acct::SigningIn => {
            if let Queue::Matched(m) = LAST.with(|l| l.borrow().0.queue.clone()) {
                hide_strip(m.set_id);
            }
            send(Cmd::SignOut)
        }
        _ => send(Cmd::SignIn),
    }
}


/// How long the worker waits for a command before its timed wake ([`Worker::tick`]).
fn poll_every(in_match: bool, signed_in: bool, q: &Queue) -> Duration {
    match (in_match, signed_in, q) {
        (true, _, _) | (false, false, _) => IDLE_WAKE,
        (false, true, Queue::Queued { .. } | Queue::Waiting(_)) => POLL_QUEUED,
        (false, true, Queue::Matched(_)) => POLL_MATCHED,
        (false, true, _) => POLL_IDLE,
    }
}


/// The status as shown: a label and numbers (`Searching 0:42`, `Matched`, `Cooldown 12:00`); a bracket set leads with
/// its event's name (data, not copy).
pub fn status_text(v: &View, now: i64) -> String {
    let mmss = |s: i64| format!("{}:{:02}", s.max(0) / 60, s.max(0) % 60);
    let base = match (&v.acct, &v.queue) {
        (Acct::NotSetUp, _) => "Offline".to_string(),
        (Acct::SignedOut, _) => "Signed out".to_string(),
        (Acct::SigningIn, _) => "Signing in".to_string(),
        (_, Queue::Idle) => "Idle".to_string(),
        (_, Queue::Queued { joined_at }) => format!("Searching {}", mmss(now - joined_at)),
        // paired, one side still in another game: the deadline counts down
        (_, Queue::Waiting(w)) => format!("Matched {} {} {}", w.opponent, w.opponent_code, mmss(w.until - now)),
        (_, Queue::Matched(m)) => match &m.event {
            Some(e) => format!("{e} {} {} {}-{}", m.opponent, m.opponent_code, m.wins[0], m.wins[1]),
            None => format!("{} {} {}-{}", m.opponent, m.opponent_code, m.wins[0], m.wins[1]),
        },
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
    /// The set statics are process-wide: the tests that use them run one at a time.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn tmpdir(n: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("melee-spool-test-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn job(set_id: i64, game_no: i64, end: &'static str) -> Job {
        Job { set_id, slp: vec![0, 10, 255, b'\n', 7], opp_uid: "uid1".into(), opp_code: "ZEST#2".into(), end, game_no, tries: 0 }
    }

    #[test]
    fn spool_write_reload_delete() {
        let d = tmpdir("a");
        spool::write(&d, &job(7, 1, "game")).unwrap();
        spool::write(&d, &job(7, 2, "left")).unwrap();
        let v = spool::load(&d);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].set_id, v[0].game_no, v[0].end, v[0].opp_code.as_str(), v[0].opp_uid.as_str()), (7, 1, "game", "ZEST#2", "uid1"));
        assert_eq!(v[0].slp, vec![0, 10, 255, b'\n', 7]);
        assert_eq!((v[1].game_no, v[1].end), (2, "left"));
        // a success or a permanent refusal deletes the file (spool::remove, via spool_done)
        spool::remove(&d, 7, 1);
        let v = spool::load(&d);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].game_no, 2);
        // a damaged file is dropped
        std::fs::write(d.join("job-9-1.slp"), b"junk").unwrap();
        assert_eq!(spool::load(&d).len(), 1);
        assert!(!d.join("job-9-1.slp").exists());
        spool::remove(&d, 7, 2);
        assert!(spool::load(&d).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn spool_game_numbers_survive_restart() {
        let d = tmpdir("b");
        let mut c = Vec::new();
        assert_eq!(spool::next_no(&d, &mut c, 5), 1);
        assert_eq!(spool::next_no(&d, &mut c, 5), 2);
        assert_eq!(spool::next_no(&d, &mut c, 6), 1);
        let mut again = spool::load_counts(&d);
        assert_eq!(spool::next_no(&d, &mut again, 5), 3);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Bug 3 (Dec 6): the set's score and end come from the site's answers, never a local count.
    #[test]
    fn the_site_decides_the_set() {
        let _g = TEST_LOCK.lock().unwrap();
        tally_start(9, [0, 0], 3);
        IN_SET.store(9, Ordering::Relaxed);
        assert!(!set_decided());
        // our game 2 won locally changes nothing
        record_game(0, 0);
        record_game(0, 0);
        assert_eq!(tally(), Some([0, 0]));
        assert!(!set_decided());
        // the site's upload answer: one game stored, set active
        let j = Json::parse(r#"{"set_id":9,"state":"pending","set":{"state":"active","wins":[0,1]}}"#).unwrap();
        site_says_from_upload(9, Some(&j));
        assert_eq!(tally(), Some([0, 1]));
        assert!(!set_decided());
        // an answer for another set is ignored
        site_says_from_upload(8, Some(&Json::parse(r#"{"set":{"state":"done","wins":[2,0]}}"#).unwrap()));
        assert!(!set_decided());
        // the site closes the set
        let j = Json::parse(r#"{"set":{"state":"done","wins":[2,0]}}"#).unwrap();
        site_says_from_upload(9, Some(&j));
        assert!(set_decided());
        assert_eq!(tally(), Some([2, 0]));
        end_set();
        assert!(!set_decided() && tally().is_none());
    }

    #[test]
    fn signed_in_offers_sign_out_never_sign_in() {
        assert_eq!(account_label(&Acct::SignedIn { name: String::new(), code: None }), "Sign out");
        assert_eq!(account_label(&Acct::SignedIn { name: "Me".into(), code: Some("ME#1".into()) }), "Sign out");
        assert_eq!(account_label(&Acct::SigningIn), "Sign out");
        assert_eq!(account_label(&Acct::SignedOut), "Sign in");
    }

    #[test]
    fn site_over_by_state_or_score() {
        assert!(!site_over(Some("active"), [1, 1], 3) && site_over(Some("done"), [0, 0], 3) && site_over(Some("disputed"), [1, 0], 3));
        assert!(!site_over(None, [1, 1], 3) && site_over(None, [2, 0], 3));
    }

    /// The matched strip is hidden once the player left the set, whatever the site still lists.
    #[test]
    fn strip_clears_when_the_set_ends() {
        let _g = TEST_LOCK.lock().unwrap();
        tally_start(12, [1, 0], 3);
        IN_SET.store(12, Ordering::Relaxed);
        assert!(!strip_hidden(12));
        end_set();
        assert!(strip_hidden(12) && !strip_hidden(13) && !strip_hidden(0));
        let mut v = View { acct: Acct::SignedIn { name: "Me".into(), code: None }, ..View::default() };
        v.queue = Queue::Matched(Matched { set_id: 12, opponent: "P".into(), opponent_code: "PEAC#463".into(), best_of: 3, wins: [1, 0], ruleset: None, event: None });
        assert_eq!(ticker_for(Fight::None, &v, None, "text".into()), None);
        // another set's strip shows
        if let Queue::Matched(m) = &mut v.queue {
            m.set_id = 13;
        }
        assert_eq!(ticker_for(Fight::None, &v, None, "text".into()), Some("text".into()));
        LEFT_SET.store(0, Ordering::Relaxed);
    }

    #[test]
    fn uploads_hold_only_for_a_fight() {
        assert!(!upload_due(true, true));
        assert!(upload_due(false, true));
        assert!(!upload_due(false, false));
        assert!(match_ended(true, false));
        assert!(!match_ended(false, true) && !match_ended(false, false) && !match_ended(true, true));
    }

    #[cfg(not(feature = "real-net"))]
    #[test]
    fn test_view_spec() {
        let v = test_view("acct=in:Maple:MAPL#1;queue=matched:Zest:ZEST#2:1-0;err=Ruleset;connect=1", 1000).unwrap();
        assert_eq!(v.acct, Acct::SignedIn { name: "Maple".into(), code: Some("MAPL#1".into()) });
        assert_eq!(v.error, Some("Ruleset"));
        assert_eq!(v.connect.as_ref().unwrap().code, "ZEST#2");
        assert_eq!(v.connect.unwrap().stages.len(), 6);
        let v = test_view("acct=in:Maple;queue=searching:42", 1000).unwrap();
        assert_eq!(status_text(&v, 1000), "Searching 0:42");
        assert!(test_view("queue=bogus", 0).is_none() && test_view("err=Nope", 0).is_none());
    }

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
        v.queue = Queue::Matched(Matched { set_id: 1, opponent: "Zest".into(), opponent_code: "ZEST#2".into(), best_of: 3, wins: [1, 0], ruleset: None, event: None });
        assert_eq!(status_text(&v, 0), "Zest ZEST#2 1-0");
        v.error = Some("Offline");
        assert_eq!(status_text(&v, 0), "Zest ZEST#2 1-0  Offline");
        assert_eq!(refusal_label(Some("not_member")), "Members only");
    }

    /// A ready bracket set as the site sends it (`ladder/bracket.rs`): matched, with the event and the event's ruleset.
    #[test]
    fn bracket_set_status() {
        let j = Json::parse(r#"{"state":"matched","set_id":41,"opponent":"Zest","opponent_code":"ZEST#2","best_of":5,"wins":[2,1],"opponent_main":null,"ruleset":{"best_of":5,"stocks":4,"timer_secs":480,"legal_stages":[2,31,32]},"event":{"id":9,"name":"Weekly 12","set":3,"direct":true}}"#).unwrap();
        let Some(Queue::Matched(m)) = parse_queue(&j) else { panic!() };
        assert_eq!((m.set_id, m.best_of, m.wins, m.event.as_deref()), (41, 5, [2, 1], Some("Weekly 12")));
        let r = m.ruleset.clone().unwrap();
        assert!(r.direct_can_play());
        assert_eq!(r.legal_stages, vec![2, 31, 32]);
        // a ladder set has no event
        let l = Json::parse(r#"{"state":"matched","set_id":7,"opponent":"Zest","opponent_code":"ZEST#2","wins":[0,0]}"#).unwrap();
        let Some(Queue::Matched(l)) = parse_queue(&l) else { panic!() };
        assert_eq!(l.event, None);
        // an event Slippi Direct cannot play: shown, not connectable (the `Ruleset` path in Worker::apply)
        let j3 = Json::parse(r#"{"state":"matched","set_id":42,"opponent":"Zest","opponent_code":"ZEST#2","wins":[0,0],"ruleset":{"best_of":3,"stocks":3,"timer_secs":480,"legal_stages":[31]},"event":{"id":9,"name":"Weekly 12","set":4,"direct":false}}"#).unwrap();
        let Some(Queue::Matched(m3)) = parse_queue(&j3) else { panic!() };
        assert!(!m3.ruleset.unwrap().direct_can_play());
        // the queue refusal while a bracket set is in play reads as `In set`
        assert_eq!(refusal_label(Some("in_bracket")), "In set");
    }

    /// The LADDER panel for a bracket set: `Connect`, the event name first, the score; idle and signed in still polls.
    #[test]
    fn bracket_set_panel() {
        let m = Matched { set_id: 41, opponent: "Zest".into(), opponent_code: "ZEST#2".into(), best_of: 3, wins: [1, 0], ruleset: None, event: Some("Weekly 12".into()) };
        let v = View { acct: Acct::SignedIn { name: "Maple".into(), code: Some("MAPL#1".into()) }, queue: Queue::Matched(m), error: None, connect: None };
        assert_eq!(status_text(&v, 0), "Weekly 12 Zest ZEST#2 1-0");
        assert_eq!(poll_every(false, true, &Queue::Idle), POLL_IDLE);
        assert_eq!(poll_every(false, true, &v.queue), POLL_MATCHED);
        assert_eq!(poll_every(false, false, &Queue::Idle), IDLE_WAKE);
        assert_eq!(poll_every(true, true, &v.queue), IDLE_WAKE);
    }
}

