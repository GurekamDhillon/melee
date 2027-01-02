//! The host half of the Slippi online select (`melee_modes::tu::slippi_css`): the session that searches while the
//! screen is up, holds the link to the opponent, sends this side's lock-in and reads theirs (Slippi's B5 / match
//! selections), as Hero's host does behind `mu_slippi_cmd`. When both are locked in, the session leaves the arguments of
//! the match (`play --slippi-peer ... --slippi-link`) and keeps its link for the match process to take over
//! (slippi_link.rs); a Direct set's next game comes back here on the same link (`start_rematch`).

use melee_modes::tu::slippi_css as sc;
use melee_net::slippi::{Client, Note, Selections, Status};
use melee_net::transport::UdpTransport;
use melee_platform::yougame_mm as ym;
use std::time::{Duration, Instant};

/// The match's arguments, once both are locked in.
/// (Host state: on the system heap, never rewound by a rollback load; see `melee_engine::arena::SysStatic`.)
static HANDOFF: melee_engine::arena::SysStatic<Option<Vec<String>>> = melee_engine::arena::SysStatic::new(|| None);
/// Both sides locked in: from then on this process is handing over to the match.
static LOCKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LAST_PICK: melee_engine::arena::SysStatic<Option<(u8, u8)>> = melee_engine::arena::SysStatic::new(|| None);

pub fn last_pick() -> Option<(u8, u8)> {
    LAST_PICK.with(|p| *p)
}

/// A dropped link's error, as the player reads it: the table's words (`S::OpponentDisconnected`), the same in a set
/// as on Unranked's idle note (Task 14, audit #13).
pub fn opp_left_words() -> &'static str {
    melee_modes::tu::setflow_strings::s(melee_modes::tu::setflow_strings::S::OpponentDisconnected)
}

/// The game of the set the handoff's match is (0: the first), as it was at the lock-in.
static HANDOFF_GAME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn handoff_game() -> u32 {
    HANDOFF_GAME.load(std::sync::atomic::Ordering::Relaxed)
}

/// Back on the select after a match played in this process (`slippi_link::inprocess`): a new search or lock-in may
/// start again (the relaunched process started with these cleared).
pub fn reset_for_select() {
    LOCKED.store(false, std::sync::atomic::Ordering::SeqCst);
    HANDOFF.with(|h| *h = None);
}

pub fn take_handoff() -> Option<Vec<String>> {
    HANDOFF.with(|h| h.take())
}

fn arg(a: &[String], k: &str) -> Option<String> {
    a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned()
}

/// The last search's arguments, for a search again from the idle select (after a hold-Z disconnect).
/// (Host state: on the system heap, never rewound by a rollback load.)
static LAST: melee_engine::arena::SysStatic<Option<(Vec<String>, i32)>> = melee_engine::arena::SysStatic::new(|| None);

/// `LAST` for the process the window relaunches into (`MELEE_SLIPPI_INPROCESS=0`: a set's next game, or the select
/// after an Unranked game, `browser.rs` `slippi_relaunch_select`): `mode`, then the arguments, unit-separated.
pub const LAST_ENV: &str = "MELEE_SLIPPI_LAST_SEARCH";
const SEP: char = '\u{1f}';
/// The value for a Slippi select or match child (`browser.rs`): this process's search, else the one it was started
/// with. Never set in this process's own environment, so other children (replays, the LAB, any other relaunch) do not
/// get it (Nov 29 review).
pub fn last_search_env() -> Option<String> {
    LAST.with(|l| l.as_ref().map(|(a, m)| encode_last(a, *m))).or_else(|| INHERITED.with(|i| i.clone()))
}
/// `LAST_ENV` as this process was started with it, taken out of the environment at start (`capture_inherited`).
static INHERITED: melee_engine::arena::SysStatic<Option<String>> = melee_engine::arena::SysStatic::new(|| None);
/// At process start: keep `LAST_ENV` for this process and drop it from the environment its children inherit.
pub fn capture_inherited() {
    if let Some(v) = std::env::var(LAST_ENV).ok().filter(|v| !v.is_empty()) {
        INHERITED.with(|i| *i = Some(v));
    }
    std::env::remove_var(LAST_ENV);
}
fn encode_last(args: &[String], mode: i32) -> String {
    std::iter::once(mode.to_string()).chain(args.iter().cloned()).collect::<Vec<_>>().join(&SEP.to_string())
}
fn decode_last(v: &str) -> Option<(Vec<String>, i32)> {
    let mut it = v.split(SEP);
    let mode = it.next()?.parse().ok()?;
    let args: Vec<String> = it.map(str::to_string).collect();
    (!args.is_empty()).then_some((args, mode))
}
/// The relaunched process takes the search it came from, so Start on its idle select (after a Z cancel or the
/// opponent leaving) searches again as the first process's would (Nov 29 review: "no search to repeat"). The variable
/// stays set: the processes this one starts (the match, the select after it) inherit it.
fn adopt_last_search() {
    let Some(v) = INHERITED.with(|i| i.clone()) else { return };
    let Some(last) = decode_last(&v) else { return };
    if LAST.with(|l| l.is_none()) {
        eprintln!("online css: session: the search to repeat came with this process ({} mode {})", LAST_ENV, last.1);
        // the signed-in player's name and code on the panel, as the first select showed them (start's set_user_from)
        set_user_from(&last.0);
        LAST.with(|l| *l = Some(last));
    }
}

/// Once per tick: the idle select asked to search again (Start after a hold-Z disconnect).
pub fn poll() {
    if sc::take_search_again() {
        adopt_last_search();
        let last = LAST.with(|l| l.clone());
        match last {
            Some((args, mode)) => {
                eprintln!("online css: session: Start with a fighter chosen: searching");
                search(args, mode);
            }
            None => eprintln!("online css: session: no search to repeat"),
        }
    }
}

/// The online select opens: idle until Start with a fighter chosen, which searches (Hero's mu_slippi_css begins
/// matchmaking only then; B before it leaves with no search). `args` are `play`'s `--slippi-*` options; `mode` the
/// online menu's mode. The screen reads the state through `slippi_css::with`.
pub fn start(args: Vec<String>, mode: i32) {
    if LOCKED.load(std::sync::atomic::Ordering::SeqCst) {
        eprintln!("online css: session: the match is on its way; no new search");
        return;
    }
    // the netplay port never shares the Slippi spectator feed's (both UDP; the feed stays where the Launcher looks)
    let args = crate::live_out::args_clear_of_feed(args);
    LAST.with(|l| *l = Some((args.clone(), mode)));
    set_user_from(&args);
    sc::wait_start(mode, &arg(&args, "--slippi-search").unwrap_or_default());
    HANDOFF.with(|h| *h = None);
}

fn set_user_from(args: &[String]) {
    // the select names the signed-in player (Hero FN_UserTextUpdate): the login's name and connect code, read here
    // and shown on the screen only, never logged
    let (name, code, words) = match arg(args, "--slippi-user-json") {
        Some(path) => {
            let acct = melee_core::inlimits::read_json_file(&path).ok().and_then(|t| melee_net::slippi_mm::Json::parse(&t));
            let field = |k: &str| acct.as_ref().and_then(|j| j.get(k)).and_then(|v| v.str()).map(str::to_string).unwrap_or_default();
            // the player's quick-chat messages (Slippi's user.json `chatMessages`; Hero's GetUserChatMessages)
            let words: Vec<String> = acct.as_ref().and_then(|j| j.get("chatMessages")).map(|a| a.arr().iter().filter_map(|m| m.str()).map(str::to_string).collect()).unwrap_or_default();
            (field("displayName"), field("connectCode"), words)
        }
        None => (arg(args, "--slippi-name").unwrap_or_default(), arg(args, "--slippi-code").unwrap_or_default(), Vec::new()),
    };
    sc::set_user(&name, &code);
    melee_modes::tu::slippi_chat::set_own_messages(&words);
}

/// Search now (Start on the idle select).
fn search(args: Vec<String>, mode: i32) {
    // both are locked in and the match is on its way: the select was left for the match, and a menu re-entered
    // meanwhile must not start a second search (it would queue again in YouGame's pool)
    if LOCKED.load(std::sync::atomic::Ordering::SeqCst) {
        eprintln!("online css: session: the match is on its way; no new search");
        return;
    }
    LAST.with(|l| *l = Some((args.clone(), mode)));
    std::env::remove_var("MELEE_SLIPPI_MM_NAMES");
    std::env::remove_var("MELEE_SLIPPI_MM_IDS");
    std::env::remove_var("MELEE_SLIPPI_MM_CHAT");
    std::env::remove_var("MELEE_SLIPPI_MATCH_ID");
    let search = arg(&args, "--slippi-search").unwrap_or_default();
    // begin() clears the screen state: the chosen flag is kept (the fighter stays picked)
    let (chosen, locks) = sc::with(|o| (o.chosen, o.start_locks));
    sc::begin(mode, &search);
    sc::with(|o| {
        o.chosen = chosen;
        o.start_locks = locks;
    });
    HANDOFF.with(|h| *h = None);
    let sess = sc::session();
    std::thread::spawn(move || {
        if let Err(e) = run(&args, sess) {
            eprintln!("online css: session: {e}");
            set_error(sess, e);
        }
    });
}

/// The session's error on the panel, unless a newer session has the select by now (`sc::with_session`).
fn set_error(sess: u64, e: String) {
    sc::with_session(sess, |o| {
        o.conn = sc::CONN_ERROR;
        o.error = e.into();
    });
}

/// One session at a time, from its search through the link and the lock-in to the handoff (or a clean give-up): a
/// search or a set's next game waits here for the one before, which its cancel (`sc::cancelled`) ends within the
/// matchmaking loops' LEAVE_POLL, the bind retry's 100 ms or the lock-in loop's 2 ms, plus its leave. So a search
/// cancelled with B or Z and started again at once never runs beside its predecessor: not in matchmaking, not on the
/// netplay port, not in the YouGame room (`room_keeper` start / close), not on the panel (Nov 29 reviews; round 3:
/// the lock was let go after matchmaking, and link / lock_in ran beside the next search).
/// (Host state on the system heap, `SysStatic`: the lock word is never in a rollback snapshot.)
static SEARCH: melee_engine::arena::SysStatic<()> = melee_engine::arena::SysStatic::new(|| ());
fn one_session<R>(f: impl FnOnce() -> R) -> R {
    SEARCH.with(|_| f())
}

/// The set goes on: the match process came back to the online select with the same opponent (Hero: after a game the
/// select comes back, connected, the loser picking the next stage). `MELEE_SLIPPI_REMATCH` (set by the match process,
/// `rematch_env`): `peer;port;local_port;decider;mode;opp_code;winner;game;link;pick`. `link` is the last match's link,
/// kept for this select (`slippi_link::hand_back`): taken over and locked in on, with no new connection (Slippi Dolphin
/// keeps one client through the set and takes no second); without it the select connects again. `pick` (`ck,color`):
/// this player's fighter of the last game, the door's default for this one. Returns the mode when it was there.
pub fn start_rematch() -> Option<i32> {
    let v = std::env::var("MELEE_SLIPPI_REMATCH").ok().filter(|v| !v.is_empty())?;
    std::env::remove_var("MELEE_SLIPPI_REMATCH");
    adopt_last_search();
    let f: Vec<&str> = v.split(';').collect();
    if f.len() < 8 {
        eprintln!("online css: rematch: malformed {v}");
        return None;
    }
    let (peer, port, local_port, decider) = (f[0].to_string(), f[1].parse::<u16>().unwrap_or(0), f[2].parse::<u8>().unwrap_or(0), f[3] == "1");
    let (mode, opp, winner, game) = (f[4].parse::<i32>().unwrap_or(0), f[5].to_string(), f[6].parse::<u8>().unwrap_or(sc::WINNER_NULL), f[7].parse::<u32>().unwrap_or(1));
    let kept = f.get(8).filter(|l| !l.is_empty()).map(|l| l.to_string());
    let pick = f.get(9).and_then(|p| parse_pick(p));
    sc::begin(mode, "");
    let sess = sc::session();
    sc::with(|o| {
        o.opp_code = opp.as_str().into();
        o.winner = winner;
        o.game = game;
        o.set_pick = pick;
        o.conn = sc::CONN_OPPONENT_CONNECTING;
    });
    HANDOFF.with(|h| *h = None);
    let max_s: u64 = std::env::var("MELEE_SLIPPI_NP_MAX_SECONDS").ok().and_then(|v| v.parse().ok()).unwrap_or(600);
    eprintln!("online css: rematch: game {} against {}, last game {}", game + 1, if opp.is_empty() { "?" } else { &opp }, ["none", "won", "lost"][winner.min(2) as usize]);
    std::thread::spawn(move || one_session(|| {
        if sc::cancelled(sess) {
            // round 3: this returned with the set's kept link never taken (its keeper held the port and KEEPING for
            // 120 s, an exiting match process with it) and the panel left on "connecting". The link is taken and
            // closed (the opponent is told), and a hold-Z leaves the select idle.
            eprintln!("online css: rematch: cancelled before the take-over");
            if let Some(spec) = &kept {
                close_kept(spec, port);
            }
            if sc::with(|o| o.disconnect) {
                sc::go_idle_if(sess, |_| {});
            }
            return;
        }
        // test hook (menu_rematch_three.sh --start-early): the take-over waits, so the select's Start lands while the
        // link is still connecting (connection 3), as a slow take-over on a real network can let it
        if let Some(ms) = std::env::var("MELEE_SLIPPI_TEST_REMATCH_DELAY_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
            eprintln!("online css: rematch: the take-over waits {ms} ms (MELEE_SLIPPI_TEST_REMATCH_DELAY_MS)");
            std::thread::sleep(Duration::from_millis(ms.min(10_000)));
        }
        let mut a: Vec<String> = vec!["--peer".into(), peer, "--local-port".into(), local_port.to_string()];
        if decider {
            a.push("--host".into());
        }
        let r = crate::slippi_np::pair(&a, max_s).map_err(|(_, m)| m).and_then(|mut p| {
            p.decider = decider;
            p.opp_code = opp;
            match &kept {
                Some(spec) => {
                    sc::with_session(sess, |o| o.opp_code = p.opp_code.as_str().into());
                    let t = take_kept(spec, &p, port)?;
                    lock_in(t.cl, &p, port, max_s, sess).map(|_| ())
                }
                None => link(&p, port, max_s, sess).map(|_| ()),
            }
        });
        if let Err(e) = r {
            eprintln!("online css: session: {e}");
            if mode != melee_modes::tu::slippi_online::MODE_DIRECT && e.contains("disconnected") {
                // Slippi: the opponent left (held Z / backed out: its CleanupConnections; Slippi Dolphin keeps the link through an
                // Unranked or Direct set otherwise, ssbm-asm VSSceneDecide); this side is
                // told and back on the idle select with the fighter kept. No search until the player presses Start.
                eprintln!("online css: rematch: the opponent left; back on the idle select, no search");
                sc::go_idle_if(sess, |o| {
                    o.error = opp_left_words().into();
                    // a real leave: the disconnect sound, once. A drop the select saw connected sounds on its own
                    // edge (connected -> idle, text_think); this one covers a link already closed on the way back.
                    o.left_sound = true;
                });
                return;
            }
            set_error(sess, e);
        }
    }));
    Some(mode)
}

/// The select's quick chat on this link (`melee_modes::tu::slippi_chat`): who is who, the names and the opponent's
/// messages as matchmaking gave them (`MELEE_SLIPPI_MM_NAMES` / `_CHAT` by port; a Direct link without them: the
/// opponent's connect code and Slippi's default messages).
fn quick_chat_link(p: &crate::slippi_np::Paired) {
    let by_port = |var: &str, i: u8| std::env::var(var).ok().and_then(|v| v.split('\t').nth(i as usize).map(str::to_string)).unwrap_or_default();
    // this player as the server named them, else the login's name, else its connect code (as `tags_env` falls back)
    let (user_name, user_code) = sc::user();
    let local_name = [by_port("MELEE_SLIPPI_MM_NAMES", p.local_port), user_name, user_code].into_iter().find(|n| !n.trim().is_empty()).unwrap_or_default();
    let mut remote_name = by_port("MELEE_SLIPPI_MM_NAMES", p.remote_port);
    if remote_name.trim().is_empty() {
        remote_name = p.opp_code.clone();
    }
    let words: Vec<String> = by_port("MELEE_SLIPPI_MM_CHAT", p.remote_port).split('\u{1F}').filter(|w| !w.is_empty()).map(str::to_string).collect();
    melee_modes::tu::slippi_chat::set_link(p.local_port, p.remote_port, &local_name, &remote_name, &words);
}

/// Quick chat is on for this select (Hero's `chat_enabled`, from the same switch as the text chat: everyone; friends
/// and Direct, on Direct only; off).
fn quick_chat_on() -> bool {
    crate::chat::quick_chat_allowed(sc::with(|o| o.mode) == melee_modes::tu::slippi_online::MODE_DIRECT)
}

/// The window's send (Slippi's BB, `SendChatMessage`): on the link when connected and chat is on, and this side's
/// bubble with it (the console shows its own message from the MSRB's user-chat byte, which only a sent message sets).
fn quick_chat_send(cl: &mut Client, local: u8) {
    let Some(id) = melee_modes::tu::slippi_chat::take_send() else { return };
    if cl.status != Status::Connected || !quick_chat_on() {
        eprintln!("online css: chat: send {id:#04x} not sent ({})", if cl.status != Status::Connected { "not connected" } else { "chat is off" });
        return;
    }
    cl.send_chat(id as i32);
    melee_modes::tu::slippi_chat::push_shown(local, id);
}

/// A message from the opponent (`ReadChatMessage`, `GetSlippiRemoteChatMessage`): a bubble when chat is on; with chat
/// off, the answer "has chat disabled" once (never to that answer itself). One opponent: shown as theirs whatever
/// index it names (Hero's single-opponent rule).
fn quick_chat_received(cl: &mut Client, p: &crate::slippi_np::Paired, from: u8, id: i32) {
    let Ok(id) = u8::try_from(id) else { return };
    if !melee_modes::tu::slippi_chat::valid_id(id) {
        eprintln!("online css: chat: invalid message {id:#04x} from player {from}, dropped");
        return;
    }
    if !quick_chat_on() {
        if id != melee_modes::tu::slippi_chat::ID_DISABLED {
            cl.send_chat(melee_modes::tu::slippi_chat::ID_DISABLED as i32);
        }
        return;
    }
    melee_modes::tu::slippi_chat::push_shown(p.remote_port, id);
}

/// `MELEE_SLIPPI_REMATCH`'s `pick` field: `ck,color` (none when empty or malformed).
fn parse_pick(p: &str) -> Option<(u8, u8)> {
    let (a, b) = p.split_once(',')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// The set's kept link, taken and closed without a game on it (a cancel before the take-over): its keeper ends now,
/// and the opponent is told.
fn close_kept(spec: &str, port: u16) {
    match crate::slippi_link::take(spec, crate::slippi_link::bind_ip(), port, |udp| Box::new(udp)) {
        Ok(mut t) => {
            t.cl.disconnect(0);
            for _ in 0..20 {
                t.cl.poll();
                std::thread::sleep(Duration::from_millis(2));
            }
            eprintln!("online css: rematch: the set's link taken and closed");
        }
        Err(e) => eprintln!("online css: rematch: the set's link could not be taken to close it: {e}"),
    }
}

/// The set's kept link taken over for the next game's select, at the address the set's link was bound at (the
/// rematch's `pair` keeps it: `slippi_np::direct_bind_ip`; Nov 28 its 127.0.0.1 met the spectator feed's socket on the
/// netplay port, os error 10048).
fn take_kept(spec: &str, p: &crate::slippi_np::Paired, port: u16) -> Result<crate::slippi_link::Taken, String> {
    let t = crate::slippi_link::take(spec, p.bind_ip, port, |udp| Box::new(udp))?;
    eprintln!("online css: rematch: the set's link taken over ({:?}) at {}:{port}, no new connection", t.cl.status, std::net::Ipv4Addr::from(p.bind_ip));
    Ok(t)
}

/// `MELEE_SLIPPI_AFTER` for a ladder set's games: after the deciding one, the online menu (browser.rs).
pub const AFTER_LADDER: &str = "ladder";

/// The environment the match process takes back to the online select after its game (`start_rematch`): `None` when
/// this match is not part of an online-select set (`MELEE_SLIPPI_SET`, set at the handoff: `mode;opp_code;game`).
/// `link`: the match's link kept for the select (`slippi_link::hand_back`).
pub fn rematch_env(match_args: &[String], winner_port: i32, link: &str) -> Option<String> {
    let set = std::env::var("MELEE_SLIPPI_SET").ok().filter(|v| !v.is_empty())?;
    let f: Vec<&str> = set.split(';').collect();
    let (mode, opp, game) = (f.first()?, f.get(1).copied().unwrap_or(""), f.get(2).and_then(|g| g.parse::<u32>().ok()).unwrap_or(0));
    let peer = arg(match_args, "--slippi-peer")?;
    let port = arg(match_args, "--slippi-port").unwrap_or_else(|| "0".into());
    let lp: u8 = arg(match_args, "--slippi-local-port").and_then(|v| v.parse().ok()).unwrap_or(0);
    let decider = match_args.iter().any(|a| a == "--slippi-host");
    let winner = if winner_port < 0 { sc::WINNER_NULL } else if winner_port as u8 == lp { sc::WINNER_WON } else { sc::WINNER_LOST };
    // this player's fighter and colour of this game: the next game's door starts on them (`slippi_css::door_default`)
    let last_pick = LAST_PICK.with(|p| *p);
    let pick = match (arg(match_args, "--slippi-char").and_then(|v| v.parse::<u8>().ok()), arg(match_args, "--slippi-color").and_then(|v| v.parse::<u8>().ok())) {
        (Some(ck), Some(wire)) => {
            let color = last_pick.filter(|&(lck, _)| lck == ck).map(|(_, c)| c).unwrap_or(wire);
            format!("{ck},{color}")
        }
        _ => String::new(),
    };
    Some(format!("{peer};{port};{lp};{};{mode};{opp};{winner};{};{link};{pick}", decider as u8, game + 1))
}

/// In the match process: this match is a game of an online-select set and the set goes on after it (its link is
/// kept for the next game, not closed). Tests: `MELEE_SLIPPI_SET_GAMES` ends the set after that many games.
pub fn set_goes_on() -> bool {
    let Some(set) = std::env::var("MELEE_SLIPPI_SET").ok().filter(|v| !v.is_empty()) else { return false };
    // a ladder set ends on the SITE's word only: a local projection (the site's score plus this game) never ends it
    // or drops its link (Dec 8: the alt projected 0-2 over a game the site excluded, dropped the link, and the owner,
    // locked in for game 2, was left on "the opponent disconnected")
    if !ladder_link_kept(crate::ladder_client::set_id(), crate::ladder_client::set_decided()) {
        return false;
    }
    let played = set.split(';').nth(2).and_then(|g| g.parse::<u32>().ok()).unwrap_or(0) + 1;
    !std::env::var("MELEE_SLIPPI_SET_GAMES").ok().and_then(|v| v.parse::<u32>().ok()).is_some_and(|n| played >= n)
}

/// A ladder / bracket set's link is kept for its next game (pure, tested): always, unless the site said the set is
/// over. The local projection (`ladder_client::projected_over`) is not an input on purpose.
pub fn ladder_link_kept(set_id: i64, site_decided: bool) -> bool {
    set_id == 0 || !site_decided
}

fn run(args: &[String], sess: u64) -> Result<(), String> {
    one_session(|| run_one(args, sess))
}

fn run_one(args: &[String], sess: u64) -> Result<(), String> {
    if sc::cancelled(sess) {
        eprintln!("online css: session: cancelled before the search started");
        if sc::with(|o| o.disconnect) {
            sc::go_idle_if(sess, |_| {});
        }
        return Ok(());
    }
    if let Some((mods, iso)) = crate::stage_looks::run_mods() {
        let mut disc = crate::stage_looks::disc_of(iso.as_deref());
        if let Some(why) = crate::nucleus::installed::slippi_block(&mods, melee_engine::geno_host::boot_mods(), &mut disc) {
            return Err(why);
        }
    }
    // an agent run's search with the real Slippi login: only MELEE_AGENT_SLIPPI_DIRECT's Direct to its one code
    // (agent_direct.rs; the online menu checked the pick, this checks every search: Start again, an inherited one)
    if args.iter().any(|a| a == "--slippi-mm-real") && crate::agent_direct::agent_run() {
        let mm_mode = crate::agent_direct::mm_mode(arg(args, "--slippi-mm-mode").as_deref());
        crate::agent_direct::allow(&crate::agent_direct::current(), mm_mode, arg(args, "--slippi-search").as_deref())?;
        eprintln!("online css: session: agent real Slippi: Direct search allowed (MELEE_AGENT_SLIPPI_DIRECT)");
    }
    // `--slippi-x` -> `--x`, as `NetDriver::connect_slippi` maps them
    let mut sub: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--slippi-route" {
            i += 2;
            continue;
        }
        if let Some(k) = args[i].strip_prefix("--slippi-") {
            sub.push(format!("--{k}"));
            if k != "mm-real" && k != "mm-lan" {
                if let Some(v) = args.get(i + 1) {
                    sub.push(v.clone());
                    i += 1;
                }
            }
        }
        i += 1;
    }
    let max_s: u64 = arg(&sub, "--max-seconds").and_then(|v| v.parse().ok()).unwrap_or(600);
    let port: u16 = arg(&sub, "--port").and_then(|v| v.parse().ok()).unwrap_or(0);
    sc::with_session(sess, |o| o.conn = sc::CONN_MATCHMAKING);
    // --slippi-route yougame|blend (from the online menu in YouGame mode): YouGame's rooms, or both pools
    let route = match arg(args, "--slippi-route").as_deref() {
        Some("yougame") => ym::Route::YouGame,
        Some("blend") => ym::Route::Blend,
        _ => ym::Route::Slippi,
    };
    let agent = crate::agent_direct::agent_run();
    let mode = sc::with(|o| o.mode);
    let found = crate::yougame_search::pair(route, mode, &sub, max_s, agent, &|| sc::cancelled(sess), &|s| eprintln!("online css: session: {s}"));
    let found = match found {
        Err(e) if e == "Cancelled" => {
            eprintln!("online css: session: search cancelled");
            if sc::with(|o| o.disconnect) {
                // Z on the select (Slippi's cleanup): the select stays up, idle; Start searches again
                sc::go_idle_if(sess, |_| {});
            }
            return Ok(());
        }
        r => r?,
    };
    // matched, but cancelled meanwhile: no room kept, no link; the match found goes (its port hold with it, HoldRef)
    if sc::cancelled(sess) {
        eprintln!("online css: session: cancelled after matchmaking");
        drop(found);
        if sc::with(|o| o.disconnect) {
            sc::go_idle_if(sess, |_| {});
        }
        return Ok(());
    }
    eprintln!("online css: session: the opponent came from {}", found.side.name());
    // the room stays open from here through the match (crate::room_keeper: this process keeps it while the match
    // runs in the relaunched window); a cancel or an error before the match leaves it
    if let Some((j, opener)) = found.room {
        crate::room_keeper::start(j, opener, mode, arg(&sub, "--friends").is_some(), found.relay);
    }
    let p = found.paired;
    // voice chat (voice_host.rs): offered only on a YouGame match's link, never a Slippi one
    VOICE_LINK.store(found.side == ym::Side::YouGame, std::sync::atomic::Ordering::Relaxed);
    let r = link(&p, port, max_s, sess);
    if !matches!(r, Ok(true)) {
        crate::room_keeper::close();
    }
    r.map(|_| ())
}

/// The link to the opponent through the select: Ok(true) when both locked in (the handoff is set).
/// The next `link` is a YouGame match's (its opponent came from YouGame's rooms): voice chat may be offered on it.
static VOICE_LINK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn link(p: &crate::slippi_np::Paired, port: u16, max_s: u64, sess: u64) -> Result<bool, String> {
    if sc::cancelled(sess) {
        eprintln!("online css: session: cancelled after matchmaking");
        // the search's STUN hold on the netplay port goes too (its own only: Nov 29 review, it leaked here)
        if let Some(h) = &p.hold {
            h.release();
        }
        if sc::with(|o| o.disconnect) {
            sc::go_idle_if(sess, |_| {});
        }
        return Ok(false);
    }
    eprintln!("online css: session: paired with {}, local player {}, decider {}", if p.opp_code.is_empty() { "?" } else { &p.opp_code }, p.local_port, p.decider);
    sc::with_session(sess, |o| {
        o.conn = sc::CONN_OPPONENT_CONNECTING;
        o.opp_code = p.opp_code.as_str().into();
    });
    // the search's STUN socket on this port (Hero's): closed now, its NAT mapping stays for the link
    if let Some(h) = &p.hold {
        h.release();
    }
    // the port can still be held a moment by the process before (the last game's match window): retry the bind, and
    // give up at once on a cancel (round 3: the 8 s retry never read it, and held the next search back that long)
    let mut udp = UdpTransport::open(p.bind_ip, port);
    let bind_t = Instant::now();
    while udp.is_err() && port != 0 && bind_t.elapsed() < Duration::from_secs(8) {
        if sc::cancelled(sess) {
            eprintln!("online css: session: cancelled while the netplay port was busy");
            if sc::with(|o| o.disconnect) {
                sc::go_idle_if(sess, |_| {});
            }
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(100));
        udp = UdpTransport::open(p.bind_ip, port);
    }
    let udp = udp.map_err(|e| format!("bind: {e}"))?;
    let mut cl = Client::new(Box::new(udp), p.local_port, p.peer, p.remote_port);
    if VOICE_LINK.swap(false, std::sync::atomic::Ordering::Relaxed) {
        crate::voice_host::offer(&mut cl);
    }
    cl.set_fallback(p.fallback);
    cl.connect_timeout_ms = 30000;
    lock_in(cl, p, port, max_s, sess)
}

/// The select on the link `cl` (new, or a set's kept from its last game): both lock in, then the link is kept for
/// the match process. Ok(true) when both locked in (the handoff is set).
fn lock_in(mut cl: Client, p: &crate::slippi_np::Paired, port: u16, max_s: u64, sess: u64) -> Result<bool, String> {
    sc::with_session(sess, |o| o.local_index = p.local_port);
    quick_chat_link(p);
    let t0 = Instant::now();
    let (mut sent, mut theirs) = (None::<(u8, u8)>, None::<Selections>);
    let mut mine_sel = Selections::default();
    let mut lock_at: Option<(i32, Option<u16>, u32)> = None;
    let mut hello_seen = false;
    // test hook (MELEE_SLIPPI_TEST_LOCK_HOLD_MS=<ms>, not in real-net builds, loopback only): this side's lock-in goes out
    // that long after the link is up, so a scripted peer has the select to itself while connected (its quick chat
    // reaches this side's first select; tools/rust-port/slippi/menu_quick_chat.sh)
    #[cfg(not(feature = "real-net"))]
    let lock_hold = std::env::var("MELEE_SLIPPI_TEST_LOCK_HOLD_MS").ok().and_then(|v| v.parse::<u64>().ok()).filter(|_| crate::slippi_link::bind_ip() >> 24 == 127).map(Duration::from_millis);
    #[cfg(feature = "real-net")]
    let lock_hold: Option<Duration> = None;
    let mut connected_at: Option<Instant> = None;
    loop {
        cl.poll();
        crate::chat::pump(&mut cl);
        quick_chat_send(&mut cl, p.local_port);
        crate::stage_forms::hear(&cl);
        while let Some(n) = cl.next_note() {
            if let Note::Chat { port: from, id } = n {
                quick_chat_received(&mut cl, p, from, id);
                continue;
            }
            if let Note::Selections(s) = n {
                if s.is_character_selected && theirs.is_none() {
                    eprintln!("online css: session: the opponent locked in fighter {} colour {}", s.character_id, s.character_color);
                    theirs = Some(s);
                    // the chooser's stage, for the fallback's check (B8): the non-chooser can hold its own lock-in for it
                    sc::with_session(sess, |o| {
                        o.remote_ready = true;
                        o.theirs_in = true;
                        o.theirs_stage = s.is_stage_selected.then_some(s.stage_id);
                        o.theirs_char = Some(s.character_id);
                    });
                }
            }
        }
        // the peer's hello (0xDE): its feature bits for the bracket procedure's front (ladder_ranked.rs, plan G1)
        if !hello_seen {
            if let Some(h) = cl.peer_hello() {
                hello_seen = true;
                let f = h.features;
                eprintln!("online css: session: the peer is our build, features {f:#x}");
                sc::with_session(sess, |o| o.peer_feats = Some(f));
                crate::stage_forms::tell(&mut cl, p.local_port, None);
            }
        }
        let (cancel, lock) = (sc::cancelled(sess), sc::with(|o| o.lock));
        if cancel {
            // B, or hold Z (Hero's cleanup command): the opponent is told, the link closes
            cl.disconnect(0);
            for _ in 0..20 {
                cl.poll();
                std::thread::sleep(Duration::from_millis(2));
            }
            let z = sc::with(|o| o.disconnect) && sc::session() == sess;
            eprintln!("online css: session: {}, link closed", if z { "disconnected (hold Z)" } else { "cancelled" });
            if z {
                // Hero: after the cleanup the select stays up, idle; Start there searches again
                sc::go_idle_if(sess, |_| {});
            }
            return Ok(false);
        }
        match cl.status {
            Status::Connected => {
                connected_at.get_or_insert_with(Instant::now);
                if sc::with(|o| o.conn) != sc::CONN_SUCCESS {
                    eprintln!("online css: session: connected after {:.2}s", t0.elapsed().as_secs_f32());
                    sc::with_session(sess, |o| o.conn = sc::CONN_SUCCESS);
                }
            }
            // the table's words, the same as Unranked's (Task 14, audit #13); `contains("disconnected")` still matches
            Status::Disconnected => return Err(opp_left_words().into()),
            Status::Failed => return Err(format!("the opponent's link {:?}", cl.status)),
            _ => {}
        }
        // the fallback's non-chooser holds its lock-in until the chooser's came (B8, plan G7); never otherwise
        let mut held = sc::with(|o| o.hold_lock);
        if let Some(d) = lock_hold {
            if sent.is_none() && connected_at.is_none_or(|t| t.elapsed() < d) {
                held = true;
            }
        }
        if let (Some((ck, color)), None, Status::Connected, false) = (lock, sent, cl.status, held) {
            let (stage, form) = sc::with(|o| (o.lock_stage, o.chose_form.filter(|_| o.lock_stage.is_some())));
            // this side's rng offset goes with the lock-in (Slippi's selections carry it; the decider's is the match's):
            // the match goes on on this link, nothing is sent again
            let rng_offset = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(1) ^ 0x9E37_79B9) % 0xFFFF;
            // test hook, as slippi_np's (MELEE_SLIPPI_TEST_RNG_OFFSET=<hex>): a scripted loopback pair plays the same
            // match twice (an A/B of a view-only change: the in-scene set-flow screens on / off, voice on / off). Not in real-net
            // builds; a link bound off loopback ignores it.
            #[cfg(not(feature = "real-net"))]
            let rng_offset = match std::env::var("MELEE_SLIPPI_TEST_RNG_OFFSET").ok().and_then(|v| u32::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok()) {
                Some(v) if crate::slippi_link::bind_ip() >> 24 == 127 => {
                    eprintln!("online css: test rng offset {:#06x} (MELEE_SLIPPI_TEST_RNG_OFFSET)", v % 0xFFFF);
                    v % 0xFFFF
                }
                _ => rng_offset,
            };
            // a skin costume goes on the Slippi wire as the retail colour it stands in for (skins everywhere Task 9); the
            // skin itself goes in our 0xDF to a peer that announces skins, before the selections on the same channel
            LAST_PICK.with(|p| *p = Some((ck, color)));
            let (wire_color, own) = crate::skin_exchange::at_lock(ck, color);
            crate::skin_exchange::own_to_env(own.as_ref());
            crate::skin_exchange::send_ours(&mut cl, p.local_port, ck, wire_color, own.as_ref());
            crate::stage_forms::tell(&mut cl, p.local_port, form);
            mine_sel = Selections {
                character_id: ck,
                character_color: wire_color,
                is_character_selected: true,
                player_idx: p.local_port,
                stage_id: stage.unwrap_or(0),
                is_stage_selected: stage.is_some(),
                rng_offset,
                ..Default::default()
            };
            cl.set_match_selections(mine_sel);
            sent = Some((ck, wire_color));
            // the set's state as it was at the lock-in (the menus can be re-entered before the handoff)
            lock_at = sc::with(|o| Some((o.mode, o.lock_stage, o.game)));
            sc::with_session(sess, |o| o.local_ready = true);
        }
        if sent.is_some() && theirs.is_some() {
            // from here the match wins over a late Z (the keeper below never reads the cancel): the select leaves.
            // Accepted only for this session, and only if no cancel or hold-Z came in since the loop's check: the
            // test and the write are one step under the select's lock (`accept`), as css_decide's cancel is (round 3:
            // a B between the two set the cancel, and this went on to accept, LOCKED and a 120 s keep).
            if !sc::accept(sess) {
                cl.disconnect(0);
                for _ in 0..20 {
                    cl.poll();
                    std::thread::sleep(Duration::from_millis(2));
                }
                let z = sc::with(|o| o.disconnect) && sc::session() == sess;
                eprintln!("online css: session: both locked in, but the select was {}; link closed", if z { "disconnected (hold Z)" } else { "cancelled or moved on" });
                if z {
                    sc::go_idle_if(sess, |_| {});
                }
                return Ok(false);
            }
            LOCKED.store(true, std::sync::atomic::Ordering::SeqCst);
            break;
        }
        if t0.elapsed().as_secs() > max_s {
            return Err("timed out".into());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let (ck, color) = sent.unwrap();
    let mut m: Vec<String> = vec![
        "--slippi-peer".into(),
        p.peer.to_string(),
        "--slippi-port".into(),
        port.to_string(),
        "--slippi-local-port".into(),
        p.local_port.to_string(),
        "--slippi-char".into(),
        ck.to_string(),
        "--slippi-color".into(),
        color.to_string(),
    ];
    if p.decider {
        m.push("--slippi-host".into());
    }
    let theirs = theirs.unwrap();
    // Direct: the loser's stage, or none from the winner (the loser's stands); Unranked keeps the match's default
    let (mode, stage, game) = lock_at.unwrap();
    let opp = p.opp_code.clone();
    // the match's name tags (Slippi's online names over the fighters): matchmaking's names, else this login's name or
    // code and the opponent's code (`play_net::apply_name_tags`; never logged)
    let mm: Vec<String> = std::env::var("MELEE_SLIPPI_MM_NAMES").unwrap_or_default().split(char::from(9)).map(str::to_string).collect();
    let (un, uc) = sc::user();
    let lp = p.local_port as usize;
    let rp = p.remote_port as usize;
    // a ladder / bracket set's opponent by the set's own name (the site's, as the select's panel shows it)
    let set_opp = sc::LADDER.with(|l| (l.on && l.mid_set && !l.name.as_str().trim().is_empty()).then(|| l.name.as_str().to_string()));
    let tags = name_tags(&mm, lp, rp, &un, &uc, &opp, set_opp.as_deref());
    // the same players' identities for the match's .slp (`slp_export`: display name, connect code, uid by port):
    // matchmaking's, else this login's name and code and the opponent's code (never logged)
    let mut ids: Vec<String> = std::env::var("MELEE_SLIPPI_MM_IDS").unwrap_or_default().split(char::from(9)).map(str::to_string).collect();
    ids.resize(4, String::new());
    if lp < 4 && ids[lp].is_empty() {
        ids[lp] = format!("{un}\u{1F}{uc}\u{1F}");
    }
    if rp < 4 && ids[rp].is_empty() {
        ids[rp] = format!("\u{1F}{opp}\u{1F}");
    }
    std::env::set_var("MELEE_SLIPPI_IDS", ids.join("\t"));
    std::env::set_var("MELEE_SLIPPI_TAGS", tags.join("\t"));
    HANDOFF_GAME.store(game, std::sync::atomic::Ordering::Relaxed);
    // Slippi's match block: pausing only in a plain Direct game (Unranked / Ranked set disable_pausing); a ladder or
    // bracket set's game is played over Direct but under the set's rules, which have pausing off (Dec 9 live test)
    let in_set = crate::ladder_client::in_set() || melee_modes::tu::slippi_proc::PROC.with(|p| p.front != melee_modes::tu::slippi_proc::PF_OFF);
    if match_pausing(mode, in_set) {
        m.extend(["--slippi-pause".into(), "1".into()]);
    }
    if mode == melee_modes::tu::slippi_online::MODE_DIRECT {
        match stage {
            Some(s) => m.extend(["--slippi-stage".into(), s.to_string()]),
            None => m.push("--slippi-stage-unset".into()),
        }
    }
    // the match process comes back to this select after its game (rematch_env / start_rematch)
    // (Direct only: Unranked's link ends with its game, as Slippi's does)
    // Unranked too (Slippi / Hero): after a game both are back on the select, still linked; the next game is played on
    // the same link once both lock in, and B on the select ends it for both
    std::env::set_var("MELEE_SLIPPI_SET", format!("{mode};{opp};{game}"));
    // Unranked (Slippi and Hero): the results, then back to the online select, idle; Start searches again
    // (the match process relaunches the menus with MELEE_SLIPPI_BACK, `slippi_after_back`)
    if crate::ladder_client::set_id() != 0 {
        // a ladder set's game: once the set is decided, the results, then the online menu (ladder_ranked.rs)
        std::env::set_var("MELEE_SLIPPI_AFTER", AFTER_LADDER);
    } else if mode == melee_modes::tu::slippi_online::MODE_DIRECT {
        std::env::remove_var("MELEE_SLIPPI_AFTER");
    } else {
        std::env::set_var("MELEE_SLIPPI_AFTER", mode.to_string());
    }
    eprintln!("online css: session: both locked in, the match next");
    // the rollback snapshot's base copy buffers (~80 MB, every page touched) are made now, on a helper thread, while
    // the match loads: made at the match's first tick (ModesGame::new) they were not ready in time, and the capture
    // took ~9-12 ms of fresh-page faults in the first online tick instead of ~3-4 ms (snapshot::prewarm)
    melee_engine::snapshot::prewarm();
    // one link into the match (Slippi Dolphin takes no second connection): kept polled on this thread until the match
    // process takes it over (slippi_link.rs); the handoff is set once the keeper listens
    // the keeper ends early if the select moves on (a newer session) or the process gives the link up
    // (`slippi_link::abandon`); any end without a handoff clears LOCKED and the handoff, so a search can start again
    let r = crate::slippi_link::keep(cl, mine_sel, theirs, "match process", move || sc::session() != sess, |link| {
        m.extend(["--slippi-link".into(), link]);
        HANDOFF.with(|h| *h = Some(m));
    });
    if let Err(e) = r {
        LOCKED.store(false, std::sync::atomic::Ordering::SeqCst);
        HANDOFF.with(|h| *h = None);
        return Err(e);
    }
    Ok(true)
}

/// The match's name tags by port (pure, tested): matchmaking's names (`mm`, by port), else this login's name (or
/// code) and the opponent's code. In a ladder or bracket set (`set_opp`) the opponent is the set's own name for them.
/// Dec 9 live test (set 8): both tags read the local player's name; matchmaking handed the same name for both ports.
/// An opponent tag equal to mine is never kept: the set's name, else their connect code.
pub fn name_tags(mm: &[String], lp: usize, rp: usize, un: &str, uc: &str, opp_code: &str, set_opp: Option<&str>) -> [String; 4] {
    let mut tags: [String; 4] = Default::default();
    for (i, t) in tags.iter_mut().enumerate() {
        *t = mm.get(i).cloned().unwrap_or_default();
    }
    if lp < 4 && tags[lp].trim().is_empty() {
        tags[lp] = if un.trim().is_empty() { uc.to_string() } else { un.to_string() };
    }
    if rp < 4 && rp != lp {
        let mine = if lp < 4 { tags[lp].clone() } else { String::new() };
        if let Some(n) = set_opp.filter(|n| !n.trim().is_empty()) {
            tags[rp] = n.to_string();
        } else if tags[rp].trim().is_empty() || tags[rp].trim().eq_ignore_ascii_case(mine.trim()) {
            tags[rp] = opp_code.to_string();
        }
    }
    tags
}

/// Whether a select's match allows pausing (pure, tested): Slippi Direct only, and never in a ladder or bracket set's
/// game (Slippi's ranked and tournament rules: pausing off).
pub fn match_pausing(mode: i32, in_set: bool) -> bool {
    mode == melee_modes::tu::slippi_online::MODE_DIRECT && !in_set
}

#[cfg(test)]
mod tests {

    #[test]
    fn sets_never_pause() {
        use melee_modes::tu::slippi_online::{MODE_DIRECT, MODE_RANKED};
        assert!(match_pausing(MODE_DIRECT, false), "a plain Direct game pauses, as Slippi's");
        assert!(!match_pausing(MODE_DIRECT, true), "a ladder / bracket set over Direct: off");
        assert!(!match_pausing(MODE_RANKED, false));
    }

    /// Dec 9 live test (set 8): both name tags read the local player's name. The set's opponent tag is the set's own
    /// name; a matchmaking name equal to mine never stands for the opponent.
    #[test]
    fn name_tags_name_the_opponent() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // matchmaking handed the same name for both ports: the set's name for the opponent
        let t = name_tags(&s(&["Peace", "Peace"]), 0, 1, "Peace", "PEAC#1", "PEAL#2", Some("PeaceAlt"));
        assert_eq!((t[0].as_str(), t[1].as_str()), ("Peace", "PeaceAlt"));
        // the same, no set: the opponent's code
        let t = name_tags(&s(&["Peace", "Peace"]), 0, 1, "Peace", "PEAC#1", "PEAL#2", None);
        assert_eq!((t[0].as_str(), t[1].as_str()), ("Peace", "PEAL#2"));
        // no matchmaking names (a kept link, Direct): mine and the set's name, either port order
        let t = name_tags(&[], 1, 0, "PeaceAlt", "PEAL#2", "PEAC#1", Some("Peace"));
        assert_eq!((t[0].as_str(), t[1].as_str()), ("Peace", "PeaceAlt"));
        let t = name_tags(&[], 1, 0, "", "PEAL#2", "PEAC#1", None);
        assert_eq!((t[0].as_str(), t[1].as_str()), ("PEAC#1", "PEAL#2"));
        // matchmaking's distinct names stand outside a set
        let t = name_tags(&s(&["A", "B"]), 0, 1, "A", "", "B#1", None);
        assert_eq!((t[0].as_str(), t[1].as_str()), ("A", "B"));
    }
    use super::*;
    use melee_net::transport::{Transport, UdpTransport};

    /// Nov 28 (owner, Unranked, real network): game 1's link was bound on every interface; the spectator feed
    /// (`slippi_spectate::serve`) held 127.0.0.1 on the same port; the rematch's `pair` (direct, `--peer`) moved the bind
    /// address to 127.0.0.1 and the take-over failed with os error 10048 after its 5 s retry. Loopback only here: the
    /// set's address is 127.0.0.2 (another address than the spectator's, as 0.0.0.0 is; no wildcard bind, so no
    /// Firewall prompt), and the take-over must come back on it.
    #[test]
    fn rematch_takes_the_set_link_where_it_was_bound() {
        let _g = crate::slippi_link::TEST_BIND_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::slippi_link::set_inprocess(true);
        // the spectator feed's socket on the netplay port
        let spectator = UdpTransport::open(0x7F000001, 0).expect("spectator bind");
        let port = spectator.local_port();
        // game 1: the pairing chose the set's address, the match's link is on it
        let set_ip = 0x7F000002;
        crate::slippi_link::set_bind_ip(set_ip);
        let udp = UdpTransport::open(set_ip, port).expect("the set's link bind");
        let peer = melee_net::transport::Addr::new(0x7F000001, port.wrapping_add(1));
        let cl = Client::new(Box::new(udp), 0, peer, 1);
        let spec = crate::slippi_link::hand_back(cl).expect("hand back");
        // game 2's select: start_rematch's pairing, then the take-over
        let a: Vec<String> = ["--peer", "127.0.0.1:1", "--local-port", "0", "--host"].iter().map(|s| s.to_string()).collect();
        let p = crate::slippi_np::pair(&a, 1).ok().expect("pair");
        assert_eq!(p.bind_ip, set_ip, "the rematch keeps the set's bind address");
        let t = take_kept(&spec, &p, port);
        assert!(t.is_ok(), "take-over: {:?}", t.err());
        drop(spectator);
    }
}

#[cfg(test)]
mod last_tests {
    #[test]
    fn last_search_round_trips() {
        let a: Vec<String> = ["--slippi-mm", "ws://127.0.0.1:1/v1/queue", "--slippi-port", "51441", "--slippi-search", ""].iter().map(|s| s.to_string()).collect();
        assert_eq!(super::decode_last(&super::encode_last(&a, 2)), Some((a, 2)));
        assert_eq!(super::decode_last("x"), None);
        assert_eq!(super::decode_last("2"), None);
    }
}

#[cfg(test)]
mod session_tests {
    use super::*;
    use melee_net::transport::Transport;

    /// The tests that move the select's session take turns (with the bind tests: the same port rules).
    fn turn() -> std::sync::MutexGuard<'static, ()> {
        crate::slippi_link::TEST_BIND_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Round 3 (MEDIUM): link's 8 s retry for a busy netplay port never read the cancel, and held the next search
    /// back that long. A cancel now ends it within one retry (100 ms).
    #[test]
    fn a_cancel_ends_the_busy_port_retry_at_once() {
        let _g = turn();
        let busy = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind");
        let port = busy.local_addr().unwrap().port();
        assert!(UdpTransport::open(0x7F000001, port).is_err(), "the port is busy (the test's premise)");
        sc::begin(melee_modes::tu::slippi_online::MODE_DIRECT, "");
        let sess = sc::session();
        let p = crate::slippi_np::Paired {
            decider: false,
            local_port: 0,
            remote_port: 1,
            peer: melee_net::transport::Addr::new(0x7F000001, 1),
            fallback: None,
            bind_ip: 0x7F000001,
            opp_code: String::new(),
            hold: None,
        };
        let canceller = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            sc::with(|o| o.cancel = true);
        });
        let t = Instant::now();
        let r = link(&p, port, 30, sess);
        canceller.join().unwrap();
        assert_eq!(r, Ok(false), "cancelled, no link");
        assert!(t.elapsed() < Duration::from_secs(2), "the retry ended at the cancel ({:?})", t.elapsed());
        drop(busy);
    }

    /// Dec 7 (bracket strikes test): the set's next game carries this player's fighter and colour to the select.
    #[test]
    fn the_next_game_carries_the_last_pick() {
        let _g = turn();
        std::env::set_var("MELEE_SLIPPI_SET", "2;ZEST#2;0");
        let a: Vec<String> = ["--slippi-peer", "127.0.0.1:5000", "--slippi-port", "41441", "--slippi-local-port", "1", "--slippi-char", "2", "--slippi-color", "3"].iter().map(|s| s.to_string()).collect();
        let env = rematch_env(&a, 1, "7:abc").unwrap();
        std::env::remove_var("MELEE_SLIPPI_SET");
        let f: Vec<&str> = env.split(';').collect();
        assert_eq!((f[7], f[8], f[9]), ("1", "7:abc", "2,3"), "{env}");
        assert_eq!(parse_pick(f[9]), Some((2, 3)));
        assert_eq!(parse_pick(""), None);
        assert_eq!(parse_pick("x,1"), None);
    }

    /// Round 3 review (HIGH): a keeper whose select moved on (or whose process ends: `slippi_link::abandon`) closes
    /// the link and ends at once, with an `Err` (lock_in then clears LOCKED), instead of waiting 120 s for a taker.
    #[test]
    fn a_keeper_ends_when_its_select_moves_on() {
        let _g = turn();
        crate::slippi_link::set_inprocess(true);
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let s2 = stop.clone();
        let h = std::thread::spawn(move || {
            let udp = UdpTransport::open(0x7F000001, 0).expect("bind");
            let peer = melee_net::transport::Addr::new(0x7F000001, udp.local_port().wrapping_add(1));
            let cl = Client::new(Box::new(udp), 0, peer, 1);
            crate::slippi_link::keep(cl, Selections::default(), Selections::default(), "test", move || s2.load(std::sync::atomic::Ordering::SeqCst), |_| {})
        });
        let t = Instant::now();
        while !crate::slippi_link::keeping() && t.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(crate::slippi_link::keeping(), "the keeper holds the link");
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let t = Instant::now();
        let r = h.join().unwrap();
        assert!(r.is_err(), "no handoff: an Err");
        assert!(t.elapsed() < Duration::from_secs(2), "ended at the stop ({:?})", t.elapsed());
        assert!(!crate::slippi_link::keeping());
    }

    /// Round 3 review (HIGH): a set's next-game select cancelled before its take-over returned with the kept link
    /// never taken (its keeper held the port and KEEPING for 120 s) and the panel left on "connecting".
    #[test]
    fn a_cancel_before_the_take_over_closes_the_kept_link() {
        let _g = turn();
        crate::slippi_link::set_inprocess(true);
        crate::slippi_link::set_bind_ip(0x7F000001);
        let udp = UdpTransport::open(0x7F000001, 0).expect("bind");
        let port = udp.local_port();
        let peer = melee_net::transport::Addr::new(0x7F000001, port.wrapping_add(1));
        let spec = crate::slippi_link::hand_back(Client::new(Box::new(udp), 0, peer, 1)).expect("hand back");
        assert!(crate::slippi_link::keeping(), "the set's link is kept for the select");
        let mode = melee_modes::tu::slippi_online::MODE_DIRECT;
        std::env::set_var("MELEE_SLIPPI_REMATCH", format!("127.0.0.1:{};{port};0;1;{mode};;0;1;{spec}", port.wrapping_add(1)));
        // the select is cancelled (hold Z) before the take-over thread gets its turn
        one_session(|| {
            assert_eq!(start_rematch(), Some(mode));
            sc::with(|o| {
                o.disconnect = true;
                o.cancel = true;
            });
        });
        let t = Instant::now();
        while (crate::slippi_link::keeping() || sc::with(|o| o.conn) != sc::CONN_IDLE) && t.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!crate::slippi_link::keeping(), "the kept link was taken and closed");
        assert_eq!(sc::with(|o| o.conn), sc::CONN_IDLE, "the select is idle, not left on connecting");
    }

    /// Round 3 (MEDIUM): one session at a time from the search through the lock-in: a second waits for the first
    /// to end (it was let go after matchmaking, and link / lock_in ran beside the next search).
    #[test]
    fn one_session_at_a_time() {
        let first_done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let d = first_done.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let a = std::thread::spawn(move || {
            one_session(|| {
                tx.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(200));
                d.store(true, std::sync::atomic::Ordering::SeqCst);
            })
        });
        rx.recv().unwrap(); // the first is in
        let saw = one_session(|| first_done.load(std::sync::atomic::Ordering::SeqCst));
        a.join().unwrap();
        assert!(saw, "the second session ran only after the first ended");
    }
}
