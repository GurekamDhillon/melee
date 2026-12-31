//! `melee spectate-follow [--origin https://melee.rs] [--event 0] [--onair URL] [window options]`: an unattended
//! viewer for the channel stream. It runs until it is closed: it polls the site's live list, follows the ladder set
//! that started most recently on our own live relay (ladder_relay.rs: `wss://<origin>/v1/live/<event>/<set>`), plays
//! each game of that set as it streams in, and shows a plain dark screen while nothing is live. The window title is
//! always "melee.rs spectate" (OBS captures that window), idle included.
//!
//! Read-only: it sends no inputs (no pad is read; the pad system is headless), joins nothing, and touches neither
//! Slippi ranked nor matchmaking. The only network traffic is two plain GETs on the origin (the live list, or the
//! `--onair` document) and the relay's viewer WebSocket on the same origin. The origin's host rule is ladder_relay.rs's:
//! `https` (any port) for a real site, plain `http` only for 127.0.0.1 (tests); nothing ever comes from an answer but
//! two decimal ids, and the URL that is connected to is rebuilt from the origin.
//!
//! Selection ([`pick`]): while a set is followed it stays followed as long as the list names it (between its games
//! too); otherwise the not-yet-ended set of `--event` with the latest `started_at` is taken. `--onair URL` (a path on
//! the origin, or a full URL on it) replaces the list: its answer is `{"event":E,"set":S}` or `null`, followed as it says.
//!
//! The parts: a follower thread (polls, connects, turns the relay's messages into one growing `.slp` per game in a
//! temp dir: [`Feed`]) and the window (the game thread: [`Follow`]) that plays each announced game as `melee play
//! --replay` plays a live file (slp_play.rs), booting the engine once and moving to the next game with
//! `Engine::next_vs`. One rendered frame per 60 Hz tick, no interpolation. A log line per state change:
//! `idle`, `following set E/S`, `set E/S: game N`, `set E/S game N: in picture`, `set E/S ended`.
//!
//! Late: the relay sends a game in progress from its start, and it is played from there. More than [`LATE`] behind the
//! players, its ticks run as fast as they can, undrawn and unheard ([`Follow::catch_up`]), over the dark screen (or the
//! last picture, in a game already shown); `in picture` is logged at the game's first drawn frame.
use crate::ladder_api::{self, Base};
use crate::ladder_relay::LiveSet;
// the ladder API answers in melee_ladder's Json (the same parser as slippi_mm's)
use melee_ladder::json::Json;
use melee_net::slippi_mm::{Ws, READ_TIMED_OUT};
use melee_net::slippi_spectate::{json_str, json_u64, Seen, Watcher};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The window title, always (OBS's window capture matches it).
pub const TITLE: &str = "melee.rs spectate";
/// How often the live list (or `--onair`) is asked.
const POLL: Duration = Duration::from_secs(3);
/// The largest relay message kept (the site's ingest caps a message at 64 KiB; with the JSON around it, less than this).
const MAX_MSG: usize = 256 << 10;
/// The most event bytes one game may hold (a long game is a few MB): over it the connection is dropped.
const MAX_RAW: usize = 64 << 20;
/// Entries of the live list read at most.
const MAX_LIST: usize = 1000;
/// Reconnect backoff: from this, doubling, up to [`BACKOFF_MAX`].
const BACKOFF_MIN: Duration = Duration::from_millis(500);
const BACKOFF_MAX: Duration = Duration::from_secs(8);
/// After the game's end the last picture stays this many ticks, then the screen goes dark.
const END_HOLD: u32 = 120;
/// Frames behind the newest one received at which the playback runs ahead undrawn, and at which it has caught up (the
/// file grows every 100 ms).
const LATE: i32 = 60;
const CAUGHT_UP: i32 = 8;
/// How long one window tick may spend catching up.
const CATCH_UP_SLICE: Duration = Duration::from_millis(100);
/// A live file that has not grown for this long is played to its end (as slp_play's).
const LIVE_IDLE: Duration = Duration::from_secs(15);

fn log(m: &str) {
    eprintln!("spectate-follow: {m}");
}

// ---------------------------------------------------------------------------------------------------------------
// The selection (pure)

/// One line of `GET /v1/live?event=E` (the site's `LiveInfo`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub live: LiveSet,
    pub game_no: u64,
    /// The set's current game has ended (the next one has not started yet).
    pub ended: bool,
    /// When the set's current game started (unix seconds).
    pub started_at: i64,
}

/// A JSON number that is a whole number in 0..2^53.
fn whole(j: Option<&Json>) -> Option<u64> {
    let n = j?.num()?;
    (n >= 0.0 && n.fract() == 0.0 && n < 9_007_199_254_740_992.0).then_some(n as u64)
}

/// A JSON number that is a whole number in -2^53..2^53 (event ids: the demo event is -1).
fn whole_i(j: Option<&Json>) -> Option<i64> {
    let n = j?.num()?;
    (n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0).then_some(n as i64)
}

/// The live list: an array of objects; entries without the ids are skipped, at most [`MAX_LIST`] are read.
pub fn parse_list(j: &Json) -> Result<Vec<Entry>, String> {
    let Json::Arr(items) = j else { return Err("the live list is not an array".into()) };
    Ok(items
        .iter()
        .take(MAX_LIST)
        .filter_map(|e| {
            let live = LiveSet { event: whole_i(e.get("event_id"))?, set: whole(e.get("set_id"))? };
            Some(Entry {
                live,
                game_no: whole(e.get("game_no")).unwrap_or(0),
                ended: e.get("ended").and_then(Json::bool).unwrap_or(false),
                started_at: e.get("started_at").and_then(Json::num).filter(|n| n.is_finite()).map_or(0, |n| n as i64),
            })
        })
        .collect())
}

/// The set to follow: `current` while the list still names it; else the not-ended set of `event` that started last
/// (ties: the higher set id). None: nothing live (idle).
pub fn pick(list: &[Entry], event: i64, current: Option<LiveSet>) -> Option<LiveSet> {
    if let Some(c) = current.filter(|c| list.iter().any(|e| e.live == *c)) {
        return Some(c);
    }
    list.iter().filter(|e| e.live.event == event && !e.ended).max_by_key(|e| (e.started_at, e.live.set)).map(|e| e.live)
}

/// The `--onair` answer: the site's channel `onair.json` (`{"mode":..,"set":null|{"event":E,"set":S,..},"recap":..}`;
/// `set` null: nothing on air), or the bare forms `null` / `{"event":E,"set":S}`.
pub fn parse_onair(j: &Json) -> Result<Option<LiveSet>, String> {
    let ids = |o: &Json| match (whole_i(o.get("event")), whole(o.get("set"))) {
        (Some(event), Some(set)) => Ok(Some(LiveSet { event, set })),
        _ => Err("the on-air answer has no whole-number event and set".to_string()),
    };
    match j {
        Json::Null => Ok(None),
        Json::Obj(_) => match j.get("set") {
            Some(Json::Null) => Ok(None),
            Some(inner @ Json::Obj(_)) => ids(inner),
            _ => ids(j),
        },
        _ => Err("the on-air answer is neither null nor an object".into()),
    }
}

/// `--origin`: `https://host[:port]` (a real site) or `http://127.0.0.1:port` (a loopback test relay); nothing after
/// the authority but an optional `/`.
pub fn parse_origin(s: &str) -> Result<Base, String> {
    let (secure, rest) = if let Some(r) = s.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = s.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("--origin {s}: wants https://HOST or http://127.0.0.1:PORT"));
    };
    let auth = rest.strip_suffix('/').unwrap_or(rest);
    let (host, port) = match auth.rsplit_once(':') {
        Some((h, p)) => (h, p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse::<u16>().ok()).flatten().filter(|p| *p != 0).ok_or_else(|| format!("--origin {s}: bad port"))?),
        None => (auth, if secure { 443 } else { 0 }),
    };
    if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') {
        return Err(format!("--origin {s}: bad host"));
    }
    if !secure && (host != "127.0.0.1" || port == 0) {
        return Err(format!("--origin {s}: plain http only for http://127.0.0.1:PORT"));
    }
    Ok(Base { secure, host: host.to_ascii_lowercase(), port })
}

/// `--onair`: a path on the origin (`/...`) or a full URL on the origin itself; returns the path (with its query).
pub fn onair_path(base: &Base, s: &str) -> Result<String, String> {
    let path = if s.starts_with('/') {
        s.to_string()
    } else {
        let scheme = if base.secure { "https://" } else { "http://" };
        let rest = s.strip_prefix(scheme).ok_or_else(|| format!("--onair {s}: not on the origin ({scheme}{})", base.host))?;
        let (auth, path) = rest.split_once('/').map_or((rest, String::from("/")), |(a, p)| (a, format!("/{p}")));
        let default = if base.secure { 443 } else { 0 };
        let (host, port) = match auth.rsplit_once(':') {
            Some((h, p)) => (h, p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse::<u16>().ok()).flatten().ok_or_else(|| format!("--onair {s}: bad port"))?),
            None => (auth, default),
        };
        if !host.eq_ignore_ascii_case(&base.host) || port != base.port {
            return Err(format!("--onair {s}: not on the origin's host and port ({})", base.host));
        }
        path
    };
    if path.len() > 512 || !path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-_.~?=&%".contains(&b)) {
        return Err(format!("--onair {s}: the path has characters this client does not send"));
    }
    Ok(path)
}

// ---------------------------------------------------------------------------------------------------------------
// The relay stream of one set, into one growing `.slp` per game (pure apart from the files)

/// What one relay message meant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fed {
    Nothing,
    /// A new game began on the relay.
    GameStart(u64),
    /// A game's head and first frame are in its file: it can be played.
    FirstFrames { game_no: u64, path: PathBuf },
    /// The game's end is in its file (complete).
    GameEnd(u64),
}

struct GameBuf {
    game_no: u64,
    /// Which copy of the game: the site sends it again from the start under another number when another source took it over.
    feed: Option<u64>,
    last_cursor: Option<u64>,
    w: Watcher,
    groups: u32,
    path: PathBuf,
    announced: bool,
    done: bool,
    dirty: bool,
    last_write: Instant,
}

/// One followed set's stream. It lives across reconnects of that set: after a reconnect the relay sends the current
/// game's head and recent messages again, and what was already seen (same game, cursor not past the last) is skipped.
pub struct Feed {
    dir: PathBuf,
    live: LiveSet,
    game: Option<GameBuf>,
    /// Files of earlier games (the newest two are kept; the player may still be on the previous one).
    old: Vec<PathBuf>,
}

impl Feed {
    pub fn new(dir: &Path, live: LiveSet) -> Feed {
        Feed { dir: dir.to_path_buf(), live, game: None, old: Vec::new() }
    }

    /// One relay text message. An error (a malformed or oversized game) drops the connection.
    pub fn message(&mut self, t: &str) -> Result<Fed, String> {
        if t.len() > MAX_MSG {
            return Err(format!("a relay message over {} KB", MAX_MSG >> 10));
        }
        let kind = json_str(t, "type");
        let game_no = json_u64(t, "game_no");
        let cursor = json_u64(t, "cursor");
        match kind.as_deref() {
            Some("start_game") => {
                let no = game_no.unwrap_or_else(|| self.game.as_ref().map_or(1, |g| g.game_no + 1));
                let feed = json_u64(t, "feed");
                if self.game.as_ref().is_some_and(|g| g.game_no == no && (g.feed == feed || g.done)) {
                    return Ok(Fed::Nothing); // the same game again after a reconnect, or one already whole
                }
                if let Some(g) = self.game.take() {
                    self.old.push(g.path);
                    while self.old.len() > 2 {
                        let _ = std::fs::remove_file(self.old.remove(0));
                    }
                }
                let mut w = Watcher::default();
                w.message(t.as_bytes());
                // a new file for every copy: the window may still have the last one open
                let copy = feed.map_or(String::new(), |f| format!("-{f}"));
                let path = self.dir.join(format!("set-{}-{}-game-{no}{copy}.slp", self.live.event, self.live.set));
                self.game = Some(GameBuf { game_no: no, feed, last_cursor: cursor, w, groups: 0, path, announced: false, done: false, dirty: false, last_write: Instant::now() });
                Ok(Fed::GameStart(no))
            }
            Some(k @ ("game_event" | "end_game")) => {
                let Some(g) = self.game.as_mut() else { return Ok(Fed::Nothing) }; // joined without the game's head
                if game_no.is_some_and(|n| n != g.game_no) || json_u64(t, "feed") != g.feed || g.done {
                    return Ok(Fed::Nothing);
                }
                if let (Some(c), Some(last)) = (cursor, g.last_cursor) {
                    if c <= last {
                        return Ok(Fed::Nothing); // seen before the reconnect
                    }
                }
                if cursor.is_some() {
                    g.last_cursor = cursor;
                }
                if k == "end_game" {
                    g.w.message(t.as_bytes());
                    g.done = true;
                    if g.groups == 0 {
                        return Ok(Fed::Nothing);
                    }
                    write_slp(&g.path, &g.w, true)?;
                    let first = !g.announced;
                    g.announced = true;
                    return Ok(if first { Fed::FirstFrames { game_no: g.game_no, path: g.path.clone() } } else { Fed::GameEnd(g.game_no) });
                }
                match g.w.message(t.as_bytes()) {
                    Seen::Events(_) => {}
                    _ => return Err("a game_event without a readable payload".into()),
                }
                if g.w.raw.len() > MAX_RAW {
                    return Err(format!("the game is over {} MB", MAX_RAW >> 20));
                }
                g.groups += 1;
                g.dirty = true;
                // the head (Event Payloads, Game Start) and then a frame's events: playable
                if !g.announced && g.groups >= 2 {
                    write_slp(&g.path, &g.w, false)?;
                    g.announced = true;
                    g.dirty = false;
                    g.last_write = Instant::now();
                    return Ok(Fed::FirstFrames { game_no: g.game_no, path: g.path.clone() });
                }
                self.flush(false);
                Ok(Fed::Nothing)
            }
            _ => Ok(Fed::Nothing), // keepalives, anything a later relay adds
        }
    }

    /// Write the game in progress if it has new events (at most every 100 ms unless `now`).
    pub fn flush(&mut self, now: bool) {
        let Some(g) = self.game.as_mut().filter(|g| g.announced && g.dirty && !g.done) else { return };
        if !now && g.last_write.elapsed() < Duration::from_millis(100) {
            return;
        }
        match write_slp(&g.path, &g.w, false) {
            Ok(()) => {
                g.dirty = false;
                g.last_write = Instant::now();
            }
            Err(e) => log(&format!("{e} (tried again with the next events)")),
        }
    }
}

/// The `.slp` of `w` to `path`, replaced atomically (`.part`, then a rename; retried a moment while the player has
/// the file open).
fn write_slp(path: &Path, w: &Watcher, done: bool) -> Result<(), String> {
    let tmp = path.with_extension("slp.part");
    std::fs::write(&tmp, w.slp(done)).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let mut tries = 0;
    loop {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(_) if tries < 10 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The follower thread

/// A game the follower has ready for the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announce {
    pub seq: u64,
    pub live: LiveSet,
    pub game_no: u64,
    pub path: PathBuf,
    /// The relay is done with it: its end arrived, or the set was left (the file may stop short).
    pub over: bool,
}

#[derive(Default)]
pub struct Shared {
    pub game: Option<Announce>,
    pub quit: bool,
}

fn lock(s: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Opts {
    pub base: Base,
    pub event: i64,
    pub onair: Option<String>,
    pub dir: PathBuf,
    pub poll: Duration,
}

/// The set to follow now (`current`: the one followed).
fn choose(o: &Opts, current: Option<LiveSet>) -> Result<Option<LiveSet>, String> {
    match &o.onair {
        Some(p) => parse_onair(&ladder_api::get_at(&o.base, p)?),
        None => Ok(pick(&parse_list(&ladder_api::get_at(&o.base, &format!("/v1/live?event={}", o.event))?)?, o.event, current)),
    }
}

struct Following {
    live: LiveSet,
    feed: Feed,
    ws: Option<Ws>,
    backoff: Duration,
    next_try: Instant,
}

/// Apply what the feed saw to the shared state (and log the game's start).
fn publish(sh: &Mutex<Shared>, live: LiveSet, f: Fed, seq: &mut u64) {
    match f {
        Fed::Nothing => {}
        Fed::GameStart(n) => log(&format!("set {}: game {n}", live.arg())),
        Fed::FirstFrames { game_no, path } => {
            *seq += 1;
            let over = path.exists() && std::fs::read(&path).is_ok_and(|d| !crate::slp_play::in_progress(&d));
            lock(sh).game = Some(Announce { seq: *seq, live, game_no, path, over });
        }
        Fed::GameEnd(n) => {
            if let Some(a) = lock(sh).game.as_mut().filter(|a| a.live == live && a.game_no == n) {
                a.over = true;
            }
        }
    }
}

/// The follower: forever (until the window closes), poll, follow, reconnect.
pub fn follower(o: Opts, sh: Arc<Mutex<Shared>>) {
    let mut cur: Option<Following> = None;
    let mut last_poll: Option<Instant> = None;
    let mut poll_failing = false;
    let mut seq = 0u64;
    log("idle");
    loop {
        if lock(&sh).quit {
            if let Some(f) = cur.as_mut().and_then(|f| f.ws.as_mut()) {
                f.close();
            }
            return;
        }
        if last_poll.is_none_or(|t| t.elapsed() >= o.poll) {
            last_poll = Some(Instant::now());
            match choose(&o, cur.as_ref().map(|f| f.live)) {
                Ok(c) => {
                    if poll_failing {
                        log("the live list answers again");
                        poll_failing = false;
                    }
                    if c != cur.as_ref().map(|f| f.live) {
                        if let Some(mut f) = cur.take() {
                            if let Some(ws) = f.ws.as_mut() {
                                ws.close();
                            }
                            log(&format!("set {} ended", f.live.arg()));
                            if let Some(a) = lock(&sh).game.as_mut().filter(|a| a.live == f.live) {
                                a.over = true;
                            }
                            if c.is_none() {
                                log("idle");
                            }
                        }
                        if let Some(live) = c {
                            log(&format!("following set {}", live.arg()));
                            cur = Some(Following { live, feed: Feed::new(&o.dir, live), ws: None, backoff: BACKOFF_MIN, next_try: Instant::now() });
                        }
                    }
                }
                Err(e) => {
                    if !poll_failing {
                        log(&format!("live list: {e} (asked again every {} s)", o.poll.as_secs()));
                        poll_failing = true;
                    }
                }
            }
        }
        let Some(f) = cur.as_mut() else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        if f.ws.is_none() {
            let now = Instant::now();
            if now < f.next_try {
                std::thread::sleep((f.next_try - now).min(Duration::from_millis(200)));
                continue;
            }
            match crate::ladder_relay::connect(&o.base, f.live) {
                Ok(mut ws) => {
                    ws.set_max_message(MAX_MSG);
                    f.ws = Some(ws);
                }
                Err(e) => {
                    log(&format!("set {}: {e}; again in {} ms", f.live.arg(), f.backoff.as_millis()));
                    f.next_try = Instant::now() + f.backoff;
                    f.backoff = (f.backoff * 2).min(BACKOFF_MAX);
                    continue;
                }
            }
        }
        // read for about a second (the poll runs between)
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(1) {
            let ws = f.ws.as_mut().unwrap();
            let r = match ws.recv_text() {
                Ok(m) => f.feed.message(&m),
                Err(e) if e == READ_TIMED_OUT => {
                    f.feed.flush(true);
                    continue;
                }
                Err(e) => Err(format!("relay: {e}")),
            };
            match r {
                Ok(fed) => {
                    f.backoff = BACKOFF_MIN;
                    publish(&sh, f.live, fed, &mut seq);
                }
                Err(e) => {
                    ws.close();
                    f.ws = None;
                    f.feed.flush(true);
                    log(&format!("set {}: the relay dropped ({e}); again in {} ms", f.live.arg(), f.backoff.as_millis()));
                    f.next_try = Instant::now() + f.backoff;
                    f.backoff = (f.backoff * 2).min(BACKOFF_MAX);
                    break;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The window

use melee_platform::gfx::Presenter;
use melee_platform::{run_windowed, Game, PadSystem};
use winit::window::Window;

/// A game file still growing.
struct LiveFile {
    len: usize,
    changed: Instant,
    checked: Instant,
}

/// The game being shown.
struct Playing {
    seq: u64,
    /// `set E/S game N`, for the log.
    name: String,
    /// A frame of it was drawn.
    shown: bool,
    /// Catching up with the players ([`Follow::catch_up`]).
    late: bool,
    path: String,
    live: Option<LiveFile>,
    last_frame: i32,
    /// The relay is done with this game (see [`Announce::over`]).
    over: bool,
    /// Ticks since it ended (its last picture stays [`END_HOLD`] ticks).
    end_age: Option<u32>,
}

struct Follow {
    shared: Arc<Mutex<Shared>>,
    iso: String,
    e: Option<melee_engine::Engine>,
    presenter: Option<Presenter>,
    audio: Option<crate::audio::Audio>,
    frame: Option<Vec<melee_gx::draw::DrawCmd>>,
    packed: Option<melee_gx::render::Packed>,
    play: Option<Playing>,
    /// The last announced game started (or refused).
    started_seq: u64,
    /// The dark screen's state (its clear colour; nothing is drawn).
    dark: Box<melee_gx::state::GxState>,
    tick_no: u64,
    quit_at: Option<u64>,
    quit: bool,
}

impl Follow {
    /// Start announced game `a`: open its file, then boot (the first game) or the next VS match.
    fn start(&mut self, a: &Announce) -> Result<(), String> {
        let path = a.path.display().to_string();
        let (pl, scn, seed) = crate::slp_open(&path, None)?;
        let last_frame = pl.r.last;
        let data = melee_data::slp::read_replay(&path).map_err(|e| format!("{path}: {e}"))?;
        let live = crate::slp_play::in_progress(&data).then(|| LiveFile { len: data.len(), changed: Instant::now(), checked: Instant::now() });
        // SAFETY: the game thread, between ticks; the engine reads these as the match boots.
        unsafe { std::env::set_var("MELEE_TEST_SEED", seed.to_string()) };
        crate::replay_modes_active(pl.slippi_version());
        match self.e.as_mut() {
            Some(e) => {
                e.next_vs(scn)?;
                crate::install_replay(pl);
            }
            None => {
                let booted = crate::engine_disc(&self.iso).and_then(|disc| melee_engine::Engine::boot_vs(disc, 64 << 20, PadSystem::headless(), scn));
                crate::install_replay(pl);
                self.e = Some(booted?);
                if std::env::var_os("MELEE_GX_SYNC").is_none() {
                    melee_engine::gxbridge::enable_async();
                    melee_engine::gxbridge::shim().max_in_flight = Some(1);
                }
                if let Some(p) = self.presenter.as_mut() {
                    melee_engine::gxbridge::shim().gx.set_pipe_factory(p.renderer.pipe_factory());
                }
            }
        }
        if self.audio.is_some() {
            crate::engine_audio::start_stage_bgm();
        }
        self.frame = None;
        self.packed = None;
        self.play = Some(Playing { seq: a.seq, name: format!("set {} game {}", a.live.arg(), a.game_no), shown: false, late: false, path, live, last_frame, over: a.over, end_age: None });
        Ok(())
    }

    /// Live: the next frame is not in the file yet. Read it again (at most every 50 ms); true while it should wait.
    fn live_wait(p: &mut Playing) -> bool {
        let pl = unsafe { crate::r_in() };
        if pl.frame < pl.r.last {
            return false;
        }
        let Some(l) = p.live.as_ref() else { return false };
        l.checked.elapsed() < Duration::from_millis(50) || Self::read_on(p)
    }

    /// Read the live file again; true while there is still no next frame.
    fn read_on(p: &mut Playing) -> bool {
        let pl = unsafe { crate::r_in() };
        let Some(l) = p.live.as_mut() else { return false };
        l.checked = Instant::now();
        let data = melee_data::slp::read_replay(&p.path).unwrap_or_default();
        if data.len() != l.len {
            l.len = data.len();
            l.changed = Instant::now();
            if pl.reload_slp(&data) {
                p.last_frame = pl.r.last;
            }
            if !crate::slp_play::in_progress(&data) {
                p.live = None;
                return false;
            }
        } else if l.changed.elapsed() > LIVE_IDLE || p.over {
            p.live = None;
            return false;
        }
        pl.frame >= pl.r.last
    }

    /// Late (module doc): run ticks nobody sees for a moment. False: the next tick is one to show.
    fn catch_up(&mut self) -> bool {
        let _quiet = crate::play_net::QuietGuard::clear_on_drop();
        let t0 = Instant::now();
        loop {
            let Some(p) = self.play.as_mut().filter(|p| p.live.is_some()) else { return false };
            // SAFETY: the game thread, between ticks
            let behind = || unsafe { crate::r_in() }.r.last - unsafe { crate::r_in() }.frame;
            if p.late && behind() <= CAUGHT_UP {
                Self::read_on(p);
            }
            p.late = behind() > if p.late { CAUGHT_UP } else { LATE };
            if !p.late || t0.elapsed() > CATCH_UP_SLICE {
                return p.late;
            }
            crate::play_net::set_quiet(true);
            if !self.step() {
                self.play.as_mut().unwrap().end_age = Some(0);
                return true;
            }
            if let Some(a) = self.audio.as_mut() {
                a.tick_unheard();
            }
        }
    }

    /// One engine tick of the game shown; false once it has ended.
    fn step(&mut self) -> bool {
        let (Some(p), Some(e)) = (self.play.as_mut(), self.e.as_mut()) else { return false };
        if Self::live_wait(p) {
            return true;
        }
        let pl = unsafe { crate::r_in() };
        // the relay left this game and the playback has caught up: nothing more will come
        if p.live.is_none() && p.over && crate::slp_play::in_progress(&std::fs::read(&p.path).unwrap_or_default()) && pl.frame >= pl.r.last {
            log(&format!("the game stopped short at replay frame {}", pl.frame));
            e.leave_scene();
            return false;
        }
        crate::slp_play::replay_frame();
        let alive = e.tick();
        if let Some(fr) = melee_engine::gxbridge::take_frame() {
            self.frame = Some(fr);
            self.packed = melee_engine::gxbridge::shim().gx.packed.take();
        }
        let past_end = unsafe { crate::r_in() }.frame > p.last_frame + 600;
        if past_end {
            e.leave_scene();
        }
        alive && !past_end
    }
}

impl Game for Follow {
    fn tick(&mut self, pads: &mut PadSystem) {
        let mut st = [melee_platform::pad::pad_disconnected(); melee_platform::pad::PAD_CHANMAX];
        pads.read(&mut st); // headless: nothing is read
        crate::hang::beat();
        self.tick_no += 1;
        let announced = lock(&self.shared).game.clone();
        if let Some(a) = announced {
            if a.seq != self.started_seq {
                self.started_seq = a.seq;
                match self.start(&a) {
                    Ok(()) => log(&format!("playing set {} game {}", a.live.arg(), a.game_no)),
                    Err(e) => {
                        log(&format!("set {} game {}: cannot play it: {e}", a.live.arg(), a.game_no));
                        self.play = None;
                    }
                }
            } else if let Some(p) = self.play.as_mut().filter(|p| p.seq == a.seq) {
                p.over = a.over;
            }
        }
        match self.play.as_ref().map(|p| p.end_age) {
            Some(None) => {
                if !self.catch_up() {
                    let on = self.step();
                    if let Some(p) = self.play.as_mut() {
                        p.end_age = (!on).then_some(0);
                        if self.frame.is_some() && !p.shown {
                            p.shown = true;
                            // SAFETY: the game thread, between ticks
                            log(&format!("{}: in picture at frame {}", p.name, unsafe { crate::r_in() }.frame));
                        }
                    }
                }
            }
            Some(Some(t)) => {
                if t >= END_HOLD {
                    self.play = None;
                    self.frame = None;
                    self.packed = None;
                } else if let Some(p) = self.play.as_mut() {
                    p.end_age = Some(t + 1);
                }
            }
            None => {}
        }
        if let Some(a) = self.audio.as_mut() {
            a.tick();
        }
        if self.quit_at.is_some_and(|n| self.tick_no >= n) {
            log(&format!("--max-seconds: closing after {} ticks", self.tick_no));
            self.quit = true;
            lock(&self.shared).quit = true;
            if let Err(e) = crate::frame_dump::finish(self.presenter.as_ref()) {
                log(&format!("frame dump: {e}"));
            }
        }
    }

    fn set_interp(&mut self, _on: bool) -> bool {
        false // one rendered frame per tick
    }

    fn present(&mut self, window: &Arc<Window>, _alpha: f64) {
        if self.presenter.is_none() {
            match Presenter::new(window.clone()) {
                Ok(mut p) => {
                    if self.e.is_some() {
                        melee_engine::gxbridge::shim().gx.set_pipe_factory(p.renderer.pipe_factory());
                    }
                    p.offthread_drop = Some(|q| !melee_engine::arena::contains(q));
                    self.presenter = Some(p);
                }
                Err(e) => {
                    log(&format!("no renderer: {e}"));
                    self.quit = true;
                    lock(&self.shared).quit = true;
                    return;
                }
            }
        }
        let p = self.presenter.as_mut().unwrap();
        if self.play.as_ref().is_some_and(|p| p.shown) && self.e.is_some() {
            let frame = self.frame.take();
            let packed = self.packed.take();
            p.set_true_widescreen(melee_engine::view::renderer_widen());
            p.set_content_aspect(melee_engine::view::aspect());
            let pose = if frame.is_some() { melee_engine::gxbridge::shim().gx.pose.take() } else { None };
            p.set_match_scene(true);
            p.present_posed(&melee_engine::gxbridge::shim().gx.state, frame, pose, packed, None);
        } else {
            // idle, or a game not caught up with yet: a plain dark screen
            p.set_match_scene(false);
            p.set_content_aspect(16.0 / 9.0);
            p.present_posed(&self.dark, Some(Vec::new()), None, None, None);
        }
        // MELEE_FRAME_DUMP: the window's frames by tick (every MELEE_FRAME_DUMP_EVERY ticks)
        if let Some((dir, every)) = crate::retail_flow::frame_dump() {
            let n = self.tick_no as u32;
            if n > 0 && n % every == 0 {
                if let Err(e) = crate::frame_dump::capture(p, &dir, n) {
                    log(&format!("frame dump: {e}"));
                }
            }
            let _ = crate::frame_dump::pump(p);
        }
        if let Some(e) = p.renderer.gpu_fault() {
            log(&format!("GPU error, stopping: {e}"));
            self.quit = true;
            lock(&self.shared).quit = true;
        }
    }

    fn resized(&mut self, w: u32, h: u32) {
        melee_engine::view::set_window(w, h);
        if let Some(p) = self.presenter.as_mut() {
            p.resize(w, h);
        }
    }

    fn should_quit(&self) -> bool {
        self.quit
    }

    fn display_stats(&mut self) -> Option<(u64, u64, f64)> {
        self.presenter.as_ref().and_then(|p| p.frame_stats())
    }
}

const USAGE: &str = "usage: melee spectate-follow [--origin https://melee.rs] [--event 0] [--onair URL] [--iso DISC.iso] [--max-seconds N] [window options]
  Follows the newest live ladder set on the origin's relay, forever; a dark screen while nothing is live.
  Window: 1920x1080, widescreen, windowed unless the command line says otherwise. Title \"melee.rs spectate\".";

/// `melee spectate-follow ...` (module doc).
pub fn run(args: &[String]) -> ExitCode {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let has = |k: &str| args.iter().any(|a| a == k);
    if has("--help") || has("-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let base = match get("--origin") {
        Some(o) => match parse_origin(&o) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("spectate-follow: {e}");
                return ExitCode::from(2);
            }
        },
        None => ladder_api::base(),
    };
    let event = match get("--event").map(|v| v.parse::<i64>()) {
        None => 0,
        Some(Ok(n)) => n,
        Some(Err(_)) => {
            eprintln!("spectate-follow: --event wants a number");
            return ExitCode::from(2);
        }
    };
    let onair = match get("--onair").map(|u| onair_path(&base, &u)) {
        None => None,
        Some(Ok(p)) => Some(p),
        Some(Err(e)) => {
            eprintln!("spectate-follow: {e}");
            return ExitCode::from(2);
        }
    };
    // the play window's defaults: 1920x1080, widescreen, windowed (the command line wins)
    let mut a: Vec<String> = args.to_vec();
    if !has("--window") {
        a.extend(["--window".into(), "1920x1080".into()]);
    }
    if !has("--widescreen") && !has("--no-widescreen") {
        a.push("--widescreen".into());
    }
    if !has("--windowed") && !args.iter().any(|x| x.starts_with("--fullscreen")) {
        a.push("--windowed".into());
    }
    let args = &a[..];
    match crate::display::setup(args) {
        Ok(d) => crate::profile::start(&d, args),
        Err(e) => {
            eprintln!("spectate-follow: {e}");
            return ExitCode::from(2);
        }
    }
    let Ok(iso) = crate::iso_path(args) else {
        eprintln!("spectate-follow: no disc image (--iso or GW_ISO_VANILLA)");
        return ExitCode::from(2);
    };
    crate::crash::note_disc(&iso);
    if let Err(er) = crate::set_engine_mods(args) {
        eprintln!("spectate-follow: mods: {er}");
        return ExitCode::FAILURE;
    }
    let audio = if !has("--no-audio") && crate::cfg::flag("audio", true) {
        match crate::audio::Audio::boot(&iso, false) {
            Ok(au) => {
                crate::engine_audio::attach(false);
                // SAFETY: single-threaded start-up, before the engine reads it.
                unsafe { std::env::set_var("MELEE_ENGINE_PRE_DRAWS", "0") };
                Some(au)
            }
            Err(e) => {
                log(&format!("audio off: {e}"));
                None
            }
        }
    } else {
        None
    };
    // SAFETY: single-threaded start-up, before the engine reads them.
    unsafe {
        if std::env::var_os("MELEE_ENGINE_PRE_DRAWS").is_none() {
            std::env::set_var("MELEE_ENGINE_PRE_DRAWS", "1");
        }
        melee_engine::engine::RENDER = true;
    }
    if melee_engine::view::sim_view().is_none() {
        melee_engine::view::set_sim_view((1920.0f32 / 1080.0f32).to_bits());
    }
    let dir = std::env::temp_dir().join(format!("melee-spectate-follow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("spectate-follow: {}: {e}", dir.display());
        return ExitCode::FAILURE;
    }
    log(&format!(
        "origin {}://{}:{}, event {event}, {}",
        if base.secure { "https" } else { "http" },
        base.host,
        base.port,
        onair.as_deref().map_or("the newest live set".to_string(), |_| "on air from the --onair URL (not logged: it carries the channel key)".to_string())
    ));
    let shared = Arc::new(Mutex::new(Shared::default()));
    let opts = Opts { base, event, onair, dir: dir.clone(), poll: POLL };
    let sh = shared.clone();
    let follower_thread = match std::thread::Builder::new().name("spectate-follow".into()).spawn(move || follower(opts, sh)) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("spectate-follow: cannot start the follower: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut dark = Box::<melee_gx::state::GxState>::default();
    dark.clear_color = [0.035, 0.035, 0.045, 1.0];
    let game = Follow {
        shared: shared.clone(),
        iso,
        e: None,
        presenter: None,
        audio,
        frame: None,
        packed: None,
        play: None,
        started_seq: 0,
        dark,
        tick_no: 0,
        quit_at: get("--max-seconds").and_then(|v| v.parse::<u64>().ok()).map(|s| s * 60),
        quit: false,
    };
    // the fixed title; an agent's test run names its window (MELEE_WINDOW_TITLE), never set on the stream box
    let title = std::env::var("MELEE_WINDOW_TITLE").ok().filter(|t| !t.is_empty()).unwrap_or_else(|| TITLE.to_string());
    let cfg = crate::display::current().window_config(title, false);
    let r = run_windowed(game, PadSystem::headless(), cfg);
    lock(&shared).quit = true;
    let _ = follower_thread.join();
    let _ = std::fs::remove_dir_all(&dir);
    match r {
        Ok((ticks, _)) => {
            log(&format!("closed after {ticks} ticks"));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("spectate-follow: event loop: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_net::yougame_relay::b64;

    fn e(event: i64, set: u64, started_at: i64, ended: bool) -> Entry {
        Entry { live: LiveSet { event, set }, game_no: 1, ended, started_at }
    }
    fn ls(event: i64, set: u64) -> LiveSet {
        LiveSet { event, set }
    }

    #[test]
    fn picks_the_newest_live_set_and_sticks_to_it() {
        // nothing live: idle
        assert_eq!(pick(&[], 0, None), None);
        // the most recent start wins; other events are not looked at
        let l = [e(0, 4, 100, false), e(0, 9, 300, false), e(0, 7, 200, false), e(5, 1, 900, false)];
        assert_eq!(pick(&l, 0, None), Some(ls(0, 9)));
        assert_eq!(pick(&l, 5, None), Some(ls(5, 1)));
        // a set between games is not picked from idle
        let l2 = [e(0, 4, 100, false), e(0, 9, 300, true)];
        assert_eq!(pick(&l2, 0, None), Some(ls(0, 4)));
        // ties: the higher set id
        assert_eq!(pick(&[e(0, 3, 50, false), e(0, 8, 50, false)], 0, None), Some(ls(0, 8)));
        // the followed set stays while it is listed: across its games (ended between them) and when a newer one starts
        assert_eq!(pick(&[e(0, 4, 100, true), e(0, 9, 300, false)], 0, Some(ls(0, 4))), Some(ls(0, 4)));
        assert_eq!(pick(&[e(0, 4, 400, false), e(0, 9, 300, false)], 0, Some(ls(0, 4))), Some(ls(0, 4)));
        // the set gone (decided): the newest other one, or idle
        assert_eq!(pick(&[e(0, 9, 300, false)], 0, Some(ls(0, 4))), Some(ls(0, 9)));
        assert_eq!(pick(&[], 0, Some(ls(0, 4))), None);
        assert_eq!(pick(&[e(0, 9, 300, true)], 0, Some(ls(0, 4))), None);
    }

    #[test]
    fn reads_the_live_list() {
        let j = Json::parse(r#"[{"event_id":0,"set_id":12,"game_no":2,"ended":false,"started_at":1765400000,"messages":10,"event_bytes":5,"gaps":0,"viewers":1},
            {"event_id":0,"set_id":-1,"game_no":1},{"set_id":3},{"event_id":0,"set_id":1.5},{"event_id":0,"set_id":13,"ended":true}]"#)
        .unwrap();
        let l = parse_list(&j).unwrap();
        assert_eq!(l, vec![Entry { live: ls(0, 12), game_no: 2, ended: false, started_at: 1765400000 }, Entry { live: ls(0, 13), game_no: 0, ended: true, started_at: 0 }]);
        assert!(parse_list(&Json::parse(r#"{"error":"x"}"#).unwrap()).is_err());
        assert_eq!(parse_list(&Json::parse("[]").unwrap()).unwrap(), vec![]);
    }

    #[test]
    fn reads_the_onair_answer() {
        assert_eq!(parse_onair(&Json::parse("null").unwrap()), Ok(None));
        assert_eq!(parse_onair(&Json::parse(r#"{"event":0,"set":42}"#).unwrap()), Ok(Some(ls(0, 42))));
        for bad in [r#"{"event":0}"#, r#"{"event":"0","set":1}"#, r#"{"event":0,"set":-2}"#, "[]", "7"] {
            assert!(parse_onair(&Json::parse(bad).unwrap()).is_err(), "{bad}");
        }
    }

    #[test]
    fn origin_and_onair_stay_on_the_origin() {
        assert_eq!(parse_origin("https://melee.rs"), Ok(Base::real()));
        assert_eq!(parse_origin("https://melee.rs/"), Ok(Base::real()));
        assert_eq!(parse_origin("https://staging.melee.rs:8443"), Ok(Base { secure: true, host: "staging.melee.rs".into(), port: 8443 }));
        assert_eq!(parse_origin("http://127.0.0.1:4100"), Ok(Base::loopback(4100)));
        for bad in ["http://melee.rs", "http://127.0.0.1", "http://localhost:4100", "ws://melee.rs", "https://melee.rs/x", "https://a@melee.rs", "https://melee.rs:0", "melee.rs", "https://"] {
            assert!(parse_origin(bad).is_err(), "{bad}");
        }
        let real = Base::real();
        assert_eq!(onair_path(&real, "/v1/channel/onair").as_deref(), Ok("/v1/channel/onair"));
        assert_eq!(onair_path(&real, "https://melee.rs/v1/channel/onair?x=1").as_deref(), Ok("/v1/channel/onair?x=1"));
        assert_eq!(onair_path(&real, "https://MELEE.RS:443/o").as_deref(), Ok("/o"));
        for bad in ["https://evil.example/o", "https://melee.rs.evil.example/o", "http://melee.rs/o", "https://melee.rs:444/o", "/o o", "/o\r\nHost: x"] {
            assert!(onair_path(&real, bad).is_err(), "{bad}");
        }
        assert_eq!(onair_path(&Base::loopback(4100), "http://127.0.0.1:4100/onair").as_deref(), Ok("/onair"));
    }

    fn ev(cmd: u8, n: usize) -> Vec<u8> {
        let mut v = vec![0u8; n];
        v[0] = cmd;
        v
    }

    /// The viewer messages of game `no` of a set, as the site sends them (`type`, `cursor`, `game_no`, `payload`).
    fn game(no: u64, frames: usize) -> (Vec<String>, Vec<u8>) {
        let head = [ev(0x35, 7), ev(0x36, 40)].concat();
        let fr = [ev(0x3A, 13), ev(0x37, 30), ev(0x38, 30), ev(0x3C, 9)].concat();
        let mut groups = vec![head];
        groups.extend(std::iter::repeat(fr).take(frames));
        groups.push(ev(0x39, 7));
        let mut m = vec![format!(r#"{{"type":"start_game","cursor":0,"game_no":{no}}}"#)];
        for (i, g) in groups.iter().enumerate() {
            m.push(format!(r#"{{"type":"game_event","cursor":{},"game_no":{no},"payload":"{}"}}"#, i + 1, b64(g)));
        }
        m.push(format!(r#"{{"type":"end_game","cursor":{},"game_no":{no}}}"#, groups.len() + 1));
        (m, groups.concat())
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("melee-spectate-follow-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn follows_a_set_across_games_and_reconnects() {
        let dir = tmp("games");
        let set = ls(0, 12);
        let mut f = Feed::new(&dir, set);
        let (g1, raw1) = game(1, 5);
        let mut seen = vec![];
        for m in &g1[..4] {
            seen.push(f.message(m).unwrap());
        }
        let p1 = dir.join("set-0-12-game-1.slp");
        assert_eq!(seen, vec![Fed::GameStart(1), Fed::Nothing, Fed::FirstFrames { game_no: 1, path: p1.clone() }, Fed::Nothing]);
        assert!(crate::slp_play::in_progress(&std::fs::read(&p1).unwrap()));
        // the relay drops; the reconnect sends the head and the recent messages again: nothing doubles
        let mut again: Vec<String> = vec![g1[0].clone(), g1[1].clone()];
        again.extend(g1[3..].iter().cloned());
        let mut last = Fed::Nothing;
        for m in &again {
            let r = f.message(m).unwrap();
            if r != Fed::Nothing {
                last = r;
            }
        }
        assert_eq!(last, Fed::GameEnd(1));
        let d = std::fs::read(&p1).unwrap();
        assert!(!crate::slp_play::in_progress(&d));
        assert_eq!(&d[15..15 + raw1.len()], &raw1[..], "the game's events once each, in order");
        // a late repeat of the ended game changes nothing; the next game of the set gets its own file
        assert_eq!(f.message(&g1[2]).unwrap(), Fed::Nothing);
        let (g2, raw2) = game(2, 3);
        let r: Vec<Fed> = g2.iter().map(|m| f.message(m).unwrap()).filter(|r| *r != Fed::Nothing).collect();
        let p2 = dir.join("set-0-12-game-2.slp");
        assert_eq!(r, vec![Fed::GameStart(2), Fed::FirstFrames { game_no: 2, path: p2.clone() }, Fed::GameEnd(2)]);
        assert_eq!(&std::fs::read(&p2).unwrap()[15..15 + raw2.len()], &raw2[..]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Another source takes the game over: it comes again from its start under another `feed`, into a file of its own.
    #[test]
    fn a_game_taken_over_starts_again() {
        let dir = tmp("takeover");
        let mut f = Feed::new(&dir, ls(0, 12));
        let (g, raw) = game(1, 5);
        let copy = |n: u64| -> Vec<String> { g.iter().map(|m| m.replacen('{', &format!("{{\"feed\":{n},"), 1)).collect() };
        let (a, b) = (copy(3), copy(4));
        for m in &a[..4] {
            f.message(m).unwrap();
        }
        assert_eq!(f.message(&a[0]).unwrap(), Fed::Nothing, "a reconnect to the same copy");
        let r: Vec<Fed> = b.iter().map(|m| f.message(m).unwrap()).filter(|r| *r != Fed::Nothing).collect();
        let p = dir.join("set-0-12-game-1-4.slp");
        assert_eq!(r, vec![Fed::GameStart(1), Fed::FirstFrames { game_no: 1, path: p.clone() }, Fed::GameEnd(1)]);
        assert_eq!(&std::fs::read(&p).unwrap()[15..15 + raw.len()], &raw[..]);
        assert_eq!(f.message(&a[4]).unwrap(), Fed::Nothing, "nothing of the old copy is mixed in");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_malformed_and_oversized_messages() {
        let dir = tmp("bad");
        let mut f = Feed::new(&dir, ls(0, 1));
        // before any game: events are ignored, unknown types too
        assert_eq!(f.message(r#"{"type":"game_event","cursor":3,"game_no":1,"payload":"AAAA"}"#), Ok(Fed::Nothing));
        assert_eq!(f.message(r#"{"type":"keepalive"}"#), Ok(Fed::Nothing));
        assert_eq!(f.message("not json at all"), Ok(Fed::Nothing));
        f.message(r#"{"type":"start_game","cursor":0,"game_no":1}"#).unwrap();
        assert!(f.message(r#"{"type":"game_event","cursor":1,"game_no":1,"payload":"!!not base64!!"}"#).is_err());
        assert!(f.message(r#"{"type":"game_event","cursor":2,"game_no":1}"#).is_err());
        let big = format!(r#"{{"type":"game_event","cursor":3,"game_no":1,"payload":"{}"}}"#, "A".repeat(MAX_MSG));
        assert!(f.message(&big).is_err());
        // events of another game number than the one started are not mixed in
        assert_eq!(f.message(&format!(r#"{{"type":"game_event","cursor":4,"game_no":2,"payload":"{}"}}"#, b64(&ev(0x35, 7)))), Ok(Fed::Nothing));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_follower_finds_a_set_on_a_loopback_relay() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        // a loopback site: GET /v1/live?event=0 lists set 0/12; its viewer socket streams one game, then holds
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (msgs, raw) = game(1, 4);
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { return };
                let msgs = msgs.clone();
                std::thread::spawn(move || {
                    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
                    let mut req = Vec::new();
                    let mut b = [0u8; 1024];
                    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut b) {
                            Ok(n) if n > 0 => req.extend_from_slice(&b[..n]),
                            _ => return,
                        }
                    }
                    let req = String::from_utf8_lossy(&req).into_owned();
                    if req.starts_with("GET /v1/live?event=0 ") {
                        let body = r#"[{"event_id":0,"set_id":12,"game_no":1,"ended":false,"started_at":5}]"#;
                        let _ = s.write_all(format!("HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
                    } else if req.starts_with("GET /v1/live/0/12?from=start ") {
                        let _ = s.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n");
                        for m in &msgs {
                            let mut fr = vec![0x81u8];
                            if m.len() < 126 {
                                fr.push(m.len() as u8);
                            } else {
                                fr.push(126);
                                fr.extend_from_slice(&(m.len() as u16).to_be_bytes());
                            }
                            fr.extend_from_slice(m.as_bytes());
                            let _ = s.write_all(&fr);
                        }
                        std::thread::sleep(Duration::from_secs(3));
                    } else {
                        let _ = s.write_all(b"HTTP/1.0 404 Not Found\r\n\r\n");
                    }
                });
            }
        });
        let dir = tmp("follower");
        let sh = Arc::new(Mutex::new(Shared::default()));
        let o = Opts { base: Base::loopback(port), event: 0, onair: None, dir: dir.clone(), poll: Duration::from_millis(300) };
        let s2 = sh.clone();
        let t = std::thread::spawn(move || follower(o, s2));
        let t0 = Instant::now();
        let a = loop {
            if let Some(a) = lock(&sh).game.clone().filter(|a| a.over) {
                break a;
            }
            assert!(t0.elapsed() < Duration::from_secs(10), "no game announced");
            std::thread::sleep(Duration::from_millis(20));
        };
        lock(&sh).quit = true;
        t.join().unwrap();
        assert_eq!((a.seq, a.live, a.game_no), (1, ls(0, 12), 1));
        let d = std::fs::read(&a.path).unwrap();
        assert!(!crate::slp_play::in_progress(&d));
        assert_eq!(&d[15..15 + raw.len()], &raw[..]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The site's demo replays live under event -1 (live_stats::DEMO_EVENT): the list, the on-air answer and the
    /// relay URL all take a negative event id.
    #[test]
    fn demo_event_is_negative() {
        let j = Json::parse(r#"[{"event_id":-1,"set_id":2,"game_no":1,"ended":false,"started_at":5}]"#).unwrap();
        let l = parse_list(&j).unwrap();
        assert_eq!(pick(&l, -1, None), Some(ls(-1, 2)));
        assert_eq!(parse_onair(&Json::parse(r#"{"event":-1,"set":2}"#).unwrap()).unwrap(), Some(ls(-1, 2)));
        assert!(parse_onair(&Json::parse(r#"{"event":-1.5,"set":2}"#).unwrap()).is_err());
        assert_eq!(LiveSet::parse_arg("-1/2"), Some(ls(-1, 2)));
        assert_eq!(LiveSet::parse_arg("--1/2"), None);
        // The site's channel onair.json: ids nested under "set"; "set": null is nothing on air.
        let site = r#"{"mode":"pinned","recap":{"id":"-1-2-3","set_id":2,"version":3},"set":{"event":-1,"set":8,"game_no":1,"best_of":3,"ended":false,"replay":true,"state":"done","players":[]}}"#;
        assert_eq!(parse_onair(&Json::parse(site).unwrap()).unwrap(), Some(ls(-1, 8)));
        assert_eq!(parse_onair(&Json::parse(r#"{"mode":"auto","recap":null,"set":null}"#).unwrap()).unwrap(), None);
        assert!(parse_onair(&Json::parse(r#"{"mode":"auto","set":{"event":-1}}"#).unwrap()).is_err());
    }
}
