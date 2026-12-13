//! End to end tests of `ladder_ranked_tick` (docs/rust-port/notes/ladder-client.md 2b, 2c, 3c): a ladder or bracket
//! set played tick by tick on the game's side, through the tick's real inputs. In process, no window, no network
//! beyond 127.0.0.1, no Slippi:
//! - **the site**: a loopback HTTP mock of the ladder API (`/me`, the queue, a set's procedure and its moves, its
//!   verdict, `back`), answering the real ladder thread (`ladder_client::harness`: the worker's own calls and parsing).
//!   The opponent's moves and the games' results are the test's, on the site;
//! - **the matchmaker and the opponent**: the host's session as `slippi_css_host` runs it on the select's state (the
//!   search, the link with the peer's hello, both lock-ins, the kept link of a set's next game), the opponent searching
//!   for this player or not;
//! - **the select**: the online select's frame as `slippi_css::inputs` runs it (its pure steps `mid_set_keys`,
//!   `guided_css`, the strike screen's `sss_input` / `sss_tick`, the door's `door_default`), with the player's pad.
//!
//! A tick is retail_flow's order: the overlay's ladder rows (`ui_tick`: the view read), the frame (the select or the
//! strike screen), `ladder_ranked_tick`, the host's pick and session; the ladder thread answers between ticks.
use super::*;
use crate::ladder_client::harness::{self as lh, Ladder};
use melee_modes::tu::slippi_proc as sp;
use melee_types::{HSD_PAD_A, HSD_PAD_START, HSD_PAD_Z};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// The screens the harness shows (bit 0: set; bit 1: the online select; bit 2: its stage select), for `css_up` /
/// `sss_up` (no engine runs the select's scenes here).
static SCREENS: AtomicU8 = AtomicU8::new(0);

/// The harness's screens while a test runs: `(select, stage select)`.
pub(super) fn screens() -> Option<(bool, bool)> {
    let s = SCREENS.load(Ordering::Relaxed);
    (s & 1 != 0).then_some((s & 2 != 0, s & 4 != 0))
}

fn show(css: bool, sss: bool) {
    SCREENS.store(1 | u8::from(css) << 1 | u8::from(sss) << 2, Ordering::Relaxed);
}

const SET: i64 = 41;
const ME_ID: i64 = 1;
const OPP_ID: i64 = 2;
const FOX: u8 = 2;
const MARTH: u8 = 9;
/// The starters (external ids); Fountain of Dreams (2) is out of the pool.
const STARTERS: [u16; 5] = [3, 8, 28, 31, 32];
/// Frames the matchmaker takes to pair two searching players, and the kept link's take-over.
const LINK_FRAMES: u32 = 30;
const TAKE_OVER_FRAMES: u32 = 10;
/// A game, and its results before the select comes back.
const FIGHT_FRAMES: u32 = 30;
const RESULTS_FRAMES: u32 = 20;
/// The select's scene change to the stage select.
const SCENE_TICKS: u32 = 4;

// ---------------------------------------------------------------------------------------------------------------
// The site

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Char,
    Strike,
    Ban,
    Pick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Me,
    Opp,
    Both,
}

impl Side {
    fn idx(self) -> usize {
        usize::from(self == Side::Opp)
    }
    fn word(self) -> &'static str {
        match self {
            Side::Me => "me",
            Side::Opp => "opponent",
            Side::Both => "both",
        }
    }
    fn other(self) -> Side {
        if self == Side::Me {
            Side::Opp
        } else {
            Side::Me
        }
    }
}

/// A bracket set's procedure as the site runs it (the site repo's docs/set-procedure.md, as this player sees it).
struct Proc {
    rev: u32,
    game: u8,
    phase: &'static str,
    /// The game's steps to come: the first is on (`left` moves of it).
    steps: Vec<(Step, Side, u8)>,
    /// Each stage: its id, state and who closed it.
    cells: Vec<(u16, &'static str, Option<Side>)>,
    /// `[me, opponent]` declared fighters.
    chars: [Option<u8>; 2],
    chosen: Option<u16>,
}

/// A ladder set's stage rule as the site runs it (the site repo's docs/ladder.md, `random_then_loser_picks` at
/// 877ce72): game 1 on the site's random stage, then the last game's loser picks, never their own last win.
struct Rule {
    rev: u32,
    game: u8,
    chosen: Option<u16>,
    picker: Option<Side>,
    deadline: i64,
    /// Each side's most recent win's stage, `[me, opponent]`.
    last_win: [Option<u16>; 2],
    /// The status leaves `excluded_stages` out (a site whose status lags its rule): the pick of the last win reaches
    /// the site, which refuses it (`dsr`).
    hide_excluded: bool,
}

const LEGAL: [u16; 6] = [2, 3, 8, 28, 31, 32];

impl Rule {
    fn excluded(&self) -> Vec<u16> {
        match self.picker {
            Some(p) if self.chosen.is_none() => self.last_win[p.idx()].into_iter().collect(),
            _ => Vec::new(),
        }
    }
    fn json(&self, me: Side) -> String {
        let picker = match self.picker {
            Some(p) if self.chosen.is_none() => format!("\"{}\"", if p == me { "me" } else { "opponent" }),
            _ => "null".into(),
        };
        let deadline = if self.chosen.is_none() && self.picker.is_some() { self.deadline.to_string() } else { "null".into() };
        let ex: Vec<String> = if self.hide_excluded { Vec::new() } else { self.excluded().iter().map(u16::to_string).collect() };
        format!(
            r#""stage_rule":"random_then_loser_picks","stage_rev":{},"stage_game":{},"chosen_stage":{},"picker":{picker},"pick_deadline":{deadline},"excluded_stages":[{}]"#,
            self.rev,
            self.game,
            self.chosen.map_or("null".to_string(), |c| c.to_string()),
            ex.join(",")
        )
    }
    /// `side` picks `stage` on revision `rev` of game `game`; the site's 409 code otherwise.
    fn pick(&mut self, side: Side, rev: u32, game: u8, stage: u16) -> Result<(), &'static str> {
        if rev != self.rev || game != self.game {
            return Err("stale");
        }
        if self.chosen.is_some() || self.picker != Some(side) {
            return Err("not_your_turn");
        }
        if !LEGAL.contains(&stage) {
            return Err("not_in_pool");
        }
        if self.last_win[side.idx()] == Some(stage) {
            return Err("dsr");
        }
        self.chosen = Some(stage);
        self.rev += 1;
        Ok(())
    }
    /// The pick's clock ran out: the site picks among the stages still open (the first, here).
    fn time_out(&mut self) -> u16 {
        let ex = self.excluded();
        let st = *LEGAL.iter().find(|s| !ex.contains(s)).expect("an open stage");
        self.chosen = Some(st);
        self.rev += 1;
        st
    }
    fn state_json(&self) -> String {
        format!(r#"{{"set_id":{SET},"rev":{},"game_no":{},"phase":"procedure","chosen_stage":{},"stage_rule":"random_then_loser_picks","excluded_stages":[{}]}}"#,
            self.rev, self.game, self.chosen.map_or("null".to_string(), |c| c.to_string()),
            self.excluded().iter().map(u16::to_string).collect::<Vec<_>>().join(","))
    }
}

struct SiteSt {
    /// A ladder set's stage rule (None: off, the fields absent).
    rule: Option<Rule>,
    matched: bool,
    procedure: bool,
    event: Option<&'static str>,
    /// `[me, opponent]`
    wins: [i64; 2],
    done: bool,
    proc: Proc,
    /// Every request: `METHOD path` (and a move's kind and value).
    reqs: Vec<String>,
    /// The between-games wait's deadline in the queue's answer (`rejoin.until`, the opponent must come back).
    rejoin_until: Option<i64>,
    /// The set ended by a forfeit (`reason: forfeit: ...` in the set's answer).
    forfeit: bool,
    /// `POST .../forfeit` is answered (else 404, as a site that never got it).
    forfeit_route: bool,
}

fn cells() -> Vec<(u16, &'static str, Option<Side>)> {
    std::iter::once((2, "out_of_pool", None)).chain(STARTERS.iter().map(|&s| (s, "open", None))).collect()
}

impl SiteSt {
    /// A Bo3 set matched at the client's start: a bracket set with its procedure (game 1: the blind declaration, then
    /// strikes 1-2-1, this player first), or a ladder set.
    fn new(bracket: bool) -> SiteSt {
        let proc = Proc { rev: 1, game: 1, phase: "procedure", steps: vec![(Step::Char, Side::Both, 1), (Step::Strike, Side::Me, 1), (Step::Strike, Side::Opp, 2), (Step::Strike, Side::Me, 1)], cells: cells(), chars: [None; 2], chosen: None };
        SiteSt { rule: None, matched: true, procedure: bracket, event: bracket.then_some("Winter Cup"), wins: [0, 0], done: false, proc, reqs: Vec::new(), rejoin_until: None, forfeit: false, forfeit_route: false }
    }

    /// A ladder set with the stage rule: game 1 on the site's random stage `g1`.
    fn ladder_rule(g1: u16) -> SiteSt {
        SiteSt { rule: Some(Rule { rev: 2, game: 1, chosen: Some(g1), picker: None, deadline: 0, last_win: [None; 2], hide_excluded: false }), ..SiteSt::new(false) }
    }

    /// A move of `side`; the site's refusal code otherwise.
    fn play(&mut self, side: Side, step: Step, value: u16) -> Result<(), &'static str> {
        let p = &mut self.proc;
        if p.phase != "procedure" {
            return Err("not_in_procedure");
        }
        let Some(&(kind, who, left)) = p.steps.first() else { return Err("no_step") };
        if kind != step {
            return Err("wrong_step");
        }
        if !(who == side || who == Side::Both && p.chars[side.idx()].is_none()) {
            return Err("not_your_turn");
        }
        match step {
            Step::Char => {
                p.chars[side.idx()] = Some(value as u8);
                if who != Side::Both || p.chars.iter().all(Option::is_some) {
                    p.steps.remove(0);
                }
            }
            _ => {
                let c = p.cells.iter_mut().find(|c| c.0 == value && c.1 == "open").ok_or("stage_closed")?;
                c.1 = match step {
                    Step::Strike => "struck",
                    Step::Ban => "banned",
                    _ => "chosen",
                };
                c.2 = Some(side);
                if step == Step::Pick {
                    p.chosen = Some(value);
                }
                if left > 1 {
                    p.steps[0].2 -= 1;
                } else {
                    p.steps.remove(0);
                }
            }
        }
        p.rev += 1;
        if p.steps.is_empty() {
            // the game is settled: the last open starter after the strikes, or the pick
            if p.chosen.is_none() {
                let c = p.cells.iter_mut().find(|c| c.1 == "open").expect("a stage left");
                c.1 = "chosen";
                p.chosen = Some(c.0);
            }
            p.phase = "ready";
        }
        Ok(())
    }

    /// The site counts a game won by `winner`: the next game's procedure (the winner bans, the loser picks, the winner
    /// declares, then the loser), or the set's end.
    fn count_game(&mut self, winner: Side) {
        self.wins[winner.idx()] += 1;
        let over = self.wins.iter().any(|&w| w >= 2);
        if let Some(r) = self.rule.as_mut() {
            r.last_win[winner.idx()] = r.chosen;
            r.rev += 1;
            if !over {
                r.game += 1;
                r.chosen = None;
                r.picker = Some(winner.other());
                r.deadline = crate::ladder_auth::now_unix() + 30;
            }
        }
        let p = &mut self.proc;
        p.rev += 1;
        if self.wins.iter().any(|&w| w >= 2) {
            self.done = true;
            self.matched = false;
            p.phase = "done";
            p.steps.clear();
            return;
        }
        let loser = winner.other();
        p.game += 1;
        p.phase = "procedure";
        p.steps = vec![(Step::Ban, winner, 1), (Step::Pick, loser, 1), (Step::Char, winner, 1), (Step::Char, loser, 1)];
        p.cells = cells();
        p.chars = [None; 2];
        p.chosen = None;
    }

    fn queue_json(&self) -> String {
        if !self.matched {
            return r#"{"state":"idle"}"#.into();
        }
        let event = self.event.map_or("null".to_string(), |e| format!(r#"{{"name":"{e}"}}"#));
        let procedure = if self.procedure { r#"{"preset":"standard","version":1}"# } else { "null" };
        let rejoin = self.rejoin_until.map_or("null".to_string(), |u| format!(r#"{{"until":{u},"side":"opponent"}}"#));
        let stage = self.rule.as_ref().map_or(String::new(), |r| format!(",{}", r.json(Side::Me)));
        format!(
            r#"{{"state":"matched","set_id":{SET},"opponent":"Zest","opponent_code":"ZEST#2","best_of":3,"wins":[{},{}],"ruleset":{{"best_of":3,"stocks":4,"timer_secs":480,"legal_stages":[2,3,8,28,31,32]}},"event":{event},"procedure":{procedure},"rejoin":{rejoin}{stage}}}"#,
            self.wins[0], self.wins[1]
        )
    }

    fn proc_json(&self) -> String {
        let p = &self.proc;
        let deadline = crate::ladder_auth::now_unix() + 30;
        let step = match p.steps.first() {
            Some((kind, who, left)) if p.phase == "procedure" => {
                let k = match kind {
                    Step::Char => "character",
                    Step::Strike => "strike",
                    Step::Ban => "ban",
                    Step::Pick => "pick",
                };
                format!(r#"{{"kind":"{k}","who":"{}","left":{left},"deadline":{deadline},"timer_s":30}}"#, who.word())
            }
            _ => "null".into(),
        };
        let stages: Vec<String> = p
            .cells
            .iter()
            .map(|(id, st, by)| match by {
                Some(b) => format!(r#"{{"id":{id},"state":"{st}","by":"{}"}}"#, b.word()),
                None => format!(r#"{{"id":{id},"state":"{st}"}}"#),
            })
            .collect();
        // a blind declaration: the opponent's is hidden until both are in
        let blind = matches!(p.steps.first(), Some((Step::Char, Side::Both, _)));
        let ch = |c: Option<u8>, hide: bool| match c {
            Some(_) if hide => r#""hidden""#.to_string(),
            Some(c) => c.to_string(),
            None => "null".into(),
        };
        format!(
            r#"{{"set_id":{SET},"rev":{},"game_no":{},"best_of":3,"score":[{},{}],"phase":"{}","front":"game","step":{step},"first_mover":"me","missed":[0,0],"stages":[{}],"characters":{{"me":{},"opponent":{}}},"chosen_stage":{},"web_url":"https://melee.rs/ladder/sets/{SET}"}}"#,
            p.rev,
            p.game,
            self.wins[0],
            self.wins[1],
            p.phase,
            stages.join(","),
            ch(p.chars[0], false),
            ch(p.chars[1], blind),
            p.chosen.map_or("null".to_string(), |c| c.to_string())
        )
    }

    /// The answer to an upload of the last game: counted, with the set's state and score.
    fn upload_json(&self) -> String {
        format!(r#"{{"state":"counted","set":{{"state":"{}","wins":[{},{}]}}}}"#, if self.done { "done" } else { "active" }, self.wins[0], self.wins[1])
    }

    fn verdict_json(&self) -> String {
        let winner = if !self.done {
            "null".to_string()
        } else if self.wins[0] > self.wins[1] {
            ME_ID.to_string()
        } else {
            OPP_ID.to_string()
        };
        let reason = if self.forfeit { r#","reason":"forfeit: did not come back""# } else { "" };
        format!(r#"{{"state":"{}","a":{{"account_id":{ME_ID}}},"b":{{"account_id":{OPP_ID}}},"wins":[{},{}],"winner":{winner}{reason}}}"#, if self.done { "done" } else { "active" }, self.wins[0], self.wins[1])
    }

    /// One request: `(status, body)`.
    fn answer(&mut self, method: &str, target: &str, body: &str) -> (u16, String) {
        let path = target.split('?').next().unwrap_or("");
        let set = format!("/ladder/api/sets/{SET}");
        let mut line = if path == "/ladder/api/queue" { format!("{method} {target}") } else { format!("{method} {path}") };
        let r = match (method, path) {
            ("GET", "/ladder/api/me") => (200, format!(r#"{{"account_id":{ME_ID},"name":"Maple","code":"MAPL#1","member":true,"queue":{}}}"#, self.queue_json())),
            ("GET", "/ladder/api/queue") => (200, self.queue_json()),
            ("POST" | "DELETE", "/ladder/api/queue") => (204, String::new()),
            ("GET", p) if p == format!("{set}/procedure") && self.procedure => (200, self.proc_json()),
            ("POST", p) if p == format!("{set}/procedure/moves") && self.procedure => {
                let j = melee_net::slippi_mm::Json::parse(body).expect("a move's body");
                let num = |k: &str| j.get(k).and_then(melee_net::slippi_mm::Json::num).unwrap_or(-1.0);
                let kind = j.get("kind").and_then(melee_net::slippi_mm::Json::str).unwrap_or("").to_string();
                let value = num("value") as u16;
                line = format!("{line} {kind} {value}");
                let step = match kind.as_str() {
                    "character" => Some(Step::Char),
                    "strike" => Some(Step::Strike),
                    "ban" => Some(Step::Ban),
                    "pick" => Some(Step::Pick),
                    _ => None,
                };
                let r = if num("rev") as u32 != self.proc.rev || num("game_no") as u8 != self.proc.game {
                    Err("stale")
                } else {
                    step.ok_or("bad_kind").and_then(|s| self.play(Side::Me, s, value))
                };
                match r {
                    Ok(()) => (200, self.proc_json()),
                    Err(code) => (409, format!(r#"{{"code":"{code}","state":{}}}"#, self.proc_json())),
                }
            }
            // a ladder set's stage rule: the loser's pick
            ("POST", p) if p == format!("{set}/procedure/moves") && self.rule.is_some() => {
                let j = melee_net::slippi_mm::Json::parse(body).expect("a pick's body");
                let num = |k: &str| j.get(k).and_then(melee_net::slippi_mm::Json::num).unwrap_or(-1.0);
                let kind = j.get("kind").and_then(melee_net::slippi_mm::Json::str).unwrap_or("").to_string();
                let value = num("value") as u16;
                line = format!("{line} {kind} {value}");
                let r = self.rule.as_mut().unwrap();
                let res = if kind == "pick" { r.pick(Side::Me, num("rev") as u32, num("game_no") as u8, value) } else { Err("wrong_kind") };
                match res {
                    Ok(()) => (200, r.state_json()),
                    Err(code) => (409, format!(r#"{{"code":"{code}","state":{}}}"#, r.state_json())),
                }
            }
            ("GET", p) if p == set => (200, self.verdict_json()),
            ("POST", p) if p == format!("{set}/back") => (204, String::new()),
            ("POST", p) if p == format!("{set}/forfeit") && self.forfeit_route && !self.done => {
                // the player leaves: the opponent wins the set
                self.forfeit = true;
                self.done = true;
                self.matched = false;
                self.wins = [self.wins[0], 2];
                (200, format!(r#"{{"set":{{"id":{SET},"state":"done","wins":[{},{}]}}}}"#, self.wins[0], self.wins[1]))
            }
            _ => (404, r#"{"code":"not_found"}"#.into()),
        };
        self.reqs.push(line);
        r
    }
}

/// The site on 127.0.0.1 (one connection at a time, each closed after its answer, as the client asks).
struct Site {
    st: Arc<Mutex<SiteSt>>,
    port: u16,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Site {
    fn start(st: SiteSt) -> Site {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind the mock site");
        let port = l.local_addr().unwrap().port();
        let st = Arc::new(Mutex::new(st));
        let stop = Arc::new(AtomicBool::new(false));
        let (s2, stop2) = (st.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            for c in l.incoming() {
                if stop2.load(Ordering::Relaxed) {
                    return;
                }
                if let Ok(c) = c {
                    serve(c, &s2);
                }
            }
        });
        Site { st, port, stop, thread: Some(thread) }
    }

    fn with<R>(&self, f: impl FnOnce(&mut SiteSt) -> R) -> R {
        f(&mut self.st.lock().unwrap())
    }

    /// The opponent's move on the site.
    fn opp(&self, step: Step, value: u16) {
        self.with(|s| s.play(Side::Opp, step, value)).unwrap_or_else(|e| panic!("the opponent's {step:?} {value}: {e}"));
    }

    fn reqs(&self, pat: &str) -> usize {
        self.with(|s| s.reqs.iter().filter(|r| r.contains(pat)).count())
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn serve(mut c: TcpStream, st: &Mutex<SiteSt>) {
    c.set_read_timeout(Some(std::time::Duration::from_secs(5))).ok();
    let mut req = Vec::new();
    let mut b = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = req.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        match c.read(&mut b) {
            Ok(n) if n > 0 => req.extend_from_slice(&b[..n]),
            _ => return,
        }
    };
    let head = String::from_utf8_lossy(&req[..head_end]).to_string();
    let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
    while req.len() < head_end + len {
        match c.read(&mut b) {
            Ok(n) if n > 0 => req.extend_from_slice(&b[..n]),
            _ => return,
        }
    }
    let body = String::from_utf8_lossy(&req[head_end..head_end + len]).to_string();
    let mut first = head.lines().next().unwrap_or("").split(' ');
    let (method, target) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    let (status, out) = st.lock().unwrap().answer(method, target, &body);
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        409 => "Conflict",
        _ => "Not Found",
    };
    let _ = c.write_all(format!("HTTP/1.0 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).as_bytes());
}

// ---------------------------------------------------------------------------------------------------------------
// The game's side

struct World {
    site: Site,
    lad: Ladder,
    rp: RetailPlay,
    ov: crate::settings_overlay::Overlay,
    t: u32,
    /// The select's door (the event data's fighter and colour, which `css_prep` starts from).
    door: (i8, u8),
    /// This frame's buttons: pressed, held.
    pad: (u32, u32),
    /// A on this stage of the strike screen this frame.
    sss_a: Option<u16>,
    /// The select left for the stage select (a ladder pick): ticks before the stage select is up (the scene change).
    to_sss_in: Option<u32>,
    /// The last stage select opened by `to_sss_in` was the strike screen (`enter_sss`).
    strikes: Option<bool>,
    /// Stage presses the strike screen refused.
    sss_refused: u32,
    /// The host's search (its session, frames) and the kept link's take-over.
    search: Option<(u64, u32)>,
    take_over: Option<(u64, u32)>,
    /// Searches the host started.
    dials: u32,
    /// The opponent is searching for this player (the matchmaker pairs them).
    mm_opp: bool,
    /// A search with no opponent fails after this many frames (the link's give-up), else it searches on.
    search_fails: Option<u32>,
    /// The opponent locked in for this game.
    peer_ready: bool,
    /// A game is on (frames), its results after it, and who wins it.
    fight: Option<u32>,
    results: Option<u32>,
    winner: Side,
    games: u32,
    /// This player's lock-in of the last game (the next game's door, `set_pick`).
    last_pick: Option<(u8, u8)>,
    /// The stage this side's lock-in carried, per game played (Direct's chooser sends one, the other side none).
    lock_stages: Vec<Option<u16>>,
    /// Every command the game sent the ladder thread, and the set-over screens that came (entries into `LP_OVER`).
    cmds: Vec<String>,
    overs: u32,
    /// The set's link is not kept after the next game: its results lead to `ladder_set_over` (`slippi_after_back`).
    after_back: bool,
    _serial: (MutexGuard<'static, ()>, MutexGuard<'static, ()>),
}

impl World {
    /// The client starts signed in with the set matched on the site (its `/me`), on the ladder's select. The
    /// thread-locals (`ladder_ranked::ST`, `ladder_client`'s `LAST`) start fresh because libtest runs each test on its
    /// own thread.
    fn new(site: SiteSt) -> World {
        let serial = (lh::serial(), crate::slippi_link::TEST_BIND_LOCK.lock().unwrap_or_else(|e| e.into_inner()));
        so::ENABLED.store(true, Ordering::Relaxed);
        let _ = (so::take_pick(), so::take_direct_code(), so::take_ranked(), so::take_online_menu_request(), sp::take_lock_rev());
        if let Ok(mut g) = LAST_LOCK.lock() {
            *g = None;
        }
        sc::LADDER.with(|l| *l = sc::Ladder::default());
        sp::PROC.with(|p| *p = sp::Proc::default());
        // the set flows' cells (setflow): no confirm or optimistic move carried from another test
        sc::CSS_CONFIRM.with(|c| *c = sc::CssConfirm::default());
        melee_modes::tu::setflow_opt::OPT.with(|o| *o = Default::default());
        let site = Site::start(site);
        let lad = Ladder::start(site.port);
        let presets = super::super::Presets { stocks: None, time_secs: None, items: None, scenario: None };
        let mut rp = RetailPlay::new(String::new(), None, presets, true, None, Vec::new(), None, None);
        rp.cur = (melee_types::GM_HANYU_CSS as u8, 0);
        // the ladder's select (the row's pick): idle, the fighter on the door
        sc::wait_start(so::MODE_RANKED, "");
        show(true, false);
        let mut w = World {
            site,
            lad,
            rp,
            ov: crate::settings_overlay::Overlay::new(40),
            t: 0,
            door: (FOX as i8, 1),
            pad: (0, 0),
            sss_a: None,
            to_sss_in: None,
            strikes: None,
            sss_refused: 0,
            search: None,
            take_over: None,
            dials: 0,
            mm_opp: false,
            search_fails: None,
            peer_ready: false,
            fight: None,
            results: None,
            winner: Side::Opp,
            games: 0,
            last_pick: None,
            lock_stages: Vec::new(),
            cmds: Vec::new(),
            overs: 0,
            after_back: false,
            _serial: serial,
        };
        w.lad.pump();
        w
    }

    fn tick(&mut self) {
        let fight = if self.fight.is_some() { Fight::Online } else { Fight::None };
        // the overlay's ladder rows read the view before the step (retail_flow settings_input)
        crate::ladder_client::ui_tick(&mut self.ov, fight, None, self.results.is_some());
        // the scene change to the stage select (css_decide, then sss_prep's enter_sss)
        if let Some(n) = self.to_sss_in.as_mut() {
            if *n == 0 {
                self.to_sss_in = None;
                show(false, true);
                self.strikes = Some(sp::enter_sss());
            } else {
                *n -= 1;
            }
        }
        match screens() {
            Some((true, _)) => self.select_frame(),
            Some((_, true)) => self.strike_frame(),
            _ => {}
        }
        let was_over = sc::ladder().phase == sc::LP_OVER;
        let _ = self.rp.ladder_ranked_tick(fight);
        if !was_over && sc::ladder().phase == sc::LP_OVER {
            self.overs += 1;
        }
        self.host();
        // the ladder thread between ticks: the commands, and the procedure's poll (its long poll answers at once)
        let done = self.lad.pump();
        self.cmds.extend(done);
        if self.t % 5 == 0 {
            self.lad.proc_poll();
        }
        // the timed wake: the queue's poll every 5 s while matched (`POLL_MATCHED`)
        if self.t % 300 == 299 {
            self.lad.poll();
        }
        self.pad = (0, 0);
        self.t += 1;
    }

    fn ticks(&mut self, n: u32) {
        for _ in 0..n {
            self.tick();
        }
    }

    /// Ticks until `done`, at most `max`; the state on failure.
    fn until(&mut self, what: &str, max: u32, done: impl Fn(&World) -> bool) -> u32 {
        for n in 0..max {
            if done(self) {
                return n;
            }
            self.tick();
        }
        if done(self) {
            return max;
        }
        let o = sc::with(|o| o.clone());
        let p = sp::proc();
        let l = sc::ladder();
        panic!(
            "{what}: not after {max} ticks (tick {}): screens {:?}; select mode {} conn {} error {:?} lock {:?} ready {}/{}; panel on {} phase {} mid_set {} line1 {:?}; procedure front {} phase {} game {} step {} mine {} pending {}; set {}; site {:?}",
            self.t,
            screens(),
            o.mode,
            o.conn,
            o.error.as_str(),
            o.lock,
            o.local_ready,
            o.remote_ready,
            l.on,
            l.phase,
            l.mid_set,
            l.line1.as_str(),
            p.front,
            p.phase,
            p.game_no,
            p.step,
            p.mine,
            p.pending,
            lc::set_id(),
            self.site.with(|s| s.reqs.iter().rev().take(8).cloned().collect::<Vec<_>>())
        );
    }

    fn press(&mut self, b: u32) {
        self.pad = (b, b);
        self.tick();
    }

    /// The set flows' "LOCK IN?" answered (setflow Task 10: A asks at an untouched door start, A sends; START locks
    /// nothing in a set): A, and A again when that first one only asked.
    fn confirm(&mut self) {
        for _ in 0..2 {
            let asked = sc::CSS_CONFIRM.with(|c| c.confirm.ask.is_some());
            self.press(HSD_PAD_A as u32);
            if asked {
                return;
            }
        }
    }

    /// The online select's frame (`slippi_css::inputs`, less its text and sounds; the stage select's way out and the
    /// match's start are the host's here).
    fn select_frame(&mut self) {
        // the set-flow layer's tick on the select (setflow/mod.rs): the optimistic move settles against the site's state
        melee_modes::tu::setflow_opt::OPT.with(|x| {
            melee_modes::tu::setflow_opt::opt_tick(x, &sp::proc());
        });
        const START: u32 = HSD_PAD_START as u32;
        const Z: u32 = HSD_PAD_Z as u32;
        let (trigger, held) = self.pad;
        let (ck, color) = self.door;
        let ready = ck >= 0;
        let (conn, local, remote, mode) = sc::with(|o| {
            o.chosen = ready;
            (o.conn, o.local_ready, o.remote_ready, o.mode)
        });
        let lad = sc::ladder();
        // the set flows' confirm: only where it runs is anything asked or masked
        let runs = sc::confirm_runs(mode, &lad, &sp::proc());
        sc::CSS_CONFIRM.with(|c| sc::css_gate(c, runs, conn == sc::CONN_SUCCESS, trigger, ready));
        if mode == so::MODE_RANKED {
            sc::ranked_inputs(trigger, conn, ready);
            return;
        }
        let (trigger, _held) = if lad.on && lad.mid_set {
            let (confirm, _, req, _, _) = sc::with(|o| sc::mid_set_keys(o, lad.confirm, trigger, held));
            if confirm != lad.confirm || req.is_some() {
                sc::LADDER.with(|l| {
                    l.confirm = confirm;
                    if let Some(r) = req {
                        l.req = r;
                    }
                });
            }
            if confirm || req.is_some() {
                sc::CSS_CONFIRM.with(|c| c.confirm = Default::default());
                return;
            }
            (trigger & !Z, held & !Z)
        } else {
            (trigger, held)
        };
        if conn == sc::CONN_IDLE {
            if trigger & START != 0 && ready {
                sc::with(|o| {
                    if !o.search_again {
                        o.search_again = true;
                        o.start_locks = true;
                        o.winner = sc::WINNER_NULL;
                        o.chose_stage = None;
                        o.error.clear();
                    }
                });
            }
            return;
        }
        if trigger & Z != 0 && matches!(conn, sc::CONN_INITIALIZING | sc::CONN_MATCHMAKING | sc::CONN_OPPONENT_CONNECTING | sc::CONN_ERROR) {
            if conn == sc::CONN_ERROR {
                sc::go_idle();
            } else {
                sc::with(|o| {
                    o.cancel = true;
                    o.disconnect = true;
                });
            }
            return;
        }
        if conn != sc::CONN_SUCCESS || local && remote && ready {
            return;
        }
        let direct = mode == so::MODE_DIRECT;
        let (winner, mut chose) = sc::with(|o| {
            if direct && o.winner == sc::WINNER_NULL {
                o.winner = if o.local_index == 0 { sc::WINNER_LOST } else { sc::WINNER_WON };
                o.chose_stage = None;
            }
            (o.winner, o.chose_stage)
        });
        let auto = sc::with(|o| std::mem::take(&mut o.start_locks));
        let pr = sp::proc();
        if sc::select_path(direct, &lad, &pr) == sc::SelectPath::Procedure {
            let chooser = winner == sc::WINNER_LOST;
            match pr.front {
                sp::PF_PENDING => {}
                sp::PF_GUIDED => match {
                    // the character step's declaration goes out on the confirm's Send only (A, A)
                    let locked = local || sc::with(|o| o.lock.is_some());
                    let opt_pending = melee_modes::tu::setflow_opt::OPT.with(|o| o.mv.is_some());
                    let mut c = sc::CSS_CONFIRM.with(|c| *c);
                    let act = sc::guided_set_frame(&mut c, &pr, trigger, ready, ck, color, chooser, locked, opt_pending, sp::board_held(pr.game_no));
                    sc::CSS_CONFIRM.with(|x| *x = c);
                    act
                } {
                    sp::CssAct::None | sp::CssAct::Sfx(_) => {}
                    sp::CssAct::Req(r, _) => sc::apply_req(r, &pr),
                    sp::CssAct::ToSss => {
                        sc::with(|o| {
                            o.to_sss = true;
                            o.chose_stage = None;
                        });
                        // css_decide -> sss_prep: the strike screen
                        show(false, true);
                        sp::enter_sss();
                    }
                    sp::CssAct::Lock { ck, color, stage } => {
                        sp::note_lock(pr.rev);
                        sc::with(|o| {
                            o.lock = Some((ck, color));
                            o.lock_stage = stage;
                        });
                    }
                },
                f => panic!("front {f}: the set page's flow is not driven here"),
            }
            return;
        }
        // a ladder set (setflow Task 10): the fighter chosen asks "LOCK IN?"; A sends, B goes back; START locks nothing
        let ladder_flow = sc::select_path(direct, &lad, &pr) == sc::SelectPath::Ladder;
        // the site's stage rule: the loser's pick takes both players to the stage select (slippi_css::inputs)
        if ladder_flow && sp::ladder_pick_to_sss(&pr, ready, ck, local || sc::with(|o| o.lock.is_some()), sp::BOARD_HOLD.load(Ordering::Relaxed) != 0) {
            sc::with(|o| {
                o.to_sss = true;
                o.chose_stage = None;
            });
            sc::CSS_CONFIRM.with(|c| c.confirm = Default::default());
            // neither screen for a few ticks: the scene change (review: a pick that ends meanwhile)
            show(false, false);
            self.to_sss_in = Some(SCENE_TICKS);
            return;
        }
        if ladder_flow {
            let random_stage = lad.on && lad.random_stage;
            let mut c = sc::CSS_CONFIRM.with(|c| *c);
            let (_, tail) = sc::with(|o| sc::ladder_flow_frame(&mut c, o, trigger, ready, ck, color, local, winner, chose, random_stage, 7, pr.front == sp::PF_PENDING));
            sc::CSS_CONFIRM.with(|x| *x = c);
            assert!(tail != sc::Tail::ToSss || !random_stage, "the ladder's chooser locks in with a stage");
            return;
        }
        let advance = trigger & START != 0 || auto && !local || direct && winner == sc::WINNER_LOST && chose.is_some();
        if advance && !local && ready {
            if direct && winner == sc::WINNER_LOST && chose.is_none() && lad.on && lad.random_stage {
                chose = Some(sc::random_legal_stage(7));
                sc::with(|o| o.chose_stage = chose);
            }
            let stage = if direct && winner == sc::WINNER_LOST { chose } else { None };
            assert!(stage.is_some() || winner != sc::WINNER_LOST, "the ladder's chooser locks in with a stage");
            sc::with(|o| {
                o.lock = Some((ck as u8, color));
                o.lock_stage = stage;
            });
        }
    }

    /// The strike screen's frame (mnstagesel.rs with the procedure: `sss_a`, `sss_tick`, then `sss_decide`).
    fn strike_frame(&mut self) {
        if let Some(id) = self.sss_a.take() {
            match sp::sss_input(&sp::proc(), Some(id)).0 {
                Some(r) => sp::PROC.with(|p| {
                    p.req = r;
                    p.pending = true;
                }),
                None => self.sss_refused += 1,
            }
        }
        if sp::sss_tick() {
            sp::leave_sss();
            sc::with(|o| {
                o.to_sss = false;
                o.chose_stage = None;
            });
            self.enter_select();
        }
    }

    /// The select's scene is entered (`css_prep`): the door starts on this player's fighter of the set's last game.
    fn enter_select(&mut self) {
        let ev = self.door;
        self.door = sc::door_default(sc::with(|o| (o.game, o.set_pick.take())), self.door);
        // a set's later game opens on its last fighter: the first A asks (css_prep, setflow Task 10)
        let lad = sc::ladder();
        let preset = self.door != ev && lad.on && lad.mid_set;
        sc::CSS_CONFIRM.with(|c| *c = sc::CssConfirm::opened(preset));
        show(true, false);
    }

    /// The host after the step: the match and its results, the ladder's pick (browser.rs `slippi_online_pick`), the
    /// select's search (`slippi_css_host::poll`), the session thread (matchmaking, the link, the lock-ins).
    fn host(&mut self) {
        if let Some(n) = self.fight.as_mut() {
            *n += 1;
            if *n >= FIGHT_FRAMES {
                // play_net at the game's end: the set's score as played here, how it ended
                self.fight = None;
                self.games += 1;
                lc::record_game(if self.winner == Side::Me { 0 } else { 1 }, 0);
                lc::note_drop(0);
                self.results = Some(RESULTS_FRAMES);
            }
            return;
        }
        if let Some(n) = self.results.as_mut() {
            *n -= 1;
            if *n == 0 {
                // the set goes on (its link kept): back to the select for the next game (`start_rematch`)
                self.results = None;
                if self.after_back {
                    // browser.rs slippi_after_back -> ladder_set_over: the select of the set-over screen
                    show(true, false);
                    let _ = self.rp.ladder_set_over();
                    return;
                }
                sc::begin(so::MODE_DIRECT, "");
                let (games, pick, won) = (self.games, self.last_pick, self.winner == Side::Me);
                sc::with(|o| {
                    o.opp_code = "ZEST#2".into();
                    o.winner = if won { sc::WINNER_WON } else { sc::WINNER_LOST };
                    o.game = games;
                    o.set_pick = pick;
                    o.conn = sc::CONN_OPPONENT_CONNECTING;
                });
                self.take_over = Some((sc::session(), 0));
                // the event data the select restores from is not the set's record (the default fighter)
                self.door = (0, 0);
                self.enter_select();
            }
            return;
        }
        if let Some(mode) = so::take_pick() {
            // slippi_css_host::start: the Direct select, idle, with the code
            let code = so::take_direct_code().unwrap_or_default();
            sc::wait_start(mode, &code);
            self.search = None;
            self.take_over = None;
            self.enter_select();
        }
        if sc::take_search_again() {
            // slippi_css_host::search: a new session, the fighter kept, matchmaking
            let (mode, code, chosen, locks) = sc::with(|o| (o.mode, o.search_code.as_str().to_string(), o.chosen, o.start_locks));
            sc::begin(mode, &code);
            sc::with(|o| {
                o.chosen = chosen;
                o.start_locks = locks;
            });
            let sess = sc::session();
            sc::with_session(sess, |o| o.conn = sc::CONN_MATCHMAKING);
            self.search = Some((sess, 0));
            self.dials += 1;
        }
        if let Some((sess, n)) = self.search {
            let n = n + 1;
            self.search = if sc::cancelled(sess) {
                if sc::with(|o| o.disconnect) {
                    sc::go_idle_if(sess, |_| {});
                }
                None
            } else if self.mm_opp && n >= LINK_FRAMES {
                Self::linked(sess);
                None
            } else if self.search_fails.is_some_and(|f| n >= f) {
                sc::with_session(sess, |o| {
                    o.conn = sc::CONN_ERROR;
                    o.error = "Could not connect to the opponent".into();
                });
                None
            } else {
                Some((sess, n))
            };
        }
        if let Some((sess, n)) = self.take_over {
            let n = n + 1;
            self.take_over = if sc::cancelled(sess) {
                None
            } else if n >= TAKE_OVER_FRAMES {
                Self::linked(sess);
                None
            } else {
                Some((sess, n))
            };
        }
        // the lock-ins over the link: ours once the screen locked in (unless held), the opponent's; both: the match
        if sc::with(|o| o.conn) == sc::CONN_SUCCESS {
            let peer = self.peer_ready;
            let go = sc::with(|o| {
                if o.lock.is_some() && !o.hold_lock {
                    o.local_ready = true;
                }
                if peer {
                    o.remote_ready = true;
                    o.theirs_in = true;
                }
                o.local_ready && o.remote_ready
            });
            if go && sc::accept(sc::session()) {
                self.last_pick = sc::with(|o| o.lock);
                self.lock_stages.push(sc::with(|o| o.lock_stage));
                self.peer_ready = false;
                show(false, false);
                self.fight = Some(0);
            }
        }
    }

    /// The link is up (lock_in): the peer's hello with our features.
    fn linked(sess: u64) {
        sc::with_session(sess, |o| {
            o.conn = sc::CONN_SUCCESS;
            o.opp_code = "ZEST#2".into();
            o.local_index = 0;
            o.peer_feats = Some(melee_net::slippi::our_features());
        });
    }

    /// The opponent's link drops on the set's select (the session's error).
    fn drop_link(&mut self) {
        let sess = sc::session();
        sc::with_session(sess, |o| {
            o.conn = sc::CONN_ERROR;
            o.error = "Your opponent disconnected".into();
        });
    }

    /// A on `id` on the strike screen.
    fn strike(&mut self, id: u16) {
        assert!(screens() == Some((false, true)), "on the strike screen to press {id}");
        self.sss_a = Some(id);
        self.tick();
    }

    fn conn(&self) -> u8 {
        sc::with(|o| o.conn)
    }

    fn lock(&self) -> Option<(u8, u8)> {
        sc::with(|o| o.lock)
    }
}

impl Drop for World {
    fn drop(&mut self) {
        SCREENS.store(0, Ordering::Relaxed);
        so::ENABLED.store(false, Ordering::Relaxed);
        sc::with(|o| *o = sc::Online { mode: -1, ..Default::default() });
        so::LADDER_ON.store(false, Ordering::Relaxed);
        so::LADDER_SIGNED_IN.store(false, Ordering::Relaxed);
        sc::LADDER.with(|l| *l = sc::Ladder::default());
        sp::PROC.with(|p| *p = sp::Proc::default());
        let _ = (so::take_pick(), so::take_direct_code(), so::take_online_menu_request(), sp::take_lock_rev());
        lc::end_set();
    }
}

/// The client on the ladder's select with the set matched on the site: the found moment, the set's connect over
/// Direct, the search.
fn connect(w: &mut World) {
    w.until("the set's Direct select searching", 300, |w| sc::with(|o| o.mode) == so::MODE_DIRECT && w.conn() == sc::CONN_MATCHMAKING);
    assert_eq!(lc::set_id(), SET);
    assert_eq!(sc::with(|o| o.search_code.as_str().to_string()), "ZEST#2", "Direct with the opponent's code");
}

/// A bracket set's game 1 up to the match: the blind declaration, strikes 1-2-1 (this player first), the lock-in by
/// itself with the site's stage, the opponent's lock-in. Returns the stage.
fn game_one(w: &mut World) -> u16 {
    w.mm_opp = true;
    connect(w);
    w.until("linked, the procedure guided", 200, |w| w.conn() == sc::CONN_SUCCESS && sp::proc().front == sp::PF_GUIDED && sp::proc().step == sp::PS_CHAR);
    let l = sc::ladder();
    assert!(l.on && l.mid_set && l.phase == sc::LP_SET, "the set's panel");
    assert_eq!((l.event.as_str(), l.name.as_str(), l.random_stage), ("Winter Cup", "Zest", false), "a bracket set keeps its stage select");
    // game 1's blind declaration: the confirm (A, A) declares the door's fighter
    w.confirm();
    w.until("the declaration on the site", 60, |w| w.site.with(|s| s.proc.chars[0]) == Some(FOX));
    assert!(w.lock().is_none(), "a declaration is not a lock-in");
    w.site.opp(Step::Char, u16::from(MARTH));
    // strikes 1-2-1 on the strike screen, this player first
    w.until("the strike screen", 60, |_| screens() == Some((false, true)) && sp::proc().step == sp::PS_STRIKE && sp::proc().mine);
    w.strike(31);
    w.until("my strike on the site", 60, |w| w.site.reqs("strike 31") == 1 && sp::proc().step == sp::PS_STRIKE && !sp::proc().mine);
    w.site.opp(Step::Strike, 32);
    w.site.opp(Step::Strike, 28);
    w.until("my second strike's turn", 60, |_| sp::proc().mine && sp::proc().step == sp::PS_STRIKE);
    w.strike(8);
    // the last starter is the game's: back to the select, which locks in by itself with it (this side is Slippi's
    // chooser in game 1: local index 0)
    w.until("locked in by itself", 200, |w| w.lock().is_some());
    assert_eq!(w.site.with(|s| (s.proc.phase, s.proc.chosen)), ("ready", Some(3)));
    assert_eq!((w.lock(), sc::with(|o| o.lock_stage)), (Some((FOX, 1)), Some(3)), "the declared fighter, the site's stage");
    assert_eq!(w.sss_refused, 0);
    w.peer_ready = true;
    w.until("game 1 on", 10, |w| w.fight.is_some());
    3
}

/// A bracket set played 0-2 here, up to the select after its last game: game 1's procedure, game 2's ban and pick,
/// the re-declaration (the winner first, then the loser, whose door starts on its game-1 fighter).
fn two_games(w: &mut World) {
    two_games_on(w);
    // Zest wins game 2: 0-2 as played here; the set goes on (its link kept) until the site's word
    w.until("game 2 over, back on the select", 100, |w| w.games == 2 && screens() == Some((true, false)) && w.conn() == sc::CONN_SUCCESS);
    w.ticks(30);
    assert!(w.lock().is_none() && sc::ladder().phase == sc::LP_SET, "no lock-in past the set's last game");
}

/// [`two_games`] up to game 2's match.
fn two_games_on(w: &mut World) {
    game_one(w);
    // Zest wins game 1; the site counts it as the game ends (both uploads in)
    w.winner = Side::Opp;
    w.until("game 1 over", 60, |w| w.games == 1);
    w.site.with(|s| s.count_game(Side::Opp));
    w.until("back on the set's select, linked", 60, |w| screens() == Some((true, false)) && w.conn() == sc::CONN_SUCCESS);
    // the queue's next poll brings the site's score
    w.lad.poll();
    assert_eq!(w.door, (FOX as i8, 1), "the loser's door starts on its game-1 fighter");
    assert!(w.lock().is_none());
    // game 2: the winner bans, then the loser picks on the strike screen
    w.until("game 2's ban", 60, |_| sp::proc().game_no == 2 && sp::proc().step == sp::PS_BAN && !sp::proc().mine && screens() == Some((false, true)));
    assert_eq!(sc::ladder().wins, [0, 1], "the site's score by the header");
    w.site.opp(Step::Ban, 32);
    w.until("my pick", 60, |_| sp::proc().step == sp::PS_PICK && sp::proc().mine);
    w.strike(32);
    assert_eq!(w.sss_refused, 1, "a banned stage is refused");
    w.strike(31);
    w.until("the pick on the site, back on the select", 120, |w| w.site.reqs("pick 31") == 1 && screens() == Some((true, false)));
    // the winner declares first: Start before that is refused
    w.until("the winner's declaration step", 60, |_| sp::proc().step == sp::PS_CHAR && !sp::proc().mine);
    w.press(HSD_PAD_START as u32);
    w.ticks(10);
    assert_eq!(w.site.reqs("character"), 1, "only game 1's declaration: Start off this player's turn is refused");
    w.site.opp(Step::Char, u16::from(MARTH));
    w.until("my declaration's turn", 60, |_| sp::proc().mine && sp::proc().step == sp::PS_CHAR);
    assert_eq!(sp::proc().opp_char, Some(MARTH), "the winner's fighter is open to the loser");
    w.confirm();
    w.until("locked in for game 2", 120, |w| w.lock().is_some());
    assert_eq!(w.site.with(|s| (s.proc.game, s.proc.chars, s.proc.chosen)), (2, [Some(FOX), Some(MARTH)], Some(31)));
    assert_eq!((w.lock(), sc::with(|o| o.lock_stage)), (Some((FOX, 1)), Some(31)), "the loser's pick goes with its lock-in");
    w.peer_ready = true;
    w.until("game 2 on", 10, |w| w.fight.is_some());
}

/// The set-over screen's own score (what it shows until the site's word: the latched end's, the last game in), not
/// the verdict's.
fn assert_score_before_the_word(want: [i64; 2]) {
    assert_eq!(sc::ladder().phase, sc::LP_OVER);
    assert_eq!(ST.with(|s| s.borrow().over.map(|o| o.tally)), Some(want), "the set-over screen's score");
    assert_eq!(over_lines(want, None, None)[0], "Lost 0-2");
}

/// Scenario 1, its games: game 1's strikes, game 2's ban and pick, the re-declaration (winner first, then the loser
/// on its game-1 fighter), the lock-ins.
#[test]
fn a_bracket_set_two_games() {
    let mut w = World::new(SiteSt::new(true));
    two_games(&mut w);
}

/// Scenario 1, its end: the site closes the set (its queue answer): the set-over screen with the site's score and
/// word, then the online menu.
///
/// The overlay's `ui_tick` runs before the step and ends the set here (`end_set`) as soon as the queue answer leaves
/// `matched`: read from `set_id` / `set_decided`, the site's end was lost (no set-over screen, the select left linked
/// on Direct with no ladder panel, its link taken for another online game). The end is latched now (`over_latched`).
#[test]
fn a_bracket_set_ends_on_the_sites_queue_answer() {
    let mut w = World::new(SiteSt::new(true));
    two_games(&mut w);
    // the site closes the set; its queue says so at the next poll
    w.site.with(|s| s.count_game(Side::Opp));
    w.lad.poll();
    w.until("the set-over screen", 30, |_| sc::ladder().phase == sc::LP_OVER);
    assert_score_before_the_word([0, 2]);
    w.until("the site's word", 30, |_| sc::ladder().line2.as_str() == "Counted");
    let l = sc::ladder();
    assert_eq!((l.line1.as_str(), l.line3.as_str(), l.event.as_str()), ("Lost 0-2", "", "Winter Cup"));
    assert_eq!(w.site.with(|s| s.reqs.iter().filter(|r| **r == format!("GET /ladder/api/sets/{SET}")).count()), 1, "the set's verdict asked once");
    w.until("back to the online menu", OVER_FRAMES + 10, |_| so::take_online_menu_request());
    assert_eq!(lc::set_id(), 0, "the set ends here");
    assert_eq!(sc::ladder(), sc::Ladder::default());
    assert!(!w.cmds.iter().any(|c| c == "Busy(true)"), "the set's link is not another online game: {:?}", w.cmds);
}

/// The site's end of the set comes with this side's upload answer (`set.state: done`) and with the queue's answer
/// (the set leaves `matched`), in either order: one set-over screen with the site's score, its word asked once,
/// the set's link never taken for another online game, and after it the online menu with the set ended.
fn the_set_ends_once(upload_first: bool) {
    let mut w = World::new(SiteSt::new(true));
    two_games(&mut w);
    w.site.with(|s| s.count_game(Side::Opp));
    let up = w.site.with(|s| s.upload_json());
    if upload_first {
        w.lad.upload_answer(SET, &up);
        w.until("the set-over screen (the upload's answer)", 30, |_| sc::ladder().phase == sc::LP_OVER);
        assert_score_before_the_word([0, 2]);
        w.ticks(5);
        w.lad.poll();
    } else {
        w.lad.poll();
        w.until("the set-over screen (the queue's answer)", 30, |_| sc::ladder().phase == sc::LP_OVER);
        assert_score_before_the_word([0, 2]);
        w.ticks(5);
        w.lad.upload_answer(SET, &up);
    }
    w.until("the site's word", 30, |_| sc::ladder().line2.as_str() == "Counted");
    assert_eq!(sc::ladder().line1.as_str(), "Lost 0-2");
    w.until("back to the online menu", OVER_FRAMES + 10, |_| so::take_online_menu_request());
    assert_eq!((lc::set_id(), sc::ladder()), (0, sc::Ladder::default()));
    // a late answer, the next polls: nothing more
    w.lad.upload_answer(SET, &up);
    w.lad.poll();
    w.ticks(600);
    assert_eq!(w.overs, 1, "one set-over screen");
    assert_eq!(w.site.with(|s| s.reqs.iter().filter(|r| **r == format!("GET /ladder/api/sets/{SET}")).count()), 1, "the set's word asked once");
    assert!(!w.cmds.iter().any(|c| c == "Busy(true)"), "the set's link is not another online game: {:?}", w.cmds);
    assert_eq!(w.site.reqs("queue?busy=1"), 0);
    assert!(w.lock().is_none());
    assert_no_stale_end(&mut w);
}

/// Nothing of the set's end is left: no latch, and a plain Direct select later (no set) is not taken for it.
fn assert_no_stale_end(w: &mut World) {
    assert_eq!(lc::over_latched(), None);
    sc::wait_start(so::MODE_DIRECT, "ABCD#1");
    show(true, false);
    w.ticks(60);
    assert_eq!(w.overs, 1, "no second set-over screen");
    assert!(sc::ladder().phase != sc::LP_OVER && !sc::with(|o| o.cancel), "a plain Direct select is left alone");
}

/// The site ends the set while the last game's results are up (its queue answer then): ui_tick ends the set here
/// before the results are left, and the way back (`ladder_set_over`, not kept: `slippi_after_back`) shows the
/// set-over screen for the latched set, its score and the site's word, once.
#[test]
fn the_set_ends_during_the_last_games_results() {
    let mut w = World::new(SiteSt::new(true));
    two_games_on(&mut w);
    w.after_back = true;
    w.until("game 2's results", 100, |w| w.games == 2 && w.results.is_some());
    w.ticks(2);
    w.site.with(|s| s.count_game(Side::Opp));
    w.lad.poll();
    w.ticks(2);
    assert_eq!(lc::set_id(), 0, "ui_tick ended the set here during the results");
    w.until("the set-over screen after the results", RESULTS_FRAMES + 5, |_| sc::ladder().phase == sc::LP_OVER);
    assert_score_before_the_word([0, 2]);
    w.until("the site's word", 30, |_| sc::ladder().line2.as_str() == "Counted");
    assert_eq!(w.site.with(|s| s.reqs.iter().filter(|r| **r == format!("GET /ladder/api/sets/{SET}")).count()), 1, "the set's word asked");
    w.until("back to the online menu", OVER_FRAMES + 10, |_| so::take_online_menu_request());
    assert_eq!((lc::set_id(), sc::ladder()), (0, sc::Ladder::default()));
    assert!(!w.cmds.iter().any(|c| c == "Busy(true)"));
    assert_no_stale_end(&mut w);
}

#[test]
fn the_set_over_screen_comes_once_upload_answer_first() {
    the_set_ends_once(true);
}

#[test]
fn the_set_over_screen_comes_once_queue_answer_first() {
    the_set_ends_once(false);
}

/// Scenario 2 (g2lock, 7ea7116b2 / 3a6250002): after game 1 the site still shows game 1's `ready` (its upload pending;
/// it bumps the revision). The select of game 2 never locks in on it: it waits for game 2's procedure, then locks in
/// on game 2's `ready`.
#[test]
fn game_two_never_locks_in_on_game_ones_ready() {
    let mut w = World::new(SiteSt::new(true));
    let rev1 = w.site.with(|s| s.proc.rev);
    game_one(&mut w);
    w.winner = Side::Opp;
    w.until("game 1 over", 60, |w| w.games == 1);
    // the upload is pending: the site bumps game 1's ready
    w.site.with(|s| s.proc.rev += 1);
    w.until("back on the set's select, linked", 60, |w| screens() == Some((true, false)) && w.conn() == sc::CONN_SUCCESS);
    // game 1's six moves (two declarations, four strikes), then the bump
    w.until("the bumped revision read", 30, |_| sp::proc().rev == rev1 + 6 + 1);
    for _ in 0..600 {
        w.tick();
        assert!(w.lock().is_none() && !sc::with(|o| o.local_ready), "game 2 locked in on game 1's ready (tick {})", w.t);
        assert_eq!(sp::proc().front, sp::PF_PENDING, "game 1's ready is pending for game 2");
    }
    assert_eq!(w.site.reqs("procedure/moves"), 3, "nothing sent on game 1's ready (game 1: a declaration, two strikes)");
    // the site counts game 1: game 2's procedure
    w.site.with(|s| s.count_game(Side::Opp));
    w.until("game 2's procedure, guided", 30, |_| sp::proc().front == sp::PF_GUIDED && sp::proc().game_no == 2);
    assert!(w.lock().is_none());
    w.site.opp(Step::Ban, 32);
    w.until("my pick", 60, |_| sp::proc().step == sp::PS_PICK && sp::proc().mine && screens() == Some((false, true)));
    w.strike(8);
    w.site.opp(Step::Char, u16::from(MARTH));
    w.until("my declaration's turn", 120, |_| sp::proc().mine && sp::proc().step == sp::PS_CHAR && screens() == Some((true, false)));
    assert!(w.lock().is_none(), "nothing locks in before game 2's ready");
    w.confirm();
    w.until("locked in on game 2's ready", 60, |w| w.lock().is_some());
    assert_eq!(sp::proc().game_no, 2);
    assert_eq!(sc::with(|o| o.lock_stage), Some(8), "game 2's stage");
}

/// Scenario 3 (c01redial, bd3633142 / 96787bc87 / f583407f2): the set matched at the client's start, the opponent not
/// searching yet. The set's connect gives up after 60 s (C01); while the site holds the set the select dials the
/// same code again after 5 s, then (its search given up again) 10 s; once the opponent searches the re-dial links.
/// Nothing locks in by itself: the player's Start does.
#[test]
fn a_c01_at_boot_dials_again_and_links() {
    let mut w = World::new(SiteSt::new(false));
    connect(&mut w);
    assert_eq!(w.dials, 1);
    let mut last = w.t;
    for (want, dials) in [(5, 2), (10, 3)] {
        let c01 = w.until("C01", CONNECT_FRAMES + 10, |w| w.conn() == sc::CONN_ERROR);
        assert!(c01 + 2 >= CONNECT_FRAMES, "C01 after the connect's 60 s, not before ({c01} ticks)");
        assert_eq!(sc::with(|o| o.error.as_str().to_string()), lc::C01.reason);
        assert_eq!(lc::set_id(), SET, "the set is still on");
        // a lock-in and Start's lock-in carried from before the C01 (the select's state is not the re-dial's)
        sc::with(|o| {
            o.lock = Some((FOX, 1));
            o.start_locks = true;
        });
        let at = w.t;
        w.until("the re-dial", want * 60 + 10, |w| w.dials == dials);
        let waited = w.t - at;
        assert!(waited.abs_diff(want * 60) <= 1, "re-dial {} after {waited} ticks, not {want} s", dials - 1);
        assert_eq!(w.conn(), sc::CONN_MATCHMAKING);
        assert!(w.lock().is_none() && !sc::with(|o| o.start_locks), "a re-dial never locks in");
        assert_eq!(sc::with(|o| o.search_code.as_str().to_string()), "ZEST#2");
        last = w.t;
    }
    // review (96787bc87): a re-dial whose search fails before its own 60 s waits its backoff step (20 s), never
    // dialling every tick
    w.search_fails = Some(120);
    w.until("the re-dial's search fails", 130, |w| w.conn() == sc::CONN_ERROR);
    let at = w.t;
    w.until("the next re-dial", 20 * 60 + 10, |w| w.dials == 4);
    assert!((w.t - at).abs_diff(20 * 60) <= 1, "after {} ticks, not 20 s", w.t - at);
    w.search_fails = None;
    last = w.t;
    // the opponent searches now: the re-dial links
    w.mm_opp = true;
    w.until("linked", LINK_FRAMES + 5, |w| w.conn() == sc::CONN_SUCCESS);
    assert!(w.t - last < 60);
    w.ticks(15 * 60);
    assert_eq!(w.dials, 4, "no dial once linked");
    assert!(w.lock().is_none() && !sc::with(|o| o.local_ready), "nothing locked in by itself");
    let l = sc::ladder();
    assert!(l.on && l.mid_set && l.phase == sc::LP_SET && l.random_stage, "the ladder set's panel");
    // the player's confirm locks in (Slippi's chooser in game 1: a random legal stage)
    w.confirm();
    let st = sc::with(|o| o.lock_stage);
    assert_eq!(w.lock(), Some((FOX, 1)));
    assert!(st.is_some_and(|s| [2, 3, 8, 28, 31, 32].contains(&s)), "a legal stage: {st:?}");
}

/// Scenario 4: the opponent's link drops on the set's select (Dec 8: locked in for game 2). The lock-in goes with the
/// link, the panel says the set waits and dials again; that dial fails, Z clears its error panel and the select dials
/// at once; the re-dial links, the site hears the set is back together, and game 2's ready locks in again.
#[test]
fn a_drop_mid_set_z_clears_and_the_redial_links() {
    let mut w = World::new(SiteSt::new(true));
    game_one(&mut w);
    w.winner = Side::Opp;
    w.until("game 1 over", 60, |w| w.games == 1);
    w.site.with(|s| s.count_game(Side::Opp));
    w.until("game 2's ban", 120, |_| sp::proc().game_no == 2 && sp::proc().step == sp::PS_BAN && screens() == Some((false, true)));
    w.site.opp(Step::Ban, 32);
    w.until("my pick", 60, |_| sp::proc().step == sp::PS_PICK && sp::proc().mine);
    w.strike(28);
    w.site.opp(Step::Char, u16::from(MARTH));
    w.until("my declaration's turn", 120, |_| sp::proc().mine && sp::proc().step == sp::PS_CHAR && screens() == Some((true, false)));
    w.confirm();
    w.until("locked in for game 2", 60, |w| w.lock().is_some() && sc::with(|o| o.local_ready));
    // the opponent's link drops; the opponent is not back yet, and the select's next dial fails
    w.mm_opp = false;
    w.search_fails = Some(90);
    let dials = w.dials;
    w.drop_link();
    w.until("the set waits, dialling again", 10, |w| w.dials == dials + 1);
    let l = sc::ladder();
    assert_eq!((l.phase, l.line1.as_str()), (sc::LP_REJOIN, lc::G01.reason), "the between-games wait");
    assert!(w.lock().is_none(), "the lock-in went with the link");
    w.until("the dial fails", 100, |w| w.conn() == sc::CONN_ERROR);
    w.ticks(10);
    assert_eq!(w.dials, dials + 1);
    // Z clears the error panel: the select dials at once (no forfeit question)
    w.press(HSD_PAD_Z as u32);
    assert!(!sc::ladder().confirm);
    w.until("dialled at once", 3, |w| w.dials == dials + 2);
    w.mm_opp = true;
    w.until("back together", LINK_FRAMES + 10, |w| w.conn() == sc::CONN_SUCCESS && sc::ladder().phase == sc::LP_SET);
    w.until("the site's wait ended", 10, |w| w.site.reqs(&format!("POST /ladder/api/sets/{SET}/back")) == 1);
    assert_eq!(lc::set_id(), SET);
    // game 2's ready was never played: it locks in again by itself
    w.until("locked in again for game 2", 120, |w| w.lock().is_some());
    assert_eq!(sc::with(|o| o.lock_stage), Some(28));
}

/// Dec 8 stock-Slippi test: after the between-games wait ran out, the client showed "G04 ... the set is forfeited"
/// and a [0,1] set-over screen while the site never recorded a forfeit (the set stayed active), then went back to
/// dialling the same set. The wait's end claims the forfeit (the queued games go up, the set's word is asked and its
/// HTTP status logged) and says it waits for the site; the set-over screen comes only on the site's word, and nothing
/// dials the set after it.
#[test]
fn a_rejoin_timeout_waits_for_the_sites_forfeit() {
    let mut w = World::new(SiteSt::new(false));
    w.mm_opp = true;
    connect(&mut w);
    w.until("linked", LINK_FRAMES + 5, |w| w.conn() == sc::CONN_SUCCESS);
    w.ticks(5);
    // the site's wait for the opponent has run out already (the time is the site's), but it holds the set
    w.site.with(|s| s.rejoin_until = Some(crate::ladder_auth::now_unix() - 1));
    w.lad.poll();
    w.mm_opp = false;
    w.search_fails = Some(60);
    let dials = w.dials;
    w.drop_link();
    w.until("the set waits, dialling again", 10, |w| w.dials == dials + 1);
    w.until("the forfeit claim", 60, |w| w.cmds.iter().any(|c| *c == format!("Claim({SET})")));
    w.ticks(30);
    assert_eq!(w.overs, 0, "no set-over screen without the site's word");
    assert_eq!(sc::ladder().phase, sc::LP_REJOIN);
    assert_eq!(sc::ladder().line1.as_str(), "Waiting for the site");
    assert!(w.site.reqs(&format!("GET /ladder/api/sets/{SET}")) >= 1, "the claim asks the site for its word");
    assert_eq!(lc::set_id(), SET, "the set is still on here");
    w.ticks(20 * 60);
    assert_eq!(w.overs, 0, "still none while the site holds the set");
    // the site forfeits the set (the opponent did not come back)
    w.site.with(|s| {
        s.forfeit = true;
        s.done = true;
        s.matched = false;
        s.wins = [1, 0];
        s.rejoin_until = None;
    });
    w.until("the set-over screen on the site's word", 15 * 60, |_| sc::ladder().phase == sc::LP_OVER);
    w.until("set forfeited", 60, |_| sc::ladder().line3.as_str() == lc::G04.reason);
    w.until("the site's word", 60, |_| sc::ladder().line2.as_str() == "Counted");
    let dials = w.dials;
    w.ticks(30 * 60);
    assert_eq!(w.overs, 1, "one set-over screen");
    assert_eq!(w.dials, dials, "no dial after the set-over screen");
    assert_eq!(lc::last_connect(), None);
}

/// "Forfeit set?" answered A: the set-over screen waits for the site's word on the forfeit ("Waiting for the site"
/// until then), and the forfeit goes again while the site has not answered.
#[test]
fn a_forfeit_shows_set_over_only_on_the_sites_word() {
    let mut w = World::new(SiteSt::new(false));
    w.mm_opp = true;
    connect(&mut w);
    w.until("linked", LINK_FRAMES + 5, |w| w.conn() == sc::CONN_SUCCESS);
    w.ticks(5);
    sc::LADDER.with(|l| l.req = sc::LREQ_FORFEIT);
    w.until("the forfeit sent", 5, |w| w.cmds.iter().any(|c| *c == format!("Forfeit({SET})")));
    w.ticks(60);
    assert_eq!(w.overs, 0, "the site has not taken the forfeit (no route): no set-over screen");
    assert_eq!(sc::ladder().line1.as_str(), "Waiting for the site");
    assert_eq!(w.dials, 1, "a set being left is not dialled again");
    // the site takes the forfeit when it is sent again
    w.site.with(|s| s.forfeit_route = true);
    w.until("the set-over screen on the site's word", 15 * 60, |_| sc::ladder().phase == sc::LP_OVER);
    assert!(w.site.reqs(&format!("POST /ladder/api/sets/{SET}/forfeit")) >= 2, "the forfeit went again");
    w.until("you left the set", 60, |_| sc::ladder().line3.as_str() == lc::G05.reason);
    w.ticks(30 * 60);
    assert_eq!(w.overs, 1);
    assert_eq!(w.dials, 1);
}

// ---------------------------------------------------------------------------------------------------------------
// A ladder set's stage rule (the site's `random_then_loser_picks`, ladder_stage.rs / ladder_pick.rs)

/// The stage select's pick cell is up: whose pick, on the strike board.
fn on_pick_board(mine: bool) -> bool {
    let p = sp::proc();
    screens() == Some((false, true)) && p.front == sp::PF_GUIDED && p.step == sp::PS_PICK && p.mine == mine
}

fn tile_look(id: u16) -> u8 {
    sp::tile_of(&sp::proc(), id).map_or(0, |t| t.look)
}

/// The match starts once the opponent locks in too; `winner` wins it; the site counts it.
fn play_game(w: &mut World, winner: Side) {
    let games = w.games;
    w.peer_ready = true;
    w.winner = winner;
    w.until("the game played", FIGHT_FRAMES + 60, |w| w.games == games + 1);
    w.site.with(|s| s.count_game(winner));
}

/// The stage rule end to end: game 1 on the site's random stage (this side is Direct's chooser: its lock-in carries
/// it); game 2 the opponent picks (the wait on the board, the clock, no lock-in until the pick, then the opponent's
/// stage); game 3 this player picks on the board with their own last win struck out; the board refuses that tile
/// itself, and a pick of it that reaches the site (a status without the exclusion) comes back as the site's `dsr`,
/// shown on the board; the next pick is taken and the lock-in carries it.
#[test]
fn a_ladder_set_with_the_stage_rule() {
    let mut w = World::new(SiteSt::ladder_rule(28));
    w.mm_opp = true;
    connect(&mut w);
    w.until("linked", LINK_FRAMES + 5, |w| w.conn() == sc::CONN_SUCCESS);
    // game 1: the site's random stage, no pick screen
    w.until("game 1's stage known", 400, |_| sc::ladder_set_stage() == sc::SetStage::Chosen(28));
    assert_eq!(sp::proc().front, sp::PF_OFF, "no pick in game 1");
    w.confirm();
    w.until("locked in", 30, |w| w.lock().is_some());
    assert_eq!(sc::with(|o| o.lock_stage), Some(28), "Direct's chooser locks in with the site's stage, not a random one");
    play_game(&mut w, Side::Me);
    assert_eq!(w.lock_stages, vec![Some(28)]);
    // game 2: the opponent picks; this side waits on the board with the clock
    w.until("the opponent's pick on the board", 700, |_| on_pick_board(false));
    let secs = sp::proc().secs;
    assert!((1..=30).contains(&secs), "the pick's clock: {secs}");
    assert_eq!(sc::ladder_set_stage(), sc::SetStage::Waiting);
    w.ticks(30);
    assert!(w.lock().is_none() && sc::with(|o| o.hold_lock), "nothing locks in while the opponent picks");
    assert_eq!(w.site.reqs("procedure/moves"), 0, "the wait sends nothing");
    w.site.with(|s| s.rule.as_mut().unwrap().pick(Side::Opp, 3, 2, 8)).expect("the opponent's pick");
    w.until("back on the select with the opponent's stage", 700, |_| screens() == Some((true, false)) && sc::ladder_set_stage() == sc::SetStage::Chosen(8));
    w.confirm();
    w.until("locked in for game 2", 60, |w| w.lock().is_some());
    assert_eq!(sc::with(|o| o.lock_stage), None, "the winner sends no stage: the opponent's client, Direct's chooser, sends theirs");
    // game 3: this player lost game 2 and picks; their game 1 win (28) is struck out
    play_game(&mut w, Side::Opp);
    w.until("my pick on the board", 700, |_| on_pick_board(true));
    assert_eq!(tile_look(28), sp::TL_WON, "Dave's rule: my last win struck out");
    assert_eq!((tile_look(8), tile_look(31)), (sp::TL_OPEN, sp::TL_OPEN));
    w.strike(28);
    assert_eq!(w.sss_refused, 1, "the board refuses my last win itself");
    w.ticks(5);
    assert_eq!(w.site.reqs("pick 28"), 0, "never sent");
    // a status without the exclusion: the pick reaches the site, which refuses it (dsr), and the board says so
    w.site.with(|s| s.rule.as_mut().unwrap().hide_excluded = true);
    w.lad.poll();
    w.until("28 open in the lagging status", 30, |_| tile_look(28) == sp::TL_OPEN);
    w.strike(28);
    w.until("the site's dsr on the board", 60, |_| sp::proc().note == sp::N_PICK_DSR && sp::proc().note_frames > 0);
    assert_eq!(w.site.reqs("pick 28"), 1);
    assert!(on_pick_board(true) && !sp::proc().pending, "still my pick: pick again");
    w.strike(31);
    w.until("my pick taken", 60, |_| sp::proc().chosen == Some(31));
    assert_ne!(sp::proc().note, sp::N_AUTO_PICK, "my own pick is never the site's random one");
    w.until("chosen, back on the select", 200, |_| screens() == Some((true, false)) && sc::ladder_set_stage() == sc::SetStage::Chosen(31));
    assert_eq!(w.site.reqs("pick 31"), 1);
    w.confirm();
    w.until("locked in for game 3", 60, |w| w.lock().is_some());
    assert_eq!(sc::with(|o| o.lock_stage), Some(31), "the loser's own pick goes with their lock-in");
    play_game(&mut w, Side::Me);
    assert_eq!(w.lock_stages, vec![Some(28), None, Some(31)]);
}

/// The pick's clock runs out: the site picks at random, the picker's board says time's up, and the lock-in carries
/// the site's stage.
#[test]
fn a_ladder_pick_that_times_out() {
    let mut w = World::new(SiteSt::ladder_rule(31));
    w.mm_opp = true;
    connect(&mut w);
    w.until("linked", LINK_FRAMES + 5, |w| w.conn() == sc::CONN_SUCCESS);
    w.until("game 1's stage known", 400, |_| sc::ladder_set_stage() == sc::SetStage::Chosen(31));
    w.confirm();
    w.until("locked in", 30, |w| w.lock().is_some());
    play_game(&mut w, Side::Opp);
    w.until("my pick on the board", 700, |_| on_pick_board(true));
    assert_eq!(tile_look(31), sp::TL_OPEN, "no win yet: nothing struck");
    w.ticks(60);
    let st = w.site.with(|s| s.rule.as_mut().unwrap().time_out());
    w.lad.poll();
    w.until("time's up on the board", 60, |_| sp::proc().note == sp::N_AUTO_PICK && sp::proc().chosen == Some(st));
    w.until("back on the select", 200, |_| screens() == Some((true, false)));
    assert_eq!(sc::ladder_set_stage(), sc::SetStage::Chosen(st));
    assert_eq!(w.site.reqs("procedure/moves"), 0);
    w.confirm();
    w.until("locked in for game 2", 60, |w| w.lock().is_some());
    assert_eq!(sc::with(|o| o.lock_stage), Some(st), "the site's random pick goes with the lock-in");
}

/// The rule off (the fields absent): nothing of it runs, game 1's chooser locks in on a random legal stage as before.
#[test]
fn a_ladder_set_without_the_stage_rule() {
    let mut w = World::new(SiteSt::new(false));
    w.mm_opp = true;
    connect(&mut w);
    w.until("linked", LINK_FRAMES + 5, |w| w.conn() == sc::CONN_SUCCESS);
    w.ticks(30);
    assert_eq!((sc::ladder_set_stage(), sp::proc().front), (sc::SetStage::Off, sp::PF_OFF));
    w.confirm();
    w.until("locked in", 30, |w| w.lock().is_some());
    let st = sc::with(|o| o.lock_stage);
    assert!(st.is_some_and(|s| LEGAL.contains(&s)), "a random legal stage: {st:?}");
    assert!(!sc::with(|o| o.hold_lock));
}

/// Review: the pick ends on the way to the stage select (the site's random pick lands during the scene change). The
/// stage select that opens is the chosen stage's moment (never the stock one, whose pick would go with the lock-in),
/// it leaves for the select, and Direct's chooser locks in with the site's stage.
#[test]
fn a_ladder_pick_that_ends_on_the_way_to_the_stage_select() {
    let mut w = World::new(SiteSt::ladder_rule(31));
    w.mm_opp = true;
    connect(&mut w);
    w.until("linked", LINK_FRAMES + 5, |w| w.conn() == sc::CONN_SUCCESS);
    w.until("game 1's stage known", 400, |_| sc::ladder_set_stage() == sc::SetStage::Chosen(31));
    w.confirm();
    w.until("locked in", 30, |w| w.lock().is_some());
    play_game(&mut w, Side::Opp);
    w.until("on the way to my pick", 700, |w| w.to_sss_in.is_some());
    let st = w.site.with(|s| s.rule.as_mut().unwrap().time_out());
    w.lad.poll();
    w.until("on the stage select", 20, |_| screens() == Some((false, true)));
    assert_eq!(w.strikes, Some(true), "the strike screen, never the stock stage select");
    assert_eq!((sp::proc().ladder_pick, sp::proc().chosen), (true, Some(st)), "the chosen stage's moment");
    w.until("back on the select", 200, |_| screens() == Some((true, false)));
    assert_eq!(sc::ladder_set_stage(), sc::SetStage::Chosen(st));
    w.confirm();
    w.until("locked in for game 2", 60, |w| w.lock().is_some());
    assert_eq!(sc::with(|o| o.lock_stage), Some(st));
}

/// The set-flow card the winner's select shows while it waits (setflow_view::card in the ladder flow, from the select's
/// cells as they are now): its game number and score, the "GAME n · a-b" of the owner's set 13 (Dec 12).
fn waiting_card() -> (u8, [u8; 2]) {
    use melee_modes::tu::setflow_view::{card, Card, CardKind, SetLog};
    let sh = melee_modes::tu::setflow_opt::project(&sp::proc(), &Default::default());
    match card(melee_modes::tu::setflow::Flow::Ladder, &sc::ladder(), &sc::with(|o| o.clone()), &sh, &SetLog::default(), Some(CardKind::Waiting)) {
        Card::Intro { game_no, score, .. } => (game_no, score),
        c => panic!("not the intro card: {c:?}"),
    }
}

/// Set 13 (Dec 12): the link drops on the set's select between game 1 and the stage pick (G01), the select dials again
/// and links in a new Direct session. The set's place survives it (the select's game count is game 1's, not 0 again),
/// the panel and cards keep the site's score, the opponent's pick shows on the board, and the winner locks in once the
/// stage is chosen.
#[test]
fn a_drop_between_games_under_the_stage_rule() {
    let mut w = World::new(SiteSt::ladder_rule(31));
    w.mm_opp = true;
    connect(&mut w);
    w.until("linked", LINK_FRAMES + 5, |w| w.conn() == sc::CONN_SUCCESS);
    w.until("game 1's stage known", 400, |_| sc::ladder_set_stage() == sc::SetStage::Chosen(31));
    w.confirm();
    w.until("locked in", 30, |w| w.lock().is_some());
    play_game(&mut w, Side::Me);
    w.until("back on the select for game 2", 200, |w| screens() == Some((true, false)) && w.conn() == sc::CONN_SUCCESS);
    let game = sc::with(|o| o.game);
    assert_eq!(game, 1, "the select counts game 1");
    // the link drops before the pick: the between-games wait dials again, and the opponent is there
    let dials = w.dials;
    w.drop_link();
    w.until("the set waits, dialling again", 10, |w| w.dials == dials + 1);
    w.until("back together", LINK_FRAMES + 60, |w| w.conn() == sc::CONN_SUCCESS && sc::ladder().phase == sc::LP_SET);
    w.ticks(2);
    w.ticks(400);
    // the owner's screen (the winner's side): "GAME 2 · 1-0", never "GAME 1 · ..." after the re-dial
    assert_eq!(waiting_card(), (2, [1, 0]), "the winner's card after the re-dial");
    assert_eq!(sc::with(|o| o.game), game, "the set's place survives the new session");
    assert_eq!(sc::ladder().wins, [1, 0], "the site's score");
    // the opponent picks on the board; the stage chosen, the winner locks in with no stage of its own
    w.until("the opponent's pick on the board", 700, |_| on_pick_board(false));
    assert_eq!((sp::proc().game_no, sp::proc().score), (2, [1, 0]), "the board's game and score are the site's");
    w.site.with(|s| s.rule.as_mut().unwrap().pick(Side::Opp, 3, 2, 8)).expect("the opponent's pick");
    w.until("back on the select with the opponent's stage", 700, |_| screens() == Some((true, false)) && sc::ladder_set_stage() == sc::SetStage::Chosen(8));
    assert_eq!(sc::ladder().wins, [1, 0], "never a recount");
    assert_eq!(waiting_card(), (2, [1, 0]), "the winner's card once the loser picked");
    w.confirm();
    w.until("locked in for game 2", 60, |w| w.lock().is_some());
    // the re-dial's new session made this side Slippi's slot 0, Direct's chooser for its first game (the winner rule
    // starts over with the session): under the stage rule its lock-in carries the site's stage, never one of its own
    assert_eq!(sc::with(|o| o.lock_stage), Some(8));
    play_game(&mut w, Side::Opp);
    assert_eq!(w.lock_stages, vec![Some(31), Some(8)]);
}
