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
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const POLL_QUEUED: Duration = Duration::from_secs(3);
pub const POLL_MATCHED: Duration = Duration::from_secs(5);
/// Matched, a ladder set's stage rule on and its stage not chosen yet (someone picks).
pub const POLL_PICK: Duration = Duration::from_secs(1);
/// Matched, a ladder set's stage rule on, its stage chosen.
pub const POLL_STAGE: Duration = Duration::from_secs(2);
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
    /// The ladder gate (the online menu's Ladder row): signed out, the browser sign-in then the account check; signed
    /// in, the account check. The answer is the view's `gate_out` (with `gate_seq` moved on).
    Gate,
    /// B on the gate, or A again on the LADDER tab while signing in: the browser wait ends (A01). Nothing else goes.
    CancelSignIn,
    /// Offer the current set's connect again (the Queue row while matched: `Connect`).
    Connect,
    /// A ladder game ended: upload what [`game_over`] queued.
    Upload,
    /// The upload thread finished one (its answer is in `UP_DONE`).
    Uploaded,
    /// "Forfeit set?" answered A: the player leaves the set (the site's `forfeit`), then its verdict.
    Forfeit(i64),
    /// The set is over here: send what is queued, then read the site's word on it (the set-over screen).
    Verdict(i64),
    /// The between-games wait ran out with the site still holding the set: the forfeit claim. The set's queued games go
    /// now (the `left` game arms the site's own wait, which forfeits the side that did not come back), then the
    /// site's word on the set, its HTTP status logged. The set-over screen waits for that word.
    Claim(i64),
    /// Linked again after a drop: the site's between-games wait ends (`POST /ladder/api/sets/{id}/back`).
    Back(i64),
    /// A bracket set's procedure move (`POST /ladder/api/sets/{set}/procedure/moves`, docs/set-procedure.md): `kind`
    /// `character` (`value` the external fighter id), `strike`, `ban` or `pick` (`value` a stage id). A 409 replaces
    /// the procedure state with the site's (P01 in the log, no sound).
    ProcMove { set: i64, rev: u32, game_no: u8, kind: &'static str, value: i32 },
    /// Keep a game played on another stage (`POST /ladder/api/sets/{set}/games/{game}/keep`): both keep -> it counts.
    ProcKeep { set: i64, game: u8 },
    /// A ladder set's stage pick (the stage rule, ladder_stage.rs): `POST /ladder/api/sets/{set}/procedure/moves`
    /// `{rev, game_no, kind: "pick", value: stage}`. The answer is the view's `stage_pick`; a 200's or a 409's state is
    /// folded into the matched set's rule, and the queue is read again at once.
    StagePick { set: i64, rev: u32, game: u8, stage: u16 },
    /// A skin report was queued at Game Start ([`report_skin`]): post what is due (skin_report.rs).
    SkinReport,
}

/// A ladder fault (ladder-flow-proposal, error table): the code for the F1 Status and the log, the reason for the
/// screen (owner Dec 6: codes only in F1 and the log), and Melee's menu sound for it (0 back, 3 error, -1 none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub code: &'static str,
    pub reason: &'static str,
    pub sfx: i8,
}

macro_rules! faults {
    ($($id:ident $code:literal $reason:literal $sfx:literal;)*) => {
        $(pub const $id: Fault = Fault { code: $code, reason: $reason, sfx: $sfx };)*
        /// Every fault, for the test hook and the tests.
        pub const FAULTS: &[Fault] = &[$($id),*];
    };
}
faults! {
    A01 "A01" "Sign-in cancelled" 0;
    A02 "A02" "Sign-in denied" 3;
    A03 "A03" "Sign-in timed out" 3;
    A04 "A04" "Could not open browser" 3;
    A05 "A05" "Sign-in port busy" 3;
    A06 "A06" "Sign-in failed" 3;
    A07 "A07" "Account not found" 3;
    A08 "A08" "Members only" 3;
    A09 "A09" "No code. Log in to Slippi first" 3;
    A10 "A10" "Code in use" 3;
    N01 "N01" "Offline" 3;
    N02 "N02" "Ladder is down" 3;
    N03 "N03" "Bad answer from site" 3;
    Q01 "Q01" "In set" 3;
    Q02 "Q02" "Cooldown" 3;
    Q03 "Q03" "Ruleset. Play this set on Slippi" 3;
    Q04 "Q04" "Opponent left" 0;
    Q05 "Q05" "Match missed" 3;
    C01 "C01" "Could not connect" 3;
    C02 "C02" "Opponent cancelled" 0;
    G01 "G01" "Opponent left" 0;
    G02 "G02" "Desync, replaying game" 3;
    G03 "G03" "Connection lost" 3;
    G04 "G04" "Set forfeited" 3;
    G05 "G05" "You left the set" 0;
    G06 "G06" "In set" 3;
    G07 "G07" "Result pending" -1;
    U01 "U01" "Result saved, sending later" -1;
    U02 "U02" "Result refused" 3;
    T01 "T01" "Signed out, sign in again" 3;
}

/// A sign-in's failure (ladder_auth.rs's words) as a fault (pure, tested).
pub fn sign_in_fault(e: &str) -> Fault {
    if e.contains("cancelled") {
        A01
    } else if e.contains("sign-in refused") {
        A02
    } else if e.contains("did not come back") {
        A03
    } else if e.contains("could not open the browser") {
        A04
    } else if e.contains("no loopback port") || e.contains("sign-in listener") {
        A05
    } else if e.contains("issuer: HTTP") || e.contains("no usable token") {
        A06
    } else {
        N01
    }
}

/// The gate's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GateOut {
    #[default]
    None,
    /// Signed in, a member, a code linked, nothing pending: the select.
    Ok,
    /// A set ready (a pairing or a bracket set): straight to the found moment.
    Set,
    Fault(Fault),
}

/// The site's word on a finished set (`GET /ladder/api/sets/{id}`), for the set-over screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub set_id: i64,
    /// `Counted`, `Pending`, `Under review`, `Not counted`.
    pub word: &'static str,
    /// `[me, opponent]`.
    pub wins: [i64; 2],
    /// The set's winner is this account (None: no winner yet).
    pub won: Option<bool>,
    /// Ended by a forfeit (`forfeit: ...`).
    pub forfeit: bool,
    /// `word`, typed (from the same state).
    pub kind: melee_modes::tu::slippi_css::OverWord,
    /// The site no longer plays the set ([`state_is_over`]): its word that the set is over.
    pub over: bool,
}

/// A set state's word, typed (pure, tested): the same states as [`verdict_word`].
pub fn verdict_kind(state: &str) -> melee_modes::tu::slippi_css::OverWord {
    use melee_modes::tu::slippi_css::OverWord;
    match state {
        "done" => OverWord::Counted,
        "disputed" => OverWord::Review,
        "void" => OverWord::NotCounted,
        _ => OverWord::Pending,
    }
}

/// A set state's word (pure, tested).
pub fn verdict_word(state: &str) -> &'static str {
    match state {
        "done" => "Counted",
        "disputed" => "Under review",
        "void" => "Not counted",
        _ => "Pending",
    }
}

/// A set state the site no longer plays (pure, tested): anything but the states of a set still on.
pub fn state_is_over(state: &str) -> bool {
    !matches!(state, "active" | "pending" | "waiting" | "ready" | "matched")
}

/// `GET /ladder/api/sets/{id}` read for `me` (pure, tested).
pub fn parse_verdict(set_id: i64, j: &Json, me: i64) -> Option<Verdict> {
    let state = j.get("state")?.str()?;
    let a = j.get("a").and_then(|s| s.get("account_id")).and_then(Json::num).map(|n| n as i64);
    let w = match j.get("wins") {
        Some(Json::Arr(w)) if w.len() == 2 => [w[0].num().unwrap_or(0.0) as i64, w[1].num().unwrap_or(0.0) as i64],
        _ => [0, 0],
    };
    let wins = if a == Some(me) { w } else { [w[1], w[0]] };
    let won = j.get("winner").and_then(Json::num).map(|n| n as i64 == me);
    let forfeit = j.get("reason").and_then(Json::str).is_some_and(|r| r.starts_with("forfeit"));
    Some(Verdict { set_id, word: verdict_word(state), wins, won, forfeit, kind: verdict_kind(state), over: state_is_over(state) })
}

/// How the last ladder game ended for the between-games wait (play_net.rs, at the game's end): 0 played out,
/// [`DROP_OPPONENT`], [`DROP_OURS`], [`DROP_DESYNC`].
static LAST_DROP: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub const DROP_OPPONENT: u8 = 1;
pub const DROP_OURS: u8 = 2;
pub const DROP_DESYNC: u8 = 3;
/// The game thread at a ladder game's end (atomics only: nothing else runs at a fight's end).
pub fn note_drop(kind: u8) {
    if IN_SET.load(Ordering::Relaxed) != 0 {
        LAST_DROP.store(kind, Ordering::Relaxed);
    }
}
/// How the last game ended (taken once).
pub fn take_drop() -> u8 {
    LAST_DROP.swap(0, Ordering::Relaxed)
}
/// The drop's fault (G01 opponent left, G03 our link, G02 a desync).
pub fn drop_fault(kind: u8) -> Option<Fault> {
    match kind {
        DROP_OPPONENT => Some(G01),
        DROP_OURS => Some(G03),
        DROP_DESYNC => Some(G02),
        _ => None,
    }
}

/// The set's uploads, for the set-over screen: 0 all taken, 1 kept on disk for later (U01), 2 refused (U02).
static UPLOAD_NOTE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub fn upload_note() -> Option<Fault> {
    match UPLOAD_NOTE.load(Ordering::Relaxed) {
        1 => Some(U01),
        2 => Some(U02),
        _ => None,
    }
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
    /// Failed tries so far (none is ever the last: [`retry_after`]).
    tries: u32,
    /// Not tried again before this (None: due now; a job loaded from the spool at boot is due at once).
    next_at: Option<Instant>,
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
        Some(Job { set_id, slp: b[at..].to_vec(), opp_uid, opp_code, end, game_no, tries: 0, next_at: None })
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

/// One signed upload, made on the ladder thread and sent from the upload thread.
struct UpReq {
    set_id: i64,
    game_no: i64,
    end: &'static str,
    bearer: String,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

/// The upload thread's answer for the ladder thread.
struct UpDone {
    set_id: i64,
    game_no: i64,
    end: &'static str,
    bytes: usize,
    elapsed: Duration,
    res: Result<ladder_api::Uploaded, String>,
}

static UP_DONE: Mutex<Vec<UpDone>> = Mutex::new(Vec::new());

/// A command from the ladder's own threads (never the game's: this waits for the channel's lock).
fn wake(c: Cmd) {
    if let Some(h) = HANDLE.get() {
        let _ = h.tx.lock().unwrap_or_else(|e| e.into_inner()).send(c);
    }
}

/// The wait before try `tries + 1` of a failed upload (pure, tested): 10 s, 30 s, 60 s, then every 2 minutes, never
/// given up on (Dec 8: a job kept after a timeout was never tried again until a restart).
fn retry_after(tries: u32) -> Duration {
    Duration::from_secs(match tries {
        0 | 1 => 10,
        2 => 30,
        3 => 60,
        _ => 120,
    })
}

/// A failed try: the job comes due again after [`retry_after`].
fn retry_later(j: &mut Job, now: Instant) {
    j.tries += 1;
    j.next_at = Some(now + retry_after(j.tries));
}

fn job_due(j: &Job, now: Instant) -> bool {
    j.next_at.is_none_or(|t| t <= now)
}

/// How long until the next queued job is due (None: nothing queued).
fn next_due_in(jobs: &[Job], now: Instant) -> Option<Duration> {
    jobs.iter().map(|j| j.next_at.map_or(Duration::ZERO, |t| t.saturating_duration_since(now))).min()
}

/// What an upload's answer means for its job (pure, tested).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpOutcome {
    /// Taken (2xx): the job is done.
    Done,
    /// Refused for good (a 4xx with its reason): the job is dropped, the body logged.
    Refused,
    /// The site does not know this install's key: a new key, then again.
    NewKey,
    /// Not an answer about the game (5xx, a timeout, a rate limit, a sign-in to refresh): kept, tried again.
    Retry,
}

fn upload_outcome(status: u16, code: Option<&str>) -> UpOutcome {
    match (status, code) {
        (200..=299, _) => UpOutcome::Done,
        (_, Some("unknown_key" | "revoked_key")) => UpOutcome::NewKey,
        // a 401 with no code is the bearer token (refreshed next time); 408/425/429 are the server's "later"
        (401, None) | (408 | 425 | 429, _) => UpOutcome::Retry,
        (400..=499, _) => UpOutcome::Refused,
        _ => UpOutcome::Retry,
    }
}

/// An answer's body for the log: one line, control characters dropped, at most 300 characters.
fn body_for_log(b: &[u8]) -> String {
    let t: String = String::from_utf8_lossy(b).chars().filter(|c| !c.is_control()).take(300).collect();
    if t.is_empty() {
        "(empty)".into()
    } else {
        t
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

/// Skin reports waiting to go (skin_report.rs; amendment A7 §1): the game thread pushes at Game Start, the ladder
/// thread posts them. Off the rollback image (SysStatic).
static REPORTS: melee_engine::arena::SysStatic<crate::skin_report::Queue> = melee_engine::arena::SysStatic::new(crate::skin_report::Queue::default);

/// The game thread at a ladder game's Game Start (slp_export): queue the local port's skin report. No network here.
pub fn report_skin(r: crate::skin_report::SkinReport) {
    if IN_SET.load(Ordering::Relaxed) != r.set_id || r.set_id == 0 {
        return;
    }
    let _s = melee_engine::arena::SysScope::enter();
    log(&format!("set {}: game {}: the skin report queued (port {})", r.set_id, r.game_no, r.port));
    REPORTS.with(|q| q.push(r, Instant::now()));
    send(Cmd::SkinReport);
}

/// The set being played (0: none).
pub fn current_set() -> i64 {
    IN_SET.load(Ordering::Relaxed)
}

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
    let job = Job { set_id, slp, opp_uid, opp_code, end, game_no: next_game_no(set_id), tries: 0, next_at: None };
    LATEST_JOB.store(job.game_no, Ordering::Relaxed);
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
        self.stocks == Self::direct_stocks() && self.timer_secs == 480 && !self.legal_stages.is_empty()
    }

    /// 4; TEST ONLY (loopback runs without real-net): `MELEE_SLIPPI_TEST_STOCKS`, which the Direct match then plays
    /// (slippi_np.rs), so a local site's 1-stock event is a ruleset the test can play end to end.
    fn direct_stocks() -> u8 {
        #[cfg(not(feature = "real-net"))]
        if let Some(n) = std::env::var("MELEE_SLIPPI_TEST_STOCKS").ok().and_then(|v| v.parse::<u8>().ok()).filter(|n| (1..=4).contains(n)) {
            return n;
        }
        4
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
    /// A player dropped in the last game and the set waits for them to come back for the next one (the site's
    /// `rejoin`): until when, and whether it is this player who must.
    pub rejoin: Option<Rejoin>,
    /// A bracket set's procedure (the queue's `procedure`: preset and version); `None` for a ladder set, whose games
    /// stay on a random stage.
    pub procedure: Option<(String, u16)>,
    /// A ladder set's stage rule (the queue's flat `stage_rule` ... `excluded_stages`, ladder_stage.rs); `None` when the
    /// site has it off (then every game is on a random legal stage, as before).
    pub stage: Option<crate::ladder_stage::StageRule>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rejoin {
    pub until: i64,
    pub me: bool,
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
    /// The last refusal or failure; cleared by the next success. Its code goes to the F1 Status, its reason to the
    /// screens.
    pub error: Option<Fault>,
    /// Moves on with every new fault (the select's error panel shows each once).
    pub fault_seq: u32,
    pub connect: Option<Connect>,
    /// The gate's answer, and its count (moves on with each answer).
    pub gate_out: GateOut,
    pub gate_seq: u32,
    /// While signing in: when the browser wait ends (unix seconds).
    pub sign_in_until: i64,
    /// The site's word on the last set that ended here.
    pub verdict: Option<Verdict>,
    /// A bracket set's procedure as the site last answered it (ladder_proc.rs; the procedure thread's long poll and the
    /// moves' answers). `None`: no procedure set, or not read yet.
    pub procedure: Option<crate::ladder_proc::ProcState>,
    /// The site's answer to this player's last stage pick (a ladder set's stage rule; `seq` moves on with each).
    pub stage_pick: Option<crate::ladder_stage::PickAnswer>,
}

impl Default for View {
    fn default() -> Self {
        View { acct: Acct::SignedOut, queue: Queue::Idle, error: None, fault_seq: 0, connect: None, gate_out: GateOut::None, gate_seq: 0, sign_in_until: 0, verdict: None, procedure: None, stage_pick: None }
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
            let rejoin = j.get("rejoin").and_then(|r| Some(Rejoin { until: r.get("until")?.num()? as i64, me: r.get("side").and_then(Json::str) == Some("me") }));
            let procedure = j.get("procedure").filter(|p| **p != Json::Null).and_then(|p| Some((ladder_api::clean(p.get("preset")?.str()?, 32), p.get("version").and_then(Json::num).unwrap_or(1.0) as u16)));
            Queue::Matched(Matched {
                set_id: i("set_id")?,
                opponent: s("opponent"),
                opponent_code: j.get("opponent_code").and_then(Json::str).filter(|c| code_ok(c))?.to_string(),
                best_of: j.get("best_of").and_then(Json::num).unwrap_or(3.0) as u8,
                wins,
                ruleset,
                event,
                rejoin,
                procedure,
                stage: crate::ladder_stage::parse(j),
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

/// The fault of a refusal `code` from the site (pure, tested); a 5xx with no code is the site being down.
pub fn refusal_fault(code: Option<&str>, status: u16) -> Fault {
    match code {
        Some("not_member") => A08,
        Some("no_code") | Some("bad_code") => A09,
        Some("in_set") | Some("in_bracket") => Q01,
        Some("cooldown") => Q02,
        Some("code_in_use") => A10,
        _ if status >= 500 => N02,
        _ => N03,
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
            TEST_MODE.store(true, Ordering::Relaxed);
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
                        Queue::Matched(Matched { set_id: 1, opponent: ladder_api::clean(p.get(1)?, 24), opponent_code: p.get(2).filter(|c| code_ok(c))?.to_string(), best_of: 3, wins: [a.parse().ok()?, b.parse().ok()?], ruleset: Some(ruleset), event: p.get(5).map(|e| ladder_api::clean(e, 24)), rejoin: None, procedure: None, stage: None })
                    }
                    _ => return None,
                }
            }
            "err" => {
                v.error = Some(*FAULTS.iter().find(|f| f.code == val)?);
                v.fault_seq = 1;
            }
            // `gate=ok|set|<code>[:<secs>]`: the gate's answer, that many seconds after the row (default 1; a browser
            // sign-in only with a delay, else it waits)
            "gate" => {
                let out = match p[0] {
                    "ok" => GateOut::Ok,
                    "set" => GateOut::Set,
                    c => GateOut::Fault(*FAULTS.iter().find(|f| f.code == c)?),
                };
                let delay = p.get(1).and_then(|s| s.parse::<i64>().ok());
                TEST_GATE.with(|g| *g = Some((delay, out, 0)));
            }
            // `joinerr=<code>`: Start on the ladder's select is refused with that fault (else it searches)
            "joinerr" => TEST_JOIN_ERR.with(|t| *t = FAULTS.iter().find(|f| f.code == val).copied()),
            // `verdict=<state>:<me>-<opp>:<won 1|0>[:forfeit]`: the site's word on the set when it is asked
            "verdict" => {
                let (a, b) = p.get(1)?.split_once('-')?;
                let v2 = Verdict { set_id: 1, word: verdict_word(p[0]), wins: [a.parse().ok()?, b.parse().ok()?], won: p.get(2).map(|w| *w == "1"), forfeit: p.get(3) == Some(&"forfeit"), kind: verdict_kind(p[0]), over: state_is_over(p[0]) };
                TEST_VERDICT.with(|t| *t = Some(v2));
            }
            "connect" => want_connect = val == "1",
            // `stage=<game>:me|opp|none:<secs>:<excluded,..>[:<chosen>]`: the matched set's stage rule (the pick
            // screen's screenshots), the clock from now
            "stage" => {
                let Queue::Matched(m) = &mut v.queue else { return None };
                let picker = match *p.get(1)? {
                    "me" => Some(crate::ladder_stage::Picker::Me),
                    "opp" => Some(crate::ladder_stage::Picker::Opponent),
                    _ => None,
                };
                let excluded = p.get(3).map_or_else(Vec::new, |e| e.split(',').filter_map(|x| x.parse().ok()).collect());
                let chosen = p.get(4).and_then(|c| c.parse().ok());
                m.stage = Some(crate::ladder_stage::StageRule { rule: crate::ladder_stage::RULE.into(), rev: 1, game: p[0].parse().ok()?, chosen, picker, deadline: Some(now + p.get(2)?.parse::<i64>().ok()?), excluded });
            }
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
/// TEST ONLY: the gate's answer (`gate=`): its delay, the answer, and when it is due once the row was picked (0: not yet).
#[cfg(not(feature = "real-net"))]
static TEST_GATE: melee_engine::arena::SysStatic<Option<(Option<i64>, GateOut, i64)>> = melee_engine::arena::SysStatic::new(|| None);
/// TEST ONLY: the set's verdict (`verdict=`), given when the game asks for it.
#[cfg(not(feature = "real-net"))]
static TEST_VERDICT: melee_engine::arena::SysStatic<Option<Verdict>> = melee_engine::arena::SysStatic::new(|| None);
/// TEST ONLY: Start's refusal (`joinerr=`).
#[cfg(not(feature = "real-net"))]
static TEST_JOIN_ERR: melee_engine::arena::SysStatic<Option<Fault>> = melee_engine::arena::SysStatic::new(|| None);
/// The view is the test hook's (no thread, no network).
#[cfg(not(feature = "real-net"))]
static TEST_MODE: AtomicBool = AtomicBool::new(false);

/// TEST ONLY: a command against the pinned view, as the worker would answer it (the gate, its cancel, the verdict).
#[cfg(not(feature = "real-net"))]
fn test_cmd(v: &mut View, c: Cmd) {
    let now = auth::now_unix();
    match c {
        Cmd::Gate => {
            if !matches!(v.acct, Acct::SignedIn { .. }) {
                v.acct = Acct::SigningIn;
                v.sign_in_until = now + auth::SIGN_IN_WITHIN.as_secs() as i64;
            }
            let browser = v.acct == Acct::SigningIn;
            TEST_GATE.with(|g| {
                if let Some((delay, _, due)) = g.as_mut() {
                    *due = match (delay, browser) {
                        (Some(d), _) => now + *d,
                        (None, true) => i64::MAX,
                        (None, false) => now + 1,
                    };
                }
            });
        }
        Cmd::CancelSignIn if v.acct == Acct::SigningIn => {
            v.acct = Acct::SignedOut;
            v.error = Some(A01);
            v.fault_seq += 1;
            v.gate_out = GateOut::Fault(A01);
            v.gate_seq += 1;
        }
        Cmd::Verdict(set) | Cmd::Forfeit(set) | Cmd::Claim(set) => v.verdict = TEST_VERDICT.with(|t| t.map(|x| Verdict { set_id: set, ..x })),
        Cmd::Join => match TEST_JOIN_ERR.with(|t| *t) {
            Some(f) => {
                v.error = Some(f);
                v.fault_seq += 1;
            }
            None if matches!(v.queue, Queue::Idle) => v.queue = Queue::Queued { joined_at: now },
            None => {}
        },
        Cmd::Leave if matches!(v.queue, Queue::Queued { .. }) => v.queue = Queue::Idle,
        // the pinned view's site takes any pick of an open stage, refuses the excluded one (dsr)
        Cmd::StagePick { set, game, stage, .. } => {
            use crate::ladder_stage as ls;
            let mut outcome = ls::Outcome::Refused(ls::Refusal::NotYourTurn);
            if let Queue::Matched(m) = &mut v.queue {
                if let Some(r) = m.stage.as_mut().filter(|r| r.my_pick()) {
                    if r.excluded.contains(&stage) {
                        outcome = ls::Outcome::Refused(ls::Refusal::Dsr);
                    } else {
                        *r = ls::StageRule { chosen: Some(stage), picker: None, deadline: None, excluded: Vec::new(), rev: r.rev + 1, ..r.clone() };
                        outcome = ls::Outcome::Accepted;
                    }
                }
            }
            let seq = v.stage_pick.map_or(1, |a| a.seq.wrapping_add(1));
            v.stage_pick = Some(ls::PickAnswer { set, game, stage, outcome, seq });
        }
        _ => {}
    }
    log(&format!("test view: {c:?}"));
}

/// TEST ONLY: apply a due `after=` transition to the pinned view (a matched state offers its connect, as the worker's
/// `apply` would).
#[cfg(not(feature = "real-net"))]
fn test_view_now(v: &mut View) {
    let gate = TEST_GATE.with(|g| match g.as_ref() {
        Some(&(_, out, due)) if due != 0 && auth::now_unix() >= due => {
            *g = None;
            Some(out)
        }
        _ => None,
    });
    if let Some(out) = gate {
        if v.acct == Acct::SigningIn && !matches!(out, GateOut::Fault(_)) {
            v.acct = Acct::SignedIn { name: "Maple".into(), code: Some("MAPL#1".into()) };
        }
        if let GateOut::Fault(f) = out {
            if v.acct == Acct::SigningIn {
                v.acct = Acct::SignedOut;
            }
            v.error = Some(f);
            v.fault_seq += 1;
        }
        v.gate_out = out;
        v.gate_seq += 1;
        log(&format!("test view: the gate answers {out:?}"));
    }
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
    if c == Cmd::SignOut || c == Cmd::CancelSignIn {
        // the browser wait reads this flag (the worker itself is inside the wait)
        h.cancel.store(true, Ordering::SeqCst);
    }
    #[cfg(not(feature = "real-net"))]
    if TEST_MODE.load(Ordering::Relaxed) {
        let _s = melee_engine::arena::SysScope::enter();
        if let Ok(mut v) = h.view.lock() {
            test_cmd(&mut v, c);
        }
        return;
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
    if !connect_allowed(c.set_id) {
        log(&format!("set {}: its set-over screen came: not connected again", c.set_id));
        return None;
    }
    let (wins, best_of) = match &g.queue {
        Queue::Matched(m) if m.set_id == c.set_id => (m.wins, m.best_of),
        _ => ([0, 0], 3),
    };
    let bracket = matches!(&g.queue, Queue::Matched(m) if m.set_id == c.set_id && m.event.is_some());
    drop(g);
    SET_BRACKET.store(bracket, Ordering::Relaxed);
    IN_SET.store(c.set_id, Ordering::Relaxed);
    // the game numbers are read from disk here, in the menus, not at a game's start (ladder_live's peek)
    let _ = peek_game_no(c.set_id);
    tally_start(c.set_id, wins, best_of);
    let _s = melee_engine::arena::SysScope::enter();
    CUR_CONNECT.with(|k| *k = Some(c.clone()));
    Some(c)
}

/// The set connected for is a bracket set's row (its games are not pushed live: ladder_live.rs).
static SET_BRACKET: AtomicBool = AtomicBool::new(false);

/// The ladder set this client plays now, for the live push (ladder_live.rs): (set id, a bracket set's, the opponent's
/// connect code). None outside a set.
pub fn live_target() -> Option<(i64, bool, String)> {
    let c = last_connect()?;
    Some((c.set_id, SET_BRACKET.load(Ordering::Relaxed), c.code))
}

/// The number the next game of `set_id` will get at its upload ([`next_game_no`]), not counted yet.
pub fn peek_game_no(set_id: i64) -> i64 {
    let _s = melee_engine::arena::SysScope::enter();
    COUNTS.with(|g| {
        let c = g.get_or_insert_with(|| spool::dir().map(|d| spool::load_counts(&d)).unwrap_or_default());
        c.iter().find(|x| x.0 == set_id).map_or(1, |x| x.1 + 1)
    })
}

/// The bearer token the ladder thread last used (refreshed by its calls), for the live push's thread. Never logged.
static BEARER: Mutex<Option<String>> = Mutex::new(None);

pub fn bearer_now() -> Option<String> {
    BEARER.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The connect of the set being played (kept for the between-games wait's re-dial).
static CUR_CONNECT: melee_engine::arena::SysStatic<Option<Connect>> = melee_engine::arena::SysStatic::new(|| None);
/// The set's connect again (the same opponent's code and stages), while the set is on.
pub fn last_connect() -> Option<Connect> {
    let _s = melee_engine::arena::SysScope::enter();
    CUR_CONNECT.with(|k| k.clone()).filter(|c| c.set_id == IN_SET.load(Ordering::Relaxed) && c.set_id != 0 && connect_allowed(c.set_id))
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
    UPLOAD_NOTE.store(0, Ordering::Relaxed);
    LAST_DROP.store(0, Ordering::Relaxed);
    PROJ_SET.store(0, Ordering::Relaxed);
    // a set connected anew (a reused id too) has had no set-over screen yet
    *OVER.lock().unwrap_or_else(|e| e.into_inner()) = Over::default();
}

/// The site's end of a set, latched until the set-over screen takes it ([`take_over`]): `end_set` does not clear it.
/// The overlay's `ui_tick` runs before the step and ends the set here as soon as the queue answer leaves `matched`;
/// read from `set_id` / `set_decided` alone, that end was lost before `ladder_ranked_tick` saw it (no set-over screen,
/// the select left linked on Direct, its link taken for another online game).
#[derive(Clone, Copy, Default)]
struct Over {
    /// The set the site said is over, and the best known score then (`[me, opponent]`), until the screen takes it.
    latched: Option<(i64, [i64; 2])>,
    /// The set whose set-over screen came: a later word about it latches nothing (one screen per set).
    shown: i64,
}
static OVER: Mutex<Over> = Mutex::new(Over { latched: None, shown: 0 });
/// The set whose set-over screen came (0: none): never connected or dialled again until the site lets its id go
/// (Dec 8: a set-over screen, then the same set dialled again). Unlike `Over::shown`, a connect does not reset it.
static OVER_SHOWN: AtomicI64 = AtomicI64::new(0);

/// A connect or re-dial of `set` may go (pure on the statics, tested): not once its set-over screen came.
pub fn connect_allowed(set: i64) -> bool {
    set == 0 || OVER_SHOWN.load(Ordering::Relaxed) != set
}

/// The site let `set`'s id go (it left `matched`): the same id later is a new set.
fn set_released(set: i64) {
    let _ = OVER_SHOWN.compare_exchange(set, 0, Ordering::Relaxed, Ordering::Relaxed);
}

/// The site said this set is over and its set-over screen has not come yet: the set and its best known score.
pub fn over_latched() -> Option<(i64, [i64; 2])> {
    OVER.lock().unwrap_or_else(|e| e.into_inner()).latched
}

/// The set-over screen of `set` comes: its latched score if the site's end was latched (taken), and no later word
/// about it latches again.
pub fn take_over(set: i64) -> Option<[i64; 2]> {
    if set != 0 {
        OVER_SHOWN.store(set, Ordering::Relaxed);
    }
    let mut o = OVER.lock().unwrap_or_else(|e| e.into_inner());
    o.shown = set;
    // (another set's latch is left alone)
    if o.latched.is_some_and(|l| l.0 == set) {
        o.latched.take().map(|l| l.1)
    } else {
        None
    }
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
        let best = projected().unwrap_or(wins);
        let mut o = OVER.lock().unwrap_or_else(|e| e.into_inner());
        // (checked again under the lock: a new set's connect, `tally_start`, may have come meanwhile)
        if o.shown != set_id && set_id == TALLY_SET.load(Ordering::Relaxed) {
            o.latched = Some((set_id, best));
        }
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
    // the site excluded the game: it will never be counted, so its projection goes (Dec 8: an excluded game kept a
    // projection of [0, 2] that nothing would ever count). A game held or counted keeps it until the score has it.
    if j.and_then(|j| j.get("state")).and_then(Json::str) == Some("excluded") && set_id != 0 && set_id == PROJ_SET.load(Ordering::Relaxed) {
        PROJ_SET.store(0, Ordering::Relaxed);
    }
}

/// Online set games ended here since the start (any end: a win, a drop, a desync), for the bracket procedure's check
/// that the `ready` it locked in for was played (ladder_ranked.rs).
static GAMES_ENDED: AtomicU32 = AtomicU32::new(0);

pub fn games_ended() -> u32 {
    GAMES_ENDED.load(Ordering::Relaxed)
}

/// The last online set game ended here had a winner (a desync or a drop has none: Slippi replays that game, and the
/// site's procedure stays on its number). The bracket procedure's check that the site's game number moved on.
static LAST_GAME_WON: AtomicBool = AtomicBool::new(false);

pub fn last_game_won() -> bool {
    LAST_GAME_WON.load(Ordering::Relaxed)
}

/// The set whose last game the site answered `excluded` (not counted: played again on the same number), since the
/// last take (0: none). The bracket procedure lets the select lock in on that number again.
static GAME_EXCLUDED: AtomicI64 = AtomicI64::new(0);
/// The number of the last game queued for upload in this process (0: none yet, a relaunched process: a spooled game
/// resumed is taken as the last one).
static LATEST_JOB: AtomicI64 = AtomicI64::new(0);

/// The set of an `excluded` answer about its last game, taken once.
pub fn take_game_excluded() -> Option<i64> {
    Some(GAME_EXCLUDED.swap(0, Ordering::Relaxed)).filter(|&s| s != 0)
}

/// An upload's answer `state` for game `game_no` of set `set_id` (tested): `excluded` about the last game queued here
/// marks it not counted (an older game's late answer is not about the lock-in in hand: review).
fn note_upload_state(set_id: i64, game_no: i64, state: Option<&str>) {
    let latest = LATEST_JOB.load(Ordering::Relaxed);
    if state == Some("excluded") && set_id != 0 && (latest == 0 || latest == game_no) {
        GAME_EXCLUDED.store(set_id, Ordering::Relaxed);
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
    LAST_GAME_WON.store(won >= 0, Ordering::Relaxed);
    GAMES_ENDED.fetch_add(1, Ordering::Relaxed);
    let Some(t) = tally() else { return };
    log(&format!("set {}: a game ended (winner port {won}, this side {local}); the site's score is {}-{} until it answers", IN_SET.load(Ordering::Relaxed), t[0], t[1]));
    // what the site will most likely say: only for showing this game's results and waiting for the site's word
    // (set_goes_on), never for leaving the set (the set-over screen waits for the site; ladder_ranked.rs)
    let p = project(t, won, local);
    PROJ_ME.store(p[0], Ordering::Relaxed);
    PROJ_OPP.store(p[1], Ordering::Relaxed);
    PROJ_SET.store(IN_SET.load(Ordering::Relaxed), Ordering::Relaxed);
}

/// The score with the last game added (pure, tested): `won` the winning port (-1 none), `local` this side's.
pub fn project(t: [i64; 2], won: i32, local: i32) -> [i64; 2] {
    match won {
        w if w < 0 => t,
        w if w == local => [t[0] + 1, t[1]],
        _ => [t[0], t[1] + 1],
    }
}

static PROJ_SET: AtomicI64 = AtomicI64::new(0);
static PROJ_ME: AtomicI64 = AtomicI64::new(0);
static PROJ_OPP: AtomicI64 = AtomicI64::new(0);

/// The score with the last game in, until the site has counted it (`[me, opponent]`).
pub fn projected() -> Option<[i64; 2]> {
    let s = PROJ_SET.load(Ordering::Relaxed);
    let p = [PROJ_ME.load(Ordering::Relaxed), PROJ_OPP.load(Ordering::Relaxed)];
    let t = tally()?;
    (s != 0 && s == IN_SET.load(Ordering::Relaxed) && p[0] + p[1] > t[0] + t[1]).then_some(p)
}

/// The last game most likely decided the set (the site's score plus that game). Only for showing it: the set ends
/// and its link goes only on the SITE's word (`set_decided`; Dec 8: a projection over a game the site excluded
/// ended the set on one side and dropped the link the other was locked in on).
pub fn projected_over() -> bool {
    projected().is_some_and(|p| decided(p, TALLY_BEST_OF.load(Ordering::Relaxed)))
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
    melee_modes::tu::slippi_css::set_ladder_set_stage(melee_modes::tu::slippi_css::SetStage::Off);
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
    /// The site's account id of the signed-in player (`/me`), for the set's verdict.
    me_id: Option<i64>,
    /// The bearer token for the procedure thread (refreshed by this thread's calls).
    proc_token: Arc<Mutex<Option<String>>>,
    /// The upload on the upload thread (set, game), if one is.
    inflight: Option<(i64, i64)>,
}

/// The set `before` showed as matched and `q` no longer does (pure, tested): it is over on the site, and the same id
/// seen matched again later is a new set (a site reset reuses ids). A `waiting` for the same set, or the same set
/// still matched (its score moving, a rejoin) is not an end; the same id with another opponent is.
fn set_left_matched(before: &Queue, q: &Queue) -> Option<i64> {
    let Queue::Matched(b) = before else { return None };
    match q {
        Queue::Matched(m) if m.set_id == b.set_id && m.opponent_code == b.opponent_code => None,
        Queue::Waiting(w) if w.set_id == b.set_id && w.opponent_code == b.opponent_code => None,
        _ => Some(b.set_id),
    }
}

impl Worker {
    fn new(view: Arc<Mutex<View>>, cancel: Arc<AtomicBool>) -> Worker {
        Worker { view, cancel, oidc: None, acc: None, base: ladder_api::base(), in_match: false, busy: false, offered: Vec::new(), me_id: None, proc_token: Arc::new(Mutex::new(None)), inflight: None }
    }

    /// A fault: its code in the log, the view's error (the F1 Status shows the code, screens the reason).
    fn fault(&self, f: Fault, why: &str) {
        log(&format!("{} {} ({why})", f.code, f.reason));
        self.set(|v| {
            v.error = Some(f);
            v.fault_seq = v.fault_seq.wrapping_add(1);
        });
    }

    /// The gate's answer.
    fn gate_done(&self, o: GateOut) {
        if let GateOut::Fault(f) = o {
            self.fault(f, "the gate");
        }
        log(&format!("gate: {o:?}"));
        self.set(|v| {
            v.gate_out = o;
            v.gate_seq = v.gate_seq.wrapping_add(1);
        });
    }

    /// The gate's account check (`/me`, at most the API's timeout; the game gives up at 10 s): a member with a code
    /// linked (linked now from the Slippi login when missing) and nothing refused; a pairing or set ready goes straight
    /// on. A revoked sign-in starts the browser sign-in instead (T01 -> the browser).
    fn gate_check(&mut self) {
        let out = match self.api("GET", "/ladder/api/me", None) {
            Err(_) if self.acc.is_none() && self.oidc.is_some() => {
                log("T01: the stored sign-in was revoked: the browser sign-in again");
                return self.sign_in(true);
            }
            Err(e) => {
                log(&format!("network: {e}"));
                GateOut::Fault(N01)
            }
            Ok((200, Some(j))) if j.get("account_id").and_then(Json::num).is_some() => {
                let name = j.get("name").and_then(Json::str).map(|s| ladder_api::clean(s, 24)).unwrap_or_default();
                let code = j.get("code").and_then(Json::str).map(str::to_string);
                self.me_id = j.get("account_id").and_then(Json::num).map(|n| n as i64);
                let member = j.get("member") != Some(&Json::Bool(false));
                let q = j.get("queue").and_then(parse_queue).unwrap_or(Queue::Idle);
                self.set(|v| {
                    v.acct = Acct::SignedIn { name, code: code.clone() };
                    v.error = None;
                });
                self.apply(q.clone());
                if !member {
                    GateOut::Fault(A08)
                } else if let Some(f) = if code.is_none() { self.link_code() } else { None } {
                    GateOut::Fault(f)
                } else {
                    match &q {
                        Queue::Cooldown { .. } => GateOut::Fault(Q02),
                        Queue::Matched(m) if m.ruleset.as_ref().is_some_and(|r| !r.direct_can_play()) => GateOut::Fault(Q03),
                        Queue::Matched(_) | Queue::Waiting(_) => GateOut::Set,
                        _ => GateOut::Ok,
                    }
                }
            }
            Ok((200, Some(_))) | Ok((401, _)) => GateOut::Fault(A07),
            Ok((200, None)) => GateOut::Fault(N03),
            Ok((s, j)) => GateOut::Fault(refusal_fault(j.as_ref().and_then(|j| j.get("code")).and_then(Json::str), s)),
        };
        self.gate_done(out);
    }

    /// The account has no connect code: link the Slippi login's (the gate). `Some`: why it could not be.
    fn link_code(&mut self) -> Option<Fault> {
        let Some(c) = Self::slippi_code() else { return Some(A09) };
        let body = format!("{{\"code\":{}}}", melee_net::slippi_mm::quote(&c));
        match self.api("POST", "/ladder/api/link", Some(&body)) {
            Ok((204, _)) => {
                log("the Slippi connect code is linked");
                self.set(|v| {
                    if let Acct::SignedIn { code, .. } = &mut v.acct {
                        *code = Some(c.clone());
                    }
                });
                None
            }
            Ok((s, j)) => Some(refusal_fault(j.as_ref().and_then(|j| j.get("code")).and_then(Json::str), s)),
            Err(_) => Some(N01),
        }
    }

    /// The site's word on a set that ended here: what is queued goes first, then `GET /ladder/api/sets/{id}`.
    fn verdict(&mut self, set: i64) {
        self.upload_all();
        if JOBS.with(|j| j.iter().any(|x| x.set_id == set)) && UPLOAD_NOTE.load(Ordering::Relaxed) == 0 {
            UPLOAD_NOTE.store(1, Ordering::Relaxed);
        }
        if self.me_id.is_none() {
            self.fetch_me();
        }
        let me = self.me_id.unwrap_or(-1);
        match self.api("GET", &format!("/ladder/api/sets/{set}"), None) {
            Ok((200, Some(j))) => match parse_verdict(set, &j, me) {
                Some(v) => {
                    // the site's word that the set is over: the id seen matched again is a new set (review: a reused
                    // id with no non-matched poll between kept the old mark)
                    if j.get("state").and_then(Json::str).is_some_and(state_is_over) {
                        self.offered.retain(|&x| x != set);
                    }
                    log(&format!("set {set}: the set's word: HTTP 200, {} {}-{} (won {:?}{})", v.word, v.wins[0], v.wins[1], v.won, if v.forfeit { ", a forfeit" } else { "" }));
                    if v.over {
                        // the site's word that the set is over ends it here (the set-over screen's latch)
                        site_says(set, v.wins, j.get("state").and_then(Json::str));
                    }
                    self.set(|x| x.verdict = Some(v));
                }
                None => self.fault(N03, "the set's answer"),
            },
            Ok((s, _)) if s >= 500 => self.fault(N02, "the set's answer"),
            Ok((s, _)) => log(&format!("set {set}: the set's word: HTTP {s}")),
            Err(e) => {
                log(&format!("set {set}: the set's word: {e}"));
                self.fault(N01, &e);
            }
        }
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
        {
            // the procedure's long poll: its own thread and HTTP connections, never this one's (ladder_client G2)
            let (v, t, base) = (self.view.clone(), self.proc_token.clone(), self.base.clone());
            let _ = std::thread::Builder::new().name("ladder-proc".into()).spawn(move || proc_loop(v, t, base));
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
            let poll = poll_every(self.in_match, self.signed_in(), &self.get().queue);
            // a kept upload's next try may come before the next poll (it wakes for the upload alone)
            let up = if self.inflight.is_none() && !self.in_match && self.signed_in() { JOBS.with(|j| next_due_in(j, Instant::now())) } else { None };
            let (wait, upload_only) = match up {
                Some(u) if u < poll => (u.max(Duration::from_secs(1)), true),
                _ => (poll, false),
            };
            // a skin report's next try may come first too (it never waits for a poll); a fight holds it back, as it
            // holds the uploads: it goes when the fight ends (Cmd::InMatch(false))
            let rep = if self.in_match { None } else { REPORTS.with(|q| q.next_due_in(Instant::now())) };
            let (wait, upload_only) = match rep {
                Some(r) if r < wait => (r.max(Duration::from_millis(200)), upload_only),
                _ => (wait, upload_only),
            };
            match rx.recv_timeout(wait) {
                Ok(c) => self.handle(c),
                Err(RecvTimeoutError::Timeout) if upload_only => {
                    self.reports_step();
                    self.upload_all()
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.reports_step();
                    self.tick()
                }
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
            Cmd::SignIn if self.acc.is_some() && !matches!(self.get().acct, Acct::SigningIn) => {
                log("already signed in: no new browser sign-in");
            }
            Cmd::SignIn => self.sign_in(false),
            Cmd::Gate if self.acc.is_some() => self.gate_check(),
            Cmd::Gate => self.sign_in(true),
            // the wait itself read the cancel flag (`send`); nothing more to do here
            Cmd::CancelSignIn => self.cancel.store(false, Ordering::SeqCst),
            Cmd::Forfeit(set) => {
                match self.api("POST", &format!("/ladder/api/sets/{set}/forfeit"), Some("{}")) {
                    Ok((200, j)) => {
                        log(&format!("set {set}: the forfeit: HTTP 200, forfeited on the site"));
                        site_says_from_upload(set, j.as_ref());
                    }
                    Ok((s, j)) => log(&format!("set {set}: the forfeit: HTTP {s} {}: not taken", j.as_ref().and_then(|j| j.get("code")).and_then(Json::str).unwrap_or("-"))),
                    Err(e) => {
                        log(&format!("set {set}: the forfeit: {e}"));
                        self.fault(N01, &e);
                    }
                }
                self.verdict(set);
            }
            Cmd::Verdict(set) => self.verdict(set),
            Cmd::Claim(set) => {
                // the set's kept games are due now (their backoff skipped), then its word
                let now = Instant::now();
                JOBS.with(|j| j.iter_mut().filter(|x| x.set_id == set).for_each(|x| x.next_at = Some(now)));
                log(&format!("set {set}: the forfeit claim: the wait ran out; its games go up, then the site's word"));
                self.verdict(set);
            }
            Cmd::Back(set) => match self.api("POST", &format!("/ladder/api/sets/{set}/back"), Some("{}")) {
                Ok((204, _)) => log(&format!("set {set}: back together: the site's wait is over")),
                Ok((s, _)) => log(&format!("set {set}: the site's wait: HTTP {s}")),
                Err(e) => log(&format!("set {set}: the site's wait: {e}")),
            },
            Cmd::Busy(b) => self.busy = b,
            Cmd::SignOut if IN_SET.load(Ordering::Relaxed) != 0 => {
                // a set is on: its games are this account's (G06), the sign-out waits for the set's end
                self.cancel.store(false, Ordering::SeqCst);
                self.fault(G06, "sign out during a set");
            }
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
                *BEARER.lock().unwrap_or_else(|e| e.into_inner()) = None;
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
                    self.reports_step();
                    self.upload_all();
                }
            }
            Cmd::Upload => self.upload_all(),
            Cmd::SkinReport => self.reports_step(),
            Cmd::Uploaded => {
                let done: Vec<UpDone> = std::mem::take(&mut *UP_DONE.lock().unwrap_or_else(|e| e.into_inner()));
                for d in done {
                    self.upload_done(d);
                }
                self.upload_all();
            }
            Cmd::ProcMove { set, rev, game_no, kind, value } => {
                let body = crate::ladder_proc::move_body(rev, game_no, kind, value);
                let path = format!("/ladder/api/sets/{set}/procedure/moves");
                match self.api_h("POST", &path, Some(&body), &proc_headers()) {
                    Ok((200, Some(j))) => {
                        log(&format!("procedure: set {set} game {game_no}: {kind} {value} accepted"));
                        self.proc_state(&j);
                    }
                    Ok((409, Some(j))) => {
                        let code = j.get("code").and_then(Json::str).unwrap_or("-");
                        log(&format!("P01 procedure: set {set} game {game_no}: {kind} {value} refused ({code}): the site's state replaces ours"));
                        if let Some(st) = j.get("state") {
                            self.proc_state(st);
                        }
                    }
                    Ok((s, j)) => log(&format!("procedure: set {set}: {kind} {value}: HTTP {s} {}", j.as_ref().and_then(|j| j.get("code")).and_then(Json::str).unwrap_or("-"))),
                    Err(e) => self.fault(N01, &e),
                }
            }
            Cmd::StagePick { set, rev, game, stage } => {
                use crate::ladder_stage as ls;
                let body = ls::pick_body(rev, game, stage);
                let path = format!("/ladder/api/sets/{set}/procedure/moves");
                let r = self.api_h("POST", &path, Some(&body), &proc_headers());
                let (outcome, state) = match &r {
                    Ok((200, Some(j))) => (ls::Outcome::Accepted, Some(j)),
                    Ok((409, Some(j))) => (ls::Outcome::Refused(ls::refusal(j.get("code").and_then(Json::str))), j.get("state")),
                    _ => (ls::Outcome::Failed, None),
                };
                match &r {
                    Ok((200, _)) => log(&format!("stage rule: set {set} game {game}: pick {stage} accepted")),
                    Ok((409, j)) => log(&format!("P02 stage rule: set {set} game {game}: pick {stage} refused ({})", j.as_ref().and_then(|j| j.get("code")).and_then(Json::str).unwrap_or("-"))),
                    Ok((s, _)) => log(&format!("P02 stage rule: set {set} game {game}: pick {stage}: HTTP {s}")),
                    Err(e) => log(&format!("P02 stage rule: set {set} game {game}: pick {stage}: {e}")),
                }
                // the answer's state (a 200's, a 409's) is the set's newest: the rule held takes it at once, in the same
                // write as the answer (the game thread never sees the chosen stage without the pick that chose it)
                let st = state.cloned();
                self.set(|v| {
                    if let (Some(st), Queue::Matched(m)) = (&st, &mut v.queue) {
                        if let Some(rule) = m.stage.as_mut().filter(|_| m.set_id == set) {
                            ls::fold_answer(rule, st);
                        }
                    }
                    let seq = v.stage_pick.map_or(1, |a| a.seq.wrapping_add(1));
                    v.stage_pick = Some(ls::PickAnswer { set, game, stage, outcome, seq });
                });
                // the queue's status again now: the site's own word on the pick, the clock, the exclusion
                self.poll();
            }
            Cmd::ProcKeep { set, game } => match self.api_h("POST", &format!("/ladder/api/sets/{set}/games/{game}/keep"), Some("{}"), &proc_headers()) {
                Ok((204, _)) => log(&format!("procedure: set {set}: game {game} kept on its stage")),
                Ok((s, _)) => log(&format!("procedure: set {set}: keep game {game}: HTTP {s}")),
                Err(e) => log(&format!("procedure: set {set}: keep game {game}: {e}")),
            },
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

    /// The browser sign-in (`gate`: the Ladder row's, which then checks the account and answers the gate).
    fn sign_in(&mut self, gate: bool) {
        let Some(oidc) = self.oidc.clone() else {
            self.fault(N01, "no issuer");
            if gate {
                self.gate_done(GateOut::Fault(N01));
            }
            return;
        };
        self.cancel.store(false, Ordering::SeqCst);
        self.set(|v| {
            v.acct = Acct::SigningIn;
            v.error = None;
            v.sign_in_until = auth::now_unix() + auth::SIGN_IN_WITHIN.as_secs() as i64;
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
                if gate {
                    self.gate_check();
                } else {
                    self.fetch_me();
                }
                self.install_key();
                self.resume_spool();
            }
            Err(e) => {
                log(&format!("sign-in: {e}"));
                let f = sign_in_fault(&e);
                self.set(|v| v.acct = Acct::SignedOut);
                self.fault(f, "sign-in");
                if gate {
                    self.gate_done(GateOut::Fault(f));
                }
            }
        }
        self.cancel.store(false, Ordering::SeqCst);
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
                    *BEARER.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    self.acc = None;
                    self.set(|v| *v = View { fault_seq: v.fault_seq, gate_seq: v.gate_seq, ..View::default() });
                    // T01: at the next menu, the online menu says so (ladder_ranked.rs)
                    self.fault(T01, "refresh: invalid_grant");
                    return None;
                }
                Err(TokenErr::Failed(e)) => {
                    log(&format!("refresh: {e}"));
                    self.fault(N01, "refresh");
                    // an unexpired token may still work
                    if acc.expires_at <= auth::now_unix() {
                        return None;
                    }
                }
            }
        }
        let t = self.acc.as_ref()?.bearer().map(str::to_string);
        if let Ok(mut g) = self.proc_token.lock() {
            g.clone_from(&t);
        }
        BEARER.lock().unwrap_or_else(|e| e.into_inner()).clone_from(&t);
        t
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

    /// [`Self::api`] with extra request headers (the procedure's `X-Procedure-Steps`).
    fn api_h(&mut self, method: &str, path: &str, body: Option<&str>, headers: &[(&str, String)]) -> Result<(u16, Option<Json>), String> {
        let base = self.base.clone();
        let call = |t: &str| {
            let b = body.unwrap_or("");
            ladder_api::call_raw(&base, method, path, t, if b.is_empty() { "" } else { "application/json" }, headers, b.as_bytes())
        };
        let t = self.token().ok_or("signed out")?;
        let r = call(&t)?;
        if r.0 != 401 {
            return Ok(r);
        }
        if let Some(a) = self.acc.as_mut() {
            a.expires_at = 0;
        }
        let t = self.token().ok_or("signed out")?;
        call(&t)
    }

    /// A procedure state from a move's answer (200, or a 409's `state`): it replaces the view's when it is newer.
    fn proc_state(&self, j: &Json) {
        if let Some(st) = crate::ladder_proc::parse(j) {
            store_proc(&self.view, st);
        }
    }

    fn offline(&self, e: &str) {
        self.fault(N01, e);
    }

    fn refused(&self, status: u16, j: Option<&Json>) {
        let code = j.and_then(|j| j.get("code")).and_then(Json::str);
        self.fault(refusal_fault(code, status), &format!("refused: HTTP {status} {}", code.unwrap_or("-")));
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
                self.me_id = j.get("account_id").and_then(Json::num).map(|n| n as i64);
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
                self.fault(A07, "/me");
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

    /// Start the next due upload (not during a fight: no network then; between the games of a set they go). One at a
    /// time, on its own thread: a slow route takes minutes for a replay, and this thread keeps polling, sending the
    /// procedure's moves and the set's `back` meanwhile. Its answer comes back as [`Cmd::Uploaded`].
    /// Post the due skin reports (skin_report.rs, amendment A7 §1): 204 done, other 4xx dropped with one line, 429 /
    /// 5xx / no answer again later (Retry-After honoured), given up once the set is over. On this thread only.
    fn reports_step(&mut self) {
        if REPORTS.with(|q| q.is_empty()) || self.in_match {
            return;
        }
        let live = |set: i64| IN_SET.load(Ordering::Relaxed) == set;
        let Some(t) = self.token() else {
            // no token (signed out, a refresh failing): drop what belongs to a finished set and wait a while, rather
            // than waking every moment to ask for a token again
            let lines = REPORTS.with(|q| q.without_token(Instant::now(), &live, Duration::from_secs(60)));
            for l in lines {
                log(&l);
            }
            return;
        };
        let base = self.base.clone();
        let mut q = REPORTS.with(std::mem::take);
        let lines = q.step(Instant::now(), &live, &mut |body| ladder_api::call_answer(&base, "POST", "/ladder/api/skins/report", &t, Some(body)));
        REPORTS.with(|r| {
            // reports queued meanwhile stay
            let mut fresh = std::mem::take(r);
            *r = q;
            r.absorb(&mut fresh);
        });
        for l in lines {
            log(&l);
        }
    }

    fn upload_all(&mut self) {
        if !upload_due(self.in_match, true) || !self.signed_in() || self.inflight.is_some() || PROC_FIGHT.load(Ordering::Relaxed) {
            return;
        }
        let now = Instant::now();
        let Some((set_id, game_no)) = JOBS.with(|j| j.iter().find(|x| job_due(x, now)).map(|x| (x.set_id, x.game_no))) else { return };
        match self.upload_request(set_id, game_no) {
            Ok(r) => {
                self.inflight = Some((set_id, game_no));
                let base = self.base.clone();
                let spawned = std::thread::Builder::new().name("ladder-upload".into()).spawn(move || {
                    let t0 = Instant::now();
                    let headers: Vec<(&str, String)> = r.headers.iter().map(|(k, v)| (*k, v.clone())).collect();
                    let stop = || PROC_FIGHT.load(Ordering::Relaxed);
                    let res = ladder_api::upload(&base, "/ladder/api/games", &r.bearer, "application/octet-stream", &headers, &r.body, &ladder_api::UPLOAD, &stop);
                    let d = UpDone { set_id: r.set_id, game_no: r.game_no, end: r.end, bytes: r.body.len(), elapsed: t0.elapsed(), res };
                    UP_DONE.lock().unwrap_or_else(|e| e.into_inner()).push(d);
                    wake(Cmd::Uploaded);
                });
                if let Err(e) = spawned {
                    log(&format!("set {set_id}: game {game_no}: no upload thread: {e}"));
                    self.inflight = None;
                    self.job_failed(set_id, game_no, now);
                }
            }
            Err(why) => {
                log(&format!("set {set_id}: game {game_no} not sent: {why}"));
                self.job_failed(set_id, game_no, now);
            }
        }
    }

    /// A try that got no answer about the game: kept (memory and spool), due again after the backoff.
    fn job_failed(&mut self, set_id: i64, game_no: i64, now: Instant) {
        let next = JOBS.with(|j| {
            j.iter_mut().find(|x| x.set_id == set_id && x.game_no == game_no).map(|x| {
                retry_later(x, now);
                (x.tries, retry_after(x.tries))
            })
        });
        if let Some((tries, wait)) = next {
            log(&format!("set {set_id}: game {game_no} is not uploaded yet (kept; try {} in {} s)", tries + 1, wait.as_secs()));
        }
        if set_id == TALLY_SET.load(Ordering::Relaxed) && UPLOAD_NOTE.load(Ordering::Relaxed) == 0 {
            UPLOAD_NOTE.store(1, Ordering::Relaxed);
        }
    }

    /// The job leaves the queue and the spool (taken, or refused for good).
    fn job_gone(&mut self, set_id: i64, game_no: i64) {
        JOBS.with(|j| j.retain(|x| !(x.set_id == set_id && x.game_no == game_no)));
        if let Some(d) = spool::dir() {
            spool::remove(&d, set_id, game_no);
        }
    }

    /// One signed upload's request, made here (the key and the token are this thread's).
    fn upload_request(&mut self, set_id: i64, game_no: i64) -> Result<UpReq, String> {
        let key = self.install_key().ok_or("no install key")?;
        let key_id = key.id.ok_or("the install key is not registered")?;
        let (slp, opp_uid, opp_code, end) = JOBS
            .with(|j| j.iter().find(|x| x.set_id == set_id && x.game_no == game_no).map(|x| (x.slp.clone(), x.opp_uid.clone(), x.opp_code.clone(), x.end)))
            .ok_or("the job is gone")?;
        let sha = auth::hex(ring::digest::digest(&ring::digest::SHA256, &slp).as_ref());
        let time = auth::now_unix();
        let nonce = auth::nonce().map_err(|e| format!("nonce: {e:?}"))?;
        let msg = auth::upload_message(&sha, set_id, game_no, time, &nonce, &opp_uid, &opp_code, end);
        let headers = vec![
            ("X-Ladder-Key", key_id.to_string()),
            ("X-Ladder-Set", set_id.to_string()),
            ("X-Ladder-Game", game_no.to_string()),
            ("X-Ladder-Time", time.to_string()),
            ("X-Ladder-Nonce", nonce),
            ("X-Ladder-Opponent-Uid", opp_uid),
            ("X-Ladder-Opponent-Code", opp_code),
            ("X-Ladder-End", end.to_string()),
            ("X-Ladder-Signature", key.sign_hex(msg.as_bytes())),
        ];
        let bearer = self.token().ok_or("signed out")?;
        Ok(UpReq { set_id, game_no, end, bearer, headers, body: slp })
    }

    /// An upload's answer (or its failure), on this thread: logged with the size, the time and the status, then the
    /// job is done, dropped on a refusal (logged with its body), or kept for its next try.
    fn upload_done(&mut self, d: UpDone) {
        if self.inflight == Some((d.set_id, d.game_no)) {
            self.inflight = None;
        }
        let now = Instant::now();
        let what = format!("set {}: game {} ({}) upload, {} bytes", d.set_id, d.game_no, d.end, d.bytes);
        let u = match d.res {
            Ok(u) => u,
            Err(e) if e.starts_with(ladder_api::UPLOAD_STOPPED) => {
                // a fight started: no try is counted, it goes again after the fight
                log(&format!("{what}: stopped after {:.1} s for a fight (sent again after it)", d.elapsed.as_secs_f32()));
                return;
            }
            Err(e) => {
                log(&format!("{what}: failed after {:.1} s: {e}", d.elapsed.as_secs_f32()));
                self.job_failed(d.set_id, d.game_no, now);
                return;
            }
        };
        let j = ladder_api::parse(&u.body).ok();
        let code = j.as_ref().and_then(|j| j.get("code")).and_then(Json::str).map(str::to_string);
        log(&format!("{what}: HTTP {} after {:.1} s", u.status, u.elapsed.as_secs_f32()));
        match upload_outcome(u.status, code.as_deref()) {
            UpOutcome::Done => {
                let get = |k: &str| j.as_ref().and_then(|j| j.get(k)).map(|v| format!("{v:?}")).unwrap_or_default();
                log(&format!("set {}: game {} ({}) uploaded: state {} held {}", d.set_id, d.game_no, d.end, get("state"), get("held")));
                note_upload_state(d.set_id, d.game_no, j.as_ref().and_then(|j| j.get("state")).and_then(Json::str));
                site_says_from_upload(d.set_id, j.as_ref());
                self.job_gone(d.set_id, d.game_no);
                // the set's note clears once none of its games waits any more
                if d.set_id == TALLY_SET.load(Ordering::Relaxed) && !JOBS.with(|q| q.iter().any(|x| x.set_id == d.set_id)) {
                    let _ = UPLOAD_NOTE.compare_exchange(1, 0, Ordering::Relaxed, Ordering::Relaxed);
                }
            }
            UpOutcome::Refused => {
                log(&format!("U02: set {}: game {} is refused for good: HTTP {} {}", d.set_id, d.game_no, u.status, body_for_log(&u.body)));
                if d.set_id == TALLY_SET.load(Ordering::Relaxed) {
                    UPLOAD_NOTE.store(2, Ordering::Relaxed);
                }
                self.job_gone(d.set_id, d.game_no);
            }
            UpOutcome::NewKey => {
                // the site no longer knows this key: a new one next time
                log(&format!("set {}: game {}: the site does not know this install's key ({}): a new key, then again", d.set_id, d.game_no, code.as_deref().unwrap_or("-")));
                auth::forget_key();
                self.job_failed(d.set_id, d.game_no, now);
            }
            UpOutcome::Retry => {
                log(&format!("set {}: game {}: HTTP {} is not an answer about the game: {}", d.set_id, d.game_no, u.status, body_for_log(&u.body)));
                self.job_failed(d.set_id, d.game_no, now);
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
            self.fault(A07, "join while signed out");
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
                // the set left `matched`: decided or closed on the site. Its score is not in this answer: the best
                // known (the last game in) until the verdict comes (review Dec 8: a stale 0-1 for a 0-2 set)
                site_says(in_set, projected().or_else(tally).unwrap_or_default(), Some("closed"));
            }
            _ => {}
        }
        // the procedure thread polls a bracket set's procedure while the set is matched (never a ladder set's)
        let proc_set = match &q {
            // a set the site answered 404 for is not followed again (its procedure is the set page's)
            Queue::Matched(m) if m.procedure.is_some() && m.set_id != PROC_GONE.load(Ordering::Relaxed) => m.set_id,
            _ => 0,
        };
        if PROC_SET.swap(proc_set, Ordering::Relaxed) != proc_set {
            log(&format!("procedure: {}", if proc_set != 0 { format!("set {proc_set} has a procedure: following it") } else { "no procedure set".into() }));
        }
        // a set that left `matched` is forgotten: the site may hand out its id again (Dec 7: after a site reset set 3
        // was a new set against PeaceAlt, and the old set 3's "offered" mark kept the client from ever connecting it)
        if let Some(gone) = set_left_matched(&before, &q) {
            self.offered.retain(|&s| s != gone);
            set_released(gone);
            // its connect, if still untaken, goes with it
            self.set(|v| {
                if v.connect.as_ref().is_some_and(|c| c.set_id == gone) {
                    v.connect = None;
                }
            });
        }
        if let Queue::Matched(m) = &q {
            // never a second connect for the set being played here (a one-poll gap mid-set, an answer read as idle),
            // unless the site said that set is over: then the id is a new set
            let playing = m.set_id == IN_SET.load(Ordering::Relaxed) && !SITE_OVER.load(Ordering::Relaxed);
            if !self.offered.contains(&m.set_id) && !playing {
                self.offered.push(m.set_id);
                // a set offered anew is not the one the player left, whatever its number
                let _ = LEFT_SET.compare_exchange(m.set_id, 0, Ordering::Relaxed, Ordering::Relaxed);
                match &m.ruleset {
                    Some(r) if !r.direct_can_play() => {
                        log(&format!("set {}: the site's ruleset ({} stocks, {} s) is not Slippi Direct's: no auto-connect", m.set_id, r.stocks, r.timer_secs));
                        error = Some(Q03);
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
                v.fault_seq = v.fault_seq.wrapping_add(1);
            }
        });
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The procedure thread (scratch/bracket-strikes-plan.md G2): a bracket set's procedure, long-polled while the set is
// matched and no online fight runs. Moves go on the command thread (`Cmd::ProcMove`); both write the view's state.

/// The bracket set whose procedure is followed (0: none). Set by the worker from the queue's `matched.procedure`.
static PROC_SET: AtomicI64 = AtomicI64::new(0);
/// The last set whose procedure the site answered 404 for: not followed again.
static PROC_GONE: AtomicI64 = AtomicI64::new(0);
/// The procedure has not answered for 30 s (N01): the select hands the set to the set page.
static PROC_SILENT: AtomicBool = AtomicBool::new(false);

/// The followed procedure has not answered for 30 s (the strike screen is left, the set page takes over).
pub fn proc_silent() -> bool {
    PROC_SILENT.load(Ordering::Relaxed)
}
/// An online fight is on (the game thread, every tick): the procedure thread sends nothing then.
static PROC_FIGHT: AtomicBool = AtomicBool::new(false);

/// `X-Procedure-Steps` when this build shows the steps itself (its hello's features carry them); none otherwise, so
/// the site runs the procedure on the set page (`front: "web"`).
pub fn proc_headers() -> Vec<(&'static str, String)> {
    let f = melee_net::slippi::our_features();
    let need = melee_net::slippi::FEAT_STRIKES | melee_net::slippi::FEAT_DECLARE;
    if f & need == need {
        vec![("X-Procedure-Steps", crate::ladder_proc::STEPS_HEADER.to_string())]
    } else {
        Vec::new()
    }
}

/// Keep `st` in the view if it is newer than the held one (same set, revision not older; or another set). Logs each
/// new revision (outside fights only: neither writer runs in one).
fn store_proc(view: &Arc<Mutex<View>>, st: crate::ladder_proc::ProcState) {
    // a late answer for a set no longer followed (a move's or a long poll's) never replaces the current one
    if st.set_id != PROC_SET.load(Ordering::Relaxed) {
        return;
    }
    let mut v = view.lock().unwrap_or_else(|e| e.into_inner());
    if !crate::ladder_proc::newer(v.procedure.as_ref(), &st) {
        return;
    }
    if v.procedure.as_ref().is_none_or(|h| h.rev != st.rev || h.set_id != st.set_id) {
        let step = st.step.map_or("-".to_string(), |s| format!("{} {:?} left {}", s.kind.as_str(), s.who, s.left));
        log(&format!(
            "procedure: set {} rev {} game {} {:?} front {} step {step} chosen {:?} chars {:?} missed {:?}{}",
            st.set_id,
            st.rev,
            st.game_no,
            st.phase,
            if st.front_game { "game" } else { "web" },
            st.chosen_stage,
            st.chars,
            st.missed,
            st.last_auto.map_or(String::new(), |(k, me)| format!(" last_auto {} {}", k.as_str(), if me { "me" } else { "opponent" }))
        ));
    }
    v.procedure = Some(st);
}

/// The procedure thread: a long poll of the followed set's procedure (`GET .../procedure?rev=N&wait=W`), its own
/// connections, the token the worker keeps fresh. Nothing while no set is followed or an online fight runs; a failed
/// poll backs off 1 s, 2 s, 5 s, and N01 is logged after 30 s of failures.
fn proc_loop(view: Arc<Mutex<View>>, token: Arc<Mutex<Option<String>>>, base: Base) {
    use crate::ladder_proc as lp;
    let mut failures = 0u32;
    let mut failing_since: Option<std::time::Instant> = None;
    let mut n01 = false;
    loop {
        let set = PROC_SET.load(Ordering::Relaxed);
        if set == 0 || PROC_FIGHT.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let held = view.lock().ok().and_then(|v| v.procedure.clone()).filter(|p| p.set_id == set);
        let (pause, wait) = lp::next_wait(held.as_ref().map(|p| p.phase), failures);
        std::thread::sleep(pause);
        // the pause may have run into a fight (the lock-in at `ready`): nothing goes out then
        if PROC_FIGHT.load(Ordering::Relaxed) || PROC_SET.load(Ordering::Relaxed) != set {
            continue;
        }
        let Some(t) = token.lock().ok().and_then(|g| g.clone()) else {
            std::thread::sleep(Duration::from_secs(1));
            continue;
        };
        // nothing held yet: the current state at once (no `rev`, no wait)
        let path = match &held {
            Some(p) => format!("/ladder/api/sets/{set}/procedure?rev={}&wait={wait}", p.rev),
            None => format!("/ladder/api/sets/{set}/procedure?wait=0"),
        };
        let r = ladder_api::call_raw(&base, "GET", &path, &t, "", &proc_headers(), &[]);
        if PROC_FIGHT.load(Ordering::Relaxed) {
            // an answer that came in after a fight started is dropped (read again after the game)
            continue;
        }
        match r {
            Ok((200, Some(j))) => match lp::parse(&j) {
                Some(st) => {
                    failures = 0;
                    failing_since = None;
                    n01 = false;
                    PROC_SILENT.store(false, Ordering::Relaxed);
                    store_proc(&view, st);
                }
                None => {
                    log("procedure: the state is not understood");
                    failures += 1;
                }
            },
            Ok((404, _)) => {
                log(&format!("procedure: set {set} has no procedure on the site"));
                PROC_GONE.store(set, Ordering::Relaxed);
                PROC_SET.compare_exchange(set, 0, Ordering::Relaxed, Ordering::Relaxed).ok();
            }
            Ok((s, _)) => {
                log(&format!("procedure: set {set}: HTTP {s}"));
                failures += 1;
            }
            Err(e) => {
                if failures == 0 {
                    log(&format!("procedure: set {set}: {e}"));
                }
                failures += 1;
            }
        }
        if failures > 0 {
            let since = *failing_since.get_or_insert_with(std::time::Instant::now);
            if !n01 && since.elapsed() >= Duration::from_secs(30) {
                n01 = true;
                PROC_SILENT.store(true, Ordering::Relaxed);
                log(&format!("{} {} (the procedure did not answer for 30 s)", N01.code, N01.reason));
            }
        }
    }
}

/// The followed bracket set's procedure as last read (the game thread; never waits on the lock).
pub fn procedure() -> Option<crate::ladder_proc::ProcState> {
    let set = PROC_SET.load(Ordering::Relaxed);
    let _s = melee_engine::arena::SysScope::enter();
    LAST.with(|l| l.borrow().0.procedure.clone()).filter(|p| p.set_id == set && set != 0)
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
/// ladder's notice for an offline fight (ladder_ranked.rs), shown on the ticker there. `on_results`: the results screen
/// is up (the ticker leaves the set score out there, as during a set: `ticker_text`).
pub fn ui_tick(o: &mut crate::settings_overlay::Overlay, fight: Fight, notice: Option<String>, on_results: bool) {
    // `LAST` and the view's strings live on the system heap, never in the game arena a load rewinds
    let _s = melee_engine::arena::SysScope::enter();
    use crate::settings_overlay::{LADDER_ACCOUNT, LADDER_STATUS};
    start();
    let in_match = fight == Fight::Online;
    // the procedure thread reads this before every request: no procedure poll while an online fight runs
    PROC_FIGHT.store(in_match, Ordering::Relaxed);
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
    // the strip is on screen: the reason, never the code (owner Dec 6: codes in the F1 Status and the log only)
    o.ticker = ticker_for(fight, &v, notice, ticker_text(&v, auth::now_unix(), in_set(), on_results));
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
        // A again while the browser is open: that sign-in ends (A01), nothing is signed out
        Acct::SigningIn => send(Cmd::CancelSignIn),
        Acct::SignedIn { .. } => {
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
        // a ladder set's stage pick is on: the pick and the site's random one show at once (a 30 s clock)
        (false, true, Queue::Matched(m)) if m.stage.as_ref().is_some_and(|s| s.chosen.is_none()) => POLL_PICK,
        // the stage rule: the next game's stage soon after the site counts a game
        (false, true, Queue::Matched(m)) if m.stage.is_some() => POLL_STAGE,
        (false, true, Queue::Matched(_)) => POLL_MATCHED,
        (false, true, _) => POLL_IDLE,
    }
}


/// The status as shown: a label and numbers (`Searching 0:42`, `Matched`, `Cooldown 12:00`); a bracket set leads with
/// its event's name (data, not copy).
/// The F1 Status: the value and the last fault's code (`Idle  A08`).
pub fn status_text(v: &View, now: i64) -> String {
    status_with(v, now, true)
}

/// The strip on the menus: the value and the last fault's reason (`Searching 0:42  Offline`).
/// The overlay's ticker (audit #5): the strip's text, without the set score while a set is on (`in_set`) or on its
/// last results screen (`on_results`): the set-flow screens' own strip shows the score there, and two scores that can
/// disagree for a moment (the site's against the tally) read as a bug.
pub fn ticker_text(v: &View, now: i64, in_set: bool, on_results: bool) -> String {
    status_full(v, now, false, !(in_set || on_results))
}

pub fn strip_text(v: &View, now: i64) -> String {
    status_with(v, now, false)
}

fn status_with(v: &View, now: i64, code: bool) -> String {
    status_full(v, now, code, true)
}

fn status_full(v: &View, now: i64, code: bool, score: bool) -> String {
    let mmss = |s: i64| format!("{}:{:02}", s.max(0) / 60, s.max(0) % 60);
    let base = match (&v.acct, &v.queue) {
        (Acct::NotSetUp, _) => "Offline".to_string(),
        (Acct::SignedOut, _) => "Signed out".to_string(),
        (Acct::SigningIn, _) if v.sign_in_until > 0 => format!("Signing in {}", mmss(v.sign_in_until - now)),
        (Acct::SigningIn, _) => "Signing in".to_string(),
        (_, Queue::Idle) => "Idle".to_string(),
        (_, Queue::Queued { joined_at }) => format!("Searching {}", mmss(now - joined_at)),
        // paired, one side still in another game: the deadline counts down
        (_, Queue::Waiting(w)) => format!("Matched {} {} {}", w.opponent, w.opponent_code, mmss(w.until - now)),
        (_, Queue::Matched(m)) => {
            let who = match &m.event {
                Some(e) => format!("{e} {} {}", m.opponent, m.opponent_code),
                None => format!("{} {}", m.opponent, m.opponent_code),
            };
            if score { format!("{who} {}-{}", m.wins[0], m.wins[1]) } else { who }
        }
        (_, Queue::Cooldown { until }) => format!("Cooldown {}", mmss(until - now)),
    };
    match v.error {
        Some(e) if code => format!("{base}  {}", e.code),
        // the reason, unless the value says it already (`Cooldown 12:00`, `Offline`)
        Some(e) if base.starts_with(e.reason) => base,
        Some(e) => format!("{base}  {}", e.reason),
        None => base,
    }
}

/// TEST ONLY: the ladder thread driven one step at a time against a loopback mock site, for the end-to-end tests of
/// `ladder_ranked_tick` (ladder_ranked_e2e.rs). The game's handle has no thread: its commands come here and the
/// worker answers them (`pump`), and its timed wake (`poll`) and the procedure thread's request (`proc_poll`) run when
/// the test says, so a test's ticks decide the order. The worker, its HTTP calls and its answers are the real ones.
#[cfg(test)]
pub(crate) mod harness {
    use super::*;
    use std::sync::mpsc::Receiver;

    /// The handle's command channel, held between tests (the handle is made once per process).
    static RX: Mutex<Option<Receiver<Cmd>>> = Mutex::new(None);

    /// The tests that use the set statics run one at a time (with ladder_client's own).
    pub(crate) fn serial() -> std::sync::MutexGuard<'static, ()> {
        super::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The ladder thread, signed in with a stored account, against the site on 127.0.0.1:`port`.
    pub(crate) struct Ladder {
        w: Worker,
        rx: Option<Receiver<Cmd>>,
    }

    impl Ladder {
        /// A fresh view and set statics, then the stored sign-in's first call (`run`: `/me`, whose queue may hold a set).
        pub(crate) fn start(port: u16) -> Ladder {
            let h = HANDLE.get_or_init(|| {
                let (tx, rx) = channel();
                *RX.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
                Handle { tx: Mutex::new(tx), view: Arc::new(Mutex::new(View::default())), cancel: Arc::new(AtomicBool::new(false)) }
            });
            let rx = RX.lock().unwrap_or_else(|e| e.into_inner()).take().expect("the test handle (no ladder thread in this process)");
            while rx.try_recv().is_ok() {}
            *h.view.lock().unwrap_or_else(|e| e.into_inner()) = View::default();
            for a in [&IN_SET, &TALLY_SET, &LEFT_SET, &PROJ_SET, &PROC_SET, &PROC_GONE, &GAME_EXCLUDED, &LATEST_JOB, &OVER_SHOWN] {
                a.store(0, Ordering::Relaxed);
            }
            SITE_OVER.store(false, Ordering::Relaxed);
            PROC_SILENT.store(false, Ordering::Relaxed);
            PROC_FIGHT.store(false, Ordering::Relaxed);
            UPLOAD_NOTE.store(0, Ordering::Relaxed);
            LAST_DROP.store(0, Ordering::Relaxed);
            {
                let _s = melee_engine::arena::SysScope::enter();
                CUR_CONNECT.with(|k| *k = None);
                JOBS.with(Vec::clear);
            }
            let mut w = Worker::new(h.view.clone(), h.cancel.clone());
            w.base = Base::loopback(port);
            w.oidc = Some(Oidc { issuer: auth::Issuer::parse("http://127.0.0.1:9").expect("issuer"), client_id: "native-test".into(), project_id: None });
            w.acc = Some(Account { refresh_token: String::new(), access_token: "e2e-header.e2e-claims.e2e-signature".into(), id_token: String::new(), expires_at: auth::now_unix() + 86_400 });
            w.set(|v| v.acct = Acct::SignedIn { name: String::new(), code: None });
            w.fetch_me();
            Ladder { w, rx: Some(rx) }
        }

        /// The commands the game sent since the last call, answered in order; their names.
        pub(crate) fn pump(&mut self) -> Vec<String> {
            let mut done = Vec::new();
            while let Some(c) = self.rx.as_ref().and_then(|r| r.try_recv().ok()) {
                done.push(format!("{c:?}"));
                self.w.handle(c);
            }
            done
        }

        /// The site's answer to this side's upload of a game of `set` (`body`), as `Worker::upload` takes it (the
        /// upload itself needs a recorded match and the install key on disk: not here).
        pub(crate) fn upload_answer(&mut self, set: i64, body: &str) {
            let j = Json::parse(body).expect("an upload answer");
            note_upload_state(set, LATEST_JOB.load(Ordering::Relaxed), j.get("state").and_then(Json::str));
            site_says_from_upload(set, Some(&j));
        }

        /// The timed wake (`Worker::tick`): the queue's poll.
        pub(crate) fn poll(&mut self) {
            self.w.tick();
        }

        /// One request of the procedure thread (`proc_loop`, no wait): the followed set's state into the view.
        pub(crate) fn proc_poll(&mut self) {
            let set = PROC_SET.load(Ordering::Relaxed);
            if set == 0 || PROC_FIGHT.load(Ordering::Relaxed) {
                return;
            }
            let Some(t) = self.w.token() else { return };
            let held = self.w.get().procedure.filter(|p| p.set_id == set);
            let path = match &held {
                Some(p) => format!("/ladder/api/sets/{set}/procedure?rev={}&wait=0", p.rev),
                None => format!("/ladder/api/sets/{set}/procedure?wait=0"),
            };
            if let Ok((200, Some(j))) = ladder_api::call_raw(&self.w.base, "GET", &path, &t, "", &proc_headers(), &[]) {
                if let Some(st) = crate::ladder_proc::parse(&j) {
                    store_proc(&self.w.view, st);
                }
            }
        }
    }

    impl Drop for Ladder {
        fn drop(&mut self) {
            *RX.lock().unwrap_or_else(|e| e.into_inner()) = self.rx.take();
            for a in [&IN_SET, &TALLY_SET, &LEFT_SET, &PROJ_SET, &PROC_SET, &PROC_GONE, &OVER_SHOWN] {
                a.store(0, Ordering::Relaxed);
            }
            SITE_OVER.store(false, Ordering::Relaxed);
            PROC_FIGHT.store(false, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The set statics are process-wide: the tests that use them run one at a time.
    pub(super) static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn tmpdir(n: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("melee-spool-test-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn job(set_id: i64, game_no: i64, end: &'static str) -> Job {
        Job { set_id, slp: vec![0, 10, 255, b'\n', 7], opp_uid: "uid1".into(), opp_code: "ZEST#2".into(), end, game_no, tries: 0, next_at: None }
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
        // a success or a permanent refusal deletes the file (spool::remove, via job_gone)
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

    /// Dec 8: after one upload timed out, `job-<set>-<game>.slp` sat for 30+ minutes ("not uploaded yet (kept)") and
    /// was never tried again. A failed upload comes due again after 10 s, 30 s, 60 s, then every 2 minutes.
    #[test]
    fn spool_retry_backoff() {
        assert_eq!(retry_after(1), Duration::from_secs(10));
        assert_eq!(retry_after(2), Duration::from_secs(30));
        assert_eq!(retry_after(3), Duration::from_secs(60));
        assert_eq!(retry_after(4), Duration::from_secs(120));
        assert_eq!(retry_after(40), Duration::from_secs(120));
        let t0 = Instant::now();
        let mut j = job(7, 1, "left");
        assert!(job_due(&j, t0), "a new job (or one loaded from the spool at boot) is due at once");
        for (n, secs) in [(1, 10), (2, 30), (3, 60), (4, 120), (5, 120), (6, 120)] {
            retry_later(&mut j, t0);
            assert_eq!(j.tries, n);
            assert!(!job_due(&j, t0 + Duration::from_secs(secs - 1)));
            assert!(job_due(&j, t0 + Duration::from_secs(secs)), "try {n} comes due again: never given up on");
        }
        // the worker wakes for the next due job, not only on its poll (the soonest one; a new job is due at once)
        let mut far = job(7, 2, "game");
        retry_later(&mut far, t0);
        assert_eq!(next_due_in(&[j, far], t0), Some(Duration::from_secs(10)));
        assert_eq!(next_due_in(&[job(9, 1, "game")], t0), Some(Duration::ZERO));
        let mut a = job(8, 1, "game");
        retry_later(&mut a, t0);
        assert_eq!(next_due_in(&[a], t0 + Duration::from_secs(4)), Some(Duration::from_secs(6)));
        assert_eq!(next_due_in(&[], t0), None);
    }

    /// The ladder thread on the upload thread's answers: a timeout or a 5xx keeps the job (due again after the backoff,
    /// the set's note says "sending later"), a 4xx refusal drops it, a 2xx drops it and the note clears.
    #[test]
    fn upload_answers_keep_or_drop_the_job() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _s = melee_engine::arena::SysScope::enter();
        let mut w = Worker::new(Arc::new(Mutex::new(View::default())), Arc::new(AtomicBool::new(false)));
        tally_start(99_001, [0, 0], 3);
        JOBS.with(|j| {
            j.clear();
            j.extend([job(99_001, 1, "left"), job(99_001, 2, "game"), job(99_002, 1, "game")]);
        });
        let up = |set_id, game_no, res| UpDone { set_id, game_no, end: "game", bytes: 2_000_000, elapsed: Duration::from_secs(31), res };
        let ans = |status, body: &str| Ok(ladder_api::Uploaded { status, body: body.as_bytes().to_vec(), bytes: 2_000_000, elapsed: Duration::from_secs(70) });
        let t0 = Instant::now();
        w.inflight = Some((99_001, 1));
        w.upload_done(up(99_001, 1, Err("127.0.0.1: the upload stalled".into())));
        assert_eq!(w.inflight, None);
        let kept = JOBS.with(|j| j.iter().find(|x| x.game_no == 1 && x.set_id == 99_001).map(|x| (x.tries, x.next_at)));
        let (tries, next) = kept.expect("a timed-out upload is kept");
        assert_eq!(tries, 1);
        assert!(next.is_some_and(|n| n >= t0 + Duration::from_secs(9)), "due again after the backoff");
        assert_eq!(upload_note(), Some(U01));
        w.upload_done(up(99_001, 1, ans(503, "<html>bad gateway</html>")));
        assert_eq!(JOBS.with(|j| j.iter().find(|x| x.game_no == 1 && x.set_id == 99_001).map(|x| x.tries)), Some(2), "a 5xx is no answer about the game");
        w.upload_done(up(99_002, 1, ans(400, r#"{"code":"bad_replay"}"#)));
        assert!(JOBS.with(|j| !j.iter().any(|x| x.set_id == 99_002)), "a 4xx refusal drops the job");
        w.upload_done(up(99_001, 1, ans(200, r#"{"state":"pending"}"#)));
        w.upload_done(up(99_001, 2, ans(200, r#"{"state":"pending"}"#)));
        assert!(JOBS.with(|j| j.is_empty()));
        assert_eq!(upload_note(), None, "every game of the set is in: no 'sending later'");
        end_set();
        UPLOAD_NOTE.store(0, Ordering::Relaxed);
    }

    /// Dec 8: the client showed a set-over screen, then dialled the same set again. Once its set-over screen came, a
    /// set is never dialled again (its connect and re-dial are refused) until the site lets the id go (it left
    /// `matched`: the same id later is a new set).
    #[test]
    fn no_redial_after_the_set_over_screen() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _s = melee_engine::arena::SysScope::enter();
        let c = Connect { set_id: 77, code: "ZEST#2".into(), stages: vec![31] };
        IN_SET.store(77, Ordering::Relaxed);
        CUR_CONNECT.with(|k| *k = Some(c.clone()));
        assert_eq!(last_connect(), Some(c.clone()));
        let _ = take_over(77);
        assert_eq!(last_connect(), None, "no re-dial of a set whose set-over screen came");
        assert!(!connect_allowed(77) && connect_allowed(78));
        // the site let the id go: a new set with it may connect
        set_released(77);
        assert!(connect_allowed(77));
        assert_eq!(last_connect(), Some(c));
        IN_SET.store(0, Ordering::Relaxed);
        CUR_CONNECT.with(|k| *k = None);
    }

    /// A job leaves the spool only on a definitive answer: a 2xx, or a 4xx refusal (logged with its body). A 5xx, a
    /// timeout, a rate limit or a sign-in to refresh keep it for the next try.
    #[test]
    fn upload_outcomes() {
        assert_eq!(upload_outcome(200, None), UpOutcome::Done);
        assert_eq!(upload_outcome(201, None), UpOutcome::Done);
        assert_eq!(upload_outcome(400, Some("bad_replay")), UpOutcome::Refused);
        assert_eq!(upload_outcome(413, None), UpOutcome::Refused);
        assert_eq!(upload_outcome(409, Some("not_in_set")), UpOutcome::Refused);
        assert_eq!(upload_outcome(401, Some("bad_signature")), UpOutcome::Refused);
        assert_eq!(upload_outcome(401, None), UpOutcome::Retry);
        assert_eq!(upload_outcome(401, Some("unknown_key")), UpOutcome::NewKey);
        assert_eq!(upload_outcome(403, Some("revoked_key")), UpOutcome::NewKey);
        assert_eq!(upload_outcome(408, None), UpOutcome::Retry);
        assert_eq!(upload_outcome(429, None), UpOutcome::Retry);
        for s in [500, 502, 503, 504, 301, 100] {
            assert_eq!(upload_outcome(s, None), UpOutcome::Retry, "{s}");
        }
        // a refusal's body as the log shows it: one line, capped
        assert_eq!(body_for_log(b"{\"code\":\"bad_replay\",\n\"error\":\"x\"}"), "{\"code\":\"bad_replay\",\"error\":\"x\"}");
        assert_eq!(body_for_log(&[b'a'; 1000]).chars().count(), 300);
        assert_eq!(body_for_log(b""), "(empty)");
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
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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

    /// Dec 8 (set 4, the alt): an extra game the site excluded made a local projection of 0-2 in a best of 3; the
    /// client ended the set and dropped the link on it. Only the site's word ends a set or drops its link; the site's
    /// answer about the game ends the projection.
    #[test]
    fn a_projection_never_ends_the_set() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        tally_start(4, [0, 1], 3);
        IN_SET.store(4, Ordering::Relaxed);
        // the opponent's port won the game here: projected 0-2, "over"
        record_game(1, 0);
        assert!(projected_over());
        assert!(!set_decided());
        assert!(crate::slippi_css_host::ladder_link_kept(set_id(), set_decided()), "the link is kept on a projection");
        // the site excluded the game: still 0-1 and pending; the projection is gone
        let _ = take_game_excluded();
        assert!(last_game_won());
        LATEST_JOB.store(2, Ordering::Relaxed);
        note_upload_state(4, 1, Some("excluded"));
        assert_eq!(take_game_excluded(), None, "a late answer about an older game");
        note_upload_state(4, 2, Some("excluded"));
        site_says_from_upload(4, Some(&Json::parse(r#"{"state":"excluded","set":{"state":"active","wins":[0,1]}}"#).unwrap()));
        assert!(!projected_over() && projected().is_none());
        assert_eq!(take_game_excluded(), Some(4), "an excluded game is replayed: the procedure may lock in on it again");
        assert_eq!(take_game_excluded(), None, "taken once");
        note_upload_state(4, 2, Some("held"));
        assert_eq!(take_game_excluded(), None);
        LATEST_JOB.store(0, Ordering::Relaxed);
        assert_eq!(tally(), Some([0, 1]));
        assert!(crate::slippi_css_host::ladder_link_kept(set_id(), set_decided()));
        // the site's word ends it
        site_says_from_upload(4, Some(&Json::parse(r#"{"set":{"state":"done","wins":[0,2]}}"#).unwrap()));
        assert!(set_decided());
        assert!(!crate::slippi_css_host::ladder_link_kept(set_id(), set_decided()));
        end_set();
        IN_SET.store(0, Ordering::Relaxed);
        LEFT_SET.store(0, Ordering::Relaxed);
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
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        tally_start(12, [1, 0], 3);
        IN_SET.store(12, Ordering::Relaxed);
        assert!(!strip_hidden(12));
        end_set();
        assert!(strip_hidden(12) && !strip_hidden(13) && !strip_hidden(0));
        let mut v = View { acct: Acct::SignedIn { name: "Me".into(), code: None }, ..View::default() };
        v.queue = Queue::Matched(Matched { set_id: 12, opponent: "P".into(), opponent_code: "PEAC#463".into(), best_of: 3, wins: [1, 0], ruleset: None, event: None, rejoin: None, procedure: None, stage: None });
        assert_eq!(ticker_for(Fight::None, &v, None, "text".into()), None);
        // another set's strip shows
        if let Queue::Matched(m) = &mut v.queue {
            m.set_id = 13;
        }
        assert_eq!(ticker_for(Fight::None, &v, None, "text".into()), Some("text".into()));
        LEFT_SET.store(0, Ordering::Relaxed);
    }

    /// Dec 7 (bracket strikes test): after a site reset the id 3 came back as a new set; the old set 3's "offered" mark
    /// kept the client from connecting it ("matched: set 3 vs PeaceAlt", never "connecting over Slippi Direct").
    #[test]
    fn a_reused_set_id_is_offered_again() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let m = |id: i64, code: &str| Queue::Matched(Matched { set_id: id, opponent: "P".into(), opponent_code: code.into(), best_of: 3, wins: [0, 0], ruleset: None, event: None, rejoin: None, procedure: None, stage: None });
        let view = Arc::new(Mutex::new(View::default()));
        let mut w = Worker::new(view.clone(), Arc::new(AtomicBool::new(false)));
        let take = || view.lock().unwrap().connect.take();
        w.apply(m(3, "PEAC#463"));
        assert_eq!(take().map(|c| c.set_id), Some(3), "a new set is offered");
        w.apply(m(3, "PEAC#463"));
        assert_eq!(take(), None, "the same set still matched is not offered twice");
        // the site closes set 3 (the player left it here), then a reset hands the id out again
        LEFT_SET.store(3, Ordering::Relaxed);
        w.apply(Queue::Idle);
        w.apply(m(3, "PEAC#463"));
        assert_eq!(take().map(|c| c.set_id), Some(3), "the reused id is a new set: offered again");
        assert!(!strip_hidden(3), "and its strip shows");
        // the same id with another opponent, seen with no gap, is a new set too
        w.apply(m(3, "ZEST#2"));
        assert_eq!(take().map(|c| c.code), Some("ZEST#2".into()));
        // mid-set: a gap while the set is played here never offers it again
        IN_SET.store(3, Ordering::Relaxed);
        SITE_OVER.store(false, Ordering::Relaxed);
        w.apply(Queue::Idle);
        w.apply(m(3, "ZEST#2"));
        assert_eq!(take(), None, "the set being played is not offered twice");
        // the site said it is over: the same id is a new set
        SITE_OVER.store(true, Ordering::Relaxed);
        w.apply(Queue::Idle);
        w.apply(m(3, "ZEST#2"));
        assert_eq!(take().map(|c| c.set_id), Some(3));
        IN_SET.store(0, Ordering::Relaxed);
        SITE_OVER.store(false, Ordering::Relaxed);
        // an untaken connect goes with its set
        w.apply(Queue::Idle);
        w.apply(m(5, "ZEST#2"));
        w.apply(Queue::Idle);
        assert_eq!(take(), None, "the ended set's connect is withdrawn");
        assert!(state_is_over("done") && state_is_over("void") && state_is_over("closed") && !state_is_over("active") && !state_is_over("pending"));
        // pure: what ends a set
        assert_eq!(set_left_matched(&m(3, "A#1"), &m(3, "A#1")), None);
        assert_eq!(set_left_matched(&m(3, "A#1"), &Queue::Waiting(Waiting { set_id: 3, opponent: "P".into(), opponent_code: "A#1".into(), until: 0, seen: [true, false] })), None);
        assert_eq!(set_left_matched(&m(3, "A#1"), &Queue::Idle), Some(3));
        assert_eq!(set_left_matched(&m(3, "A#1"), &m(4, "A#1")), Some(3));
        assert_eq!(set_left_matched(&Queue::Idle, &m(3, "A#1")), None);
        LEFT_SET.store(0, Ordering::Relaxed);
        PROC_SET.store(0, Ordering::Relaxed);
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
        let v = test_view("acct=in:Maple:MAPL#1;queue=matched:Zest:ZEST#2:1-0;err=Q03;connect=1", 1000).unwrap();
        assert_eq!(v.acct, Acct::SignedIn { name: "Maple".into(), code: Some("MAPL#1".into()) });
        assert_eq!(v.error, Some(Q03));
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

    /// Audit #5: the overlay's ticker leaves the set score out while a set is on and on its last results screen (the
    /// set-flow screens' strip shows it); elsewhere it stays.
    #[test]
    fn ticker_score_hidden_in_set() {
        let v = View { acct: Acct::SignedIn { name: "Maple".into(), code: None }, queue: Queue::Matched(Matched { set_id: 1, opponent: "Zest".into(), opponent_code: "ZEST#2".into(), best_of: 3, wins: [1, 0], ruleset: None, event: Some("Winners R2".into()), rejoin: None, procedure: None, stage: None }), ..View::default() };
        assert_eq!(ticker_text(&v, 0, false, false), "Winners R2 Zest ZEST#2 1-0");
        assert_eq!(ticker_text(&v, 0, true, false), "Winners R2 Zest ZEST#2");
        assert_eq!(ticker_text(&v, 0, false, true), "Winners R2 Zest ZEST#2");
        // not a set: unchanged
        let q = View { queue: Queue::Cooldown { until: 0 }, ..v.clone() };
        assert_eq!(ticker_text(&q, 720, true, true), strip_text(&q, 720));
    }

    #[test]
    fn codes_and_status() {
        assert!(code_ok("ZEST#2") && code_ok("AB#1234") && !code_ok("ZEST2") && !code_ok("ABCDE#1") && !code_ok("AB#") && !code_ok("A B#1"));
        let mut v = View { acct: Acct::SignedIn { name: "Maple".into(), code: None }, queue: Queue::Queued { joined_at: 100 }, ..View::default() };
        assert_eq!(status_text(&v, 142), "Searching 0:42");
        v.queue = Queue::Matched(Matched { set_id: 1, opponent: "Zest".into(), opponent_code: "ZEST#2".into(), best_of: 3, wins: [1, 0], ruleset: None, event: None, rejoin: None, procedure: None, stage: None });
        assert_eq!(status_text(&v, 0), "Zest ZEST#2 1-0");
        v.error = Some(N01);
        // the F1 Status carries the code, the strip the reason (owner Dec 6)
        assert_eq!(status_text(&v, 0), "Zest ZEST#2 1-0  N01");
        assert_eq!(strip_text(&v, 0), "Zest ZEST#2 1-0  Offline");
        // a reason the value already says is not repeated
        v.queue = Queue::Cooldown { until: 720 };
        v.error = Some(Q02);
        assert_eq!((status_text(&v, 0).as_str(), strip_text(&v, 0).as_str()), ("Cooldown 12:00  Q02", "Cooldown 12:00"));
        // signing in counts down
        let s = View { acct: Acct::SigningIn, sign_in_until: 180, ..View::default() };
        assert_eq!(status_text(&s, 1), "Signing in 2:59");
        assert_eq!(refusal_fault(Some("not_member"), 403), A08);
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
        assert_eq!(refusal_fault(Some("in_bracket"), 409), Q01);
    }

    /// The LADDER panel for a bracket set: `Connect`, the event name first, the score; idle and signed in still polls.
    #[test]
    fn bracket_set_panel() {
        let m = Matched { set_id: 41, opponent: "Zest".into(), opponent_code: "ZEST#2".into(), best_of: 3, wins: [1, 0], ruleset: None, event: Some("Weekly 12".into()), rejoin: None, procedure: None, stage: None };
        let v = View { acct: Acct::SignedIn { name: "Maple".into(), code: Some("MAPL#1".into()) }, queue: Queue::Matched(m), ..View::default() };
        assert_eq!(status_text(&v, 0), "Weekly 12 Zest ZEST#2 1-0");
        assert_eq!(poll_every(false, true, &Queue::Idle), POLL_IDLE);
        assert_eq!(poll_every(false, true, &v.queue), POLL_MATCHED);
        assert_eq!(poll_every(false, false, &Queue::Idle), IDLE_WAKE);
        assert_eq!(poll_every(true, true, &v.queue), IDLE_WAKE);
    }

    /// The error table's faults: unique codes, short reasons (Slippi's 30-letter wrap), the sounds as proposed.
    #[test]
    fn fault_table() {
        let mut codes: Vec<&str> = FAULTS.iter().map(|f| f.code).collect();
        codes.sort();
        codes.dedup();
        assert_eq!(codes.len(), FAULTS.len());
        assert!(FAULTS.iter().all(|f| f.reason.len() <= 32 && f.code.len() == 3));
        assert_eq!((A01.sfx, G05.sfx, Q04.sfx, U01.sfx, A08.sfx), (0, 0, 0, -1, 3));
        assert_eq!(sign_in_fault("sign-in cancelled"), A01);
        assert_eq!(sign_in_fault("sign-in refused (access_denied)"), A02);
        assert_eq!(sign_in_fault("the browser did not come back in time"), A03);
        assert_eq!(sign_in_fault("could not open the browser (NotFound)"), A04);
        assert_eq!(sign_in_fault("no loopback port for the sign-in (AddrInUse)"), A05);
        assert_eq!(sign_in_fault("issuer: HTTP 400"), A06);
        assert_eq!(sign_in_fault("connect: timed out"), N01);
        assert_eq!(refusal_fault(None, 502), N02);
        assert_eq!(refusal_fault(None, 400), N03);
        assert_eq!(refusal_fault(Some("code_in_use"), 409), A10);
        assert_eq!(refusal_fault(Some("no_code"), 409), A09);
        assert_eq!(refusal_fault(Some("cooldown"), 409), Q02);
        assert_eq!((drop_fault(DROP_OPPONENT), drop_fault(DROP_OURS), drop_fault(DROP_DESYNC), drop_fault(0)), (Some(G01), Some(G03), Some(G02), None));
    }

    /// The set-over screen's word from the site's set page, read from either side.
    #[test]
    fn set_verdicts() {
        let j = Json::parse(r#"{"id":7,"a":{"account_id":11},"b":{"account_id":22},"state":"done","wins":[2,1],"winner":11,"reason":"played"}"#).unwrap();
        assert_eq!(parse_verdict(7, &j, 11), Some(Verdict { set_id: 7, word: "Counted", wins: [2, 1], won: Some(true), forfeit: false, kind: melee_modes::tu::slippi_css::OverWord::Counted, over: true }));
        assert_eq!(parse_verdict(7, &j, 22), Some(Verdict { set_id: 7, word: "Counted", wins: [1, 2], won: Some(false), forfeit: false, kind: melee_modes::tu::slippi_css::OverWord::Counted, over: true }));
        let f = Json::parse(r#"{"a":{"account_id":11},"b":{"account_id":22},"state":"done","wins":[0,1],"winner":22,"reason":"forfeit: left the set"}"#).unwrap();
        assert!(parse_verdict(7, &f, 11).unwrap().forfeit);
        let p = Json::parse(r#"{"a":{"account_id":11},"b":{"account_id":22},"state":"active","wins":[1,1],"winner":null}"#).unwrap();
        assert_eq!(parse_verdict(7, &p, 22).map(|v| (v.word, v.won)), Some(("Pending", None)));
        assert_eq!((verdict_word("disputed"), verdict_word("void")), ("Under review", "Not counted"));
        {
            use melee_modes::tu::slippi_css::OverWord;
            assert_eq!([verdict_kind("done"), verdict_kind("disputed"), verdict_kind("void"), verdict_kind("active")], [OverWord::Counted, OverWord::Review, OverWord::NotCounted, OverWord::Pending]);
        }
        // the site's between-games wait on the matched answer
        let m = Json::parse(r#"{"state":"matched","set_id":7,"opponent":"Zest","opponent_code":"ZEST#2","wins":[1,0],"rejoin":{"until":1120,"side":"opponent"}}"#).unwrap();
        let Some(Queue::Matched(m)) = parse_queue(&m) else { panic!() };
        assert_eq!(m.rejoin, Some(Rejoin { until: 1120, me: false }));
    }

    /// The test hook's gate: the browser while signed out, the answer after its delay; B cancels with A01.
    #[cfg(not(feature = "real-net"))]
    #[test]
    fn test_gate_hook() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut v = test_view("acct=signed_out;gate=A08:0", 1000).unwrap();
        test_cmd(&mut v, Cmd::Gate);
        assert_eq!(v.acct, Acct::SigningIn);
        assert!(v.sign_in_until > 0);
        test_view_now(&mut v);
        assert_eq!((v.gate_seq, v.gate_out, v.acct.clone()), (1, GateOut::Fault(A08), Acct::SignedOut));
        let mut v = test_view("acct=signed_out", 1000).unwrap();
        test_cmd(&mut v, Cmd::Gate);
        test_cmd(&mut v, Cmd::CancelSignIn);
        assert_eq!((v.gate_out, v.error), (GateOut::Fault(A01), Some(A01)));
    }

    /// The last game added to the site's score (for showing the results and waiting, never for leaving the set).
    #[test]
    fn projection() {
        assert_eq!(project([1, 0], 0, 0), [2, 0]);
        assert_eq!(project([1, 0], 1, 0), [1, 1]);
        assert_eq!(project([1, 1], -1, 0), [1, 1]);
        assert!(decided(project([1, 0], 0, 0), 3) && !decided(project([1, 0], 1, 0), 3));
    }
}
